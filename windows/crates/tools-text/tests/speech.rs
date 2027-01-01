//! Text to Speech with the voices on this PC. Playback is muted. The neural voice part needs
//! `TOOLSHED_TEST_DATA` (with `TOOLSHED_TEST_DOWNLOAD=1` to fetch the engine and a voice, about
//! 137 MB).

use std::path::Path;
use std::process::Command;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::{Duration, Instant};
use toolshed_kit::{json, Ctx, Result, Value};
use toolshed_tools_text::speech::{self, chunks};

fn call(action: &str, args: Value) -> Result<Value> {
    speech::call(&Ctx::silent(), action, &args)
}

/// Loudest sample in dB, decoded by FFmpeg; None when FFmpeg isn't available.
fn peak(file: &Path) -> Option<f64> {
    let ffmpeg = Path::new(&std::env::var_os("TOOLSHED_BIN")?).join("ffmpeg.exe");
    let out = Command::new(ffmpeg).arg("-i").arg(file).args(["-af", "volumedetect", "-f", "null", "-"]).output().ok()?;
    let log = String::from_utf8_lossy(&out.stderr).into_owned();
    let value = log.split("max_volume: ").nth(1)?.split(' ').next()?;
    value.parse().ok()
}

fn save_all(folder: &Path, voice: &str, text: &str, label: &str) {
    for format in ["wav", "m4a", "mp3"] {
        let path = folder.join(format!("{label}.{format}"));
        let saved = call("save", json!({ "voice": voice, "text": text, "path": path })).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(saved["bytes"].as_u64(), Some(bytes.len() as u64));
        assert!(saved["seconds"].as_f64().unwrap() > 0.8, "{saved}");
        match format {
            "wav" => assert_eq!(&bytes[..4], b"RIFF"),
            "m4a" => assert_eq!(&bytes[4..8], b"ftyp"),
            _ => assert!(bytes.starts_with(b"ID3") || bytes[0] == 0xFF, "{:?}", &bytes[..4]),
        }
        let level = peak(&path);
        println!("{label}.{format}: {} bytes, {:.2}s, peak {level:?} dB", bytes.len(), saved["seconds"].as_f64().unwrap());
        assert!(level.is_none_or(|db| db > -20.0), "silent recording");
        assert!(!folder.join(format!("{label}.{format}.part")).exists());
    }
}

#[test]
fn splits_text_into_pieces() {
    let text = "One. Two! 三。 ".repeat(100) + &"x".repeat(2500);
    let pieces = chunks(&text);
    assert!(pieces.len() > 3);
    assert!(pieces.iter().all(|&(a, b)| b - a <= 900));
    assert_eq!(pieces.iter().map(|&(a, b)| b - a).sum::<usize>(), text.len());
    assert!(chunks(" \n ... ").is_empty());
}

// One test, because the data folder is an environment variable shared by the whole process.
#[test]
fn speaks_and_saves() {
    let folder = std::env::temp_dir().join(format!("toolshed-speech-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let data = std::env::var_os("TOOLSHED_TEST_DATA");
    std::env::set_var("TOOLSHED_DATA", data.clone().unwrap_or_else(|| folder.join("data").into()));

    let listed = call("voices", json!({})).unwrap();
    let voices = listed["voices"].as_array().unwrap().clone();
    for v in &voices {
        println!("{} | {} | {} | {}", v["name"], v["language"], v["engine"], v["installed"]);
    }
    assert!(voices.iter().any(|v| v["engine"] == "neural"));
    for removed in ["piper:en_US-joe-medium", "piper:en_GB-alba-medium", "piper:en_US-libritts_r-medium"] {
        assert!(!voices.iter().any(|v| v["id"] == removed), "{removed} must be removed");
    }
    for lang in ["en", "de", "es", "fr", "pt", "nl", "pl", "uk", "vi"] {
        assert!(
            voices.iter().any(|v| v["engine"] == "neural" && v["language"].as_str().unwrap_or("").starts_with(lang)),
            "missing neural voice for {lang}"
        );
    }
    assert!(call("save", json!({ "text": "hi", "path": folder.join("a.ogg") })).is_err());
    assert!(call("save", json!({ "text": "  ", "path": folder.join("a.wav") })).is_err());
    assert!(call("speak", json!({ "text": "" })).is_err());
    assert!(call("speak", json!({ "text": "hi", "voice": "win:nothing" })).is_err());
    assert!(call("download", json!({ "voice": "piper:nothing" })).is_err());

    let text_file = folder.join("note.txt");
    std::fs::write(&text_file, "\u{FEFF}Line one\r\nLine two").unwrap();
    assert_eq!(call("load", json!({ "path": text_file })).unwrap()["text"], "Line one\nLine two");

    if !voices.iter().any(|v| v["engine"] == "windows") {
        println!("skipped: no Windows voice is installed");
        return;
    }
    let default = listed["default"].as_str().unwrap().to_string();
    println!("default: {default}");
    save_all(&folder, &default, "Toolshed reads this sentence aloud. Then it saves it to a file.", "windows");
    let length = |rate: f64| {
        let path = folder.join("rate.wav");
        call("save", json!({ "text": "The quick brown fox jumps over the lazy dog.", "path": path, "rate": rate })).unwrap()["seconds"]
            .as_f64()
            .unwrap()
    };
    assert!(length(2.0) < length(1.0) && length(1.0) < length(0.5));
    if let Some(korean) = voices.iter().find(|v| v["engine"] == "windows" && v["language"] == "ko-KR") {
        save_all(&folder, korean["id"].as_str().unwrap(), "안녕하세요. 오늘도 좋은 하루 보내세요.", "korean");
    }

    // Muted: this checks that playback runs to the end, and that Stop and Cancel end it.
    let started = Instant::now();
    let done = call("speak", json!({ "text": "Muted playback check. Second sentence.", "volume": 0.0 })).unwrap();
    assert_eq!(done["finished"], true);
    assert!(started.elapsed() > Duration::from_secs(1), "ended too early: {:?}", started.elapsed());
    let long = "This sentence is read until somebody presses stop. ".repeat(40);
    let reading = std::thread::spawn({
        let long = long.clone();
        move || call("speak", json!({ "text": long, "volume": 0.0 }))
    });
    std::thread::sleep(Duration::from_millis(1500));
    let asked = Instant::now();
    call("stop", json!({})).unwrap();
    assert_eq!(reading.join().unwrap().unwrap()["finished"], false);
    assert!(asked.elapsed() < Duration::from_secs(3), "{:?}", asked.elapsed());
    let cancel = Arc::new(AtomicBool::new(true));
    let cancelled = Ctx::new(|_| {}, |_, _| {}, cancel, Vec::new());
    let out = speech::call(&cancelled, "speak", &json!({ "text": long, "volume": 0.0 })).unwrap();
    assert_eq!(out["finished"], false);

    if data.is_none() {
        // An already-downloaded voice from the older pin (different file sizes) must not be
        // treated as installed or used.
        let piper_dir = folder.join("data").join("voices").join("piper");
        std::fs::create_dir_all(&piper_dir).unwrap();
        std::fs::write(piper_dir.join("de_DE-thorsten-medium.onnx"), b"old-pin-onnx").unwrap();
        std::fs::write(piper_dir.join("de_DE-thorsten-medium.onnx.json"), b"old-pin-json").unwrap();
        let after = call("voices", json!({})).unwrap();
        let thorsten = after["voices"].as_array().unwrap().iter().find(|v| v["id"] == "piper:de_DE-thorsten-medium").unwrap();
        assert_eq!(thorsten["installed"], false);
        assert!(call("save", json!({ "voice": "piper:de_DE-thorsten-medium", "text": "Hallo.", "path": folder.join("old.wav") })).is_err());
        println!("skipped neural voice: set TOOLSHED_TEST_DATA");
        return;
    }
    let id = "piper:en_US-kristin-medium";
    if std::env::var_os("TOOLSHED_TEST_DOWNLOAD").is_some() {
        call("download", json!({ "voice": id })).unwrap();
    }
    let voices = call("voices", json!({})).unwrap();
    let neural = voices["voices"].as_array().unwrap().iter().find(|v| v["id"] == id).unwrap().clone();
    if neural["installed"] == true {
        let started = Instant::now();
        save_all(&folder, id, "Neural voices sound more natural.\nThey run on this computer, café included", "neural");
        println!("neural: three saves in {:?}", started.elapsed());
        let done = call("speak", json!({ "voice": id, "text": "Muted neural check. Second sentence.", "volume": 0.0 })).unwrap();
        assert_eq!(done["finished"], true);
    } else {
        println!("skipped kristin neural voice: not downloaded ({})", neural["size"]);
    }

    let moved = [
        ("piper:de_DE-thorsten-medium", "Guten Tag, dies ist ein kurzer Test."),
        ("piper:es_ES-davefx-medium", "Hola, esta es una prueba corta."),
        ("piper:fr_FR-siwis-medium", "Bonjour, ceci est un court essai."),
        ("piper:pt_BR-faber-medium", "Olá, este é um teste curto."),
        ("piper:nl_BE-nathalie-medium", "Hallo, dit is een korte test."),
        ("piper:pl_PL-gosia-medium", "Cześć, to jest krótki test."),
        ("piper:vi_VN-vais1000-medium", "Xin chào, đây là một bài kiểm tra ngắn."),
    ];
    for (vid, sentence) in moved {
        let entry = voices["voices"].as_array().unwrap().iter().find(|v| v["id"] == vid).unwrap();
        if entry["installed"] != true {
            println!("skipped {vid}: not downloaded ({})", entry["size"]);
            continue;
        }
        let wav_path = folder.join(format!("{}.wav", vid.trim_start_matches("piper:")));
        let saved = call("save", json!({ "voice": vid, "text": sentence, "path": wav_path })).unwrap();
        let bytes = std::fs::read(&wav_path).unwrap();
        assert_eq!(&bytes[..4], b"RIFF");
        assert!(saved["seconds"].as_f64().unwrap() > 0.5, "{vid}: {saved}");
        let done = call("speak", json!({ "voice": vid, "text": sentence, "volume": 0.0 })).unwrap();
        assert_eq!(done["finished"], true);
        println!("{vid}: saved {:.2}s and spoke muted", saved["seconds"].as_f64().unwrap());
    }
    println!("files left in {}", folder.display());
}

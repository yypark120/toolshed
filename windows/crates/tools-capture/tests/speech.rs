//! Transcribe and Add Subtitles from speech. The speech is synthesized by FFmpeg's `flite` source.
//!
//! The Whisper tests need `ggml-tiny.bin` in the folder `TOOLSHED_MODELS` points at; they skip
//! without it. Nothing is downloaded here except from a server these tests start on this PC.

mod common;

use common::*;
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::sync::{Arc, Mutex};
use toolshed_kit::{json, Ctx, Value};
use toolshed_tools_capture::speech::{self, Request};
use toolshed_tools_capture::{add_subtitles, models, transcribe};

const SENTENCE: &str = "The quick brown fox jumps over the lazy dog. This computer turns speech into text.";

fn speak(out: &Path, lead_seconds: f64) {
    let voice = format!("flite=text='{SENTENCE}':voice=slt");
    let delay = format!("adelay={}:all=1", (lead_seconds * 1000.0) as u64);
    make(&["-f", "lavfi", "-i", &voice, "-af", &delay], out);
}

fn has_tiny() -> bool {
    let found = models::installed(models::find("tiny").unwrap()).is_some();
    if !found {
        eprintln!("SKIPPED: ggml-tiny.bin isn't in TOOLSHED_MODELS");
    }
    found
}

fn whisper<'a>(language: &'a str) -> Request<'a> {
    Request { engine: "whisper", model: "tiny", language, download: false }
}

fn heard(text: &str, words: &[&str]) {
    let lower = text.to_lowercase();
    let found = words.iter().filter(|w| lower.contains(**w)).count();
    assert!(found * 4 >= words.len() * 3, "heard {text:?}");
}

const EXPECTED: [&str; 8] = ["quick", "brown", "fox", "lazy", "dog", "computer", "speech", "text"];

#[test]
fn whisper_transcribes_with_times_on_the_recordings_clock() {
    if !has_ffmpeg() || !has_tiny() {
        return;
    }
    let dir = Scratch::new();
    // Speech after 40 s of silence: the silent part is skipped but times must still be right.
    let late = dir.join("late.wav");
    speak(&late, 40.0);
    let progress = Arc::new(Mutex::new(Vec::new()));
    let log = progress.clone();
    let ctx = Ctx::new(move |f| log.lock().unwrap().push(f), |_, _| {}, Default::default(), Vec::new());
    let got = speech::transcribe(&ctx, &late, &whisper("en-US")).unwrap();
    assert_eq!((got.engine, got.model), ("whisper", Some("tiny")));
    heard(&got.text(), &EXPECTED);
    assert!(got.words.iter().all(|w| w.0 > 38.0 && w.0 < duration(&late) + 0.1), "{:?}", got.words);
    assert!(got.words.windows(2).all(|p| p[0].0 <= p[1].0), "{:?}", got.words);
    assert!(!progress.lock().unwrap().is_empty());
}

#[test]
fn a_long_recording_is_cut_in_pauses() {
    if !has_ffmpeg() || !has_tiny() {
        return;
    }
    let dir = Scratch::new();
    let one = dir.join("one.wav");
    speak(&one, 0.8);
    let long = dir.join("long.wav");
    // Nine sentences, about a minute: more than two of Whisper's windows.
    make(&["-stream_loop", "8", "-i", &one.to_string_lossy(), "-c", "copy"], &long);
    let got = speech::transcribe(&Ctx::silent(), &long, &whisper("auto")).unwrap();
    assert_eq!(got.language, "auto");
    let text = got.text().to_lowercase();
    assert!(text.matches("fox").count() >= 7, "{text}");
    assert!(got.words.last().unwrap().0 > duration(&long) - 6.0, "{:?}", got.words.last());
}

#[test]
fn model_path_with_awkward_characters() {
    if !has_ffmpeg() || !has_tiny() {
        return;
    }
    // The filter escaping is what matters, so a copy of the model goes where escaping is needed.
    let dir = Scratch::new();
    let odd = dir.join("it's [1], 50%; done");
    std::fs::create_dir_all(&odd).unwrap();
    let copy = odd.join("ggml-tiny.bin");
    let original = models::installed(models::find("tiny").unwrap()).unwrap();
    std::fs::copy(original, &copy).unwrap();
    let wav = dir.join("s.wav");
    speak(&wav, 0.2);
    let filter = format!(
        "aformat=sample_rates=16000:channel_layouts=mono,whisper=model={}:language=en:queue=25:destination=out.txt",
        speech::filter_value(&copy)
    );
    toolshed_kit::ffmpeg::run_in(&Ctx::silent(), &["-i", &wav.to_string_lossy(), "-af", &filter, "-f", "null", "-"], Some(&dir.0)).unwrap();
    heard(&std::fs::read_to_string(dir.join("out.txt")).unwrap(), &EXPECTED);
}

#[test]
fn the_page_transcribes_edits_and_saves() {
    if !has_ffmpeg() || !has_tiny() {
        return;
    }
    let dir = Scratch::new();
    let video = dir.join("talk.mp4");
    let voice = format!("flite=text='{SENTENCE}':voice=slt");
    make(&["-f", "lavfi", "-i", "testsrc=size=320x240:rate=10:duration=8", "-f", "lavfi", "-i", &voice, "-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac"], &video);
    let ctx = Ctx::silent();
    let call = |action: &str, args: Value| transcribe::call(&ctx, action, &args);
    let path = video.to_string_lossy().into_owned();

    let status = call("status", json!({})).unwrap();
    assert_eq!(status["whisper"], true);
    assert!(status["models"].as_array().unwrap().iter().any(|m| m["id"] == "tiny" && m["installed"] == true));
    assert!(!status["windowsLanguages"].as_array().unwrap().is_empty(), "{status}");

    let got = call("transcribe", json!({ "path": path, "model": "tiny", "language": "en" })).unwrap();
    let text = got["text"].as_str().unwrap().to_string();
    heard(&text, &EXPECTED);

    let txt = call("save", json!({ "source": path, "format": "txt", "text": "edited text" })).unwrap();
    assert!(txt["path"].as_str().unwrap().ends_with("talk.txt"));
    assert_eq!(std::fs::read_to_string(txt["path"].as_str().unwrap()).unwrap(), "edited text");

    // Editing a word keeps the timings.
    let edited = text.replacen("fox", "wolf", 1).replacen("Fox", "Wolf", 1);
    let srt = call("save", json!({ "source": path, "format": "srt", "text": edited, "recognized": text, "words": got["words"] })).unwrap();
    let cues = toolshed_tools_capture::subtitles::read(Path::new(srt["path"].as_str().unwrap())).unwrap();
    let all = cues.iter().map(|c| c.text.as_str()).collect::<Vec<_>>().join(" ").to_lowercase();
    assert!(all.contains("wolf") && !all.contains("fox"), "{all}");
    assert!(cues.windows(2).all(|p| p[0].end <= p[1].start + 0.01));

    assert!(call("save", json!({ "source": path, "format": "srt", "text": "x", "words": [] })).is_err());
    assert!(call("transcribe", json!({})).is_err());
    assert!(call("nonsense", json!({})).is_err());

    // And the whole way through Add Subtitles, from the speech.
    let mut opts = add_subtitles::ui().default_opts();
    opts["model"] = json!("tiny");
    opts["language"] = json!("en");
    opts["style"] = json!("soft");
    let out = add_subtitles::each(&ctx, &video, &opts).unwrap();
    heard(&subtitle_track(&out).replace('\n', " "), &["quick", "brown", "lazy", "computer"]);
}

#[test]
fn windows_dictation_transcribes() {
    if !has_ffmpeg() {
        return;
    }
    if !speech::windows_languages(&Ctx::silent()).iter().any(|l| l == "en-US") {
        eprintln!("SKIPPED: no en-US Windows recognizer");
        return;
    }
    let dir = Scratch::new();
    let wav = dir.join("say é.wav");
    speak(&wav, 3.0);
    let got = speech::transcribe(&Ctx::silent(), &wav, &Request { engine: "windows", model: "", language: "en-US", download: false }).unwrap();
    assert_eq!((got.engine, got.model), ("windows", None));
    // Noticeably less accurate than Whisper, so only half the words are asked for.
    let text = got.text().to_lowercase();
    assert!(EXPECTED.iter().filter(|w| text.contains(**w)).count() >= 4, "{text}");
    assert!(got.words.first().unwrap().0 > 2.5, "{:?}", got.words.first());
    let missing = speech::transcribe(&Ctx::silent(), &wav, &Request { engine: "windows", model: "", language: "xx-XX", download: false });
    assert!(missing.unwrap_err().message.contains("no speech recognizer"));
}

#[test]
fn silence_and_missing_things() {
    if !has_ffmpeg() {
        return;
    }
    let dir = Scratch::new();
    let quiet = dir.join("quiet.wav");
    make(&["-f", "lavfi", "-i", "anullsrc=r=16000:cl=mono:d=5"], &quiet);
    let ctx = Ctx::silent();
    assert!(speech::transcribe(&ctx, &dir.join("gone.wav"), &whisper("en")).unwrap_err().message.contains("can't be found"));
    if has_tiny() {
        assert!(speech::transcribe(&ctx, &quiet, &whisper("en")).unwrap().words.is_empty());
        let err = transcribe::call(&ctx, "transcribe", &json!({ "path": quiet.to_string_lossy(), "model": "tiny" })).unwrap_err();
        assert_eq!(err.message, "No speech was recognized.");
    }
    if models::installed(models::find("small").unwrap()).is_none() {
        let err = speech::transcribe(&ctx, &quiet, &Request { engine: "whisper", model: "small", language: "en", download: false });
        assert!(err.unwrap_err().message.contains("isn't downloaded yet"));
    }
}

/// Serves one body for every request, on this PC only.
fn serve(body: &'static [u8]) -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/model.bin", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut reader = BufReader::new(stream);
            let mut line = String::new();
            while reader.read_line(&mut line).unwrap_or(0) > 2 {
                line.clear();
            }
            let mut stream = reader.into_inner();
            let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
            let _ = stream.write_all(body);
        }
    });
    url
}

#[test]
fn downloaded_models_are_checked() {
    let dir = Scratch::new();
    let out = dir.join("models/ggml-test.bin");
    let url = serve(b"pretend model");
    let good = "4be2816a58063e1b41d9d88205d108e1aac6493ebb67839ca8976e0ea0c02be5";
    let bad = "0000000000000000000000000000000000000000000000000000000000000000";
    let ctx = Ctx::silent();
    let err = models::fetch(&ctx, &url, &out, 13, bad).unwrap_err();
    assert!(err.message.contains("damaged"), "{}", err.message);
    assert_eq!(std::fs::read_dir(dir.join("models")).unwrap().count(), 0, "a part file was left");
    models::fetch(&ctx, &url, &out, 13, good).unwrap();
    assert_eq!(std::fs::read(&out).unwrap(), b"pretend model");
    let refused = models::fetch(&ctx, "http://127.0.0.1:1/none", &dir.join("x.bin"), 1, bad).unwrap_err();
    assert!(refused.message.starts_with("Couldn't download the speech model"), "{}", refused.message);
    assert_eq!(models::MODELS.len(), 4);
    assert!(models::find("huge").is_err());
    assert_eq!(models::url(models::find("base").unwrap()), "https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/ggml-base.bin");
}

#[test]
#[ignore = "goes online: downloads the 74 MB tiny model from Hugging Face"]
fn downloads_the_real_model() {
    let dir = Scratch::new();
    let model = models::find("tiny").unwrap();
    let out = dir.join(model.file);
    models::fetch(&Ctx::silent(), &models::url(model), &out, model.bytes, model.sha256).unwrap();
    assert_eq!(std::fs::metadata(out).unwrap().len(), model.bytes);
}

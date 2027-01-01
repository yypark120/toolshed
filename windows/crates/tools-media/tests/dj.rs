//! Checks for Merge Audio, Split, the DJ tools and what the audio player draws. Like `media.rs`
//! they make their own samples with FFmpeg and pass with a note when it isn't installed
//! (`TOOLSHED_BIN=<folder with ffmpeg.exe and ffprobe.exe>`).

use std::path::{Path, PathBuf};
use std::time::Instant;
use toolshed_kit::{ffmpeg, json, Ctx, Value};
use toolshed_tools_media::{analysis, dj, player, split};

macro_rules! need_ffmpeg {
    () => {
        if ffmpeg::path().is_none() || ffmpeg::probe_path().is_none() {
            println!("(FFmpeg not installed: skipped)");
            return;
        }
    };
}

fn work(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join("toolshed-media-tests").join(format!("{}-dj-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn make(args: &[&str], out: &Path) {
    let text = out.to_string_lossy().into_owned();
    let mut all = args.to_vec();
    all.push(&text);
    ffmpeg::run(&Ctx::silent(), &all).unwrap_or_else(|e| panic!("couldn't make {}: {}", out.display(), e.message));
}

/// A kick on every beat at `bpm` over an A minor chord.
fn beat(dir: &Path, name: &str, bpm: f64, seconds: u32) -> PathBuf {
    let period = 60.0 / bpm;
    let expr = format!("aevalsrc='0.6*sin(2*PI*60*t)*exp(-25*mod(t\\,{period}))+0.08*(sin(2*PI*220*t)+sin(2*PI*261.63*t)+sin(2*PI*329.63*t))':s=44100:d={seconds}");
    let out = dir.join(name);
    make(&["-f", "lavfi", "-i", &expr, "-ac", "2"], &out);
    out
}

fn opts(v: Value) -> toolshed_kit::Opts {
    v
}

fn seconds(file: &Path) -> f64 {
    ffmpeg::duration(&Ctx::silent(), file)
}

fn timed<T>(label: &str, f: impl FnOnce() -> T) -> T {
    let start = Instant::now();
    let value = f();
    println!("{label}: {:.2} s", start.elapsed().as_secs_f64());
    value
}

#[test]
fn tempo_key_and_loops() {
    need_ffmpeg!();
    let dir = work("tempo");
    let ctx = Ctx::silent();
    for bpm in [90.0, 128.0, 140.0, 174.0] {
        let file = beat(&dir, &format!("beat {bpm}.wav"), bpm, 60);
        let t = timed("analyze 60 s", || analysis::track(&ctx, &file).unwrap());
        println!("{bpm} -> {} {} {} first {:.3}", t.bpm, t.key, t.camelot, t.first_beat);
        assert!((t.bpm - bpm).abs() < 0.3, "{bpm} read as {}", t.bpm);
        assert_eq!((t.key.as_str(), t.camelot.as_str()), ("A minor", "8A"));
        assert!(t.first_beat < 0.08, "first beat {}", t.first_beat);
    }
    let file = beat(&dir, "loops.mp3", 120.0, 33);
    let folder = timed("loops of a 33 s track", || dj::export_loops(&ctx, &file, 120.0, 4, 0.0).unwrap());
    assert_eq!(folder.file_name().unwrap(), "loops loops");
    let first = folder.join("loops 120bpm 4bar 01.wav");
    assert!(first.is_file(), "{:?}", std::fs::read_dir(&folder).unwrap().collect::<Vec<_>>());
    assert!((seconds(&first) - 8.0).abs() < 0.001);
    assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 4);
    let info = ffmpeg::probe_json(&ctx, &first, &["-show_entries", "stream=codec_name,channels"]).unwrap();
    assert_eq!(info["streams"][0]["codec_name"], "pcm_s24le");
    assert!(dj::export_loops(&ctx, &file, 120.0, 16, 30.0).unwrap_err().message.contains("shorter than one loop"));
    assert_eq!(dj::loop_starts(120.0, 4, 0.5, 33.0), vec![0.5, 8.5, 16.5, 24.5]);

    let short = beat(&dir, "short.wav", 120.0, 2);
    assert!(analysis::track(&ctx, &short).unwrap_err().message.contains("too short"));
    let quiet = dir.join("silent.wav");
    make(&["-f", "lavfi", "-i", "anullsrc=r=44100:cl=mono", "-t", "6"], &quiet);
    assert!(analysis::track(&ctx, &quiet).unwrap_err().message.contains("no beat"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn track_check() {
    need_ffmpeg!();
    let dir = work("quality");
    let ctx = Ctx::silent();
    let noise = dir.join("noise.wav");
    make(&["-f", "lavfi", "-i", "anoisesrc=r=44100:a=0.3:d=20:seed=1", "-ac", "2"], &noise);
    let q = timed("quality of 20 s", || analysis::quality(&ctx, &noise).unwrap());
    println!("noise: {} LUFS, peak {}, clipped {}, cutoff {}", q.loudness, q.peak, q.clipped, q.cutoff);
    assert!(q.cutoff > 20_000.0 && q.clipped == 0);
    assert!(q.bandwidth().text.contains("the full range"), "{}", q.bandwidth().text);

    let low = dir.join("low.mp3");
    make(&["-i", &noise.to_string_lossy(), "-c:a", "libmp3lame", "-b:a", "96k"], &low);
    let q = analysis::quality(&ctx, &low).unwrap();
    println!("96k mp3: cutoff {}, {} kbps", q.cutoff, q.kilobits);
    assert!(q.cutoff < 19_000.0, "{}", q.cutoff);

    let loud = dir.join("clipped.wav");
    make(&["-f", "lavfi", "-i", "sine=f=100:r=44100:d=5", "-af", "volume=20"], &loud);
    let q = analysis::quality(&ctx, &loud).unwrap();
    assert!(q.clipped > 100, "{}", q.clipped);
    assert_eq!(q.overall(), analysis::Verdict::Poor);
    assert!(q.clipping().text.starts_with("Clips in "));

    // Runs are counted per channel, and a jump between extremes starts a new one.
    let mut c = analysis::Clipping::new(2);
    c.add(&[1.0, 0.0, 1.0, 0.0, 1.0, 0.0, -1.0, 0.0, -1.0, 0.0]);
    assert_eq!(c.total, 1);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn tags_round_trip() {
    need_ffmpeg!();
    let dir = work("tags");
    let ctx = Ctx::silent();
    let art = dir.join("art.jpg");
    make(&["-f", "lavfi", "-i", "color=c=red:s=64x64", "-frames:v", "1"], &art);
    for ext in ["mp3", "flac", "m4a", "ogg", "opus", "aiff", "wav"] {
        let file = beat(&dir, &format!("song.{ext}"), 120.0, 4);
        let o = opts(json!({ "title": "Night", "artist": "Nobody", "bpm": "128", "key": "8A", "year": "2026", "artwork": art.to_string_lossy() }));
        let out = dj::tags_each(&ctx, &file, &o).unwrap_or_else(|e| panic!("{ext}: {}", e.message));
        assert_eq!(out.file_name().unwrap().to_string_lossy(), format!("song tagged.{ext}"));
        // The sound is copied, all of it, art or no art.
        assert!((seconds(&out) - seconds(&file)).abs() < 0.1, "{ext}: {} of {}", seconds(&out), seconds(&file));
        let t = dj::read_tags(&ctx, &out);
        println!("{ext}: {t:?}");
        assert_eq!((t.title.as_str(), t.artist.as_str()), ("Night", "Nobody"), "{ext}");
        if dj::keeps_bpm_and_key(ext) {
            assert_eq!((t.bpm.as_str(), t.key.as_str()), ("128", "8A"), "{ext}");
        }
        if dj::keeps_artwork(ext) {
            let v = ffmpeg::probe_json(&ctx, &out, &["-select_streams", "v", "-show_entries", "stream=index"]).unwrap();
            assert_eq!(v["streams"].as_array().map(Vec::len), Some(1), "{ext} art");
        }
        // Empty fields keep what the file has.
        let again = dj::tags_each(&ctx, &out, &opts(json!({ "album": "Second" }))).unwrap();
        let t = dj::read_tags(&ctx, &again);
        assert_eq!((t.title.as_str(), t.album.as_str()), ("Night", "Second"), "{ext}");
    }
    // The BPM Finder's tagged copy.
    let file = beat(&dir, "find.mp3", 128.0, 20);
    let out = dj::bpm_tag(&ctx, &file, &opts(json!({}))).unwrap();
    let t = dj::read_tags(&ctx, &out);
    assert_eq!((t.bpm.as_str(), t.key.as_str()), ("128", "8A"));
    let m4a = beat(&dir, "no.m4a", 128.0, 5);
    assert!(dj::bpm_tag(&ctx, &m4a, &opts(json!({}))).unwrap_err().message.contains("can't hold"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn tempo_and_pitch() {
    need_ffmpeg!();
    let dir = work("pitch");
    let ctx = Ctx::silent();
    let file = beat(&dir, "song.wav", 120.0, 20);
    assert!(dj::tempo_each(&ctx, &file, &opts(json!({}))).unwrap_err().message.contains("first"));
    let out = timed("tempo and pitch, 20 s", || dj::tempo_each(&ctx, &file, &opts(json!({ "percent": 110.0, "semitones": -2.0 }))).unwrap());
    assert_eq!(out.file_name().unwrap().to_string_lossy(), "song 110pct -2st.wav");
    assert!((seconds(&out) - 20.0 / 1.1).abs() < 0.001, "{}", seconds(&out));
    assert!((analysis::track(&ctx, &out).unwrap().bpm - 132.0).abs() < 0.5);
    let m4a = dj::tempo_each(&ctx, &file, &opts(json!({ "percent": 100.0, "semitones": 3.0, "format": "m4a" }))).unwrap();
    assert_eq!(m4a.file_name().unwrap().to_string_lossy(), "song +3st.m4a");
    assert_eq!(dj::tempo_suffix(112.5, 0.0), " 112.5pct");
    let clip = dj::tempo_call(&ctx, "preview", &json!({ "path": file.to_string_lossy(), "from": 5.0, "percent": 90.0, "semitones": 1.0, "length": 5.0 })).unwrap();
    let path = PathBuf::from(clip["path"].as_str().unwrap());
    assert!((seconds(&path) - 5.0).abs() < 0.1 && (clip["next"].as_f64().unwrap() - 9.5).abs() < 0.001);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn merge_and_split() {
    need_ffmpeg!();
    let dir = work("split");
    let ctx = Ctx::silent();
    let a = beat(&dir, "a.mp3", 120.0, 6);
    let b = beat(&dir, "b.wav", 100.0, 4);
    let merged = timed("merge 10 s", || split::merge(&ctx, &[a.clone(), b], &opts(json!({}))).unwrap());
    assert_eq!(merged.file_name().unwrap(), "Merged.m4a");
    assert!((seconds(&merged) - 10.0).abs() < 0.15, "{}", seconds(&merged));
    assert!(split::merge(&ctx, &[a.clone()], &opts(json!({}))).is_err());

    let folder = timed("split 6 s in 3", || split::split(&ctx, &a, &opts(json!({ "mode": "parts", "parts": 3 }))).unwrap());
    assert_eq!(folder.file_name().unwrap(), "a parts");
    assert!((seconds(&folder.join("a part 3.mp3")) - 2.0).abs() < 0.1);
    assert!(split::split(&ctx, &a, &opts(json!({ "mode": "length", "minutes": 10.0 }))).unwrap_err().message.contains("shorter than that"));
    assert!(split::split(&ctx, &a, &opts(json!({ "mode": "silence" }))).unwrap_err().message.contains("no pauses"));

    let gaps = dir.join("gaps.wav");
    make(&["-f", "lavfi", "-i", "aevalsrc='0.5*sin(2*PI*440*t)*(1-between(t\\,4\\,6))':s=44100:d=10"], &gaps);
    let folder = split::split(&ctx, &gaps, &opts(json!({ "mode": "silence" }))).unwrap();
    assert!((seconds(&folder.join("gaps part 1.wav")) - 5.0).abs() < 0.1);

    let clip = dir.join("clip.webm");
    make(&["-f", "lavfi", "-i", "testsrc=s=160x120:r=10:d=6", "-c:v", "libvpx-vp9"], &clip);
    let folder = split::split(&ctx, &clip, &opts(json!({ "mode": "length", "minutes": 0.05 }))).unwrap();
    assert!(folder.join("clip part 1.mp4").is_file() && folder.join("clip part 2.mp4").is_file());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn player_profile_and_source() {
    need_ffmpeg!();
    let dir = work("player");
    let ctx = Ctx::silent();
    let file = beat(&dir, "song.aiff", 120.0, 12);
    let p = timed("profile 12 s", || player::profile(&ctx, &file).unwrap());
    assert!((p["duration"].as_f64().unwrap() - 12.0).abs() < 0.01);
    assert_eq!(p["peaks"].as_array().unwrap().len(), 600);
    // (12 s × 22050 − 1024) / 735 + 1 windows of 32 bands, in base64.
    let frames = (12 * 22_050 - 1024) / 735 + 1;
    assert_eq!(p["levels"].as_str().unwrap().len(), (frames * 32usize).div_ceil(3) * 4);
    let copy = player::source(&ctx, &file).unwrap();
    assert_ne!(copy, file);
    assert!((seconds(&copy) - 12.0).abs() < 0.01);
    let mp3 = beat(&dir, "song.mp3", 120.0, 3);
    assert_eq!(player::source(&ctx, &mp3).unwrap(), mp3);

    let long = beat(&dir, "long.mp3", 126.0, 600);
    timed("profile of 10 minutes", || player::profile(&ctx, &long).unwrap());
    timed("BPM and key of 10 minutes", || analysis::track(&ctx, &long).unwrap());
    timed("track check of 10 minutes", || analysis::quality(&ctx, &long).unwrap());
    let _ = std::fs::remove_dir_all(&dir);
}

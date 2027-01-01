//! Headless checks for the video and audio tools: the Windows counterpart of the FFmpeg parts of
//! `Tests/ToolChecks/main.swift`. They make their own sample media with FFmpeg's lavfi sources.
//!
//! Point the kit at FFmpeg with `TOOLSHED_BIN=<folder with ffmpeg.exe and ffprobe.exe>`. Without
//! FFmpeg the checks that need it print a note and pass.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use toolshed_kit::shell::{self, Options};
use toolshed_kit::{ffmpeg, json, timecode, Ctx, Result, ToolDef, Ui, Value};
use toolshed_tools_media::{audio, audio_codec_args, frames, info, tools, video};

// MARK: Helpers

fn has_ffmpeg() -> bool {
    ffmpeg::path().is_some() && ffmpeg::probe_path().is_some()
}

macro_rules! need_ffmpeg {
    () => {
        if !has_ffmpeg() {
            println!("(FFmpeg not installed: skipped)");
            return;
        }
    };
}

fn root() -> PathBuf {
    std::env::temp_dir().join("toolshed-media-tests")
}

/// A new, empty folder for one test.
fn work(name: &str) -> PathBuf {
    let dir = root().join(format!("{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn done(dir: &Path) {
    let _ = std::fs::remove_dir_all(dir);
}

fn s(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// Runs FFmpeg to make a sample; the output path goes last.
fn make(args: &[&str], out: &Path) {
    let out_text = s(out);
    let mut all = args.to_vec();
    all.push(&out_text);
    if let Err(e) = ffmpeg::run(&Ctx::silent(), &all) {
        panic!("couldn't make {}: {}", out.display(), e.message);
    }
}

/// The sample files every test copies from, made once.
fn samples() -> &'static PathBuf {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        // Folders left by earlier runs.
        if let Ok(entries) = std::fs::read_dir(root()) {
            let mine = format!("{}-", std::process::id());
            for entry in entries.flatten() {
                if !entry.file_name().to_string_lossy().starts_with(&mine) {
                    let _ = std::fs::remove_dir_all(entry.path());
                }
            }
        }
        let dir = work("samples");
        make(
            &["-f", "lavfi", "-i", "testsrc=size=640x360:rate=30:duration=6", "-f", "lavfi", "-i", "sine=frequency=440:duration=6", "-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac", "-shortest"],
            &dir.join("clip.mp4"),
        );
        make(&["-f", "lavfi", "-i", "testsrc=size=320x240:rate=24:duration=3", "-c:v", "libx264", "-pix_fmt", "yuv420p"], &dir.join("silent.mov"));
        make(
            &["-f", "lavfi", "-i", "testsrc=size=640x280:rate=30:duration=4", "-vf", "pad=640:360:0:40:black", "-c:v", "libx264", "-pix_fmt", "yuv420p"],
            &dir.join("letterbox.mp4"),
        );
        make(&["-f", "lavfi", "-i", "anoisesrc=d=4:c=pink:a=0.2", "-f", "lavfi", "-i", "sine=f=300:d=4", "-filter_complex", "amix=inputs=2"], &dir.join("voice.wav"));
        // A clip with bits to spare, so compressing it makes it smaller.
        make(
            &["-f", "lavfi", "-i", "testsrc2=size=640x360:rate=30:duration=4", "-f", "lavfi", "-i", "sine=frequency=440:duration=4", "-c:v", "libx264", "-b:v", "4M", "-pix_fmt", "yuv420p", "-c:a", "aac", "-shortest"],
            &dir.join("big.mp4"),
        );
        dir
    })
}

/// A copy of a sample in the test's own folder, so results of different tests never meet.
fn sample(name: &str, dir: &Path) -> PathBuf {
    let to = dir.join(name);
    std::fs::copy(samples().join(name), &to).unwrap();
    to
}

fn tool(id: &str) -> ToolDef {
    tools().into_iter().find(|t| t.id == id).unwrap_or_else(|| panic!("no tool {id}"))
}

/// The tool's default options with some replaced.
fn opts(id: &str, changes: Value) -> Value {
    let mut all = (tool(id).ui)().default_opts();
    if let (Some(all), Some(changes)) = (all.as_object_mut(), changes.as_object()) {
        for (k, v) in changes {
            assert!(all.contains_key(k), "{id} has no option {k}");
            all.insert(k.clone(), v.clone());
        }
    }
    all
}

fn each(id: &str, file: &Path, changes: Value) -> Result<PathBuf> {
    (tool(id).each.expect("each"))(&Ctx::silent(), file, &opts(id, changes))
}

fn combine(id: &str, files: &[PathBuf], changes: Value) -> Result<PathBuf> {
    (tool(id).combine.expect("combine"))(&Ctx::silent(), files, &opts(id, changes))
}

fn ok(result: Result<PathBuf>) -> PathBuf {
    match result {
        Ok(path) => {
            assert!(path.exists(), "{} wasn't written", path.display());
            path
        }
        Err(e) => panic!("failed: {}", e.message),
    }
}

fn message(result: Result<PathBuf>) -> String {
    match result {
        Ok(path) => panic!("expected an error, got {}", path.display()),
        Err(e) => e.message,
    }
}

fn name(path: &Path) -> String {
    path.file_name().unwrap().to_string_lossy().into_owned()
}

fn seconds(path: &Path) -> f64 {
    ffmpeg::duration(&Ctx::silent(), path)
}

fn near(path: &Path, want: f64, slack: f64) {
    let got = seconds(path);
    assert!((got - want).abs() < slack, "{} is {got}s long, expected about {want}s", path.display());
}

/// ffprobe's csv output for some entries ("stream=width,height").
fn probe(path: &Path, entries: &str) -> String {
    let probe = ffmpeg::probe_path().unwrap();
    shell::run_text(&Ctx::silent(), probe, &["-v", "error", "-show_entries", entries, "-of", "csv=p=0", &s(path)]).unwrap_or_default().trim().replace("\r\n", "\n")
}

fn size_of(path: &Path) -> (u32, u32) {
    ffmpeg::video_size(&Ctx::silent(), path).unwrap_or((0, 0))
}

fn len(path: &Path) -> u64 {
    std::fs::metadata(path).map(|m| m.len()).unwrap_or(0)
}

/// A context that records the progress it is given.
fn recording() -> (Ctx, Arc<Mutex<Vec<f64>>>) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let sink = seen.clone();
    (Ctx::new(move |v| sink.lock().unwrap().push(v), |_, _| {}, Arc::new(AtomicBool::new(false)), Vec::new()), seen)
}

/// A context that is cancelled after a while.
fn cancelling(after_ms: u64) -> Ctx {
    let flag = Arc::new(AtomicBool::new(false));
    let setter = flag.clone();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(after_ms));
        setter.store(true, Ordering::Relaxed);
    });
    Ctx::new(|_| {}, |_, _| {}, flag, Vec::new())
}

/// One frame as a small RGB picture, for comparing.
fn thumbnail(file: &Path, seek: &[&str]) -> Vec<u8> {
    let mut args: Vec<&str> = vec!["-v", "error", "-nostdin"];
    args.extend_from_slice(seek);
    let file = s(file);
    args.extend(["-i", &file, "-frames:v", "1", "-vf", "scale=64:36", "-f", "rawvideo", "-pix_fmt", "rgb24", "-"]);
    shell::capture(&Ctx::silent(), ffmpeg::path().unwrap(), &args, Options::default()).map(|o| o.stdout).unwrap_or_default()
}

fn difference(a: &[u8], b: &[u8]) -> f64 {
    assert!(!a.is_empty() && a.len() == b.len(), "frames of {} and {} bytes", a.len(), b.len());
    a.iter().zip(b).map(|(x, y)| (*x as f64 - *y as f64).abs()).sum::<f64>() / a.len() as f64
}

fn files_in(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir).map(|e| e.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect()).unwrap_or_default();
    names.sort();
    names
}

// MARK: Without FFmpeg

#[test]
fn registry_has_every_tool() {
    let ids: Vec<&str> = tools().iter().map(|t| t.id).collect();
    let want = [
        "compress-video", "convert-video", "resize-video", "crop-rotate-video", "trim-video", "trim-audio", "merge-videos", "replace-audio", "video-to-gif",
        "change-speed", "extract-frames", "stabilize-video", "reverse-video", "media-info", "mute-video", "extract-audio", "convert-audio", "clean-audio", "even-loudness",
        "merge-audio", "split-media", "bpm-finder", "audio-quality", "audio-tags", "tempo-pitch", "loop-chopper",
    ];
    assert_eq!(ids.len(), 26);
    for id in want {
        assert!(ids.contains(&id), "{id} is missing");
        let t = tool(id);
        let ui = (t.ui)();
        let Ui::Files(files) = &ui else { panic!("{id} should be a Files page") };
        assert!(files.requires.contains(&"ffmpeg".to_string()), "{id} should ask for FFmpeg");
        assert!(t.each.is_some() || t.combine.is_some() || t.inspect.is_some(), "{id} has no function");
        assert!(ui.default_opts().is_object());
    }
}

#[test]
fn timecode_parse_and_format() {
    assert_eq!(timecode::parse("1:05"), Some(65.0));
    assert_eq!(timecode::format(65.0), "1:05");
    // Absurd values once crashed the Mac app.
    assert_eq!(timecode::parse("99999999999999999999"), None);
    assert_eq!(timecode::format(1e300), "0:00");
    assert_eq!(timecode::parse("-5"), None);
}

#[test]
fn atempo_chains() {
    assert_eq!(video::atempo(4.0), "atempo=2.0,atempo=2.0");
    assert_eq!(video::atempo(0.25), "atempo=0.5,atempo=0.5");
    assert_eq!(video::atempo(1.5), "atempo=1.5");
    assert_eq!(video::atempo(f64::NAN), "atempo=1.0");
}

#[test]
fn opus_bitrate_above_192_is_honoured() {
    assert_eq!(audio_codec_args("opus", 256).last().map(String::as_str), Some("256k"));
    assert_eq!(audio_codec_args("opus", 320).last().map(String::as_str), Some("256k"));
    assert_eq!(audio_codec_args("mp3", 320), ["-c:a", "libmp3lame", "-b:a", "320k"]);
    assert_eq!(audio_codec_args("aiff", 192), ["-c:a", "pcm_s16be"]);
    assert_eq!(audio_codec_args("m4a", 128), ["-c:a", "aac", "-b:a", "128k"]);
}

#[test]
fn progress_does_not_restart_after_a_fallback() {
    let (ctx, seen) = recording();
    let rising = frames::RisingProgress::new(&ctx);
    let inner = rising.ctx();
    inner.progress(0.4);
    rising.start_over();
    inner.progress(0.0);
    inner.progress(0.5);
    inner.progress(1.0);
    assert_eq!(*seen.lock().unwrap(), vec![0.4, 0.4, 0.7, 1.0]);
}

#[test]
fn frame_rates_become_the_fractions_ffmpeg_uses() {
    assert_eq!(frames::rational(0.5), Some((1, 2)));
    assert_eq!(frames::rational(25.0), Some((25, 1)));
    assert_eq!(frames::rational(30000.0 / 1001.0), Some((30000, 1001)));
    assert_eq!(frames::rational(1.0 / 9.7), Some((10, 97)));
    assert_eq!(frames::rational(0.0), None);
    assert_eq!(frames::rational(f64::INFINITY), None);
}

#[test]
fn pages_carry_the_mac_presets() {
    let presets = |id: &str, field: &str| -> Vec<f64> { (tool(id).ui)().options().iter().find(|f| f.id == field).unwrap().presets.iter().map(|p| p.value).collect() };
    assert_eq!(presets("compress-video", "target_mb"), [8.0, 10.0, 25.0, 50.0]);
    assert_eq!(presets("change-speed", "speed"), [0.25, 0.5, 0.75, 1.25, 1.5, 2.0, 4.0, 8.0]);
    for id in ["trim-video", "trim-audio", "media-info", "convert-audio"] {
        let Ui::Files(page) = (tool(id).ui)() else { panic!("{id}") };
        assert!(page.view, "{id} has its own page module");
    }
}

#[test]
fn options_match_the_mac_defaults() {
    let d = |id: &str| (tool(id).ui)().default_opts();
    assert_eq!(d("compress-video"), json!({"mode": "size", "target_mb": 25.0, "quality": "medium", "hevc": false}));
    assert_eq!(d("convert-video"), json!({"target": "mp4", "fast": false}));
    assert_eq!(d("resize-video"), json!({"height": "1080"}));
    assert_eq!(d("crop-rotate-video"), json!({"rotate": "none", "crop": "none"}));
    assert_eq!(d("trim-video"), json!({"start": "0:00", "end": "", "mode": "keep", "fast": false}));
    assert_eq!(d("trim-audio"), d("trim-video"));
    assert_eq!(d("replace-audio"), json!({"mode": "replace", "original_volume": 30.0, "loop": true}));
    assert_eq!(d("video-to-gif"), json!({"width": 480.0, "fps": 15.0, "start": "", "length": ""}));
    assert_eq!(d("change-speed"), json!({"speed": 2.0, "drop_audio": false}));
    assert_eq!(d("extract-frames"), json!({"mode": "interval", "seconds": 1.0, "count": 10.0, "at": "0:00", "jpeg": false}));
    assert_eq!(d("stabilize-video"), json!({"strength": "medium"}));
    assert_eq!(d("reverse-video"), json!({"audio": "reverse", "boomerang": false}));
    assert_eq!(d("convert-audio"), json!({"format": "mp3", "kbps": "192"}));
    assert_eq!(d("clean-audio"), json!({"strength": "medium", "cut_rumble": true, "normalize": true}));
    assert_eq!(d("even-loudness"), json!({"target": "voice", "even_out": false}));
    for id in ["merge-videos", "media-info", "mute-video", "extract-audio"] {
        assert_eq!(d(id), json!({}));
    }
}

// MARK: Trim

#[test]
fn trim_video() {
    need_ffmpeg!();
    let dir = work("trim-video");
    let ctx = Ctx::silent();
    let clip = sample("clip.mp4", &dir);
    let a = video::trim(&ctx, &clip, 1.0, Some(3.0), false, false, true).unwrap();
    near(&a, 2.0, 0.25);
    assert_eq!(name(&a), "clip trimmed.mp4");
    let b = video::trim(&ctx, &clip, 1.0, Some(3.0), true, false, true).unwrap();
    near(&b, 4.0, 0.3);
    assert_eq!(name(&b), "clip trimmed 2.mp4", "a second result gets its own name");
    // The end is past the clip.
    let c = video::trim(&ctx, &clip, 1.0, Some(999.0), false, false, true).unwrap();
    near(&c, 5.0, 0.3);
    // A video with no sound.
    let silent = sample("silent.mov", &dir);
    let d = video::trim(&ctx, &silent, 1.0, Some(2.0), true, false, true).unwrap();
    near(&d, 2.0, 0.3);
    assert_eq!(name(&d), "silent trimmed.mp4");
    done(&dir);
}

#[test]
fn trim_video_tool() {
    need_ffmpeg!();
    let dir = work("trim-video-tool");
    let clip = sample("clip.mp4", &dir);
    // The defaults keep the whole clip.
    near(&ok(each("trim-video", &clip, json!({}))), 6.0, 0.3);
    let fast = ok(each("trim-video", &clip, json!({"start": "0:01", "end": "4", "fast": true})));
    near(&fast, 3.0, 1.1); // cuts snap to keyframes
    let cut = ok(each("trim-video", &clip, json!({"start": "1", "end": "0:03", "mode": "remove", "fast": true})));
    near(&cut, 4.0, 0.3);
    assert_eq!(message(each("trim-video", &clip, json!({"start": "3", "end": "2"}))), "The end must come after the start.");
    assert_eq!(message(each("trim-video", &clip, json!({"start": "0:30"}))), "The end must come after the start.");
    assert_eq!(len(&clip), len(&samples().join("clip.mp4")), "the input isn't touched");
    done(&dir);
}

#[test]
fn trim_audio() {
    need_ffmpeg!();
    let dir = work("trim-audio");
    let voice = sample("voice.wav", &dir);
    let e = video::trim(&Ctx::silent(), &voice, 0.5, Some(2.0), false, false, false).unwrap();
    near(&e, 1.5, 0.1);
    assert_eq!(name(&e), "voice trimmed.wav");
    near(&ok(each("trim-audio", &voice, json!({}))), 4.0, 0.1);
    let cut = ok(each("trim-audio", &voice, json!({"start": "1", "end": "2.5", "mode": "remove"})));
    near(&cut, 2.5, 0.1);
    // Formats the Mac doesn't write back come out as M4A.
    let ogg = dir.join("song.ogg");
    make(&["-i", &s(&voice), "-c:a", "libvorbis"], &ogg);
    let m4a = ok(each("trim-audio", &ogg, json!({"end": "0:02"})));
    assert_eq!(name(&m4a), "song trimmed.m4a");
    near(&m4a, 2.0, 0.15);
    done(&dir);
}

#[test]
fn trim_page_actions() {
    need_ffmpeg!();
    let dir = work("trim-call");
    let ctx = Ctx::silent();
    let clip = sample("clip.mp4", &dir);
    let call = tool("trim-video").call.unwrap();
    let info = call(&ctx, "info", &json!({"path": s(&clip)})).unwrap();
    assert_eq!(info["length"], "0:06");
    assert!((info["duration"].as_f64().unwrap() - 6.0).abs() < 0.1);
    assert_eq!((info["has_video"].as_bool(), info["has_audio"].as_bool()), (Some(true), Some(true)));
    assert_eq!((info["video_codec"].as_str(), info["audio_codec"].as_str()), (Some("h264"), Some("aac")));
    assert_eq!(info["fps"].as_f64(), Some(30.0));
    let out = call(&ctx, "trim", &json!({"path": s(&clip), "start": "1", "end": "3", "mode": "keep", "fast": false})).unwrap();
    near(Path::new(out["path"].as_str().unwrap()), 2.0, 0.25);
    let preview = PathBuf::from(call(&ctx, "preview", &json!({"path": s(&clip)})).unwrap()["path"].as_str().unwrap());
    assert_eq!(size_of(&preview), (640, 360));
    near(&preview, 6.0, 0.3);
    // Only a preview copy is ever removed.
    call(&ctx, "discard", &json!({"path": s(&clip)})).unwrap();
    assert!(clip.exists(), "discard leaves other files alone");
    call(&ctx, "discard", &json!({"path": s(&preview)})).unwrap();
    assert!(!preview.exists() && !preview.parent().unwrap().exists());

    // A copy left behind by a closed window goes when the next one is made, once it is a day old.
    let aged = |folder: &str, file: &str| {
        let path = std::env::temp_dir().join("toolshed").join(format!("{folder}-{}", std::process::id())).join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let two_days_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(2 * 24 * 60 * 60);
        std::fs::File::create(&path).unwrap().set_modified(two_days_ago).unwrap();
        path
    };
    let (left_behind, unrelated) = (aged("left-behind", "preview.mp4"), aged("unrelated", "frame.png"));
    let next = PathBuf::from(call(&ctx, "preview", &json!({"path": s(&clip)})).unwrap()["path"].as_str().unwrap());
    assert!(!left_behind.parent().unwrap().exists(), "the day-old copy is gone");
    assert!(unrelated.exists() && next.exists());
    done(next.parent().unwrap());
    done(unrelated.parent().unwrap());

    let voice = sample("voice.wav", &dir);
    let call = tool("trim-audio").call.unwrap();
    assert_eq!(call(&ctx, "info", &json!({"path": s(&voice)})).unwrap()["has_video"], false);
    let preview = PathBuf::from(call(&ctx, "preview", &json!({"path": s(&voice)})).unwrap()["path"].as_str().unwrap());
    assert_eq!(name(&preview), "preview.m4a");
    done(preview.parent().unwrap());
    assert_eq!(call(&ctx, "play", &json!({"path": s(&voice)})).unwrap_err().message, "Trim has no action called play.");
    assert_eq!(call(&ctx, "info", &json!({})).unwrap_err().message, "Choose a file first.");
    done(&dir);
}

#[test]
fn fast_trim_of_prores_keeps_the_container() {
    need_ffmpeg!();
    let dir = work("trim-prores");
    let prores = dir.join("prores.mov");
    make(&["-f", "lavfi", "-i", "testsrc=size=320x240:rate=24:duration=2", "-c:v", "prores_ks"], &prores);
    let fast = video::trim(&Ctx::silent(), &prores, 0.0, Some(1.0), false, true, true).unwrap();
    assert!(fast.exists() && name(&fast).ends_with(".mov"));
    done(&dir);
}

// MARK: Merge

#[test]
fn merge_videos() {
    need_ffmpeg!();
    let dir = work("merge");
    let ctx = Ctx::silent();
    let clip = sample("clip.mp4", &dir);
    let silent = sample("silent.mov", &dir);
    assert!(video::all_compatible(&ctx, &[clip.clone(), clip.clone()]), "identical clips merge by copy");
    assert!(!video::all_compatible(&ctx, &[clip.clone(), silent.clone()]), "mixed clips need a re-encode");

    let mixed = ok(combine("merge-videos", &[clip.clone(), silent.clone()], json!({})));
    assert_eq!(name(&mixed), "Merged.mp4");
    near(&mixed, 9.0, 0.4);
    assert_eq!(size_of(&mixed), (640, 360), "the first clip's size");

    let copied = ok(combine("merge-videos", &[clip.clone(), clip.clone()], json!({})));
    assert_eq!(name(&copied), "Merged 2.mp4");
    near(&copied, 12.0, 0.4);

    assert_eq!(message(combine("merge-videos", &[clip.clone()], json!({}))), "Add at least two videos.");

    // Progress of a join covers all the inputs.
    let (recorder, seen) = recording();
    let joined = dir.join("o-join.mp4");
    video::reencode(&recorder, &[clip.clone(), clip.clone(), clip.clone()], &joined).unwrap();
    let seen = seen.lock().unwrap().clone();
    assert!(seen.last().is_some_and(|v| *v > 0.9) && seen.iter().filter(|v| **v >= 0.999).count() <= 2, "{seen:?}");
    done(&dir);
}

#[test]
fn merge_follows_rotation_and_odd_sizes() {
    need_ffmpeg!();
    let dir = work("merge-odd");
    let ctx = Ctx::silent();
    let silent = sample("silent.mov", &dir);
    let flat = dir.join("flat-phone.mp4");
    make(&["-f", "lavfi", "-i", "testsrc=size=320x240:rate=24:duration=2", "-c:v", "libx264", "-pix_fmt", "yuv420p"], &flat);
    let phone = dir.join("phone.mp4");
    make(&["-display_rotation", "90", "-i", &s(&flat), "-c", "copy"], &phone);
    let portrait = dir.join("portrait.mp4");
    video::reencode(&ctx, &[phone.clone(), silent.clone()], &portrait).unwrap();
    assert!(probe(&portrait, "stream=width,height").starts_with("240,320"), "merge follows the first clip's rotation");
    assert!(!video::all_compatible(&ctx, &[flat.clone(), phone.clone()]), "rotation makes clips incompatible for stream copy");

    let odd = dir.join("odd.mp4");
    make(&["-f", "lavfi", "-i", "testsrc=size=321x241:rate=24:duration=2", "-c:v", "libx264", "-pix_fmt", "yuv444p"], &odd);
    let merged = dir.join("odd-merged.mp4");
    video::reencode(&ctx, &[odd.clone(), silent.clone()], &merged).unwrap();
    assert!(merged.exists(), "merge with an odd-sized first clip");
    let reversed = dir.join("odd-rev.mp4");
    video::reverse(&ctx, &odd, &reversed, false, true, 10.0).unwrap();
    assert!(reversed.exists(), "reverse an odd-sized video");
    done(&dir);
}

// MARK: One-step video tools

#[test]
fn compress_video() {
    need_ffmpeg!();
    let dir = work("compress");
    let big = sample("big.mp4", &dir);
    // Target size: 25 MB is more than the clip has, so the bitrate is capped below the original's.
    let sized = ok(each("compress-video", &big, json!({})));
    assert_eq!(name(&sized), "big compressed.mp4");
    assert!(len(&sized) < len(&big));
    assert_eq!(probe(&sized, "stream=codec_name").lines().next(), Some("h264"));
    near(&sized, 4.0, 0.3);
    // A target the clip can actually reach: 0.5 MB.
    let half = ok(each("compress-video", &big, json!({"target_mb": 0.5})));
    assert!(len(&half) < 600_000, "{} bytes", len(&half));
    // Quality mode, HEVC.
    let small = ok(each("compress-video", &big, json!({"mode": "quality", "quality": "small", "hevc": true})));
    assert!(len(&small) < len(&big));
    assert_eq!(probe(&small, "stream=codec_name,codec_tag_string").lines().next(), Some("hevc,hvc1"));

    assert_eq!(message(each("compress-video", &big, json!({"target_mb": 0.05}))), "0 MB is too small for a 0:04 video.");
    assert_eq!(message(each("compress-video", &big, json!({"target_mb": -3}))), "Enter a size between 1 and 100,000 MB.");
    // A clip that is already small comes out bigger, so nothing is saved.
    let clip = sample("clip.mp4", &dir);
    let before = files_in(&dir);
    assert_eq!(message(each("compress-video", &clip, json!({"mode": "quality", "quality": "high"}))), "Already compact: compressing didn't make it smaller, so nothing was saved.");
    assert_eq!(files_in(&dir), before, "no file is left behind");
    done(&dir);
}

#[test]
fn convert_video() {
    need_ffmpeg!();
    let dir = work("convert-video");
    let clip = sample("clip.mp4", &dir);
    for (target, file, codecs) in [
        ("mp4", "clip converted.mp4", "h264\naac"),
        ("mp4_hevc", "clip converted 2.mp4", "hevc\naac"),
        ("mov", "clip.mov", "prores\npcm_s16le"),
        ("mkv", "clip.mkv", "h264\naac"),
        ("webm", "clip.webm", "vp9\nopus"),
    ] {
        let out = ok(each("convert-video", &clip, json!({"target": target})));
        assert_eq!(name(&out), file);
        assert_eq!(probe(&out, "stream=codec_name"), codecs, "{target}");
        near(&out, 6.0, 0.3);
    }
    // Fast: the streams are copied.
    let fast = ok(each("convert-video", &clip, json!({"target": "mkv", "fast": true})));
    assert_eq!(name(&fast), "clip 2.mkv");
    assert_eq!(probe(&fast, "stream=codec_name"), "h264\naac");
    done(&dir);
}

#[test]
fn resize_video() {
    need_ffmpeg!();
    let dir = work("resize");
    let clip = sample("clip.mp4", &dir);
    let hd = ok(each("resize-video", &clip, json!({})));
    assert_eq!(name(&hd), "clip 1080p.mp4");
    assert_eq!(size_of(&hd), (1920, 1080));
    let small = ok(each("resize-video", &clip, json!({"height": "240"})));
    assert_eq!(name(&small), "clip 240p.mp4");
    assert_eq!(size_of(&small), (426, 240));
    // A vertical video: the shorter side is the width.
    let tall = dir.join("tall.mp4");
    make(&["-f", "lavfi", "-i", "testsrc=size=360x640:rate=24:duration=1", "-c:v", "libx264", "-pix_fmt", "yuv420p"], &tall);
    assert_eq!(size_of(&ok(each("resize-video", &tall, json!({"height": "480"})))), (480, 854));
    done(&dir);
}

#[test]
fn crop_and_rotate() {
    need_ffmpeg!();
    let dir = work("crop");
    let clip = sample("clip.mp4", &dir);
    assert_eq!(message(each("crop-rotate-video", &clip, json!({}))), "Choose a rotation or a crop.");
    let vertical = ok(each("crop-rotate-video", &clip, json!({"crop": "vertical", "rotate": "right"})));
    assert_eq!(name(&vertical), "clip edited.mp4");
    // 640×360 cropped to 9:16 is 202×360; turned right it is 360×202.
    assert_eq!(size_of(&vertical), (360, 202));
    assert_eq!(size_of(&ok(each("crop-rotate-video", &clip, json!({"crop": "square"})))), (360, 360));
    assert_eq!(size_of(&ok(each("crop-rotate-video", &clip, json!({"rotate": "flip_h"})))), (640, 360));
    assert_eq!(size_of(&ok(each("crop-rotate-video", &clip, json!({"rotate": "half", "crop": "portrait"})))), (288, 360));

    let letterbox = sample("letterbox.mp4", &dir);
    let bars = video::detect_bars(&Ctx::silent(), &letterbox).unwrap();
    assert!(bars.starts_with("crop=640:28"), "{bars}");
    let cropped = ok(each("crop-rotate-video", &letterbox, json!({"crop": "bars"})));
    let (w, h) = size_of(&cropped);
    assert!(w == 640 && (278..=282).contains(&h), "{w}x{h}");
    done(&dir);
}

#[test]
fn video_to_gif() {
    need_ffmpeg!();
    let dir = work("gif");
    let clip = sample("clip.mp4", &dir);
    let gif = ok(each("video-to-gif", &clip, json!({})));
    assert_eq!(name(&gif), "clip.gif");
    assert_eq!(probe(&gif, "stream=codec_name,width"), "gif,480");
    near(&gif, 6.0, 0.3);
    let short = ok(each("video-to-gif", &clip, json!({"width": 320, "fps": 10, "start": "0:01", "length": "2"})));
    assert_eq!(name(&short), "clip 2.gif");
    assert_eq!(probe(&short, "stream=width,r_frame_rate"), "320,10/1");
    near(&short, 2.0, 0.3);
    done(&dir);
}

#[test]
fn change_speed() {
    need_ffmpeg!();
    let dir = work("speed");
    let clip = sample("clip.mp4", &dir);
    let fast = ok(each("change-speed", &clip, json!({})));
    assert_eq!(name(&fast), "clip 2x.mp4");
    near(&fast, 3.0, 0.3);
    assert!(ffmpeg::has_audio(&Ctx::silent(), &fast));
    let slow = ok(each("change-speed", &clip, json!({"speed": 0.5, "drop_audio": true})));
    assert_eq!(name(&slow), "clip 0.5x.mp4");
    near(&slow, 12.0, 0.4);
    assert!(!ffmpeg::has_audio(&Ctx::silent(), &slow));
    // A video with no sound, at a speed atempo needs two stages for.
    let silent = sample("silent.mov", &dir);
    let quick = ok(each("change-speed", &silent, json!({"speed": 4})));
    assert_eq!(name(&quick), "silent 4x.mp4");
    near(&quick, 0.75, 0.2);
    near(&ok(each("change-speed", &clip, json!({"speed": 0.25}))), 24.0, 0.6);
    done(&dir);
}

#[test]
fn replace_audio() {
    need_ffmpeg!();
    let dir = work("replace-audio");
    let ctx = Ctx::silent();
    let clip = sample("clip.mp4", &dir);
    let voice = sample("voice.wav", &dir);
    // Replace, looping the 4-second sound under the 6-second video. The order dropped doesn't matter.
    let replaced = ok(combine("replace-audio", &[voice.clone(), clip.clone()], json!({})));
    assert_eq!(name(&replaced), "clip with audio.mp4");
    near(&replaced, 6.0, 0.3);
    assert_eq!(probe(&replaced, "stream=codec_name"), "h264\naac");
    let mixed = ok(combine("replace-audio", &[clip.clone(), voice.clone()], json!({"mode": "mix", "original_volume": 50, "loop": false})));
    near(&mixed, 6.0, 0.3);
    assert!(ffmpeg::has_audio(&ctx, &mixed));
    // Not looped: the video stays whole and the sound ends early.
    let plain = ok(combine("replace-audio", &[clip.clone(), voice.clone()], json!({"loop": false})));
    near(&plain, 6.0, 0.3);
    // Mixing into a silent video is a plain replace.
    let silent = sample("silent.mov", &dir);
    let added = ok(combine("replace-audio", &[silent.clone(), voice.clone()], json!({"mode": "mix"})));
    assert_eq!(name(&added), "silent with audio.mp4");
    near(&added, 3.0, 0.3);
    assert_eq!(message(combine("replace-audio", &[clip.clone(), silent.clone()], json!({}))), "Add one video and one audio file.");
    done(&dir);
}

#[test]
fn stabilize_video() {
    need_ffmpeg!();
    let dir = work("stabilize");
    let clip = sample("clip.mp4", &dir);
    if !video::has_filter(&Ctx::silent(), "vidstabdetect") {
        println!("(this FFmpeg has no vid.stab: the deshake fallback is what runs)");
    }
    let (recorder, seen) = recording();
    let steady = (tool("stabilize-video").each.unwrap())(&recorder, &clip, &opts("stabilize-video", json!({}))).unwrap();
    assert_eq!(name(&steady), "clip stabilized.mp4");
    near(&steady, 6.0, 0.3);
    assert_eq!(size_of(&steady), (640, 360));
    let seen = seen.lock().unwrap().clone();
    assert!(seen.windows(2).all(|w| w[0] <= w[1] + 1e-9) && seen.last().is_some_and(|v| *v > 0.9), "two passes share one bar: {seen:?}");
    near(&ok(each("stabilize-video", &clip, json!({"strength": "strong"}))), 6.0, 0.3);
    near(&ok(each("stabilize-video", &clip, json!({"strength": "gentle"}))), 6.0, 0.3);
    done(&dir);
}

#[test]
fn reverse_video() {
    need_ffmpeg!();
    let dir = work("reverse");
    let ctx = Ctx::silent();
    let clip = sample("clip.mp4", &dir);
    let reversed = dir.join("o-rev.mp4");
    video::reverse(&ctx, &clip, &reversed, true, false, 2.5).unwrap();
    near(&reversed, 6.0, 0.35);
    assert!(ffmpeg::has_audio(&ctx, &reversed), "reverse keeps the sound");
    // 5.95 s is inside the last but one frame's slot, so the frame returned is the very last one (5.967 s).
    let (first, last) = (thumbnail(&clip, &["-ss", "0"]), thumbnail(&clip, &["-ss", "5.95"]));
    let rev_first = thumbnail(&reversed, &["-ss", "0"]);
    let (to_last, to_first) = (difference(&rev_first, &last), difference(&rev_first, &first));
    assert!(to_last < 1.0 && to_first > 2.0 * to_last, "reversed video starts where the original ends: to last {to_last}, to first {to_first}");

    let boomerang = dir.join("o-boom.mp4");
    video::reverse(&ctx, &clip, &boomerang, false, true, 10.0).unwrap();
    near(&boomerang, 12.0, 0.5);

    // Sound that runs past the picture.
    let tail = dir.join("tail.mp4");
    make(
        &["-f", "lavfi", "-i", "testsrc=size=320x240:rate=24:duration=2", "-f", "lavfi", "-i", "sine=duration=2.1", "-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac"],
        &tail,
    );
    let tail_rev = dir.join("tail-rev.mp4");
    video::reverse(&ctx, &tail, &tail_rev, true, false, 2.0).unwrap();
    assert!(probe(&tail_rev, "stream=codec_type").contains("video"), "reverse keeps the picture when sound runs long");
    done(&dir);
}

#[test]
fn reverse_video_tool() {
    need_ffmpeg!();
    let dir = work("reverse-tool");
    let ctx = Ctx::silent();
    let clip = sample("clip.mp4", &dir);
    let reversed = ok(each("reverse-video", &clip, json!({})));
    assert_eq!(name(&reversed), "clip reversed.mp4");
    near(&reversed, 6.0, 0.35);
    assert!(ffmpeg::has_audio(&ctx, &reversed));
    let quiet = ok(each("reverse-video", &clip, json!({"audio": "remove"})));
    assert!(!ffmpeg::has_audio(&ctx, &quiet));
    let boomerang = ok(each("reverse-video", &clip, json!({"boomerang": true})));
    assert_eq!(name(&boomerang), "clip boomerang.mp4");
    near(&boomerang, 12.0, 0.5);
    assert!(!ffmpeg::has_audio(&ctx, &boomerang), "a boomerang is silent");
    done(&dir);
}

#[test]
fn mute_video() {
    need_ffmpeg!();
    let dir = work("mute");
    let ctx = Ctx::silent();
    let clip = sample("clip.mp4", &dir);
    let muted = ok(each("mute-video", &clip, json!({})));
    assert_eq!(name(&muted), "clip muted.mp4");
    assert_eq!(probe(&muted, "stream=codec_name"), "h264");
    near(&muted, 6.0, 0.2);
    // Nothing is re-encoded: the picture's packets are the same ones.
    assert_eq!(packets(&muted, "v:0"), packets(&clip, "v:0"));
    assert_eq!(packets(&muted, "v:0").lines().count(), 180);
    // Other containers.
    let mov = dir.join("clip.mov");
    make(&["-i", &s(&clip), "-c", "copy"], &mov);
    assert_eq!(name(&ok(each("mute-video", &mov, json!({})))), "clip muted.mov");
    let webm = dir.join("av.webm");
    make(&["-f", "lavfi", "-i", "testsrc=size=320x240:rate=24:duration=2", "-f", "lavfi", "-i", "sine=duration=2", "-c:v", "libvpx", "-c:a", "libopus", "-shortest"], &webm);
    let quiet = ok(each("mute-video", &webm, json!({})));
    assert_eq!(name(&quiet), "av muted.webm");
    assert!(!ffmpeg::has_audio(&ctx, &quiet));
    // An .avi whose video a .mov can't hold ends up in Matroska.
    let avi = dir.join("old.avi");
    make(&["-f", "lavfi", "-i", "testsrc=size=320x240:rate=24:duration=1", "-f", "lavfi", "-i", "sine=duration=1", "-c:v", "libvpx", "-c:a", "libmp3lame", "-shortest"], &avi);
    let from_avi = ok(each("mute-video", &avi, json!({})));
    assert!(!ffmpeg::has_audio(&ctx, &from_avi), "{}", name(&from_avi));
    // A file with no picture.
    let sound = dir.join("sound.mp4");
    make(&["-f", "lavfi", "-i", "sine=duration=1", "-c:a", "aac"], &sound);
    assert_eq!(message(each("mute-video", &sound, json!({}))), "No video track found.");
    done(&dir);
}

// MARK: Extract frames

#[test]
fn extract_frames() {
    need_ffmpeg!();
    let dir = work("frames");
    let clip = sample("clip.mp4", &dir);
    // One frame every second of a 6-second clip.
    let folder = ok(each("extract-frames", &clip, json!({})));
    assert_eq!(name(&folder), "clip frames");
    let names = files_in(&folder);
    assert!((6..=7).contains(&names.len()) && names[0] == "frame 0001.png", "{names:?}");
    // A set number, as JPEG.
    let counted = ok(each("extract-frames", &clip, json!({"mode": "count", "count": 4, "jpeg": true})));
    assert_eq!(name(&counted), "clip frames 2");
    let names = files_in(&counted);
    assert!((4..=5).contains(&names.len()) && names.iter().all(|n| n.ends_with(".jpg")), "{names:?}");
    // One frame.
    let one = ok(each("extract-frames", &clip, json!({"mode": "single", "at": "0:02"})));
    assert_eq!(name(&one), "clip 0-02.png");
    let half = ok(each("extract-frames", &clip, json!({"mode": "single", "at": "1.5", "jpeg": true})));
    assert_eq!(name(&half), "clip 0-01.5.jpg");
    let before = files_in(&dir);
    assert_eq!(message(each("extract-frames", &clip, json!({"mode": "single", "at": "1:00"}))), "There's no frame at 1:00; the video is shorter than that.");
    assert_eq!(message(each("extract-frames", &clip, json!({"seconds": 0}))), "Enter how many seconds apart the frames should be.");
    assert_eq!(files_in(&dir), before, "a failed run leaves nothing behind");
    done(&dir);
}

#[test]
fn frames_into_a_folder_with_a_percent_sign() {
    need_ffmpeg!();
    let dir = work("frames-percent");
    let percent = dir.join("50% off");
    std::fs::create_dir_all(&percent).unwrap();
    let flat = percent.join("flat.mp4");
    make(&["-f", "lavfi", "-i", "testsrc=size=320x240:rate=24:duration=2", "-c:v", "libx264", "-pix_fmt", "yuv420p"], &flat);
    let folder = ok(each("extract-frames", &flat, json!({})));
    assert!(folder.join("frame 0002.png").exists(), "{:?}", files_in(&folder));
    // A single frame whose own name has a "%".
    let odd = percent.join("50% 0-00.mp4");
    std::fs::copy(&flat, &odd).unwrap();
    let one = ok(each("extract-frames", &odd, json!({"mode": "single"})));
    assert_eq!(name(&one), "50% 0-00 0-00.png");
    done(&dir);
}

#[test]
fn sparse_frames_are_sought_and_match_a_full_decode() {
    need_ffmpeg!();
    let dir = work("frames-seek");
    let ctx = Ctx::silent();
    let sparse = dir.join("sparse.mp4");
    make(&["-f", "lavfi", "-i", "testsrc2=size=320x240:rate=30000/1001:duration=40", "-c:v", "libx264", "-g", "30", "-pix_fmt", "yuv420p"], &sparse);
    let mkv = dir.join("sparse.mkv");
    make(&["-i", &s(&sparse), "-c", "copy", "-output_ts_offset", "7.5"], &mkv);
    for (file, rate) in [(&sparse, format!("fps={:?}", 5.0 / 40.04)), (&mkv, "fps=1/9.7".to_string())] {
        let full = toolshed_kit::paths::folder_beside(file, " full").unwrap();
        let sought = toolshed_kit::paths::folder_beside(file, " seek").unwrap();
        ffmpeg::run(&ctx, &["-i", &s(file), "-vf", &rate, &s(&full.join("frame %04d.png"))]).unwrap();
        let (recorder, seen) = recording();
        let used = frames::seek_extract(&recorder, file, &sought, &rate, "png", &[], false).unwrap();
        let names = files_in(&full);
        assert!(used, "{} should be sought", name(file));
        assert!(names.len() > 3 && names == files_in(&sought), "{names:?} against {:?}", files_in(&sought));
        for n in &names {
            assert!(std::fs::read(full.join(n)).unwrap() == std::fs::read(sought.join(n)).unwrap(), "{n} of {} differs from a full decode", name(file));
        }
        assert_eq!(seen.lock().unwrap().last().copied(), Some(1.0));
    }
    // The tool takes the same path, and the folder it returns holds the same frames.
    let folder = ok(each("extract-frames", &sparse, json!({"seconds": 9.5})));
    let full = toolshed_kit::paths::folder_beside(&sparse, " full every").unwrap();
    ffmpeg::run(&ctx, &["-i", &s(&sparse), "-vf", "fps=1/9.5", &s(&full.join("frame %04d.png"))]).unwrap();
    assert_eq!(files_in(&folder), files_in(&full), "the same frames as a full decode");

    assert!(frames::plan(&ctx, &sparse, "fps=1/0.5", false).is_none(), "dense frames use a full decode");
    assert!(frames::plan(&ctx, &sparse, "fps=1/0.5", true).is_some());
    done(&dir);
}

#[test]
fn videos_that_cannot_be_sought_use_a_full_decode() {
    need_ffmpeg!();
    let dir = work("frames-full");
    let ctx = Ctx::silent();
    // A video that changes size partway.
    for (file, size) in [("small.ts", "320x240"), ("large.ts", "640x360")] {
        make(&["-f", "lavfi", "-i", &format!("testsrc2=size={size}:rate=30:duration=20"), "-c:v", "libx264", "-pix_fmt", "yuv420p"], &dir.join(file));
    }
    let resized = dir.join("resized.mp4");
    make(&["-i", &format!("concat:{}|{}", s(&dir.join("small.ts")), s(&dir.join("large.ts"))), "-c", "copy"], &resized);
    assert!(frames::plan(&ctx, &resized, "fps=1/9.7", true).is_none(), "a video that changes size partway uses a full decode");

    let cases: [(&str, &[&str]); 3] = [
        ("opengop.mp4", &["-c:v", "libx264", "-x264-params", "open-gop=1:keyint=60:bframes=8"]),
        ("refresh.mp4", &["-c:v", "libx264", "-x264-params", "intra-refresh=1:keyint=60"]),
        ("fields.mp4", &["-c:v", "libx264", "-flags", "+ildct+ilme", "-x264-params", "tff=1"]),
    ];
    for (file, options) in cases {
        let mut args = vec!["-f", "lavfi", "-i", "testsrc2=size=320x240:rate=30:duration=12"];
        args.extend_from_slice(options);
        args.extend(["-pix_fmt", "yuv420p"]);
        make(&args, &dir.join(file));
        assert!(frames::plan(&ctx, &dir.join(file), "fps=1/5.0", true).is_none(), "{file} uses a full decode");
        // The tool still gets its frames, the slow way.
        let folder = ok(each("extract-frames", &dir.join(file), json!({"seconds": 5})));
        assert!((2..=3).contains(&files_in(&folder).len()), "{file}: {:?}", files_in(&folder));
    }
    // Containers and codecs the seek doesn't cover.
    let webm = dir.join("vp8.webm");
    make(&["-f", "lavfi", "-i", "testsrc=size=320x240:rate=24:duration=2", "-c:v", "libvpx"], &webm);
    assert!(frames::plan(&ctx, &webm, "fps=1/5.0", true).is_none());
    assert!(frames::plan(&ctx, &dir.join("missing.mp4"), "fps=1/5.0", true).is_none());
    done(&dir);
}

// MARK: Audio

#[test]
fn convert_audio() {
    need_ffmpeg!();
    let dir = work("convert-audio");
    let voice = sample("voice.wav", &dir);
    let mp3 = ok(each("convert-audio", &voice, json!({})));
    assert_eq!(name(&mp3), "voice.mp3");
    assert_eq!(probe(&mp3, "stream=codec_name"), "mp3");
    for (format, codec) in [("m4a", "aac"), ("flac", "flac"), ("aiff", "pcm_s16be"), ("opus", "opus"), ("wav", "pcm_s16le")] {
        let out = ok(each("convert-audio", &voice, json!({"format": format, "kbps": "320"})));
        assert_eq!(name(&out), if format == "wav" { "voice converted.wav".to_string() } else { format!("voice.{format}") });
        assert_eq!(probe(&out, "stream=codec_name"), codec);
        near(&out, 4.0, 0.15);
    }
    // The sound of a video.
    let clip = sample("clip.mp4", &dir);
    let from_video = ok(each("convert-audio", &clip, json!({"kbps": "128"})));
    assert_eq!(name(&from_video), "clip.mp3");
    assert_eq!(probe(&from_video, "stream=codec_type"), "audio");
    done(&dir);
}

#[test]
fn clean_audio() {
    need_ffmpeg!();
    let dir = work("clean");
    let voice = sample("voice.wav", &dir);
    let clean = ok(each("clean-audio", &voice, json!({})));
    assert_eq!(name(&clean), "voice clean.wav");
    assert_eq!(probe(&clean, "stream=codec_name,sample_rate"), "pcm_s16le,48000");
    near(&clean, 4.0, 0.15);
    // A video keeps its picture and container.
    let clip = sample("clip.mp4", &dir);
    let video = ok(each("clean-audio", &clip, json!({"strength": "strong", "cut_rumble": false, "normalize": false})));
    assert_eq!(name(&video), "clip clean.mp4");
    assert_eq!(probe(&video, "stream=codec_name"), "h264\naac");
    near(&video, 6.0, 0.3);
    assert_eq!(probe(&video, "stream=sample_rate"), "44100", "the rate only changes with loudness levelling");
    // Audio the Mac doesn't write back comes out as M4A.
    let ogg = dir.join("talk.ogg");
    make(&["-i", &s(&voice), "-c:a", "libvorbis"], &ogg);
    assert_eq!(name(&ok(each("clean-audio", &ogg, json!({"strength": "light"})))), "talk clean.m4a");
    done(&dir);
}

#[test]
fn even_out_loudness() {
    need_ffmpeg!();
    let dir = work("loudness");
    let ctx = Ctx::silent();
    let quiet = dir.join("quiet.wav");
    make(&["-f", "lavfi", "-i", "sine=frequency=330:duration=4", "-af", "volume=0.02"], &quiet);
    let before = audio::integrated(&ctx, &quiet).unwrap();
    let leveled = ok(each("even-loudness", &quiet, json!({})));
    assert_eq!(name(&leveled), "quiet leveled.wav");
    let after = audio::integrated(&ctx, &leveled).unwrap();
    assert!(before < -30.0 && (after + 16.0).abs() < 1.5, "even out loudness hits the target: {before} → {after} LUFS");
    let loud = ok(each("even-loudness", &quiet, json!({"target": "broadcast"})));
    let broadcast = audio::integrated(&ctx, &loud).unwrap();
    assert!((broadcast + 23.0).abs() < 1.5, "{broadcast} LUFS");

    // In a video the picture is kept.
    let clip = sample("clip.mp4", &dir);
    let video = ok(each("even-loudness", &clip, json!({"target": "streaming", "even_out": true})));
    assert_eq!(name(&video), "clip leveled.mp4");
    near(&video, 6.0, 0.3);
    assert_eq!(probe(&video, "stream=codec_name"), "h264\naac");

    // WebM takes Opus.
    let webm = dir.join("av.webm");
    make(&["-f", "lavfi", "-i", "testsrc=size=320x240:rate=24:duration=2", "-f", "lavfi", "-i", "sine=duration=2", "-c:v", "libvpx", "-c:a", "libopus", "-shortest"], &webm);
    let out = ok(each("even-loudness", &webm, json!({})));
    assert_eq!(name(&out), "av leveled.webm");
    assert_eq!(probe(&out, "stream=codec_name"), "vp8\nopus");

    let silent = sample("silent.mov", &dir);
    assert_eq!(message(each("even-loudness", &silent, json!({}))), "There's no sound to level.");
    // Digital silence has no loudness to measure.
    let nothing = dir.join("nothing.wav");
    make(&["-f", "lavfi", "-i", "anullsrc=r=44100:cl=mono", "-t", "2"], &nothing);
    assert_eq!(message(each("even-loudness", &nothing, json!({}))), "There's no sound to level.");
    done(&dir);
}

#[test]
fn extract_audio() {
    need_ffmpeg!();
    let dir = work("extract-audio");
    let clip = sample("clip.mp4", &dir);
    let m4a = ok(each("extract-audio", &clip, json!({})));
    assert_eq!(name(&m4a), "clip.m4a");
    assert_eq!(probe(&m4a, "stream=codec_type,codec_name"), "aac,audio");
    near(&m4a, 6.0, 0.2);
    // AAC is copied, not encoded again: the packets are the original's.
    assert_eq!(packets(&m4a, "a:0"), packets(&clip, "a:0"));
    // Other sound is encoded to AAC.
    let webm = dir.join("av.webm");
    make(&["-f", "lavfi", "-i", "testsrc=size=320x240:rate=24:duration=2", "-f", "lavfi", "-i", "sine=duration=2", "-c:v", "libvpx", "-c:a", "libopus", "-shortest"], &webm);
    let from_opus = ok(each("extract-audio", &webm, json!({})));
    assert_eq!(name(&from_opus), "av.m4a");
    assert_eq!(probe(&from_opus, "stream=codec_name"), "aac");
    near(&from_opus, 2.0, 0.2);
    let silent = sample("silent.mov", &dir);
    assert_eq!(message(each("extract-audio", &silent, json!({}))), "This video has no audio track.");
    done(&dir);
}

/// The sizes of one stream's packets ("v:0", "a:0"), one per line.
fn packets(file: &Path, stream: &str) -> String {
    let probe = ffmpeg::probe_path().unwrap();
    shell::run_text(&Ctx::silent(), probe, &["-v", "error", "-select_streams", stream, "-show_entries", "packet=size", "-of", "csv=p=0", &s(file)])
        .unwrap_or_default()
        .trim()
        .replace("\r\n", "\n")
}

#[test]
fn extract_audio_mixes_the_tracks_that_play_together() {
    need_ffmpeg!();
    let dir = work("extract-two");
    let inputs = ["-f", "lavfi", "-i", "sine=f=300:d=2", "-f", "lavfi", "-i", "sine=f=900:d=2", "-f", "lavfi", "-i", "testsrc=d=2:s=160x120", "-map", "2", "-map", "0", "-map", "1", "-c:v", "libx264", "-c:a", "aac"];
    // How loud one tone is in the result, in dB.
    let level = |file: &Path, hz: u32| {
        let log = ffmpeg::analyze(&Ctx::silent(), &["-i", &s(file), "-af", &format!("bandpass=f={hz}:width_type=h:w=40,volumedetect"), "-f", "null", "-"]).unwrap();
        log.split("mean_volume:").nth(1).and_then(|r| r.split_whitespace().next()).and_then(|v| v.parse::<f64>().ok()).unwrap()
    };
    let both = dir.join("both.mp4");
    let mut args = inputs.to_vec();
    args.extend(["-disposition:a:0", "default", "-disposition:a:1", "default"]);
    make(&args, &both);
    let mixed = ok(each("extract-audio", &both, json!({})));
    assert_eq!(probe(&mixed, "stream=codec_type"), "audio");
    assert!(level(&mixed, 300) > -35.0 && level(&mixed, 900) > -35.0, "both tones: {} and {}", level(&mixed, 300), level(&mixed, 900));
    // With the second track switched off, only the first is saved.
    let first = dir.join("first.mp4");
    make(&inputs, &first);
    let one = ok(each("extract-audio", &first, json!({})));
    assert!(level(&one, 300) > -35.0 && level(&one, 900) < -45.0, "one tone: {} and {}", level(&one, 300), level(&one, 900));
    done(&dir);
}

#[test]
fn merging_many_clips_fits_the_command_line() {
    need_ffmpeg!();
    let dir = work("merge-many");
    let tiny = dir.join("t.mp4");
    make(&["-f", "lavfi", "-i", "testsrc=size=64x48:rate=30:duration=0.2", "-f", "lavfi", "-i", "sine=duration=0.2", "-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac", "-shortest"], &tiny);
    // 120 clips with long names are well past what one command line could carry with the graph on it.
    let clips: Vec<PathBuf> = (0..120)
        .map(|i| {
            let to = dir.join(format!("holiday clip from the camera, it's number {i:03} ünï.mp4"));
            std::fs::copy(&tiny, &to).unwrap();
            to
        })
        .collect();
    let (recorder, seen) = recording();
    let out = dir.join("all.mp4");
    video::reencode(&recorder, &clips, &out).unwrap_or_else(|e| panic!("{}", e.message));
    near(&out, 24.0, 3.0);
    let seen = seen.lock().unwrap().clone();
    assert!(seen.iter().filter(|v| **v >= 0.999).count() <= 2, "progress runs over all the clips: {seen:?}");
    // Copied, not re-encoded, the same names go through the list file.
    near(&ok(combine("merge-videos", &clips, json!({}))), 24.0, 3.0);
    done(&dir);
}

// MARK: Media info

#[test]
fn media_info() {
    need_ffmpeg!();
    let dir = work("info");
    let ctx = Ctx::silent();
    let clip = sample("clip.mp4", &dir);
    let sections = info::sections(&ctx, &clip).unwrap();
    let titles: Vec<&str> = sections.iter().map(|s| s.0.as_str()).collect();
    assert_eq!(titles, ["General", "Video track 1", "Audio track 2"]);
    let get = |section: usize, label: &str| sections[section].1.iter().find(|r| r.0 == label).map(|r| r.1.clone()).unwrap_or_default();
    assert_eq!(get(0, "File"), "clip.mp4");
    assert_eq!(get(0, "Duration"), "0:06");
    assert_eq!(get(0, "Container"), "MPEG-4 video");
    assert!(get(0, "Size").ends_with("KB") && get(0, "Overall bitrate").ends_with("kbps"), "{:?}", sections[0]);
    assert_eq!(get(1, "Codec"), "H.264 (avc1)");
    assert_eq!(get(1, "Resolution"), "640 × 360");
    assert_eq!(get(1, "Frame rate"), "30 fps");
    assert!(get(1, "Bitrate").ends_with("bps"));
    assert_eq!(get(1, "Rotation"), "");
    assert_eq!(get(2, "Codec"), "AAC (mp4a)");
    assert_eq!(get(2, "Sample rate"), "44100 Hz");
    assert_eq!(get(2, "Channels"), "Mono");

    // The tool's report carries the same rows.
    let report = (tool("media-info").inspect.unwrap())(&ctx, &clip, &json!({})).unwrap();
    let row = |label: &str| report.rows.iter().find(|r| r.label == label).map(|r| r.value.clone()).unwrap_or_default();
    assert_eq!(row("Duration"), "0:06");
    assert_eq!(row("Resolution"), "640 × 360");
    assert_eq!(row("Channels"), "Mono");
    let headings: Vec<&str> = report.rows.iter().filter(|r| r.value.is_empty()).map(|r| r.label.as_str()).collect();
    assert_eq!(headings, ["General", "Video track 1", "Audio track 2"]);
    assert_eq!(report.rows[0].label, "General");

    // A phone video lying on its side.
    let phone = dir.join("phone.mp4");
    make(&["-display_rotation", "90", "-i", &s(&clip), "-c", "copy"], &phone);
    let turned = info::sections(&ctx, &phone).unwrap();
    let get = |label: &str| turned[1].1.iter().find(|r| r.0 == label).map(|r| r.1.clone()).unwrap_or_default();
    assert_eq!(get("Resolution"), "360 × 640");
    assert_eq!(get("Rotation"), "-90°");

    // Audio, and a container the Mac can't open.
    let voice = sample("voice.wav", &dir);
    let sound = info::sections(&ctx, &voice).unwrap();
    assert_eq!(sound[1].0, "Audio track 1");
    assert!(sound[1].1.contains(&("Codec".to_string(), "PCM".to_string())), "{:?}", sound[1]);
    let mkv = dir.join("film.mkv");
    make(&["-f", "lavfi", "-i", "testsrc=size=320x240:rate=30000/1001:duration=2", "-f", "lavfi", "-i", "sine=duration=2", "-ac", "2", "-c:v", "libvpx-vp9", "-c:a", "libopus", "-shortest"], &mkv);
    let film = info::sections(&ctx, &mkv).unwrap();
    assert_eq!(film[0].1[3], ("Container".to_string(), "Matroska video".to_string()));
    assert!(film[1].1.contains(&("Codec".to_string(), "VP9".to_string())) && film[1].1.contains(&("Frame rate".to_string(), "30 fps".to_string())), "{:?}", film[1]);
    assert!(film[2].1.contains(&("Channels".to_string(), "Stereo".to_string())), "{:?}", film[2]);

    // Not media at all.
    let text = dir.join("notes.mp4");
    std::fs::write(&text, "just some words").unwrap();
    let e = info::sections(&ctx, &text).unwrap_err();
    assert_eq!(e.message, "notes.mp4 isn't a video or audio file that can be read.");
    assert_eq!(info::rate(2_500_000.0), "2.50 Mbps");
    assert_eq!(info::rate(128_000.0), "128 kbps");
    done(&dir);
}

// MARK: Progress and cancel

#[test]
fn progress_is_reported() {
    need_ffmpeg!();
    let dir = work("progress");
    let clip = sample("clip.mp4", &dir);
    let (recorder, seen) = recording();
    (tool("convert-video").each.unwrap())(&recorder, &clip, &opts("convert-video", json!({}))).unwrap();
    let seen = seen.lock().unwrap().clone();
    assert!(seen.last().is_some_and(|v| *v > 0.9), "{seen:?}");
    done(&dir);
}

#[test]
fn cancel_stops_ffmpeg_and_removes_the_partial_file() {
    need_ffmpeg!();
    let dir = work("cancel");
    let clip = sample("clip.mp4", &dir);
    // A name with a "%" once kept the partial file from being removed on the Mac.
    let odd = dir.join("50% off.mp4");
    let e = ffmpeg::run(&cancelling(1000), &["-stream_loop", "20", "-i", &s(&clip), "-c:v", "libx264", "-preset", "veryslow", &s(&odd)]).unwrap_err();
    assert!(e.cancelled && !odd.exists());

    // A tool stopped partway leaves nothing beside the input.
    let long = dir.join("long.mp4");
    make(&["-f", "lavfi", "-i", "testsrc2=size=1280x720:rate=30:duration=60", "-c:v", "libx264", "-preset", "ultrafast", "-b:v", "8M", "-pix_fmt", "yuv420p"], &long);
    let before = files_in(&dir);
    for (id, changes) in [
        ("compress-video", json!({"hevc": true})),
        ("stabilize-video", json!({})),
        ("reverse-video", json!({})),
        ("extract-frames", json!({"seconds": 0.1})),
    ] {
        let e = (tool(id).each.unwrap())(&cancelling(700), &long, &opts(id, changes)).unwrap_err();
        assert!(e.cancelled, "{id}: {}", e.message);
        assert_eq!(files_in(&dir), before, "{id} left something behind");
    }
    done(&dir);
}

//! The recorders. The tests marked ignored capture this PC's real screen and microphone into a
//! temp folder (deleted afterwards), so they only run when asked for:
//! `cargo test -p toolshed-tools-capture --test recording -- --ignored`

mod common;

use common::*;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use toolshed_kit::{ffmpeg, json, Ctx, Value};
use toolshed_tools_capture::{recording, voice};

static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

fn alone() -> MutexGuard<'static, ()> {
    ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner())
}

fn screen(action: &str, args: Value) -> Result<Value, String> {
    recording::call(&Ctx::silent(), action, &args).map_err(|e| e.message)
}

fn audio(action: &str, args: Value) -> Result<Value, String> {
    voice::call(&Ctx::silent(), action, &args).map_err(|e| e.message)
}

#[test]
fn idle_recorders_and_bad_choices() {
    let _lock = alone();
    let list = screen("list", json!({})).unwrap();
    assert!(!list["displays"].as_array().unwrap().is_empty() || list["windows"].as_array().unwrap().is_empty(), "{list}");
    assert_eq!(screen("status", json!({})).unwrap()["recording"], false);
    assert_eq!(screen("stop", json!({})).unwrap()["file"], Value::Null);
    assert_eq!(audio("stop", json!({})).unwrap()["file"], Value::Null);
    assert_eq!(audio("status", json!({})).unwrap()["recording"], false);
    assert!(!recording::is_active() && !voice::is_active() && recording::elapsed().is_none());
    assert!(screen("dance", json!({})).is_err() && audio("dance", json!({})).is_err());
    let dir = Scratch::new();
    let folder = dir.0.to_string_lossy().into_owned();
    let quiet = |mut args: Value| {
        args["folder"] = json!(folder);
        args["systemAudio"] = json!(false);
        screen("start", args).unwrap_err()
    };
    assert_eq!(quiet(json!({ "source": "window" })), "Choose a window to record.");
    assert!(quiet(json!({ "source": "window", "window": 1 })).contains("can't be recorded"));
    assert!(quiet(json!({ "source": "display", "display": 12345 })).contains("isn't connected"));
    assert!(!recording::is_active());
    assert_eq!(std::fs::read_dir(&dir.0).unwrap().count(), 0);
}

#[test]
#[ignore = "records the microphone"]
fn records_audio() {
    let _lock = alone();
    if !has_ffmpeg() {
        return;
    }
    let status = audio("status", json!({})).unwrap();
    if status["devices"].as_array().unwrap().is_empty() {
        eprintln!("SKIPPED: no microphone");
        return;
    }
    let dir = Scratch::new();
    // The default microphone, then one picked from the list.
    for device in ["".to_string(), status["devices"][0]["id"].as_str().unwrap().to_string()] {
        let started = audio("start", json!({ "folder": dir.0.to_string_lossy(), "device": device })).unwrap();
        assert!(voice::is_active());
        assert_eq!(audio("start", json!({})).unwrap_err(), "Already recording.");
        let events = Arc::new(AtomicUsize::new(0));
        let seen = events.clone();
        let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let ctx = Ctx::new(
            |_| {},
            move |name, v| {
                assert_eq!(name, "record-level");
                assert!((0.0..=1.0).contains(&v["level"].as_f64().unwrap()));
                seen.fetch_add(1, Ordering::Relaxed);
            },
            cancel.clone(),
            Vec::new(),
        );
        let watch = std::thread::spawn(move || voice::call(&ctx, "watch", &json!({})).unwrap());
        std::thread::sleep(Duration::from_secs(2));
        let elapsed = audio("status", json!({})).unwrap()["elapsed"].as_f64().unwrap();
        let stopped = audio("stop", json!({})).unwrap();
        watch.join().unwrap();
        assert!(events.load(Ordering::Relaxed) > 20);
        assert!((1.7..2.4).contains(&elapsed), "{elapsed}");
        let file = PathBuf::from(stopped["file"].as_str().unwrap());
        assert_eq!(stopped["file"], started["file"]);
        assert!(file.file_name().unwrap().to_string_lossy().starts_with("Recording 2"));
        assert_eq!(probe(&file, "stream=codec_name,sample_rate,channels"), "aac,48000,1");
        let length = duration(&file);
        assert!((1.8..2.4).contains(&length), "{length}");
    }
}

/// Pulls one value per 50 ms out of a recording: the average colour, as (red, blue).
fn colours(file: &Path) -> Vec<(u8, u8)> {
    let out = std::process::Command::new(ffmpeg::path().unwrap())
        .args(["-hide_banner", "-loglevel", "error", "-i"])
        .arg(file)
        .args(["-vf", "fps=20,scale=1:1:flags=area", "-f", "rawvideo", "-pix_fmt", "rgb24", "-"])
        .output()
        .unwrap();
    out.stdout.chunks_exact(3).map(|p| (p[0], p[2])).collect()
}

/// When the sound starts, in seconds.
fn onset(file: &Path) -> Option<f64> {
    let out = std::process::Command::new(ffmpeg::path().unwrap())
        .args(["-hide_banner", "-loglevel", "error", "-i"])
        .arg(file)
        .args(["-map", "0:a", "-ac", "1", "-ar", "8000", "-f", "s16le", "-"])
        .output()
        .unwrap();
    out.stdout.chunks_exact(2).position(|b| i16::from_le_bytes([b[0], b[1]]).unsigned_abs() > 150).map(|i| i as f64 / 8000.0)
}

#[test]
#[ignore = "records the screen, system audio and microphone"]
fn records_a_display() {
    let _lock = alone();
    if !has_ffmpeg() {
        return;
    }
    let dir = Scratch::new();
    let list = screen("list", json!({})).unwrap();
    let display = &list["displays"][0];
    let microphone = list["microphones"].as_u64().unwrap() > 0;
    // A window of this process stands in for Toolshed's: it must be hidden while recording.
    use windows::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, GetWindowDisplayAffinity, WINDOW_EX_STYLE, WS_POPUP};
    let own = unsafe { CreateWindowExW(WINDOW_EX_STYLE(0), windows::core::w!("STATIC"), windows::core::w!("own"), WS_POPUP, 0, 0, 10, 10, None, None, None, None) }.unwrap();
    let affinity = || {
        let mut value = 99;
        unsafe { GetWindowDisplayAffinity(own, &mut value) }.unwrap();
        value
    };
    for (system, mic, cursor) in [(true, microphone, true), (false, false, false)] {
        let started = screen(
            "start",
            json!({ "source": "display", "display": display["id"], "systemAudio": system, "microphone": mic, "showCursor": cursor, "folder": dir.0.to_string_lossy() }),
        )
        .unwrap();
        assert!(recording::is_active());
        assert_eq!(affinity(), 0x11, "not excluded from capture");
        assert_eq!(screen("start", json!({})).unwrap_err(), "Already recording.");
        std::thread::sleep(Duration::from_secs(3));
        assert!(recording::elapsed().unwrap() >= 3.0);
        let file = recording::stop().unwrap().unwrap();
        assert_eq!(affinity(), 0, "not restored");
        assert!(!recording::is_active());
        assert_eq!(file.to_string_lossy(), started["file"].as_str().unwrap());
        let even = |v: &Value| (v.as_u64().unwrap() + 1) & !1;
        assert_eq!(probe(&file, "stream=codec_name"), if system || mic { "h264\naac" } else { "h264" });
        assert_eq!(
            ffmpeg::video_size(&Ctx::silent(), &file).unwrap(),
            (even(&display["width"]) as u32, even(&display["height"]) as u32)
        );
        let video: f64 = probe(&file, "stream=duration").lines().next().unwrap().parse().unwrap();
        assert!((2.8..3.6).contains(&video), "video {video}");
        if system || mic {
            let sound: f64 = probe(&file, "stream=duration").lines().nth(1).unwrap().parse().unwrap();
            assert!((sound - video).abs() < 0.15, "video {video}, audio {sound}");
        }
        eprintln!("display {}×{}: {:.2}s, {} bytes", display["width"], display["height"], video, std::fs::metadata(&file).unwrap().len());
    }
    unsafe { DestroyWindow(own) }.unwrap();
}

const WINDOW_SCRIPT: &str = r#"
param([string]$Tone)
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
$form = New-Object System.Windows.Forms.Form
$form.Text = 'Toolshed sync test'
$form.Size = New-Object System.Drawing.Size(421, 321)
$form.TopMost = $true
$form.BackColor = [System.Drawing.Color]::Red
$form.Show()
$player = New-Object System.Media.SoundPlayer $Tone
$player.Load()
function Pump($ms) { $w = [Diagnostics.Stopwatch]::StartNew(); while ($w.ElapsedMilliseconds -lt $ms) { [System.Windows.Forms.Application]::DoEvents(); Start-Sleep -Milliseconds 5 } }
Pump 500
[Console]::Out.WriteLine("HWND $($form.Handle.ToInt64())")
$null = [Console]::In.ReadLine()
Pump 2000
$form.BackColor = [System.Drawing.Color]::Blue
$form.Refresh()
$player.Play()
[Console]::Out.WriteLine('CHANGE')
Pump 2000
$form.Close()
"#;

#[test]
#[ignore = "shows a window, plays a short quiet tone and records both"]
fn records_a_window_in_sync() {
    let _lock = alone();
    if !has_ffmpeg() {
        return;
    }
    let dir = Scratch::new();
    let tone = dir.join("tone.wav");
    make(&["-f", "lavfi", "-i", "sine=frequency=1000:duration=0.5:sample_rate=48000", "-af", "volume=0.15"], &tone);
    let script = dir.join("window.ps1");
    std::fs::write(&script, WINDOW_SCRIPT).unwrap();
    let mut child = toolshed_kit::shell::command("powershell.exe")
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
        .arg(&script)
        .arg("-Tone")
        .arg(&tone)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let hwnd: u64 = lines.next().unwrap().unwrap().strip_prefix("HWND ").unwrap().parse().unwrap();

    let list = screen("list", json!({})).unwrap();
    let listed = list["windows"].as_array().unwrap().iter().find(|w| w["id"] == hwnd);
    assert_eq!(listed.map(|w| w["title"].clone()), Some(json!("Toolshed sync test")), "{list}");

    let started = screen("start", json!({ "source": "window", "window": hwnd, "folder": dir.0.to_string_lossy() })).unwrap();
    let began = Instant::now();
    writeln!(child.stdin.take().unwrap(), "go").unwrap();
    assert_eq!(lines.next().unwrap().unwrap(), "CHANGE");
    let changed = began.elapsed().as_secs_f64();
    child.wait().unwrap();

    // Closing the window ends the recording by itself, and keeps it.
    let waiting = Instant::now();
    while recording::is_active() && waiting.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(50));
    }
    let status = screen("status", json!({})).unwrap();
    assert_eq!(status["recording"], false, "{status}");
    assert!(status["error"].as_str().unwrap_or("").contains("closed"), "{status}");
    let stopped = screen("stop", json!({})).unwrap();
    assert_eq!(stopped["file"], started["file"]);

    let file = PathBuf::from(stopped["file"].as_str().unwrap());
    let (w, h) = ffmpeg::video_size(&Ctx::silent(), &file).unwrap();
    assert!(w % 2 == 0 && h % 2 == 0 && w >= 400 && h >= 300, "{w}×{h}");
    let seen = colours(&file);
    assert!(seen.first().is_some_and(|c| c.0 > 150 && c.1 < 100), "starts {:?}", seen.first());
    let picture = seen.iter().position(|c| c.1 > c.0).expect("the window never turned blue") as f64 / 20.0;
    let sound = onset(&file);
    eprintln!("changed at {changed:.2}s; picture {picture:.2}s; sound {sound:?}; {w}×{h}");
    assert!((picture - changed).abs() < 0.3, "picture {picture}, changed {changed}");
    let sound = sound.expect("no system audio was recorded");
    assert!((picture - sound).abs() < 0.25, "picture {picture}, sound {sound}");
}

const MOTION_SCRIPT: &str = r#"
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
$form = New-Object System.Windows.Forms.Form
$form.Text = 'Toolshed motion test'
$form.Size = New-Object System.Drawing.Size(640, 480)
$form.TopMost = $true
$form.Show()
[System.Windows.Forms.Application]::DoEvents()
[Console]::Out.WriteLine("HWND $($form.Handle.ToInt64())")
$null = [Console]::In.ReadLine()
$watch = [Diagnostics.Stopwatch]::StartNew()
$painted = 0
while ($watch.ElapsedMilliseconds -lt 3000) {
    $shade = ($painted * 16) % 256
    $form.BackColor = [System.Drawing.Color]::FromArgb($shade, 255 - $shade, 128)
    $form.Refresh()
    [System.Windows.Forms.Application]::DoEvents()
    $painted++
    Start-Sleep -Milliseconds 10
}
[Console]::Out.WriteLine("PAINTED $painted")
$null = [Console]::In.ReadLine()
$form.Close()
"#;

#[test]
#[ignore = "shows an animating window and records it"]
fn keeps_up_with_motion() {
    let _lock = alone();
    if !has_ffmpeg() {
        return;
    }
    let dir = Scratch::new();
    let script = dir.join("motion.ps1");
    std::fs::write(&script, MOTION_SCRIPT).unwrap();
    let mut child = toolshed_kit::shell::command("powershell.exe")
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
        .arg(&script)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let mut input = child.stdin.take().unwrap();
    let hwnd: u64 = lines.next().unwrap().unwrap().strip_prefix("HWND ").unwrap().parse().unwrap();
    screen("start", json!({ "source": "window", "window": hwnd, "systemAudio": false, "folder": dir.0.to_string_lossy() })).unwrap();
    writeln!(input, "go").unwrap();
    let painted: f64 = lines.next().unwrap().unwrap().strip_prefix("PAINTED ").unwrap().parse().unwrap();
    let file = recording::stop().unwrap().unwrap();
    writeln!(input, "done").unwrap();
    child.wait().unwrap();
    let frames: f64 = probe(&file, "stream=nb_frames").parse().unwrap();
    eprintln!("painted {painted} in 3s; recorded {frames} frames over {:.2}s", duration(&file));
    assert!(frames >= painted.min(180.0) * 0.85, "dropped frames: {frames} of {painted}");
}

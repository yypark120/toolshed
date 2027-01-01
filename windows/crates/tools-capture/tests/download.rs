//! Download Video against a web server these tests run on this PC, so nothing goes online.
//! `a_real_site` does, and is ignored unless asked for.

mod common;

use common::*;
use std::io::{BufRead, BufReader, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use toolshed_kit::{json, pkg, Ctx};
use toolshed_tools_capture::download;

fn has_ytdlp() -> bool {
    let found = pkg::find("yt-dlp").is_some();
    if !found {
        eprintln!("SKIPPED: yt-dlp not found (set TOOLSHED_BIN)");
    }
    found && has_ffmpeg()
}

/// Serves `body` as a video file. With `slow`, a little at a time.
fn serve(body: Vec<u8>, slow: bool) -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let body = Arc::new(body);
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let body = body.clone();
            std::thread::spawn(move || {
                let mut reader = BufReader::new(stream);
                let mut request = String::new();
                reader.read_line(&mut request).ok()?;
                let mut line = String::new();
                while reader.read_line(&mut line).ok()? > 2 {
                    line.clear();
                }
                let mut stream = reader.into_inner();
                let status = if request.contains("missing") { "404 Not Found" } else { "200 OK" };
                write!(stream, "HTTP/1.1 {status}\r\nContent-Type: video/mp4\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).ok()?;
                if request.starts_with("HEAD") || request.contains("missing") {
                    return Some(());
                }
                if slow {
                    for piece in body.chunks(2048) {
                        stream.write_all(piece).ok()?;
                        std::thread::sleep(Duration::from_millis(100));
                    }
                } else {
                    stream.write_all(&body).ok()?;
                }
                Some(())
            });
        }
    });
    url
}

fn sample_video(dir: &Scratch) -> Vec<u8> {
    let file = dir.join("source.mp4");
    make(&["-f", "lavfi", "-i", "testsrc=size=640x360:rate=24:duration=3", "-f", "lavfi", "-i", "sine=duration=3", "-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac"], &file);
    std::fs::read(file).unwrap()
}

#[test]
fn downloads_video_and_audio() {
    if !has_ytdlp() {
        return;
    }
    let dir = Scratch::new();
    let base = serve(sample_video(&dir), false);
    let folder = dir.join("saved 100% é");
    let progress = Arc::new(Mutex::new(Vec::new()));
    let events = Arc::new(Mutex::new(Vec::new()));
    let (p, e) = (progress.clone(), events.clone());
    let ctx = Ctx::new(move |f| p.lock().unwrap().push(f), move |name, _| e.lock().unwrap().push(name.to_string()), Default::default(), Vec::new());
    let folder_s = folder.to_string_lossy().into_owned();

    let got = download::call(&ctx, "download", &json!({ "url": format!("{base}/holiday%20é.mp4"), "format": "best", "folder": folder_s })).unwrap();
    let file = std::path::PathBuf::from(got["files"][0].as_str().unwrap());
    assert!(file.is_file() && file.starts_with(&folder), "{got}");
    assert!(file.file_name().unwrap().to_string_lossy().starts_with("holiday é ["), "{}", file.display());
    assert_eq!(got["newFiles"], got["files"]);
    assert!(progress.lock().unwrap().last().is_some_and(|&f| f > 0.99), "{:?}", progress.lock().unwrap());
    assert!(events.lock().unwrap().iter().any(|n| n == "download-progress"));

    // Asking again finds it there already: listed, but not new.
    let again = download::call(&ctx, "download", &json!({ "url": format!("{base}/holiday%20é.mp4"), "format": "best", "folder": folder_s })).unwrap();
    assert_eq!(again["files"], got["files"]);
    assert_eq!(again["newFiles"].as_array().unwrap().len(), 0);

    let audio = download::call(&ctx, "download", &json!({ "url": format!("{base}/song.mp4"), "format": "audio", "folder": folder_s })).unwrap();
    let mp3 = std::path::PathBuf::from(audio["files"][0].as_str().unwrap());
    assert_eq!(mp3.extension().unwrap(), "mp3", "{audio}");
    assert_eq!(probe(&mp3, "stream=codec_name"), "mp3");
}

/// Unpacked copies of yt-dlp under Toolshed's temp folder.
fn yt_dlp_leftovers() -> usize {
    let root = std::env::temp_dir().join("toolshed");
    let folders = std::fs::read_dir(root).map(|d| d.flatten().collect::<Vec<_>>()).unwrap_or_default();
    folders.iter().filter_map(|f| std::fs::read_dir(f.path()).ok()).flat_map(|d| d.flatten()).filter(|e| e.file_name().to_string_lossy().starts_with("_MEI")).count()
}

#[test]
fn failures_and_cancel_leave_nothing() {
    if !has_ytdlp() {
        return;
    }
    let dir = Scratch::new();
    let folder = dir.join("saved");
    let folder_s = folder.to_string_lossy().into_owned();
    let call = |ctx: &Ctx, url: String| download::call(ctx, "download", &json!({ "url": url, "format": "best", "folder": folder_s.clone() }));
    let silent = Ctx::silent();
    assert!(call(&silent, "file:///C:/x".into()).unwrap_err().message.contains("http"));
    assert!(call(&silent, "".into()).is_err());
    let base = serve(sample_video(&dir), false);
    let missing = call(&silent, format!("{base}/missing.mp4")).unwrap_err();
    assert!(missing.message.contains("ERROR"), "{}", missing.message);

    let big = serve(vec![0u8; 4 << 20], true);
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    let ctx = Ctx::new(move |_| flag.store(true, Ordering::Relaxed), |_, _| {}, stop.clone(), Vec::new());
    let scratch_before = yt_dlp_leftovers();
    let began = std::time::Instant::now();
    let err = call(&ctx, format!("{big}/long.mp4")).unwrap_err();
    assert!(err.cancelled, "{}", err.message);
    assert!(began.elapsed() < Duration::from_secs(30));
    let left: Vec<_> = std::fs::read_dir(&folder).map(|d| d.flatten().map(|e| e.file_name()).collect()).unwrap_or_default();
    assert!(left.is_empty(), "left behind: {left:?}");
    assert_eq!(yt_dlp_leftovers(), scratch_before, "unpacked files were left in the temp folder");
}

#[test]
fn status_and_format_choices() {
    let status = download::call(&Ctx::silent(), "status", &json!({})).unwrap();
    assert!(status["install"].as_str().unwrap().contains("yt-dlp.yt-dlp"));
    assert!(download::format_args("720p")[1].contains("height<=720"));
    assert!(download::format_args("1080p")[1].contains("height<=1080"));
    assert_eq!(download::format_args("audio")[0], "-x");
    assert_eq!(download::format_args("")[1], download::format_args("best")[1]);
}

#[test]
#[ignore = "goes online: downloads a short clip from YouTube"]
fn a_real_site() {
    if !has_ytdlp() {
        return;
    }
    let dir = Scratch::new();
    let got = download::call(
        &Ctx::silent(),
        "download",
        &json!({ "url": "https://www.youtube.com/watch?v=jNQXAC9IVRw", "format": "720p", "folder": dir.0.to_string_lossy() }),
    )
    .unwrap();
    let file = std::path::PathBuf::from(got["files"][0].as_str().unwrap());
    assert!(duration(&file) > 10.0, "{got}");
}

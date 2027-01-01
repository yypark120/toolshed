#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::process::Command;
use toolshed_kit::{ffmpeg, paths};

/// A scratch folder that is removed when the test ends.
pub struct Scratch(pub PathBuf);

impl Scratch {
    pub fn new() -> Scratch {
        Scratch(paths::temp_dir().unwrap())
    }
    pub fn join(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub fn has_ffmpeg() -> bool {
    let found = ffmpeg::path().is_some() && ffmpeg::probe_path().is_some();
    if !found {
        eprintln!("SKIPPED: FFmpeg not found (set TOOLSHED_BIN)");
    }
    found
}

pub fn make(args: &[&str], out: &Path) {
    let status = Command::new(ffmpeg::path().unwrap())
        .args(["-hide_banner", "-loglevel", "error", "-y"])
        .args(args)
        .arg(out)
        .status()
        .unwrap();
    assert!(status.success(), "ffmpeg couldn't make {}", out.display());
}

pub fn probe(file: &Path, entries: &str) -> String {
    let out = Command::new(ffmpeg::probe_path().unwrap())
        .args(["-v", "error", "-show_entries", entries, "-of", "csv=p=0"])
        .arg(file)
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).trim().replace('\r', "")
}

pub fn duration(file: &Path) -> f64 {
    probe(file, "format=duration").parse().unwrap_or(0.0)
}

/// One frame as 8-bit grey, scaled to `w`×`h`.
pub fn gray(file: &Path, at: f64, w: usize, h: usize) -> Vec<u8> {
    let out = Command::new(ffmpeg::path().unwrap())
        .args(["-hide_banner", "-loglevel", "error", "-ss", &at.to_string(), "-i"])
        .arg(file)
        .args(["-frames:v", "1", "-vf", &format!("scale={w}:{h}"), "-f", "rawvideo", "-pix_fmt", "gray", "-"])
        .output()
        .unwrap();
    assert_eq!(out.stdout.len(), w * h, "no frame at {at} in {}", file.display());
    out.stdout
}

/// The subtitle track's contents.
pub fn subtitle_track(file: &Path) -> String {
    let out = Command::new(ffmpeg::path().unwrap())
        .args(["-hide_banner", "-loglevel", "error", "-i"])
        .arg(file)
        .args(["-map", "0:s", "-c", "copy", "-f", "data", "-"])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).into_owned()
}

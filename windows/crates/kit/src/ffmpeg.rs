//! FFmpeg, with progress. Ported from `Components/Shell.swift`.

use crate::shell::{self, Options};
use crate::{pkg, Ctx, Result, ToolError};
use std::path::{Path, PathBuf};

pub fn path() -> Option<PathBuf> {
    pkg::find("ffmpeg")
}

/// ffprobe ships beside ffmpeg.
pub fn probe_path() -> Option<PathBuf> {
    let ffmpeg = path()?;
    let beside = ffmpeg.with_file_name("ffprobe.exe");
    if beside.is_file() {
        return Some(beside);
    }
    pkg::on_path("ffprobe.exe")
}

fn missing() -> ToolError {
    ToolError::msg(format!("FFmpeg isn't installed: {}", pkg::install_command("ffmpeg")))
}

/// Runs FFmpeg with the usual quiet flags, reporting progress to `ctx` when the length of the
/// output can be worked out. The last argument is taken to be the output file, and is removed if
/// FFmpeg fails or is cancelled, so no half-written file is left behind.
pub fn run(ctx: &Ctx, args: &[&str]) -> Result<()> {
    run_in(ctx, args, None)
}

pub fn run_in(ctx: &Ctx, args: &[&str], dir: Option<&Path>) -> Result<()> {
    let ffmpeg = path().ok_or_else(missing)?;
    let mut args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
    // A numbered output pattern ("frame %04d.png") reads every "%" in the path, so ones in folder
    // names are doubled.
    let mut pattern_output = false;
    if let Some(last) = args.last().cloned() {
        let out = Path::new(&last);
        let name = out.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        if out.is_absolute() && has_number_pattern(&name) {
            pattern_output = true;
            if let Some(parent) = out.parent() {
                let n = args.len();
                args[n - 1] = format!("{}\\{}", parent.to_string_lossy().replace('%', "%%"), name);
            }
        }
    }
    let total = expected_output_seconds(ctx, &args);
    let mut full: Vec<&str> = vec!["-hide_banner", "-loglevel", "error", "-nostdin", "-y"];
    let result = if total > 0.0 {
        full.extend(["-progress", "pipe:1", "-nostats"]);
        full.extend(args.iter().map(String::as_str));
        // FFmpeg writes "out_time_us=…" lines to stdout every half second.
        let on_line = |line: &str| {
            if let Some(us) = line.strip_prefix("out_time_us=").and_then(|v| v.trim().parse::<f64>().ok()) {
                ctx.progress(us / 1_000_000.0 / total);
            }
        };
        shell::capture(ctx, &ffmpeg, &full, Options { dir, on_line: Some(&on_line), ..Default::default() }).map(|_| ())
    } else {
        full.extend(args.iter().map(String::as_str));
        shell::capture(ctx, &ffmpeg, &full, Options { dir, ..Default::default() }).map(|_| ())
    };
    if result.is_err() && !pattern_output {
        if let Some(out) = args.last().map(PathBuf::from).filter(|p| p.is_absolute()) {
            let _ = std::fs::remove_file(out);
        }
    }
    result
}

/// Runs FFmpeg and returns what it wrote to stderr (analysis filters report there). No progress.
pub fn analyze(ctx: &Ctx, args: &[&str]) -> Result<String> {
    let ffmpeg = path().ok_or_else(missing)?;
    let mut full: Vec<&str> = vec!["-hide_banner", "-nostdin", "-y"];
    full.extend_from_slice(args);
    Ok(shell::capture(ctx, &ffmpeg, &full, Options::default())?.stderr)
}

fn has_number_pattern(name: &str) -> bool {
    // %04d, %03d…
    let bytes = name.as_bytes();
    (0..bytes.len()).any(|i| {
        bytes[i] == b'%' && bytes.get(i + 1) == Some(&b'0') && {
            let mut j = i + 2;
            while j < bytes.len() && bytes[j].is_ascii_digit() {
                j += 1;
            }
            j > i + 2 && bytes.get(j) == Some(&b'd')
        }
    })
}

/// How long the output will be, so progress can be shown as a fraction.
fn expected_output_seconds(ctx: &Ctx, args: &[String]) -> f64 {
    let value = |flag: &str| -> Option<f64> {
        args.iter().position(|a| a == flag).and_then(|i| args.get(i + 1)).and_then(|v| v.parse::<f64>().ok())
    };
    let mut seconds;
    if let Some(t) = value("-t") {
        seconds = t;
    } else if let Some(to) = value("-to") {
        seconds = to - value("-ss").unwrap_or(0.0);
    } else if let Some(i) = args.iter().position(|a| a == "-i").filter(|i| i + 1 < args.len()) {
        seconds = duration(ctx, Path::new(&args[i + 1])) - value("-ss").unwrap_or(0.0);
        // A join plays its inputs one after another.
        if args.iter().any(|a| a.contains("concat=n=")) {
            for j in i + 2..args.len() {
                if args[j] == "-i" && j + 1 < args.len() {
                    seconds += duration(ctx, Path::new(&args[j + 1]));
                }
            }
        }
    } else {
        return 0.0;
    }
    // Speed changes shrink or stretch the output.
    for a in args {
        if let Some(i) = a.find("setpts=PTS/") {
            let rest = &a[i + 11..];
            let end = rest.find(|c: char| !(c.is_ascii_digit() || c == '.')).unwrap_or(rest.len());
            if let Ok(speed) = rest[..end].parse::<f64>() {
                if speed > 0.0 {
                    seconds /= speed;
                }
            }
            break;
        }
    }
    seconds.max(0.0)
}

/// Duration in seconds (via ffprobe, which reads every container FFmpeg can). 0 if unknown.
pub fn duration(ctx: &Ctx, file: &Path) -> f64 {
    let Some(probe) = probe_path() else { return 0.0 };
    let file = file.to_string_lossy();
    shell::run_text(ctx, probe, &["-v", "error", "-show_entries", "format=duration", "-of", "default=nw=1:nk=1", &file])
        .ok()
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(0.0)
}

pub fn has_audio(ctx: &Ctx, file: &Path) -> bool {
    let Some(probe) = probe_path() else { return true };
    let file = file.to_string_lossy();
    match shell::run_text(ctx, probe, &["-v", "error", "-select_streams", "a", "-show_entries", "stream=index", "-of", "csv=p=0", &file]) {
        Ok(out) => !out.trim().is_empty(),
        Err(_) => true,
    }
}

pub fn has_video(ctx: &Ctx, file: &Path) -> bool {
    let Some(probe) = probe_path() else { return true };
    let file = file.to_string_lossy();
    match shell::run_text(ctx, probe, &["-v", "error", "-select_streams", "v", "-show_entries", "stream=index", "-of", "csv=p=0", &file]) {
        Ok(out) => !out.trim().is_empty(),
        Err(_) => true,
    }
}

/// Runs ffprobe with `-of json` and the given selection flags, parsed.
pub fn probe_json(ctx: &Ctx, file: &Path, args: &[&str]) -> Result<serde_json::Value> {
    let probe = probe_path().ok_or_else(missing)?;
    let file = file.to_string_lossy();
    let mut full: Vec<&str> = vec!["-v", "error", "-of", "json"];
    full.extend_from_slice(args);
    full.push(&file);
    let out = shell::run(ctx, probe, &full)?;
    Ok(serde_json::from_slice(&out)?)
}

/// Width and height of the first video stream, after rotation metadata is applied.
pub fn video_size(ctx: &Ctx, file: &Path) -> Option<(u32, u32)> {
    let v = probe_json(ctx, file, &["-select_streams", "v:0", "-show_entries", "stream=width,height:stream_side_data=rotation:stream_tags=rotate"]).ok()?;
    let s = v.get("streams")?.get(0)?;
    let (w, h) = (s.get("width")?.as_u64()? as u32, s.get("height")?.as_u64()? as u32);
    let mut rotation = s.get("tags").and_then(|t| t.get("rotate")).and_then(|r| r.as_str()).and_then(|r| r.parse::<f64>().ok()).unwrap_or(0.0);
    if let Some(list) = s.get("side_data_list").and_then(|l| l.as_array()) {
        for d in list {
            if let Some(r) = d.get("rotation").and_then(|r| r.as_f64()) {
                rotation = r;
            }
        }
    }
    if (rotation.abs() as i64) % 180 == 90 {
        Some((h, w))
    } else {
        Some((w, h))
    }
}

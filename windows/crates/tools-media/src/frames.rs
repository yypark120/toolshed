//! Extract Frames: saving the frames `-vf fps=…` picks. When they are sparse, each one is sought
//! instead of decoding the whole video. Ported from `FrameSeek` in `FFmpegTools.swift`.

use crate::util::p;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use toolshed_kit::shell::{self, Options};
use toolshed_kit::{ffmpeg, Ctx, Result, ToolError};

/// Saves the frames `-vf fps=…` picks. Seeks to them when they're sparse, otherwise decodes the whole video.
pub fn extract(ctx: &Ctx, input: &Path, folder: &Path, rate: &str, ext: &str, quality: &[&str]) -> Result<()> {
    // If seeking gives up partway, the full decode carries the progress bar on from there instead of restarting it.
    let rising = RisingProgress::new(ctx);
    if seek_extract(&rising.ctx(), input, folder, rate, ext, quality, false)? {
        return Ok(());
    }
    rising.start_over();
    let pattern = folder.join(format!("frame %04d.{ext}"));
    let mut args: Vec<String> = vec!["-i".into(), p(input), "-vf".into(), rate.into()];
    args.extend(quality.iter().map(|s| s.to_string()));
    args.push(p(&pattern));
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    ffmpeg::run(&rising.ctx(), &refs)
}

/// Progress that never goes backwards: a second attempt fills what's left of the bar.
pub struct RisingProgress {
    ctx: Ctx,
    state: Arc<Mutex<(f64, f64)>>, // (floor, shown)
}

impl RisingProgress {
    pub fn new(target: &Ctx) -> Self {
        let state = Arc::new(Mutex::new((0.0f64, 0.0f64)));
        let (shared, report, events) = (state.clone(), target.clone(), target.clone());
        let ctx = Ctx::new(
            move |value| {
                let shown = {
                    let mut s = shared.lock().unwrap_or_else(|e| e.into_inner());
                    s.1 = s.1.max(s.0 + (1.0 - s.0) * value);
                    s.1
                };
                report.progress(shown);
            },
            move |name, payload| events.emit(name, payload),
            target.cancel_flag(),
            target.batch.to_vec(),
        );
        RisingProgress { ctx, state }
    }

    /// The context whose progress goes through this.
    pub fn ctx(&self) -> Ctx {
        self.ctx.clone()
    }

    pub fn start_over(&self) {
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        s.0 = s.1;
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Frame {
    /// The `-ss` value; `None` for the first frame.
    pub time: Option<String>,
    /// The frame's timestamp after that seek.
    pub expected: f64,
    pub tolerance: f64,
    /// Frames this seek has to decode.
    pub decoded: usize,
}

/// Gets the same files as `-vf fps=…` by seeking to each picked frame, so the frames in between aren't decoded.
/// Anything it can't predict or confirm returns false, and the caller decodes the whole video instead.
/// `always` skips the is-it-faster test, so checks can compare both ways on short clips.
pub fn seek_extract(ctx: &Ctx, input: &Path, folder: &Path, rate: &str, ext: &str, quality: &[&str], always: bool) -> Result<bool> {
    // A "%" in the path would be read as a numbering pattern.
    let frames = match (ffmpeg::path(), folder.to_string_lossy().contains('%')) {
        (Some(_), false) => plan(ctx, input, rate, always),
        _ => None,
    };
    ctx.check()?;
    let (Some(ffmpeg), Some(frames)) = (ffmpeg::path(), frames) else { return Ok(false) };
    if frames.is_empty() {
        return Ok(false);
    }
    let files: Vec<PathBuf> = (0..frames.len()).map(|i| folder.join(format!("frame {:04}.{ext}", i + 1))).collect();
    let source = p(input);

    // The workers stop when the job is cancelled or one of them fails.
    let stop = Arc::new(AtomicBool::new(false));
    let worker = Ctx::new(|_| {}, |_, _| {}, stop.clone(), Vec::new());
    let save = |i: usize| -> Result<()> {
        let frame = &frames[i];
        let file = p(&files[i]);
        let mut args: Vec<&str> = vec!["-hide_banner", "-loglevel", "level+info", "-nostats", "-nostdin", "-y", "-threads", "2"];
        if let Some(time) = &frame.time {
            args.extend(["-ss", time.as_str()]);
        }
        args.extend(["-i", source.as_str(), "-vf", "showinfo", "-frames:v", "1"]);
        args.extend_from_slice(quality);
        args.push(&file);
        let log = shell::capture(&worker, &ffmpeg, &args, Options::default())?.stderr;
        // Decoding from mid-file can differ from a full decode (damaged data, open GOPs, intra refresh).
        // Those show up as decoder errors or as landing on a different frame.
        if ["[error]", "[fatal]", "conceal"].iter().any(|bad| log.contains(bad)) {
            return Err(ToolError::msg("Seek unclean."));
        }
        let got = log
            .lines()
            .find(|l| l.contains("Parsed_showinfo") && l.contains("pts_time:"))
            .and_then(|l| l.rsplit("pts_time:").next())
            .and_then(|rest| rest.split_whitespace().next())
            .and_then(|v| v.parse::<f64>().ok());
        match got {
            Some(got) if (got - frame.expected).abs() <= frame.tolerance && files[i].exists() => Ok(()),
            _ => Err(ToolError::msg("Seek missed.")),
        }
    };

    // The last frame first, then the longest decodes: a file that can't be sought tends to show it there,
    // before much work is spent.
    let mut rest: Vec<usize> = (0..frames.len() - 1).collect();
    rest.sort_by(|a, b| frames[*b].decoded.cmp(&frames[*a].decoded));
    let mut order = vec![frames.len() - 1];
    order.extend(rest);

    let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2);
    let width = (cores / 2).clamp(1, 4).min(order.len());
    let (next, done, alive) = (AtomicUsize::new(0), AtomicUsize::new(0), AtomicUsize::new(width));
    let failed = AtomicBool::new(false);
    std::thread::scope(|scope| {
        for _ in 0..width {
            scope.spawn(|| {
                loop {
                    if failed.load(Ordering::Relaxed) || ctx.is_cancelled() {
                        break;
                    }
                    let k = next.fetch_add(1, Ordering::Relaxed);
                    if k >= order.len() {
                        break;
                    }
                    match save(order[k]) {
                        Ok(()) => {
                            let n = done.fetch_add(1, Ordering::Relaxed) + 1;
                            ctx.progress(n as f64 / frames.len() as f64);
                        }
                        Err(_) => {
                            failed.store(true, Ordering::Relaxed);
                            break;
                        }
                    }
                }
                alive.fetch_sub(1, Ordering::Relaxed);
            });
        }
        while alive.load(Ordering::Relaxed) > 0 {
            if ctx.is_cancelled() || failed.load(Ordering::Relaxed) {
                stop.store(true, Ordering::Relaxed);
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    });

    let complete = !failed.load(Ordering::Relaxed) && done.load(Ordering::Relaxed) == frames.len();
    if ctx.is_cancelled() || !complete {
        for file in &files {
            let _ = std::fs::remove_file(file);
        }
    }
    ctx.check()?;
    Ok(complete)
}

/// Which frames to seek to, or `None` when a full decode is safer or faster.
pub fn plan(ctx: &Ctx, input: &Path, rate: &str, always: bool) -> Option<Vec<Frame>> {
    let probe = ffmpeg::probe_path()?;
    let expression = rate.strip_prefix("fps=")?;
    let file = p(input);
    let info = shell::run(
        ctx,
        &probe,
        &["-v", "error", "-select_streams", "v", "-show_entries", "stream=codec_name,time_base,nb_frames,field_order:format=format_name,start_time", "-of", "json", &file],
    )
    .ok()?;
    let json: serde_json::Value = serde_json::from_slice(&info).ok()?;
    let streams = json.get("streams")?.as_array()?;
    if streams.len() != 1 {
        return None;
    }
    let stream = &streams[0];
    let format = json.get("format")?;
    let container = format.get("format_name")?.as_str()?;
    if !(container.starts_with("mov,") || container.starts_with("matroska,")) {
        return None;
    }
    let codec = stream.get("codec_name")?.as_str()?;
    if !["h264", "hevc"].contains(&codec) {
        return None;
    }
    // Interlaced video isn't covered.
    if !matches!(stream.get("field_order").and_then(|v| v.as_str()), None | Some("progressive") | Some("unknown")) {
        return None;
    }
    let base: Vec<i128> = stream.get("time_base")?.as_str()?.split('/').filter_map(|s| s.parse().ok()).collect();
    if base.len() != 2 || base[0] <= 0 || base[1] <= 0 {
        return None;
    }
    let start: f64 = format.get("start_time")?.as_str()?.parse().ok()?;
    if !(start.abs() < 1e8) {
        return None;
    }
    let value = match expression.strip_prefix("1/") {
        Some(x) => x.parse::<f64>().ok().map(|v| 1.0 / v),
        None => expression.parse::<f64>().ok(),
    }?;
    if !(value > 0.0 && value <= 1000.0) {
        return None;
    }
    let fps = rational(value)?;
    // Reading packet timestamps doesn't decode anything.
    let list = shell::run(ctx, &probe, &["-v", "error", "-select_streams", "v", "-show_entries", "packet=pts,duration,flags", "-of", "csv=p=0", &file]).ok()?;

    struct Packet {
        pts: i128,
        duration: i128,
        key: bool,
    }
    let mut packets: Vec<Packet> = Vec::new(); // in file (decode) order
    for line in String::from_utf8_lossy(&list).lines().filter(|l| !l.is_empty()) {
        let fields: Vec<&str> = line.split(',').collect();
        // Missing timestamps, or packets that are trimmed (D) or corrupt (C): not predictable.
        if fields.len() < 3 || fields[2].contains('D') || fields[2].contains('C') {
            return None;
        }
        let pts: i64 = fields[0].parse().ok()?;
        let duration: i64 = fields[1].parse().ok()?;
        packets.push(Packet { pts: pts as i128, duration: duration as i128, key: fields[2].starts_with('K') });
    }
    // Open GOP: a frame stored after a keyframe but shown before it leans on the previous group.
    let mut newest_key = i128::MIN;
    for packet in &packets {
        if packet.key {
            newest_key = packet.pts;
        } else if packet.pts < newest_key {
            return None;
        }
    }
    // A cut-off file lists fewer packets than its header promises.
    if let Some(promised) = stream.get("nb_frames").and_then(|v| v.as_str()).and_then(|s| s.parse::<usize>().ok()) {
        if promised != packets.len() {
            return None;
        }
    }
    packets.sort_by_key(|packet| packet.pts);
    if packets.len() <= 1 || packets[packets.len() - 1].duration <= 0 {
        return None;
    }
    let last_duration = packets[packets.len() - 1].duration;

    // FFmpeg shifts timestamps so the file starts at zero, then the fps filter rounds them to output frames.
    let shift = (start * base[1] as f64 / base[0] as f64).round() as i128;
    let pts: Vec<i128> = packets.iter().map(|packet| packet.pts - shift).collect();
    if pts[0] < 0 || pts[pts.len() - 1] >= 1 << 50 || !pts.windows(2).all(|w| w[0] < w[1]) {
        return None;
    }
    let slot = |t: i128| -> i128 {
        let n = t * base[0] * fps.0;
        let d = base[1] * fps.1;
        (2 * n + d) / (2 * d)
    };
    let (first, end) = (slot(pts[0]), slot(pts[pts.len() - 1] + last_duration));
    if end <= first || end - first > 2000 {
        return None;
    }

    let seconds = base[0] as f64 / base[1] as f64;
    let mut frames: Vec<Frame> = Vec::new();
    let (mut i, mut key, mut scanned, mut cost) = (0usize, 0usize, 0usize, 0usize);
    for n in first..end {
        while i + 1 < pts.len() && slot(pts[i + 1]) <= n {
            i += 1;
        }
        while scanned <= i {
            if packets[scanned].key {
                key = scanned;
            }
            scanned += 1;
        }
        // Frames a seek decodes, plus about 30 frames' worth of time to start FFmpeg.
        cost += i - key + 30;
        if i == 0 {
            frames.push(Frame { time: None, expected: pts[0] as f64 * seconds, tolerance: (pts[1] - pts[0]) as f64 * seconds / 4.0, decoded: 1 });
        } else {
            // Aim halfway after the previous frame, so this is the first one at or past the seek point.
            let micros = ((pts[i - 1] + pts[i]) as f64 / 2.0 * seconds * 1_000_000.0).round();
            let gap = (pts[i] - pts[i - 1]) as f64 * seconds;
            frames.push(Frame {
                time: Some(format!("{:.6}", micros / 1_000_000.0)),
                expected: pts[i] as f64 * seconds - micros / 1_000_000.0,
                tolerance: gap / 4.0,
                decoded: i - key + 1,
            });
        }
    }
    // Only worth it when seeking decodes at most a quarter of the video. That also caps what a late
    // fallback adds to the full decode at about a quarter.
    let keys = packets.iter().filter(|packet| packet.key).count();
    if !(always || cost * 4 <= pts.len()) {
        return None;
    }
    if codec == "h264" && !starts_only_at_idr(ctx, &file, keys) {
        return None;
    }
    if !keeps_one_format(ctx, &probe, &file, keys) {
        return None;
    }
    Some(frames)
}

/// H.264 can also be entered at "recovery points" (intra refresh, some open GOPs), where decoding isn't exact.
/// Only an IDR picture is a clean start, so every keyframe has to be one. Copies packets; decodes nothing.
fn starts_only_at_idr(ctx: &Ctx, file: &str, keys: usize) -> bool {
    let Some(ffmpeg) = ffmpeg::path() else { return false };
    let Ok(out) = shell::run(ctx, ffmpeg, &["-v", "error", "-nostdin", "-i", file, "-map", "0:v:0", "-c", "copy", "-bsf:v", "filter_units=pass_types=5", "-f", "framecrc", "-"]) else {
        return false;
    };
    String::from_utf8_lossy(&out).lines().filter(|l| !l.is_empty() && !l.starts_with('#')).count() == keys
}

/// A full decode restarts the fps filter when the picture's size or format changes partway, which seeking can't
/// copy. These codecs only change at keyframes, so decoding just those finds it.
fn keeps_one_format(ctx: &Ctx, probe: &Path, file: &str, count: usize) -> bool {
    const KEYS: &str = "width,height,pix_fmt,sample_aspect_ratio,color_range,color_space,color_primaries,color_transfer";
    let entries = format!("frame=interlaced_frame,{KEYS}");
    let Ok(result) = shell::capture(ctx, probe, &["-v", "error", "-skip_frame", "nokey", "-select_streams", "v", "-show_entries", &entries, "-of", "compact=p=0", file], Options::default())
    else {
        return false;
    };
    if !result.stderr.trim().is_empty() {
        return false;
    }
    // Frames with side data get extra fields, so compare only the ones asked for.
    let wanted: Vec<&str> = std::iter::once("interlaced_frame").chain(KEYS.split(',')).collect();
    let formats: Vec<String> = result
        .text()
        .lines()
        .filter_map(|line| {
            let fields: Vec<&str> = line.trim().split('|').filter(|f| wanted.contains(&f.split('=').next().unwrap_or(""))).collect();
            (!fields.is_empty()).then(|| fields.join("|"))
        })
        .collect();
    // Every keyframe has to decode, progressive and in one format.
    formats.len() == count && !formats.is_empty() && formats.iter().all(|f| *f == formats[0]) && formats[0].contains("interlaced_frame=0")
}

/// The fraction FFmpeg turns a decimal frame rate into (av_d2q with a limit of 1001000).
pub fn rational(value: f64) -> Option<(i128, i128)> {
    if !(value > 0.0 && value.is_finite() && value < 1e9) {
        return None;
    }
    // The binary exponent, as Swift's `Double.exponent` gives it (values below 1 count as 0 here).
    let exponent = (((value.to_bits() >> 52) & 0x7ff) as i64 - 1023).max(0);
    let scale: i128 = 1i128 << (61 - exponent);
    let mut num = (value * scale as f64 + 0.5).floor() as i128;
    let mut den = scale;
    let limit: i128 = 1_001_000;
    let (mut a, mut b) = (num, den);
    while b != 0 {
        (a, b) = (b, a % b);
    }
    if a <= 0 {
        return None;
    }
    num /= a;
    den /= a;
    let (mut p0, mut q0, mut p1, mut q1): (i128, i128, i128, i128) = (0, 1, 1, 0);
    if num <= limit && den <= limit {
        p1 = num;
        q1 = den;
        den = 0;
    }
    while den != 0 {
        let mut x = num / den;
        let rest = num - den * x;
        let (p2, q2) = (x * p1 + p0, x * q1 + q0);
        if p2 > limit || q2 > limit {
            if p1 != 0 {
                x = (limit - p0) / p1;
            }
            if q1 != 0 {
                x = x.min((limit - q0) / q1);
            }
            if den * (2 * x * q1 + q0) > num * q1 {
                p1 = x * p1 + p0;
                q1 = x * q1 + q0;
            }
            break;
        }
        (p0, q0, p1, q1) = (p1, q1, p2, q2);
        num = den;
        den = rest;
    }
    (p1 > 0 && q1 > 0).then_some((p1, q1))
}

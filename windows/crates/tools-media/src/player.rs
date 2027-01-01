//! What the audio player draws (`AudioProfile` in `AudioPlayer.swift`) and a copy the window can
//! play for the formats it can't. The page side is `app/ui/audio-player.js`, which reaches these
//! through the Convert Audio tool's actions from any page.

use crate::samples::{self, Spectrum};
use crate::util::{args, p, run};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use toolshed_kit::{bail, ffmpeg, json, shell, Ctx, Result, Value};

pub const BANDS: usize = 32;
const FRAMES_PER_SECOND: u32 = 30;
const RATE: u32 = 22_050;

pub fn call(ctx: &Ctx, action: &str, args: &Value) -> Result<Value> {
    let path = PathBuf::from(args["path"].as_str().unwrap_or(""));
    if !path.is_file() {
        bail!("That file isn't there any more.");
    }
    match action {
        "audio_profile" => profile(ctx, &path),
        "audio_source" => Ok(json!({ "path": p(&source(ctx, &path)?) })),
        _ => bail!("Unknown action."),
    }
}

static CACHE: Mutex<Vec<(String, Value)>> = Mutex::new(Vec::new());

/// A name that changes when the file does.
fn stamp(file: &Path) -> String {
    let meta = std::fs::metadata(file).ok();
    let modified = meta.as_ref().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_nanos()).unwrap_or(0);
    format!("{}|{modified}|{}", file.display(), meta.map(|m| m.len()).unwrap_or(0))
}

/// `{ duration, peaks: 600 numbers, bands, fps, levels: base64 of bands × frames bytes }`.
pub fn profile(ctx: &Ctx, file: &Path) -> Result<Value> {
    let key = stamp(file);
    if let Some((_, v)) = CACHE.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|(k, _)| *k == key) {
        return Ok(v.clone());
    }
    let size = 1024usize;
    let hop = (RATE / FRAMES_PER_SECOND) as usize;
    let rate = RATE as f64;
    // Bands spaced evenly by pitch, from 50 Hz to 10 kHz.
    let edges: Vec<usize> = (0..=BANDS).map(|i| ((50.0 * 200f64.powf(i as f64 / BANDS as f64) / rate * size as f64) as usize).min(size / 2 - 1)).collect();
    let mut spectrum = Spectrum::new(size);
    let expected = ffmpeg::duration(ctx, file) * rate;
    let mut raw: Vec<f32> = Vec::new();
    // The loudest sample of every 16, from which the 600 peaks are taken at the end.
    let mut blocks: Vec<f32> = Vec::new();
    let (mut peak, mut held, mut count) = (0f32, 0usize, 0usize);
    let mut window: Vec<f32> = Vec::new();
    samples::stream(ctx, file, &samples::mono_args(RATE), |chunk| {
        for s in chunk {
            peak = peak.max(s.abs());
            held += 1;
            if held == 16 {
                blocks.push(peak);
                (peak, held) = (0.0, 0);
            }
        }
        count += chunk.len();
        window.extend_from_slice(chunk);
        let mut start = 0;
        while start + size <= window.len() {
            let magnitudes = spectrum.of(&window[start..start + size]);
            for band in 0..BANDS {
                let top = edges[band].max(edges[band + 1]);
                let power = magnitudes[edges[band]..=top].iter().copied().fold(0f32, f32::max);
                // Music has far less energy up high, so each octave is lifted a little to be seen.
                let tilt = 4.0 * (((edges[band] + 1) as f64 * rate / size as f64) as f32 / 100.0).max(1.0).log2();
                let decibels = 20.0 * (power / (size / 4) as f32 + 1e-6).log10() + tilt;
                raw.push(((decibels + 60.0) / 60.0).clamp(0.0, 1.0));
            }
            start += hop;
        }
        window.drain(..start.min(window.len()));
        if expected > 0.0 {
            ctx.progress(count as f64 / expected);
        }
    })?;
    if held > 0 {
        blocks.push(peak);
    }
    let levels: Vec<u8> = smoothed(&raw).iter().map(|v| (v * 255.0).round() as u8).collect();
    let peaks: Vec<f64> = samples::peaks(&blocks, 600).iter().map(|v| (*v as f64 * 1000.0).round() / 1000.0).collect();
    let value = json!({ "duration": count as f64 / rate, "peaks": peaks, "bands": BANDS, "fps": FRAMES_PER_SECOND, "levels": shell::base64(&levels) });
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if cache.len() >= 12 {
        cache.clear();
    }
    cache.push((key, value.clone()));
    Ok(value)
}

/// Calms raw levels: each band leans on its neighbours, rises quickly and falls slowly.
pub fn smoothed(raw: &[f32]) -> Vec<f32> {
    let mut out = raw.to_vec();
    for start in (0..raw.len() / BANDS * BANDS).step_by(BANDS) {
        for band in 0..BANDS {
            let (left, right) = (raw[start + band.saturating_sub(1)], raw[start + (band + 1).min(BANDS - 1)]);
            let level = 0.25 * left + 0.5 * raw[start + band] + 0.25 * right;
            let before = if start == 0 { level } else { out[start - BANDS + band] };
            out[start + band] = before + (level - before) * if level > before { 0.6 } else { 0.2 };
        }
    }
    out
}

/// A folder for the player's and previews' throwaway copies. Anything a day old is cleared out.
pub fn preview_dir() -> Result<PathBuf> {
    let dir = std::env::temp_dir().join("toolshed").join("audio-preview");
    std::fs::create_dir_all(&dir)?;
    for entry in std::fs::read_dir(&dir)?.flatten() {
        let old = entry.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|age| age.as_secs() > 86_400);
        if old {
            let _ = std::fs::remove_file(entry.path());
        }
    }
    Ok(dir)
}

/// The file itself when the window can play it, else a lossless copy it can.
pub fn source(ctx: &Ctx, file: &Path) -> Result<PathBuf> {
    let ext = toolshed_kit::paths::extension(file);
    let codec = ffmpeg::probe_json(ctx, file, &["-select_streams", "a:0", "-show_entries", "stream=codec_name"])
        .ok()
        .and_then(|v| v["streams"][0]["codec_name"].as_str().map(str::to_string))
        .unwrap_or_default();
    let playable = ["mp3", "m4a", "m4b", "wav", "flac", "aac", "ogg", "oga", "opus", "mp4", "m4v", "webm"].contains(&ext.as_str())
        && (["aac", "mp3", "opus", "vorbis", "flac"].contains(&codec.as_str()) || (ext == "wav" && codec.starts_with("pcm_")));
    if playable {
        return Ok(file.to_path_buf());
    }
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    stamp(file).hash(&mut hasher);
    let out = preview_dir()?.join(format!("{:016x}.flac", hasher.finish()));
    if !out.is_file() {
        // Made under another name first, so a half-written copy is never played.
        let part = out.with_extension("part.flac");
        run(ctx, &args!["-i", p(file), "-vn", "-map", "0:a:0", "-ac", "2", "-c:a", "flac", "-compression_level", "0", p(&part)])?;
        std::fs::rename(&part, &out)?;
    }
    Ok(out)
}

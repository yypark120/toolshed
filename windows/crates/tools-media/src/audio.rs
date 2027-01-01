//! The audio tools. Ported from `FFmpegTools.swift` (Convert Audio, Clean Up Audio),
//! `VideoEffectTools.swift` (Even Out Loudness) and `MediaTools.swift` (Extract Audio).

use crate::util::{args, audio_codec_args, is_video, need_ffmpeg, num, p, run};
use std::path::{Path, PathBuf};
use toolshed_kit::{bail, err, ext, ffmpeg, opt_bool, opt_i64, opt_str, paths, Ctx, Field, FilesUi, Opts, Result, Ui};

// MARK: - Convert audio

pub const AUDIO_FORMATS: [&str; 6] = ["mp3", "m4a", "wav", "flac", "aiff", "opus"];

pub fn convert_ui() -> Ui {
    let accepts = ext::join(&[ext::AUDIO, ext::VIDEO]);
    FilesUi::new(&accepts, "Convert")
        .requires("ffmpeg")
        .options(vec![
            Field::select("format", "Format", &[("mp3", "MP3"), ("m4a", "M4A"), ("wav", "WAV"), ("flac", "FLAC"), ("aiff", "AIFF"), ("opus", "OPUS")], "mp3"),
            Field::segmented("kbps", "Quality", &[("128", "128 kbps"), ("192", "192 kbps"), ("256", "256 kbps"), ("320", "320 kbps")], "192")
                .help("Opus stops at 256 kbps.")
                .when("format", &["mp3", "m4a", "opus"]),
        ])
        .own_view()
        .ui()
}

pub fn convert(ctx: &Ctx, input: &Path, opts: &Opts) -> Result<PathBuf> {
    need_ffmpeg()?;
    let format = AUDIO_FORMATS.iter().copied().find(|f| *f == opt_str(opts, "format")).unwrap_or("mp3");
    let kbps = opt_i64(opts, "kbps", 192).clamp(8, 512);
    let out = paths::beside(input, if paths::extension(input) == format { " converted" } else { "" }, Some(format));
    let mut a = args!["-i", p(input), "-vn"];
    a.extend(audio_codec_args(format, kbps));
    a.push(p(&out));
    run(ctx, &a)?;
    Ok(out)
}

// MARK: - Clean up audio

pub fn clean_ui() -> Ui {
    let accepts = ext::join(&[ext::AUDIO, ext::VIDEO]);
    FilesUi::new(&accepts, "Clean Up")
        .requires("ffmpeg")
        .options(vec![
            Field::segmented("strength", "Noise reduction", &[("light", "Light"), ("medium", "Medium"), ("strong", "Strong")], "medium"),
            Field::toggle("cut_rumble", "Cut low rumble and hum (below 80 Hz)", true),
            Field::toggle("normalize", "Even out loudness (podcast level)", true),
        ])
        .note("Works best on steady noise like fans, hiss and hum. Strong settings can make voices sound watery.")
        .ui()
}

/// On unless the option is there and off (both toggles start on).
fn on_by_default(opts: &Opts, key: &str) -> bool {
    opts.get(key).is_none() || opt_bool(opts, key)
}

pub fn clean(ctx: &Ctx, input: &Path, opts: &Opts) -> Result<PathBuf> {
    need_ffmpeg()?;
    let (nr, nf) = match opt_str(opts, "strength") {
        "light" => (10, -25),
        "strong" => (28, -35),
        _ => (18, -30),
    };
    let normalize = on_by_default(opts, "normalize");
    let mut chain: Vec<String> = Vec::new();
    if on_by_default(opts, "cut_rumble") {
        chain.push("highpass=f=80".into());
    }
    chain.push(format!("afftdn=nr={nr}:nf={nf}:tn=1"));
    if normalize {
        chain.push("loudnorm=I=-16:TP=-1.5:LRA=11".into());
    }
    let video = is_video(ctx, input);
    // Videos keep their container (ProRes can't go into .mp4); audio keeps common formats.
    let source = paths::extension(input);
    let out_ext = if video {
        if ["mov", "mp4", "m4v", "mkv", "webm"].contains(&source.as_str()) { source.as_str() } else { "mov" }
    } else if ["mp3", "wav", "flac", "aiff"].contains(&source.as_str()) {
        source.as_str()
    } else {
        "m4a"
    };
    let out = paths::beside(input, " clean", Some(out_ext));
    let mut a = args!["-i", p(input), "-af", chain.join(",")];
    if video {
        // WebM only takes Opus or Vorbis sound.
        a.extend(args!["-c:v", "copy", "-c:a", if out_ext == "webm" { "libopus" } else { "aac" }, "-b:a", "192k"]);
    } else {
        a.extend(audio_codec_args(out_ext, 192));
    }
    if normalize {
        a.extend(args!["-ar", "48000"]);
    }
    a.push(p(&out));
    run(ctx, &a)?;
    Ok(out)
}

// MARK: - Even out loudness

/// Measures with FFmpeg's EBU R128 loudnorm filter. Returns its JSON report (input_i, input_tp…).
pub fn measure(ctx: &Ctx, input: &Path, filter: &str) -> Result<serde_json::Map<String, serde_json::Value>> {
    need_ffmpeg()?;
    let log = ffmpeg::analyze(ctx, &["-i", &p(input), "-vn", "-af", &format!("{filter}:print_format=json"), "-f", "null", "-"])?;
    let report = match (log.rfind('{'), log.rfind('}')) {
        (Some(open), Some(close)) if open < close => serde_json::from_str::<serde_json::Value>(&log[open..=close]).ok(),
        _ => None,
    };
    match report {
        Some(serde_json::Value::Object(map)) if map.values().all(|v| v.is_string()) => Ok(map),
        _ => Err(err!("Couldn't measure the loudness.")),
    }
}

pub fn chain(target: f64, even_out: bool) -> String {
    format!("{}loudnorm=I={}:TP=-1.5:LRA=11", if even_out { "dynaudnorm=f=250:g=15:p=0.9," } else { "" }, num(target))
}

/// Integrated loudness in LUFS.
pub fn integrated(ctx: &Ctx, input: &Path) -> Result<f64> {
    let m = measure(ctx, input, &chain(-16.0, false))?;
    Ok(m.get("input_i").and_then(|v| v.as_str()).and_then(|s| s.trim().parse().ok()).unwrap_or(f64::NEG_INFINITY))
}

/// Two passes: measure, then correct with the measured values so the level lands on target.
pub fn normalize(ctx: &Ctx, input: &Path, out: &Path, target: f64, even_out: bool, video: bool) -> Result<()> {
    let base = chain(target, even_out);
    let m = measure(ctx, input, &base)?;
    let get = |key: &str| m.get(key).and_then(|v| v.as_str());
    let (Some(i), Some(tp), Some(lra), Some(th), Some(offset)) = (get("input_i"), get("input_tp"), get("input_lra"), get("input_thresh"), get("target_offset")) else {
        bail!("There's no sound to level.");
    };
    if !i.trim().parse::<f64>().map(f64::is_finite).unwrap_or(false) {
        bail!("There's no sound to level.");
    }
    let filter = format!("{base}:measured_I={i}:measured_TP={tp}:measured_LRA={lra}:measured_thresh={th}:offset={offset}:linear=true");
    let out_ext = paths::extension(out);
    let mut a = args!["-i", p(input), "-af", filter, "-ar", "48000"];
    if video {
        a.extend(args!["-c:v", "copy", "-c:a", if out_ext == "webm" { "libopus" } else { "aac" }, "-b:a", "192k"]);
    } else {
        a.extend(audio_codec_args(&out_ext, 192));
    }
    a.push(p(out));
    run(ctx, &a)
}

pub fn loudness_ui() -> Ui {
    let accepts = ext::join(&[ext::AUDIO, ext::VIDEO]);
    FilesUi::new(&accepts, "Even Out Loudness")
        .requires("ffmpeg")
        .options(vec![
            Field::select(
                "target",
                "Target",
                &[("voice", "Podcast & voice (−16 LUFS)"), ("streaming", "Music & streaming (−14 LUFS)"), ("broadcast", "Broadcast (−23 LUFS)")],
                "voice",
            ),
            Field::toggle("even_out", "Also even out quiet and loud parts within the file (voices at different distances)", false),
        ])
        .note("Every file comes out at the same volume, so a batch of episodes or clips plays at one level.")
        .ui()
}

pub fn even_loudness(ctx: &Ctx, input: &Path, opts: &Opts) -> Result<PathBuf> {
    need_ffmpeg()?;
    let lufs = match opt_str(opts, "target") {
        "streaming" => -14.0,
        "broadcast" => -23.0,
        _ => -16.0,
    };
    if !ffmpeg::has_audio(ctx, input) {
        bail!("There's no sound to level.");
    }
    ctx.check()?;
    let video = is_video(ctx, input);
    let source = paths::extension(input);
    let out_ext = if video {
        if ["mp4", "mov", "m4v", "webm"].contains(&source.as_str()) { source.as_str() } else { "mp4" }
    } else if ["mp3", "wav", "aiff", "flac", "m4a", "opus"].contains(&source.as_str()) {
        source.as_str()
    } else {
        "m4a"
    };
    let out = paths::beside(input, " leveled", Some(out_ext));
    normalize(ctx, input, &out, lufs, opt_bool(opts, "even_out"), video)?;
    Ok(out)
}

// MARK: - Extract audio

pub fn extract_ui() -> Ui {
    FilesUi::new(ext::VIDEO, "Extract Audio")
        .requires("ffmpeg")
        .note("Saves the soundtrack as an M4A (AAC) file. For MP3, use Convert Audio afterwards.")
        .ui()
}

/// (codec, enabled) for each audio track, in order. Empty if they can't be read.
fn audio_tracks(ctx: &Ctx, input: &Path) -> Vec<(String, bool)> {
    let Ok(v) = ffmpeg::probe_json(ctx, input, &["-select_streams", "a", "-show_entries", "stream=codec_name:stream_disposition=default"]) else {
        return Vec::new();
    };
    let Some(streams) = v.get("streams").and_then(|s| s.as_array()) else { return Vec::new() };
    streams
        .iter()
        .map(|s| {
            let codec = s.get("codec_name").and_then(|c| c.as_str()).unwrap_or("").to_string();
            let enabled = s.get("disposition").and_then(|d| d.get("default")).and_then(|d| d.as_i64()) == Some(1);
            (codec, enabled)
        })
        .collect()
}

pub fn extract(ctx: &Ctx, input: &Path, _opts: &Opts) -> Result<PathBuf> {
    need_ffmpeg()?;
    if !ffmpeg::has_audio(ctx, input) {
        bail!("This video has no audio track.");
    }
    let tracks = audio_tracks(ctx, input);
    ctx.check()?;
    let enabled: Vec<usize> = tracks.iter().enumerate().filter(|(_, t)| t.1).map(|(i, _)| i).collect();
    let out = paths::beside(input, "", Some("m4a"));
    let encode = args!["-c:a", "aac", "-b:a", "256k", "-movflags", "+faststart", p(&out)];

    // Several tracks that all play together (system sound and microphone in a screen recording) are
    // mixed, as the Mac's export does. Tracks that are switched off, like other languages, are left out.
    if enabled.len() > 1 {
        let pads: String = enabled.iter().map(|i| format!("[0:a:{i}]")).collect();
        let mut a = args!["-i", p(input), "-filter_complex", format!("{pads}amix=inputs={}:duration=longest:normalize=0[a]", enabled.len()), "-map", "[a]"];
        a.extend(encode);
        run(ctx, &a)?;
        return Ok(out);
    }

    let track = enabled.first().copied().unwrap_or(0);
    let map = format!("0:a:{track}");
    // Sound that is already AAC is copied as it is: instant, and nothing is lost to a second encode.
    if tracks.get(track).is_some_and(|t| t.0 == "aac") {
        match run(ctx, &args!["-i", p(input), "-vn", "-map", map, "-c:a", "copy", "-movflags", "+faststart", p(&out)]) {
            Ok(()) => return Ok(out),
            Err(e) if e.cancelled => return Err(e),
            Err(_) => {}
        }
    }
    let mut a = args!["-i", p(input), "-vn", "-map", map];
    a.extend(encode);
    run(ctx, &a)?;
    Ok(out)
}

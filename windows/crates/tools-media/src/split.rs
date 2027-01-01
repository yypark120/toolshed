//! Merge Audio (`NewTools.swift`) and Split Audio or Video (`MoreTools.swift`).

use crate::util::{args, need_ffmpeg, p, run};
use std::path::{Path, PathBuf};
use toolshed_kit::{bail, ext, ffmpeg, opt_f64, opt_i64, opt_str, paths, shell, Ctx, Field, FilesUi, Opts, Preview, Result, Ui};

// MARK: - Merge audio

pub fn merge_ui() -> Ui {
    FilesUi::new(ext::AUDIO, "Merge")
        .combine()
        .requires("ffmpeg")
        .preview(Preview::ResultOnly)
        .note("Joins the recordings in the order shown, as one M4A file.")
        .ui()
}

pub fn merge(ctx: &Ctx, inputs: &[PathBuf], _opts: &Opts) -> Result<PathBuf> {
    need_ffmpeg()?;
    if inputs.len() < 2 {
        bail!("Add at least two audio files.");
    }
    let dir = inputs[0].parent().unwrap_or_else(|| Path::new("."));
    let out = paths::named("Merged", dir, "m4a");
    // Brought to one rate and layout first: the join needs them to match.
    let mut filter = String::new();
    for i in 0..inputs.len() {
        filter.push_str(&format!("[{i}:a:0]aformat=sample_rates=48000:channel_layouts=stereo[a{i}];"));
    }
    for i in 0..inputs.len() {
        filter.push_str(&format!("[a{i}]"));
    }
    filter.push_str(&format!("concat=n={}:v=0:a=1[out]", inputs.len()));
    let mut a: Vec<String> = inputs.iter().flat_map(|input| args!["-i", p(input)]).collect();
    a.extend(args!["-filter_complex", filter, "-map", "[out]", "-c:a", "aac", "-b:a", "192k", p(&out)]);
    run(ctx, &a)?;
    Ok(out)
}

// MARK: - Split audio or video

pub fn split_ui() -> Ui {
    let accepts = ext::join(&[ext::VIDEO, ext::AUDIO]);
    FilesUi::new(&accepts, "Split")
        .requires("ffmpeg")
        .options(vec![
            Field::segmented("mode", "Split", &[("parts", "Equal parts"), ("length", "Every few minutes"), ("silence", "At silences")], "parts"),
            Field::number("parts", "Parts", 2.0, 100.0, 1.0, 2.0, "").when("mode", &["parts"]),
            Field::number("minutes", "Minutes per file", 0.02, 100_000.0, 0.5, 10.0, "min").when("mode", &["length"]),
            Field::note("Cuts in the middle of each pause of a second or more.").when("mode", &["silence"]),
        ])
        .note("Audio is cut without re-encoding. Video is re-encoded so each part starts exactly on the cut, which takes longer.")
        .ui()
}

pub fn split(ctx: &Ctx, input: &Path, opts: &Opts) -> Result<PathBuf> {
    need_ffmpeg()?;
    let total = ffmpeg::duration(ctx, input);
    if total <= 0.0 {
        bail!("Couldn't tell how long this is.");
    }
    let cuts: Vec<f64> = match opt_str(opts, "mode") {
        "length" => {
            let step = opt_f64(opts, "minutes", 10.0) * 60.0;
            if !(step >= 1.0) {
                bail!("Each file needs to be at least a second long.");
            }
            if total <= step {
                bail!("It's already shorter than that.");
            }
            if total / step > 500.0 {
                bail!("That would make more than 500 files.");
            }
            (1..).map(|i| step * i as f64).take_while(|t| *t < total - 0.5).collect()
        }
        "silence" => {
            let cuts: Vec<f64> = silences(ctx, input)?.into_iter().filter(|t| *t > 1.0 && *t < total - 1.0).collect();
            if cuts.is_empty() {
                bail!("There are no pauses to cut at.");
            }
            cuts
        }
        _ => {
            let parts = opt_i64(opts, "parts", 2).clamp(2, 100);
            (1..parts).map(|i| total * i as f64 / parts as f64).collect()
        }
    };
    // Copying video can only cut on keyframes, which would repeat footage between parts.
    let e = paths::extension(input);
    let is_video = !ext::AUDIO.contains(&e.as_str());
    let codec: Vec<String> = if is_video {
        args!["-c:v", "libx264", "-preset", "veryfast", "-crf", "18", "-pix_fmt", "yuv420p", "-c:a", "aac", "-b:a", "192k"]
    } else {
        args!["-c", "copy"]
    };
    let own = input.extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_default();
    let ext_out = if is_video && !["mp4", "mov", "mkv", "m4v"].contains(&e.as_str()) { "mp4".to_string() } else { own };
    let base = input.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let folder = paths::folder_beside(input, " parts")?;
    let mut edges = vec![0.0];
    edges.extend(cuts);
    edges.push(total);
    let pieces = edges.len() - 1;
    for i in 0..pieces {
        let out = folder.join(format!("{base} part {}.{ext_out}", i + 1));
        let mut a = args!["-ss", edges[i], "-i", p(input), "-t", edges[i + 1] - edges[i], "-map", "0:v:0?", "-map", "0:a?"];
        a.extend(codec.clone());
        a.push(p(&out));
        let step = ctx.slice(i as f64 / pieces as f64, (i + 1) as f64 / pieces as f64);
        if let Err(e) = ctx.check().and_then(|_| run(&step, &a)) {
            let _ = std::fs::remove_dir_all(&folder); // ours, made above
            return Err(e);
        }
        ctx.progress((i + 1) as f64 / pieces as f64);
    }
    Ok(folder)
}

/// The middle of each pause, in seconds.
pub fn silences(ctx: &Ctx, file: &Path) -> Result<Vec<f64>> {
    let Some(ffmpeg) = ffmpeg::path() else { bail!("FFmpeg isn't installed.") };
    let file = p(file);
    let text = shell::run_text(ctx, ffmpeg, &["-hide_banner", "-loglevel", "error", "-nostdin", "-i", &file, "-vn",
        "-af", "silencedetect=noise=-35dB:d=1,ametadata=print:file=-", "-f", "null", "-"])?;
    let (mut start, mut middles) = (None::<f64>, Vec::new());
    for line in text.lines() {
        let Some(value) = line.rsplit('=').next().and_then(|v| v.trim().parse::<f64>().ok()) else { continue };
        if line.starts_with("lavfi.silence_start=") {
            start = Some(value);
        } else if line.starts_with("lavfi.silence_end=") {
            if let Some(begun) = start.take() {
                middles.push((begun + value) / 2.0);
            }
        }
    }
    Ok(middles)
}

//! The video tools. Ported from `FFmpegTools.swift`, `VideoEffectTools.swift` and the Mute Video
//! part of `MediaTools.swift`. Encoders and quality settings are the Mac's: libx264 / libx265 with
//! the same presets and CRF values.

use crate::frames;
use crate::util::{args, audio_codec_args, file_len, has_picture, is_video, need_ffmpeg, num, p, run, run_in, TempDir};
use std::path::{Path, PathBuf};
use toolshed_kit::{bail, err, ext, ffmpeg, json, opt_bool, opt_f64, opt_i64, opt_path, opt_str, paths, shell, timecode, Ctx, Field, FilesUi, Opts, Preview, Result, Ui, Value};

const X264_FAST: [&str; 8] = ["-c:v", "libx264", "-preset", "veryfast", "-crf", "18", "-pix_fmt", "yuv420p"];

fn x264(crf: &str) -> Vec<String> {
    args!["-c:v", "libx264", "-preset", "veryfast", "-crf", crf, "-pix_fmt", "yuv420p"]
}

// MARK: - Compress video

pub fn compress_ui() -> Ui {
    FilesUi::new(ext::VIDEO, "Compress")
        .requires("ffmpeg")
        .options(vec![
            Field::segmented("mode", "Compress to", &[("size", "Target size"), ("quality", "Quality")], "size"),
            Field::number("target_mb", "About", 1.0, 100_000.0, 1.0, 25.0, "MB")
                .help("Discord: 10 MB · Email: about 20–25 MB")
                .presets(&[("8 MB", 8.0), ("10 MB", 10.0), ("25 MB", 25.0), ("50 MB", 50.0)])
                .when("mode", &["size"]),
            Field::segmented("quality", "Quality", &[("high", "High"), ("medium", "Medium"), ("small", "Smallest")], "medium")
                .when("mode", &["quality"]),
            Field::toggle("hevc", "Use HEVC (smaller, but older devices may not play it)", false),
        ])
        .ui()
}

pub fn compress(ctx: &Ctx, input: &Path, opts: &Opts) -> Result<PathBuf> {
    need_ffmpeg()?;
    let hevc = opt_bool(opts, "hevc");
    let mut a = args!["-i", p(input), "-c:v", if hevc { "libx265" } else { "libx264" }, "-preset", "medium"];
    if hevc {
        a.extend(args!["-tag:v", "hvc1"]);
    }
    if opt_str(opts, "mode") == "quality" {
        let crf = match opt_str(opts, "quality") {
            "high" => if hevc { 24 } else { 21 },
            "small" => if hevc { 32 } else { 30 },
            _ => if hevc { 28 } else { 25 },
        };
        a.extend(args!["-crf", crf]);
    } else {
        let seconds = ffmpeg::duration(ctx, input);
        ctx.check()?;
        if !(seconds > 0.0) {
            bail!("Couldn't read the video's length.");
        }
        // Total bits ÷ seconds, minus 128 kbps for audio, with 5% headroom for the container.
        let target = opt_f64(opts, "target_mb", 25.0);
        if !target.is_finite() || target <= 0.0 || target > 100_000.0 {
            bail!("Enter a size between 1 and 100,000 MB.");
        }
        let mut kbps = (target * 8192.0 * 0.95 / seconds) as i64 - 128;
        if kbps < 80 {
            bail!("{} MB is too small for a {} video.", target as i64, timecode::format(seconds));
        }
        // Never ask for more than the original has; that would make the file bigger.
        let source = (file_len(input) as f64 * 8.0 / 1000.0 / seconds) as i64;
        if source > 0 {
            kbps = kbps.min((source * 7 / 10).max(80));
        }
        a.extend(args!["-b:v", format!("{kbps}k"), "-maxrate", format!("{}k", kbps * 3 / 2), "-bufsize", format!("{}k", kbps * 2)]);
    }
    let out = paths::beside(input, " compressed", Some("mp4"));
    a.extend(args!["-c:a", "aac", "-b:a", "128k", "-movflags", "+faststart", p(&out)]);
    run(ctx, &a)?;
    if file_len(&out) >= file_len(input) {
        let _ = std::fs::remove_file(&out);
        bail!("Already compact: compressing didn't make it smaller, so nothing was saved.");
    }
    Ok(out)
}

// MARK: - Convert video

/// (id, label, extension)
pub const CONVERT_TARGETS: [(&str, &str, &str); 5] = [
    ("mp4", "MP4 (H.264)", "mp4"),
    ("mp4_hevc", "MP4 (HEVC)", "mp4"),
    ("mov", "MOV (ProRes, for editing)", "mov"),
    ("mkv", "MKV", "mkv"),
    ("webm", "WebM", "webm"),
];

pub fn convert_target_args(target: &str) -> Vec<String> {
    match target {
        "mp4_hevc" => args!["-c:v", "libx265", "-crf", "24", "-tag:v", "hvc1", "-c:a", "aac", "-b:a", "192k"],
        "mov" => args!["-c:v", "prores_ks", "-profile:v", "3", "-c:a", "pcm_s16le"],
        "webm" => args!["-c:v", "libvpx-vp9", "-crf", "32", "-b:v", "0", "-c:a", "libopus", "-b:a", "128k"],
        _ => args!["-c:v", "libx264", "-preset", "veryfast", "-crf", "20", "-pix_fmt", "yuv420p", "-c:a", "aac", "-b:a", "192k"],
    }
}

pub fn convert_ui() -> Ui {
    let choices: Vec<(&str, &str)> = CONVERT_TARGETS.iter().map(|t| (t.0, t.1)).collect();
    FilesUi::new(ext::VIDEO, "Convert")
        .requires("ffmpeg")
        .options(vec![
            Field::select("target", "Convert to", &choices, "mp4"),
            Field::toggle("fast", "Fast: copy streams without re-encoding (only works if the codecs already fit)", false),
        ])
        .ui()
}

pub fn convert(ctx: &Ctx, input: &Path, opts: &Opts) -> Result<PathBuf> {
    need_ffmpeg()?;
    let target = CONVERT_TARGETS.iter().find(|t| t.0 == opt_str(opts, "target")).unwrap_or(&CONVERT_TARGETS[0]);
    let out_ext = target.2;
    let out = paths::beside(input, if paths::extension(input) == out_ext { " converted" } else { "" }, Some(out_ext));
    let mut a = args!["-i", p(input)];
    if opt_bool(opts, "fast") {
        a.extend(args!["-c", "copy"]);
    } else {
        a.extend(convert_target_args(target.0));
    }
    if out_ext == "mp4" || out_ext == "mov" {
        a.extend(args!["-movflags", "+faststart"]);
    }
    a.push(p(&out));
    run(ctx, &a)?;
    Ok(out)
}

// MARK: - Resize video

pub fn resize_ui() -> Ui {
    FilesUi::new(ext::VIDEO, "Resize")
        .requires("ffmpeg")
        .options(vec![Field::select(
            "height",
            "Resolution",
            &[("2160", "4K (2160p)"), ("1440", "1440p"), ("1080", "1080p"), ("720", "720p"), ("480", "480p"), ("360", "360p")],
            "1080",
        )])
        .note("Sets the shorter side, keeping the aspect ratio (works for vertical videos too). For square or 9:16, use Crop & Rotate Video.")
        .ui()
}

pub fn resize(ctx: &Ctx, input: &Path, opts: &Opts) -> Result<PathBuf> {
    need_ffmpeg()?;
    let height = opt_i64(opts, "height", 1080);
    if !(16..=8640).contains(&height) {
        bail!("Choose a resolution.");
    }
    let out = paths::beside(input, &format!(" {height}p"), Some("mp4"));
    // Scale the shorter side to `height`, whichever orientation the video has.
    let scale = format!("scale='if(gt(iw,ih),-2,{height})':'if(gt(iw,ih),{height},-2)'");
    let mut a = args!["-i", p(input), "-vf", scale];
    a.extend(x264("20"));
    a.extend(args!["-c:a", "aac", "-b:a", "192k", "-movflags", "+faststart", p(&out)]);
    run(ctx, &a)?;
    Ok(out)
}

// MARK: - Crop & rotate video

pub fn crop_rotate_ui() -> Ui {
    FilesUi::new(ext::VIDEO, "Apply")
        .requires("ffmpeg")
        .options(vec![
            Field::select(
                "rotate",
                "Rotate",
                &[("none", "None"), ("right", "90° right"), ("left", "90° left"), ("half", "180°"), ("flip_h", "Flip H"), ("flip_v", "Flip V")],
                "none",
            ),
            Field::select(
                "crop",
                "Crop",
                &[("none", "None"), ("bars", "Remove black bars"), ("square", "1:1"), ("vertical", "9:16"), ("wide", "16:9"), ("portrait", "4:5")],
                "none",
            ),
        ])
        .note("Aspect-ratio crops keep the center of the frame.")
        .ui()
}

pub fn crop_rotate(ctx: &Ctx, input: &Path, opts: &Opts) -> Result<PathBuf> {
    need_ffmpeg()?;
    let mut filters: Vec<String> = Vec::new();
    match opt_str(opts, "crop") {
        "" | "none" => {}
        "bars" => filters.push(detect_bars(ctx, input)?),
        crop => {
            let r = match crop {
                "square" => "1",
                "vertical" => "9/16",
                "wide" => "16/9",
                _ => "4/5",
            };
            filters.push(format!("crop='trunc(min(iw,ih*{r})/2)*2':'trunc(min(ih,iw/({r}))/2)*2'"));
        }
    }
    match opt_str(opts, "rotate") {
        "right" => filters.push("transpose=1".into()),
        "left" => filters.push("transpose=2".into()),
        "half" => filters.push("transpose=1,transpose=1".into()),
        "flip_h" => filters.push("hflip".into()),
        "flip_v" => filters.push("vflip".into()),
        _ => {}
    }
    if filters.is_empty() {
        bail!("Choose a rotation or a crop.");
    }
    let out = paths::beside(input, " edited", Some("mp4"));
    let mut a = args!["-i", p(input), "-vf", filters.join(",")];
    a.extend(x264("19"));
    a.extend(args!["-c:a", "copy", "-movflags", "+faststart", p(&out)]);
    run(ctx, &a)?;
    Ok(out)
}

/// Samples the video with FFmpeg's cropdetect and returns the crop it settles on.
pub fn detect_bars(ctx: &Ctx, input: &Path) -> Result<String> {
    let start = (ffmpeg::duration(ctx, input) * 0.2).max(0.0);
    let log = ffmpeg::analyze(ctx, &["-ss", &num(start), "-i", &p(input), "-t", "8", "-vf", "cropdetect=24:2:0", "-f", "null", "-"])?;
    last_crop(&log).ok_or_else(|| err!("Couldn't detect black bars."))
}

/// The last `crop=W:H:X:Y` in FFmpeg's log.
fn last_crop(log: &str) -> Option<String> {
    let mut found = None;
    for (i, _) in log.match_indices("crop=") {
        let rest = &log[i + 5..];
        let end = rest.find(|c: char| !(c.is_ascii_digit() || c == ':')).unwrap_or(rest.len());
        let parts: Vec<&str> = rest[..end].split(':').collect();
        if parts.len() >= 4 && parts[..4].iter().all(|s| !s.is_empty()) {
            found = Some(format!("crop={}", parts[..4].join(":")));
        }
    }
    found
}

// MARK: - Trim (video and audio)

fn trim_options() -> Vec<Field> {
    vec![
        Field::text("start", "Start", "0:00", "0:00").help("e.g. 1:05 or 65.5"),
        Field::text("end", "End", "", "blank = end"),
        Field::segmented("mode", "Selection", &[("keep", "Keep the selection"), ("remove", "Cut the selection out")], "keep"),
        Field::toggle("fast", "Fast: no re-encoding (cuts snap to the nearest keyframe)", false).when("mode", &["keep"]),
    ]
}

fn trim_page(accepts: &[&str]) -> Ui {
    FilesUi::new(accepts, "Trim").single().requires("ffmpeg").options(trim_options()).preview(Preview::ResultOnly).own_view().ui()
}

pub fn trim_video_ui() -> Ui {
    trim_page(ext::VIDEO)
}

pub fn trim_audio_ui() -> Ui {
    trim_page(ext::AUDIO)
}

pub fn trim_video(ctx: &Ctx, input: &Path, opts: &Opts) -> Result<PathBuf> {
    trim_with(ctx, input, opts, true)
}

pub fn trim_audio(ctx: &Ctx, input: &Path, opts: &Opts) -> Result<PathBuf> {
    trim_with(ctx, input, opts, false)
}

fn trim_with(ctx: &Ctx, input: &Path, opts: &Opts, video: bool) -> Result<PathBuf> {
    need_ffmpeg()?;
    let start = timecode::parse(opt_str(opts, "start")).unwrap_or(0.0);
    let end = timecode::parse(opt_str(opts, "end"));
    trim(ctx, input, start, end, opt_str(opts, "mode") == "remove", opt_bool(opts, "fast"), video)
}

pub fn trim_video_call(ctx: &Ctx, action: &str, args: &Value) -> Result<Value> {
    trim_call(ctx, action, args, true)
}

pub fn trim_audio_call(ctx: &Ctx, action: &str, args: &Value) -> Result<Value> {
    trim_call(ctx, action, args, false)
}

/// For a page with its own player, as the Mac's Trim page has: the clip's length (to fill in End
/// and show "Length 0:06"), a copy any player can play, and the trim itself.
fn trim_call(ctx: &Ctx, action: &str, args: &Value, video: bool) -> Result<Value> {
    need_ffmpeg()?;
    let path = opt_path(args, "path").ok_or_else(|| err!("Choose a file first."))?;
    match action {
        // The frame rate and codecs let the page step by frames and know whether it can play the file itself.
        "info" => {
            let duration = ffmpeg::duration(ctx, &path);
            let probed = ffmpeg::probe_json(ctx, &path, &["-show_entries", "stream=codec_type,codec_name,avg_frame_rate:stream_disposition=attached_pic"])?;
            let streams = probed.get("streams").and_then(Value::as_array).cloned().unwrap_or_default();
            let first = |kind: &str| {
                streams.iter().find(|s| {
                    s.get("codec_type").and_then(Value::as_str) == Some(kind)
                        && s.get("disposition").and_then(|d| d.get("attached_pic")).and_then(Value::as_i64) != Some(1)
                })
            };
            let text = |s: Option<&Value>, key: &str| s.and_then(|s| s.get(key)).and_then(Value::as_str).unwrap_or("").to_string();
            let (picture, sound) = (first("video"), first("audio"));
            let rate = text(picture, "avg_frame_rate");
            let fps = rate.split_once('/').and_then(|(n, d)| Some(n.parse::<f64>().ok()? / d.parse::<f64>().ok()?)).filter(|f| f.is_finite() && *f > 0.0);
            Ok(json!({
                "duration": duration,
                "length": timecode::format(duration),
                "has_video": picture.is_some(),
                "has_audio": sound.is_some(),
                "video_codec": text(picture, "codec_name"),
                "audio_codec": text(sound, "codec_name"),
                "fps": fps,
            }))
        }
        // A small H.264 + AAC copy (AAC alone for sound) in a temp folder, for files the page's player can't open.
        "preview" => {
            discard_old_previews();
            let picture = video && has_picture(ctx, &path);
            let out = paths::temp_dir()?.join(if picture { "preview.mp4" } else { "preview.m4a" });
            let mut a = args!["-i", p(&path)];
            if picture {
                a.extend(args!["-vf", "scale=-2:360", "-c:v", "libx264", "-preset", "ultrafast", "-crf", "28", "-pix_fmt", "yuv420p"]);
            } else {
                a.push("-vn".into());
            }
            a.extend(args!["-c:a", "aac", "-b:a", "96k", "-movflags", "+faststart", p(&out)]);
            run(ctx, &a)?;
            Ok(json!({ "path": p(&out) }))
        }
        "trim" => Ok(json!({ "path": p(&trim_with(ctx, &path, args, video)?) })),
        // Removes a preview copy made above, and nothing else.
        "discard" => {
            discard_preview(&path);
            Ok(json!({}))
        }
        _ => bail!("Trim has no action called {action}."),
    }
}

fn discard_preview(file: &Path) {
    let scratch = std::env::temp_dir().join("toolshed");
    let ours = file.file_stem().is_some_and(|s| s == "preview") && file.parent().and_then(Path::parent) == Some(scratch.as_path());
    if ours {
        if let Some(folder) = file.parent() {
            let _ = std::fs::remove_dir_all(folder);
        }
    }
}

/// A page can't discard its copy when the window is simply closed, so day-old ones go before the next is made.
fn discard_old_previews() {
    let Ok(folders) = std::fs::read_dir(std::env::temp_dir().join("toolshed")) else { return };
    for folder in folders.flatten() {
        for name in ["preview.mp4", "preview.m4a"] {
            let file = folder.path().join(name);
            let age = file.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
            if age.is_some_and(|a| a.as_secs() > 24 * 60 * 60) {
                discard_preview(&file);
            }
        }
    }
}

/// Keeps `start…end` of the file, or with `remove` cuts that part out and joins the rest.
pub fn trim(ctx: &Ctx, input: &Path, start: f64, end: Option<f64>, remove: bool, fast: bool, video: bool) -> Result<PathBuf> {
    let length = ffmpeg::duration(ctx, input);
    ctx.check()?;
    let stop = end.unwrap_or(length).min(length);
    if !(stop > start) {
        bail!("The end must come after the start.");
    }
    let source = paths::extension(input);
    // A fast trim copies the streams, so it keeps the container: ProRes or VP9 can't always go into .mp4.
    let out_ext: &str = if video {
        if fast && !remove && ["mp4", "m4v", "mov", "mkv", "webm"].contains(&source.as_str()) { source.as_str() } else { "mp4" }
    } else if ["mp3", "m4a", "wav", "flac", "aiff"].contains(&source.as_str()) {
        source.as_str()
    } else {
        "m4a"
    };
    let out = paths::beside(input, " trimmed", Some(out_ext));
    let audio_codec = audio_codec_args(out_ext, 192);

    if !remove {
        let mut a = args!["-ss", num(start), "-to", num(stop), "-i", p(input)];
        if fast {
            a.extend(args!["-c", "copy"]);
        } else if video {
            a.extend(X264_FAST.iter().map(|s| s.to_string()));
            a.extend(args!["-c:a", "aac", "-b:a", "192k"]);
        } else {
            a.extend(audio_codec);
        }
        a.push(p(&out));
        run(ctx, &a)?;
        return Ok(out);
    }

    // Remove [start, stop]: keep what's before and after, then join.
    let (s, e) = (num(start), num(stop));
    let graph;
    let mut maps: Vec<String>;
    if video {
        let has_audio = ffmpeg::has_audio(ctx, input);
        let mut g = format!("[0:v]trim=end={s},setpts=PTS-STARTPTS[v0];[0:v]trim=start={e},setpts=PTS-STARTPTS[v1];");
        if has_audio {
            g += &format!("[0:a]atrim=end={s},asetpts=PTS-STARTPTS[a0];[0:a]atrim=start={e},asetpts=PTS-STARTPTS[a1];");
            g += "[v0][a0][v1][a1]concat=n=2:v=1:a=1[v][a]";
            maps = args!["-map", "[v]", "-map", "[a]"];
            maps.extend(X264_FAST.iter().map(|s| s.to_string()));
            maps.extend(args!["-c:a", "aac"]);
        } else {
            g += "[v0][v1]concat=n=2:v=1:a=0[v]";
            maps = args!["-map", "[v]"];
            maps.extend(X264_FAST.iter().map(|s| s.to_string()));
        }
        graph = g;
    } else {
        graph = format!("[0:a]atrim=end={s},asetpts=PTS-STARTPTS[a0];[0:a]atrim=start={e},asetpts=PTS-STARTPTS[a1];[a0][a1]concat=n=2:v=0:a=1[a]");
        maps = args!["-map", "[a]"];
        maps.extend(audio_codec);
    }
    let mut a = args!["-i", p(input), "-filter_complex", graph];
    a.extend(maps);
    a.push(p(&out));
    run(ctx, &a)?;
    Ok(out)
}

// MARK: - Merge videos

pub fn merge_ui() -> Ui {
    FilesUi::new(ext::VIDEO, "Merge")
        .combine()
        .requires("ffmpeg")
        .note("Joins clips in the order shown. Clips from the same camera merge instantly; mixed sources get re-encoded to the first clip's size.")
        .ui()
}

pub fn merge(ctx: &Ctx, inputs: &[PathBuf], _opts: &Opts) -> Result<PathBuf> {
    need_ffmpeg()?;
    if inputs.len() < 2 {
        bail!("Add at least two videos.");
    }
    let folder = inputs[0].parent().map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from("."));
    let out = paths::named("Merged", &folder, "mp4");
    // Stream copy is only safe when every clip has the same codecs, size and frame rate;
    // otherwise FFmpeg can "succeed" and still write a broken file.
    if all_compatible(ctx, inputs) {
        ctx.check()?;
        let temp = TempDir::new()?;
        let list = temp.path().join("concat.txt");
        let lines: Vec<String> = inputs.iter().map(|u| format!("file '{}'", p(u).replace('\\', "/").replace('\'', "'\\''"))).collect();
        std::fs::write(&list, lines.join("\n"))?;
        match run(ctx, &args!["-f", "concat", "-safe", "0", "-i", p(&list), "-c", "copy", "-movflags", "+faststart", p(&out)]) {
            Ok(()) => return Ok(out),
            Err(e) if e.cancelled => return Err(e),
            Err(_) => {}
        }
    }
    ctx.check()?;
    reencode(ctx, inputs, &out)?;
    Ok(out)
}

/// Codec, size, frame rate and audio layout of each clip, compared across clips.
pub fn all_compatible(ctx: &Ctx, inputs: &[PathBuf]) -> bool {
    let Some(probe) = ffmpeg::probe_path() else { return false };
    let mut signatures = std::collections::HashSet::new();
    for input in inputs {
        let file = p(input);
        let video = shell::run_text(
            ctx,
            &probe,
            &["-v", "error", "-select_streams", "v:0", "-show_entries", "stream=codec_name,width,height,r_frame_rate,pix_fmt:stream_side_data=rotation", "-of", "csv=p=0", &file],
        )
        .unwrap_or_else(|_| "?".into());
        let audio = shell::run_text(
            ctx,
            &probe,
            &["-v", "error", "-select_streams", "a:0", "-show_entries", "stream=codec_name,sample_rate,channels", "-of", "csv=p=0", &file],
        )
        .unwrap_or_else(|_| "?".into());
        signatures.insert(format!("{}|{}", video.trim(), audio.trim()));
    }
    signatures.len() == 1
}

/// The size a clip plays at (FFmpeg turns sideways phone video upright), rounded down to even for H.264.
fn frame_size(ctx: &Ctx, input: &Path) -> Result<(u32, u32)> {
    let (w, h) = ffmpeg::video_size(ctx, input).ok_or_else(|| err!("Couldn't read the first clip's size."))?;
    Ok((w / 2 * 2, h / 2 * 2))
}

/// Scales every clip to the first clip's frame (letterboxing as needed) and concatenates.
pub fn reencode(ctx: &Ctx, inputs: &[PathBuf], out: &Path) -> Result<()> {
    if ffmpeg::probe_path().is_none() {
        bail!("ffprobe is missing: it comes with FFmpeg.");
    }
    let first = inputs.first().ok_or_else(|| err!("Add at least two videos."))?;
    let (w, h) = frame_size(ctx, first)?;
    let mut a: Vec<String> = Vec::new();
    let (mut graph, mut concat_inputs) = (String::new(), String::new());
    for (i, input) in inputs.iter().enumerate() {
        ctx.check()?;
        a.extend(args!["-i", p(input)]);
        graph += &format!("[{i}:v]scale={w}:{h}:force_original_aspect_ratio=decrease:force_divisible_by=2,pad={w}:{h}:(ow-iw)/2:(oh-ih)/2,setsar=1,fps=30[v{i}];");
        if ffmpeg::has_audio(ctx, input) {
            graph += &format!("[{i}:a]aresample=48000[a{i}];");
        } else {
            let seconds = ffmpeg::duration(ctx, input);
            graph += &format!("anullsrc=r=48000:cl=stereo,atrim=duration={}[a{i}];", num(seconds));
        }
        concat_inputs += &format!("[v{i}][a{i}]");
    }
    graph += &format!("{concat_inputs}concat=n={}:v=1:a=1[v][a]", inputs.len());
    // Windows caps a command line at 32,767 characters, which a few dozen clips can pass, so a long
    // graph is read from a file (`-/option`, FFmpeg 7 and later). The kit looks for "concat=n=" in
    // the arguments to add up the clips' lengths for the progress bar, hence the file's name.
    let scratch;
    let long = graph.len() + a.iter().map(|s| s.len() + 3).sum::<usize>() > LONG_COMMAND;
    if long {
        scratch = TempDir::new()?;
        let file = scratch.path().join("concat=n=graph.txt");
        std::fs::write(&file, &graph)?;
        a.extend(args!["-/filter_complex", p(&file)]);
    } else {
        a.extend(args!["-filter_complex", graph]);
    }
    a.extend(args!["-map", "[v]", "-map", "[a]"]);
    a.extend(x264("20"));
    a.extend(args!["-c:a", "aac", "-movflags", "+faststart", p(out)]);
    if a.iter().map(|s| s.len() + 3).sum::<usize>() > 32_000 {
        bail!("That's too many clips to join at once. Merge them in smaller groups, then merge the results.");
    }
    run(ctx, &a)
}

const LONG_COMMAND: usize = 24_000;

// MARK: - Replace audio

pub fn replace_audio_ui() -> Ui {
    let accepts = ext::join(&[ext::VIDEO, ext::AUDIO]);
    FilesUi::new(&accepts, "Add Audio")
        .combine()
        .requires("ffmpeg")
        .options(vec![
            Field::segmented("mode", "Sound", &[("replace", "Replace original sound"), ("mix", "Mix with original")], "replace"),
            Field::slider("original_volume", "Original volume", 0.0, 100.0, 1.0, 30.0, "%").when("mode", &["mix"]),
            Field::toggle("loop", "Loop the audio if it's shorter than the video", true),
        ])
        .note("Drop one video and one audio file.")
        .ui()
}

pub fn replace_audio(ctx: &Ctx, inputs: &[PathBuf], opts: &Opts) -> Result<PathBuf> {
    need_ffmpeg()?;
    let kinds: Vec<bool> = inputs.iter().map(|u| is_video(ctx, u)).collect();
    let video = inputs.iter().zip(&kinds).find(|(_, v)| **v).map(|(u, _)| u);
    let audio = inputs.iter().zip(&kinds).find(|(_, v)| !**v).map(|(u, _)| u);
    let (Some(video), Some(audio)) = (video, audio) else { bail!("Add one video and one audio file.") };
    let looped = opts.get("loop").is_none() || opt_bool(opts, "loop");
    let mix = opt_str(opts, "mode") == "mix";
    let volume = (opt_f64(opts, "original_volume", 30.0) / 100.0).clamp(0.0, 1.0);
    let out = paths::beside(video, " with audio", Some("mp4"));
    let mut a = args!["-i", p(video)];
    if looped {
        a.extend(args!["-stream_loop", "-1"]);
    }
    a.extend(args!["-i", p(audio)]);
    if mix && ffmpeg::has_audio(ctx, video) {
        a.extend(args![
            "-filter_complex",
            format!("[0:a]volume={}[a0];[1:a]volume=1.0[a1];[a0][a1]amix=inputs=2:duration=first:normalize=0[a]", num(volume)),
            "-map",
            "0:v",
            "-map",
            "[a]"
        ]);
    } else {
        // Stop at the video's end when looping; otherwise keep the whole video
        // (the new audio just ends early if it's shorter).
        a.extend(args!["-map", "0:v", "-map", "1:a"]);
        if looped {
            a.push("-shortest".into());
        }
    }
    a.extend(args!["-c:v", "copy", "-c:a", "aac", "-b:a", "192k", "-movflags", "+faststart", p(&out)]);
    run(ctx, &a)?;
    Ok(out)
}

// MARK: - Video to GIF

pub fn gif_ui() -> Ui {
    FilesUi::new(ext::VIDEO, "Make GIF")
        .requires("ffmpeg")
        .options(vec![
            Field::slider("width", "Width", 240.0, 1080.0, 20.0, 480.0, "px"),
            Field::slider("fps", "Frame rate", 5.0, 30.0, 1.0, 15.0, "fps"),
            Field::text("start", "Start", "", "Start (optional)"),
            Field::text("length", "Length", "", "Length in seconds (optional)"),
        ])
        .note("Tip: GIFs get big fast. Under 10 seconds at 480 px is a good size for chat.")
        .ui()
}

pub fn gif(ctx: &Ctx, input: &Path, opts: &Opts) -> Result<PathBuf> {
    need_ffmpeg()?;
    let fps = opt_i64(opts, "fps", 15).clamp(1, 60);
    let width = opt_i64(opts, "width", 480).clamp(16, 7680);
    let out = paths::beside(input, "", Some("gif"));
    let mut a: Vec<String> = Vec::new();
    if let Some(s) = timecode::parse(opt_str(opts, "start")) {
        a.extend(args!["-ss", num(s)]);
    }
    if let Some(l) = timecode::parse(opt_str(opts, "length")) {
        a.extend(args!["-t", num(l)]);
    }
    let filter = format!("fps={fps},scale={width}:-1:flags=lanczos,split[a][b];[a]palettegen=stats_mode=diff[p];[b][p]paletteuse=dither=bayer:bayer_scale=5");
    a.extend(args!["-i", p(input), "-filter_complex", filter, "-loop", "0", p(&out)]);
    run(ctx, &a)?;
    Ok(out)
}

// MARK: - Change speed

pub fn speed_ui() -> Ui {
    FilesUi::new(ext::VIDEO, "Change Speed")
        .requires("ffmpeg")
        .options(vec![
            Field::slider("speed", "Speed", 0.25, 8.0, 0.05, 2.0, "×").presets(&[
                ("0.25×", 0.25),
                ("0.5×", 0.5),
                ("0.75×", 0.75),
                ("1.25×", 1.25),
                ("1.5×", 1.5),
                ("2×", 2.0),
                ("4×", 4.0),
                ("8×", 8.0),
            ]),
            Field::toggle("drop_audio", "Remove audio (good for timelapses)", false),
        ])
        .ui()
}

pub fn change_speed(ctx: &Ctx, input: &Path, opts: &Opts) -> Result<PathBuf> {
    need_ffmpeg()?;
    let speed = opt_f64(opts, "speed", 2.0);
    if !speed.is_finite() || !(0.05..=100.0).contains(&speed) {
        bail!("Choose a speed between 0.25× and 8×.");
    }
    let out = paths::beside(input, &format!(" {}x", short_number(speed)), Some("mp4"));
    let mut a = args!["-i", p(input), "-filter:v", format!("setpts=PTS/{}", num(speed))];
    if opt_bool(opts, "drop_audio") || !ffmpeg::has_audio(ctx, input) {
        a.push("-an".into());
    } else {
        a.extend(args!["-filter:a", atempo(speed), "-c:a", "aac", "-b:a", "192k"]);
    }
    a.extend(x264("20"));
    a.extend(args!["-movflags", "+faststart", p(&out)]);
    run(ctx, &a)?;
    Ok(out)
}

/// "2", "1.5", "0.25": at most three decimals, as the Mac writes the speed in the file name.
fn short_number(v: f64) -> String {
    let s = format!("{v:.3}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// atempo only accepts 0.5–2.0 per stage, so chain stages for bigger changes.
pub fn atempo(speed: f64) -> String {
    let mut f = speed;
    let mut parts: Vec<String> = Vec::new();
    if !f.is_finite() || f <= 0.0 {
        return "atempo=1.0".into();
    }
    while f > 2.0 {
        parts.push("atempo=2.0".into());
        f /= 2.0;
    }
    while f < 0.5 {
        parts.push("atempo=0.5".into());
        f /= 0.5;
    }
    parts.push(format!("atempo={}", num(f)));
    parts.join(",")
}

// MARK: - Extract frames

pub fn frames_ui() -> Ui {
    FilesUi::new(ext::VIDEO, "Extract Frames")
        .requires("ffmpeg")
        .options(vec![
            Field::segmented("mode", "Frames", &[("interval", "Every few seconds"), ("count", "A set number"), ("single", "One frame")], "interval"),
            Field::number("seconds", "One frame every", 0.1, 600.0, 0.5, 1.0, "s").when("mode", &["interval"]),
            Field::number("count", "Frames, evenly spaced", 1.0, 1000.0, 1.0, 10.0, "").when("mode", &["count"]),
            Field::text("at", "Time", "0:00", "Time, e.g. 1:23").when("mode", &["single"]),
            Field::toggle("jpeg", "Save as JPEG instead of PNG", false),
        ])
        .ui()
}

pub fn extract_frames(ctx: &Ctx, input: &Path, opts: &Opts) -> Result<PathBuf> {
    need_ffmpeg()?;
    let jpeg = opt_bool(opts, "jpeg");
    let image_ext = if jpeg { "jpg" } else { "png" };
    let quality: &[&str] = if jpeg { &["-q:v", "2"] } else { &[] };
    let mode = opt_str(opts, "mode");
    if mode == "single" {
        let t = timecode::parse(opt_str(opts, "at")).unwrap_or(0.0);
        let out = paths::beside(input, &format!(" {}", timecode::format(t).replace(':', "-")), Some(image_ext));
        let mut a = args!["-ss", num(t), "-i", p(input), "-frames:v", "1"];
        a.extend(quality.iter().map(|s| s.to_string()));
        a.push(p(&out));
        run(ctx, &a)?;
        // Past the end FFmpeg writes nothing and still reports success.
        if !out.exists() {
            bail!("There's no frame at {}; the video is shorter than that.", timecode::format(t));
        }
        return Ok(out);
    }
    let rate = if mode == "count" {
        let count = opt_i64(opts, "count", 10);
        if !(1..=100_000).contains(&count) {
            bail!("Enter how many frames to save.");
        }
        let d = ffmpeg::duration(ctx, input);
        ctx.check()?;
        if !(d > 0.0) {
            bail!("Couldn't read the video's length.");
        }
        format!("fps={}", num(count as f64 / d))
    } else {
        let seconds = opt_f64(opts, "seconds", 1.0);
        if !seconds.is_finite() || seconds <= 0.0 {
            bail!("Enter how many seconds apart the frames should be.");
        }
        format!("fps=1/{}", num(seconds))
    };
    let folder = paths::folder_beside(input, " frames")?;
    match frames::extract(ctx, input, &folder, &rate, image_ext, quality) {
        Ok(()) => Ok(folder),
        Err(e) => {
            // The folder is this run's own, so nothing of the user's is in it.
            let _ = std::fs::remove_dir_all(&folder);
            Err(e)
        }
    }
}

// MARK: - Stabilize video

/// (smoothing for vid.stab, largest shift for deshake)
fn stabilize_strength(name: &str) -> (i64, i64) {
    match name {
        "gentle" => (10, 16),
        "strong" => (60, 64),
        _ => (30, 32),
    }
}

pub fn stabilize_ui() -> Ui {
    FilesUi::new(ext::VIDEO, "Stabilize")
        .requires("ffmpeg")
        .options(vec![Field::segmented("strength", "Strength", &[("gentle", "Gentle"), ("medium", "Medium"), ("strong", "Strong")], "medium")])
        .note("Zooms in slightly so the moving edges stay hidden. Stronger smoothing zooms more.")
        .ui()
}

pub fn stabilize_video(ctx: &Ctx, input: &Path, opts: &Opts) -> Result<PathBuf> {
    need_ffmpeg()?;
    let out = paths::beside(input, " stabilized", Some("mp4"));
    stabilize(ctx, input, &out, opt_str(opts, "strength"))?;
    Ok(out)
}

pub fn has_filter(ctx: &Ctx, name: &str) -> bool {
    let Some(ffmpeg) = ffmpeg::path() else { return false };
    shell::run_text(ctx, ffmpeg, &["-hide_banner", "-filters"]).map(|out| out.contains(&format!(" {name} "))).unwrap_or(false)
}

/// Uses vid.stab (two passes, in "full" builds of FFmpeg) when available, otherwise FFmpeg's built-in deshake.
pub fn stabilize(ctx: &Ctx, input: &Path, out: &Path, strength: &str) -> Result<()> {
    let (smoothing, shift) = stabilize_strength(strength);
    let mut encode = x264("18");
    encode.extend(args!["-c:a", "aac", "-b:a", "192k", "-movflags", "+faststart"]);
    if has_filter(ctx, "vidstabdetect") {
        ctx.check()?;
        // The motion file is named relative to this folder, so its path needs no escaping in the filter.
        let dir = TempDir::new()?;
        run_in(&ctx.slice(0.0, 0.5), &args!["-i", p(input), "-vf", "vidstabdetect=shakiness=6:accuracy=15:result=motion.trf", "-f", "null", "-"], dir.path())?;
        let mut a = args!["-i", p(input), "-vf", format!("vidstabtransform=input=motion.trf:smoothing={smoothing}:optzoom=1,unsharp=5:5:0.6:3:3:0.3")];
        a.extend(encode);
        a.push(p(out));
        run_in(&ctx.slice(0.5, 1.0), &a, dir.path())
    } else {
        ctx.check()?;
        let zoom = num(1.0 - shift as f64 / 640.0);
        let mut a = args![
            "-i",
            p(input),
            "-vf",
            format!("deshake=rx={shift}:ry={shift}:edge=mirror,crop=trunc(iw*{zoom}/2)*2:trunc(ih*{zoom}/2)*2,scale=trunc(iw/{zoom}/2)*2:trunc(ih/{zoom}/2)*2")
        ];
        a.extend(encode);
        a.push(p(out));
        run(ctx, &a)
    }
}

// MARK: - Reverse video

pub fn reverse_ui() -> Ui {
    FilesUi::new(ext::VIDEO, "Reverse")
        .requires("ffmpeg")
        .options(vec![
            Field::segmented("audio", "Sound", &[("reverse", "Play it backwards too"), ("remove", "Remove it")], "reverse").when_off("boomerang"),
            Field::toggle("boomerang", "Boomerang: play forward, then backward (silent)", false),
        ])
        .ui()
}

pub fn reverse_video(ctx: &Ctx, input: &Path, opts: &Opts) -> Result<PathBuf> {
    need_ffmpeg()?;
    let boomerang = opt_bool(opts, "boomerang");
    let keep_audio = opt_str(opts, "audio") != "remove" && !boomerang;
    let out = paths::beside(input, if boomerang { " boomerang" } else { " reversed" }, Some("mp4"));
    reverse(ctx, input, &out, keep_audio, boomerang, 10.0)?;
    Ok(out)
}

const EVEN_SIZE: &str = "crop=trunc(iw/2)*2:trunc(ih/2)*2";

/// Reverses in short pieces (FFmpeg's reverse filter holds a whole clip in memory), then joins them
/// back to front.
pub fn reverse(ctx: &Ctx, input: &Path, out: &Path, keep_audio: bool, boomerang: bool, chunk: f64) -> Result<()> {
    let duration = ffmpeg::duration(ctx, input);
    ctx.check()?;
    if !(duration > 0.0) || !(chunk > 0.0) {
        bail!("Couldn't read the video's length.");
    }
    let with_audio = keep_audio && ffmpeg::has_audio(ctx, input);
    let dir = TempDir::new()?;
    let pieces = (duration / chunk).ceil() as usize;
    let steps = (pieces + usize::from(boomerang)) as f64;
    let mut parts: Vec<String> = Vec::new();
    for i in 0..pieces {
        ctx.check()?;
        let part = format!("part{i}.mp4");
        let file = dir.path().join(&part);
        // H.264 needs even sizes.
        let mut a = args!["-ss", num(i as f64 * chunk), "-t", num(chunk), "-i", p(input), "-vf", format!("reverse,{EVEN_SIZE}")];
        if with_audio {
            a.extend(args!["-af", "areverse", "-c:a", "aac", "-b:a", "192k"]);
        } else {
            a.push("-an".into());
        }
        a.extend(X264_FAST.iter().map(|s| s.to_string()));
        a.push(p(&file));
        run(&ctx.slice(i as f64 / steps, (i + 1) as f64 / steps), &a)?;
        // Sound can run a moment past the picture, leaving a last piece with no video. Joined first, it
        // would make the result sound only.
        if file.exists() && ffmpeg::has_video(ctx, &file) {
            parts.push(part);
        }
    }
    ctx.check()?;
    let list = dir.path().join("list.txt");
    let lines: Vec<String> = parts.iter().rev().map(|part| format!("file '{part}'")).collect();
    std::fs::write(&list, lines.join("\n"))?;
    let reversed = if boomerang { dir.path().join("reversed.mp4") } else { out.to_path_buf() };
    run_in(ctx, &args!["-f", "concat", "-safe", "0", "-i", p(&list), "-c", "copy", "-movflags", "+faststart", p(&reversed)], dir.path())?;
    if boomerang {
        let a = args![
            "-i",
            p(input),
            "-i",
            p(&reversed),
            "-filter_complex",
            format!("[0:v]{EVEN_SIZE},format=yuv420p,setsar=1[a];[1:v]format=yuv420p,setsar=1[b];[a][b]concat=n=2:v=1:a=0[v]"),
            "-map",
            "[v]",
            "-c:v",
            "libx264",
            "-preset",
            "veryfast",
            "-crf",
            "18",
            "-movflags",
            "+faststart",
            p(out)
        ];
        run(&ctx.slice(pieces as f64 / steps, 1.0), &a)?;
    }
    Ok(())
}

// MARK: - Mute video

pub fn mute_ui() -> Ui {
    FilesUi::new(ext::VIDEO, "Remove Audio").requires("ffmpeg").ui()
}

/// Copies the picture into a new file without the sound. Nothing is re-encoded.
pub fn mute(ctx: &Ctx, input: &Path, _opts: &Opts) -> Result<PathBuf> {
    need_ffmpeg()?;
    if !has_picture(ctx, input) {
        bail!("No video track found.");
    }
    ctx.check()?;
    // The Mac writes .mp4 for .mp4 and .mov for the rest. Matroska and WebM keep their own container
    // here, because their codecs don't all fit in a .mov.
    let source = paths::extension(input);
    let out_ext = match source.as_str() {
        "mp4" | "mkv" | "webm" => source.as_str(),
        _ => "mov",
    };
    match mute_into(ctx, input, out_ext) {
        // An .avi or .wmv can hold video a .mov can't; Matroska takes anything.
        Err(e) if !e.cancelled && out_ext == "mov" => mute_into(ctx, input, "mkv"),
        other => other,
    }
}

fn mute_into(ctx: &Ctx, input: &Path, out_ext: &str) -> Result<PathBuf> {
    let out = paths::beside(input, " muted", Some(out_ext));
    let mut a = args!["-i", p(input), "-map", "0:V", "-c", "copy"];
    if out_ext == "mp4" || out_ext == "mov" {
        a.extend(args!["-movflags", "+faststart"]);
    }
    a.push(p(&out));
    run(ctx, &a)?;
    Ok(out)
}

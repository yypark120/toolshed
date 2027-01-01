//! BPM Finder, Track Quality Check, Tag Editor, Tempo and Pitch and Loop Chopper, ported from
//! `DJTools.swift` and the parts of `AudioAnalysis.swift` that write files.

use crate::analysis::{self, tempo_text, Track};
use crate::player;
use crate::util::{args, file_len, need_ffmpeg, p, run, TempDir};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use toolshed_kit::{bail, ext, ffmpeg, json, opt_f64, opt_path, opt_str, paths, Ctx, Field, FilesUi, Opts, Preview, Report, Result, Ui, Value};

fn arg_path(args: &Value) -> Result<PathBuf> {
    let path = PathBuf::from(args["path"].as_str().unwrap_or(""));
    if !path.is_file() {
        bail!("That file isn't there any more.");
    }
    Ok(path)
}

fn sounds_and_videos() -> Vec<&'static str> {
    ext::join(&[ext::AUDIO, ext::VIDEO])
}

// MARK: - BPM Finder

pub fn bpm_ui() -> Ui {
    let mut ui = FilesUi::new(&sounds_and_videos(), "Find BPM and Key").inspect().requires("ffmpeg").own_view();
    ui.note = "Estimates from the audio. Half or double tempo is the usual miss, and keys are less certain than tempo.".into();
    ui.ui()
}

fn clock(seconds: f64) -> String {
    toolshed_kit::timecode::format(seconds.round())
}

pub fn bpm_inspect(ctx: &Ctx, file: &Path, _opts: &Opts) -> Result<Report> {
    need_ffmpeg()?;
    let track = analysis::track(ctx, file)?;
    Ok(Report::rows(vec![("BPM", tempo_text(track.bpm)), ("Key", track.key), ("Camelot", track.camelot), ("Length", clock(track.duration))]))
}

/// A tagged copy carrying the tempo and key, which is also what a recipe's "Tag BPM and Key" does.
pub fn bpm_tag(ctx: &Ctx, file: &Path, _opts: &Opts) -> Result<PathBuf> {
    need_ffmpeg()?;
    if !keeps_bpm_and_key(&paths::extension(file)) {
        bail!("This format can't hold BPM and key.");
    }
    let track = analysis::track(ctx, file)?;
    let tags = Tags { bpm: tempo_text(track.bpm), key: track.camelot, ..Default::default() };
    write_tags(ctx, &tags, None, file)
}

pub fn bpm_call(ctx: &Ctx, action: &str, args: &Value) -> Result<Value> {
    need_ffmpeg()?;
    let file = arg_path(args)?;
    match action {
        "analyze" => Ok(serde_json::to_value(analysis::track(ctx, &file)?)?),
        // The values already on screen are written, not measured again.
        "tag" => {
            if !keeps_bpm_and_key(&paths::extension(&file)) {
                return Ok(json!({ "path": null }));
            }
            let text = |k: &str| args[k].as_str().unwrap_or("").to_string();
            let tags = Tags { bpm: text("bpm"), key: text("camelot"), ..Default::default() };
            Ok(json!({ "path": p(&write_tags(ctx, &tags, None, &file)?) }))
        }
        _ => bail!("Unknown action."),
    }
}

// MARK: - Track Quality Check

pub fn quality_ui() -> Ui {
    let mut ui = FilesUi::new(&sounds_and_videos(), "Check Quality").inspect().requires("ffmpeg").own_view();
    ui.note = "Measures loudness, clipping and how high the sound really goes. It can't tell how good a mix is.".into();
    ui.ui()
}

const TITLES: [&str; 3] = ["Ready to play", "Worth a listen", "Find a better copy"];

pub fn quality_inspect(ctx: &Ctx, file: &Path, _opts: &Opts) -> Result<Report> {
    need_ffmpeg()?;
    let q = analysis::quality(ctx, file)?;
    Ok(Report::rows(vec![
        ("Verdict", TITLES[q.overall() as usize].to_string()),
        ("Range", q.bandwidth().text),
        ("Clipping", q.clipping().text),
        ("Loudness", q.level().text),
        ("Bit rate", format!("{} kbps", q.kilobits)),
    ]))
}

pub fn quality_call(ctx: &Ctx, action: &str, args: &Value) -> Result<Value> {
    need_ffmpeg()?;
    let file = arg_path(args)?;
    if action != "check" {
        bail!("Unknown action.");
    }
    let q = analysis::quality(ctx, &file)?;
    let spectrum: Vec<f64> = q.spectrum.iter().map(|v| (*v as f64 * 10.0).round() / 10.0).collect();
    Ok(json!({
        "overall": q.overall(), "title": TITLES[q.overall() as usize], "kilobits": q.kilobits, "cutoff": q.cutoff, "spectrum": spectrum,
        "rows": [
            { "label": "Range", "check": q.bandwidth() },
            { "label": "Clipping", "check": q.clipping() },
            { "label": "Loudness", "check": q.level() },
        ],
    }))
}

// MARK: - Tags

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Tags {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub genre: String,
    pub year: String,
    pub bpm: String,
    pub key: String,
    pub comment: String,
}

const FIELDS: [(&str, &str); 8] = [("title", "Title"), ("artist", "Artist"), ("album", "Album"), ("genre", "Genre"),
    ("year", "Year"), ("bpm", "BPM"), ("key", "Key"), ("comment", "Comment")];

impl Tags {
    pub fn get(&self, id: &str) -> &str {
        match id {
            "title" => &self.title,
            "artist" => &self.artist,
            "album" => &self.album,
            "genre" => &self.genre,
            "year" => &self.year,
            "bpm" => &self.bpm,
            "key" => &self.key,
            _ => &self.comment,
        }
    }
    pub fn set(&mut self, id: &str, value: String) {
        match id {
            "title" => self.title = value,
            "artist" => self.artist = value,
            "album" => self.album = value,
            "genre" => self.genre = value,
            "year" => self.year = value,
            "bpm" => self.bpm = value,
            "key" => self.key = value,
            _ => self.comment = value,
        }
    }
}

/// Each tag's names when reading, and what FFmpeg calls it when writing to this kind of file.
fn tag_names(ext: &str, id: &str) -> (&'static [&'static str], &'static str) {
    let id3 = ["mp3", "aif", "aiff"].contains(&ext);
    match id {
        "title" => (&["title"], "title"),
        "artist" => (&["artist"], "artist"),
        "album" => (&["album"], "album"),
        "genre" => (&["genre"], "genre"),
        "year" => (&["date", "year", "TYER"], "date"),
        "bpm" => (&["TBPM", "bpm", "tmpo"], if id3 { "TBPM" } else { "BPM" }),
        "key" => (&["TKEY", "initialkey", "key"], if id3 { "TKEY" } else { "INITIALKEY" }),
        _ => (&["comment"], "comment"),
    }
}

/// MP4 audio keeps only the standard tags, so BPM and key can't be written there.
pub fn keeps_bpm_and_key(ext: &str) -> bool {
    ["mp3", "flac", "aif", "aiff", "ogg", "opus"].contains(&ext.to_ascii_lowercase().as_str())
}

pub fn keeps_artwork(ext: &str) -> bool {
    ["mp3", "flac", "m4a"].contains(&ext.to_ascii_lowercase().as_str())
}

pub fn read_tags(ctx: &Ctx, file: &Path) -> Tags {
    let mut found = std::collections::HashMap::new();
    if let Ok(json) = ffmpeg::probe_json(ctx, file, &["-show_entries", "format_tags:stream=codec_type:stream_tags"]) {
        // Ogg keeps its tags on the stream; everything else on the file, which wins.
        // Cover art is a stream too, and its "Cover (front)" note isn't the song's comment.
        let streams: Vec<Value> = json["streams"].as_array().cloned().unwrap_or_default().into_iter().filter(|s| s["codec_type"] != "video").collect();
        for tags in streams.iter().map(|s| &s["tags"]).chain([&json["format"]["tags"]]) {
            for (k, v) in tags.as_object().into_iter().flatten() {
                if let Some(v) = v.as_str() {
                    found.insert(k.to_lowercase(), v.to_string());
                }
            }
        }
    }
    let ext = paths::extension(file);
    let mut tags = Tags::default();
    for (id, _) in FIELDS {
        let (read, _) = tag_names(&ext, id);
        tags.set(id, read.iter().find_map(|n| found.get(&n.to_lowercase()).cloned()).unwrap_or_default());
    }
    tags
}

/// A tagged copy beside the original. Empty fields keep what the file already has.
pub fn write_tags(ctx: &Ctx, tags: &Tags, artwork: Option<&Path>, file: &Path) -> Result<PathBuf> {
    let ext = paths::extension(file);
    let out = paths::beside(file, " tagged", None);
    let mut a = args!["-i", p(file)];
    match artwork.filter(|_| keeps_artwork(&ext)) {
        Some(art) => a.extend(args!["-i", p(art), "-map", "0:a", "-map", "1:v", "-disposition:v", "attached_pic", "-metadata:s:v", "comment=Cover (front)"]),
        None => a.extend(args!["-map", "0"]),
    }
    a.extend(args!["-c", "copy", "-map_metadata", "0"]);
    // Ogg and Opus keep their tags on the audio stream, where a file-wide tag never lands.
    let on_stream = ["ogg", "oga", "opus"].contains(&ext.as_str());
    for (id, _) in FIELDS {
        let value = tags.get(id).trim();
        if value.is_empty() {
            continue;
        }
        let (_, write) = tag_names(&ext, id);
        a.extend(args![if on_stream { "-metadata:s:a:0" } else { "-metadata" }, format!("{write}={value}")]);
    }
    if ext == "mp3" {
        a.extend(args!["-id3v2_version", "3"]);
    }
    if ["aif", "aiff"].contains(&ext.as_str()) {
        a.extend(args!["-write_id3v2", "1"]);
    }
    a.push(p(&out));
    run(ctx, &a)?;
    Ok(out)
}

pub fn tags_ui() -> Ui {
    let mut fields: Vec<Field> = FIELDS.iter().map(|(id, label)| Field::text(id, label, "", "")).collect();
    fields.push(Field::file("artwork", "Cover art", &["jpg", "jpeg", "png"]));
    FilesUi::new(ext::AUDIO, "Save Tagged Copies")
        .requires("ffmpeg")
        .options(fields)
        .preview(Preview::ResultOnly)
        .own_view()
        .ui()
}

pub fn tags_each(ctx: &Ctx, file: &Path, opts: &Opts) -> Result<PathBuf> {
    need_ffmpeg()?;
    let mut tags = Tags::default();
    for (id, _) in FIELDS {
        tags.set(id, opt_str(opts, id).to_string());
    }
    // One title can't belong to several tracks.
    if ctx.batch.len() > 1 {
        tags.title.clear();
    }
    write_tags(ctx, &tags, opt_path(opts, "artwork").as_deref(), file)
}

pub fn tags_call(ctx: &Ctx, action: &str, args: &Value) -> Result<Value> {
    need_ffmpeg()?;
    let file = arg_path(args)?;
    if action != "read" {
        bail!("Unknown action.");
    }
    let tags = read_tags(ctx, &file);
    let mut out = serde_json::Map::new();
    for (id, _) in FIELDS {
        out.insert(id.into(), json!(tags.get(id)));
    }
    Ok(Value::Object(out))
}

// MARK: - Tempo and Pitch

pub fn tempo_ui() -> Ui {
    FilesUi::new(ext::AUDIO, "Save")
        .requires("ffmpeg")
        .options(vec![
            Field::number("percent", "Tempo", 50.0, 150.0, 0.5, 100.0, "%"),
            Field::number("semitones", "Pitch", -12.0, 12.0, 1.0, 0.0, "st"),
            Field::segmented("format", "Save as", &[("wav", "WAV"), ("m4a", "M4A")], "wav"),
        ])
        .preview(Preview::ResultOnly)
        .own_view()
        .ui()
}

/// Up to two decimals, as Swift's `formatted()` writes the values these controls produce.
fn plain(v: f64) -> String {
    let text = format!("{v:.2}");
    text.trim_end_matches('0').trim_end_matches('.').to_string()
}

pub fn tempo_suffix(percent: f64, semitones: f64) -> String {
    let mut parts = String::new();
    if percent != 100.0 {
        parts += &format!(" {}pct", plain(percent));
    }
    if semitones != 0.0 {
        parts += &format!(" {}{}st", if semitones > 0.0 { "+" } else { "" }, plain(semitones));
    }
    parts
}

fn tempo_values(percent: f64, semitones: f64) -> (f64, f64) {
    (percent.clamp(50.0, 150.0), semitones.clamp(-12.0, 12.0))
}

/// Rubber Band does the stretching (the Mac uses Apple's time-pitch unit).
fn stretch_filter(percent: f64, semitones: f64) -> String {
    format!("rubberband=tempo={}:pitch={}:pitchq=quality", percent / 100.0, 2f64.powf(semitones / 12.0))
}

pub fn tempo_each(ctx: &Ctx, file: &Path, opts: &Opts) -> Result<PathBuf> {
    need_ffmpeg()?;
    let (percent, semitones) = tempo_values(opt_f64(opts, "percent", 100.0), opt_f64(opts, "semitones", 0.0));
    if percent == 100.0 && semitones == 0.0 {
        bail!("Change the tempo or the pitch first.");
    }
    let m4a = opt_str(opts, "format") == "m4a";
    let seconds = ffmpeg::duration(ctx, file);
    let out = paths::beside(file, &tempo_suffix(percent, semitones), Some(if m4a { "m4a" } else { "wav" }));
    let mut filter = stretch_filter(percent, semitones);
    let mut a = args!["-i", p(file), "-vn", "-map", "0:a:0"];
    if seconds > 0.0 {
        // Exactly the original's length at the new tempo.
        filter.push_str(",apad");
    }
    a.extend(args!["-af", filter]);
    if seconds > 0.0 {
        a.extend(args!["-t", format!("{:.6}", seconds / (percent / 100.0))]);
    }
    a.extend(if m4a { args!["-c:a", "aac", "-b:a", "256k"] } else { args!["-c:a", "pcm_s24le"] });
    a.push(p(&out));
    run(ctx, &a)?;
    Ok(out)
}

pub fn tempo_call(ctx: &Ctx, action: &str, args: &Value) -> Result<Value> {
    need_ffmpeg()?;
    let file = arg_path(args)?;
    match action {
        "analyze" => Ok(serde_json::to_value(analysis::track(ctx, &file)?)?),
        // A stretch of the track, as it would be saved, starting `from` seconds into the original.
        "preview" => {
            let (percent, semitones) = tempo_values(args["percent"].as_f64().unwrap_or(100.0), args["semitones"].as_f64().unwrap_or(0.0));
            let from = args["from"].as_f64().unwrap_or(0.0).max(0.0);
            let length = args["length"].as_f64().unwrap_or(20.0).clamp(1.0, 60.0);
            let total = ffmpeg::duration(ctx, &file);
            static TURN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let turn = TURN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let out = player::preview_dir()?.join(format!("tempo-{}-{turn}.wav", std::process::id()));
            run(ctx, &args!["-ss", from, "-t", length * percent / 100.0, "-i", p(&file), "-vn", "-map", "0:a:0", "-ac", "2",
                "-af", stretch_filter(percent, semitones), "-c:a", "pcm_s16le", p(&out)])?;
            let next = from + length * percent / 100.0;
            Ok(json!({ "path": p(&out), "next": if total > 0.0 && next >= total - 0.05 { Value::Null } else { json!(next) } }))
        }
        _ => bail!("Unknown action."),
    }
}

// MARK: - Loop Chopper

/// Where each loop starts, in seconds: whole loops only, four beats to a bar.
pub fn loop_starts(bpm: f64, bars: u32, first_beat: f64, duration: f64) -> Vec<f64> {
    let length = (bars * 4) as f64 * 60.0 / bpm;
    if !(bpm > 0.0 && length > 0.0 && length.is_finite() && duration > 0.0) {
        return Vec::new();
    }
    (0..500).map(|i| first_beat + length * i as f64).take_while(|t| *t < duration - length + 0.05).collect()
}

const BARS: [u32; 5] = [1, 2, 4, 8, 16];

pub fn loop_ui() -> Ui {
    FilesUi::new(ext::AUDIO, "Export Loops")
        .single()
        .requires("ffmpeg")
        .options(vec![
            Field::segmented("bars", "Bars per loop", &[("1", "1"), ("2", "2"), ("4", "4"), ("8", "8"), ("16", "16")], "4"),
            Field::number("bpm", "BPM (0 finds it)", 0.0, 1000.0, 0.01, 0.0, ""),
            Field::number("first_beat", "First beat (−1 finds it)", -1.0, 100_000.0, 0.01, -1.0, "s"),
        ])
        .preview(Preview::None)
        .own_view()
        .ui()
}

/// A WAV header for 24-bit PCM.
fn wav_header(rate: u32, channels: u16, data: u32) -> [u8; 44] {
    let mut h = [0u8; 44];
    let align = channels * 3;
    h[0..4].copy_from_slice(b"RIFF");
    h[4..8].copy_from_slice(&(36 + data).to_le_bytes());
    h[8..16].copy_from_slice(b"WAVEfmt ");
    h[16..20].copy_from_slice(&16u32.to_le_bytes());
    h[20..22].copy_from_slice(&1u16.to_le_bytes());
    h[22..24].copy_from_slice(&channels.to_le_bytes());
    h[24..28].copy_from_slice(&rate.to_le_bytes());
    h[28..32].copy_from_slice(&(rate * align as u32).to_le_bytes());
    h[32..34].copy_from_slice(&align.to_le_bytes());
    h[34..36].copy_from_slice(&24u16.to_le_bytes());
    h[36..40].copy_from_slice(b"data");
    h[40..44].copy_from_slice(&data.to_le_bytes());
    h
}

/// Cuts the track at whole bars into `<name> loops`, to the sample.
pub fn export_loops(ctx: &Ctx, file: &Path, bpm: f64, bars: u32, first_beat: f64) -> Result<PathBuf> {
    need_ffmpeg()?;
    let stream = ffmpeg::probe_json(ctx, file, &["-select_streams", "a:0", "-show_entries", "stream=sample_rate,channels"])?;
    let stream = &stream["streams"][0];
    let rate: u32 = stream["sample_rate"].as_str().and_then(|s| s.parse().ok()).unwrap_or(0);
    let channels = stream["channels"].as_u64().unwrap_or(0) as u16;
    if rate == 0 || channels == 0 {
        bail!("There is no audio in this file.");
    }
    // Decoded once to a scratch file, so every cut lands on an exact sample.
    let temp = TempDir::new()?;
    let raw = temp.path().join("track.f32");
    run(&ctx.slice(0.0, 0.6), &args!["-i", p(file), "-vn", "-map", "0:a:0", "-c:a", "pcm_f32le", "-f", "f32le", p(&raw)])?;
    let frame = 4 * channels as u64;
    let total = file_len(&raw) / frame;
    let starts = loop_starts(bpm, bars, first_beat, total as f64 / rate as f64);
    if starts.is_empty() {
        bail!("The track is shorter than one loop. Choose fewer bars.");
    }
    let frames = ((bars * 4) as f64 * 60.0 / bpm * rate as f64).round() as u64;
    if frames * channels as u64 * 3 > 0xFFFF_0000 {
        bail!("One loop would be too large for a WAV file. Choose fewer bars.");
    }
    let name = file.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let folder = paths::folder_beside(file, " loops")?;
    let write = || -> Result<()> {
        let mut input = std::fs::File::open(&raw)?;
        for (i, start) in starts.iter().enumerate() {
            ctx.check()?;
            let first = ((start * rate as f64).round() as u64).min(total);
            let count = frames.min(total - first);
            input.seek(SeekFrom::Start(first * frame))?;
            let mut bytes = vec![0u8; (count * frame) as usize];
            input.read_exact(&mut bytes)?;
            let mut pcm = Vec::with_capacity(bytes.len() / 4 * 3);
            for c in bytes.chunks_exact(4) {
                let v = (f32::from_le_bytes([c[0], c[1], c[2], c[3]]) as f64 * 8_388_608.0).round().clamp(-8_388_608.0, 8_388_607.0) as i32;
                pcm.extend_from_slice(&v.to_le_bytes()[..3]);
            }
            let out = folder.join(format!("{name} {}bpm {bars}bar {:02}.wav", tempo_text(bpm), i + 1));
            let mut output = std::io::BufWriter::new(std::fs::File::create(out)?);
            output.write_all(&wav_header(rate, channels, pcm.len() as u32))?;
            output.write_all(&pcm)?;
            // A chunk of odd length is followed by a pad byte.
            if pcm.len() % 2 == 1 {
                output.write_all(&[0])?;
            }
            output.flush()?;
            ctx.progress(0.6 + 0.4 * (i + 1) as f64 / starts.len() as f64);
        }
        Ok(())
    };
    if let Err(e) = write() {
        let _ = std::fs::remove_dir_all(&folder); // ours, made above
        return Err(e);
    }
    Ok(folder)
}

fn bars_of(value: Option<u64>) -> u32 {
    value.map(|v| v as u32).filter(|v| BARS.contains(v)).unwrap_or(4)
}

/// The command line's way in: the tempo and first beat are measured unless given.
pub fn loop_each(ctx: &Ctx, file: &Path, opts: &Opts) -> Result<PathBuf> {
    need_ffmpeg()?;
    let bars = bars_of(opt_str(opts, "bars").parse().ok());
    let (mut bpm, mut first) = (opt_f64(opts, "bpm", 0.0), opt_f64(opts, "first_beat", -1.0));
    if bpm <= 0.0 || first < 0.0 {
        match analysis::track(ctx, file) {
            Ok(Track { bpm: found, first_beat, .. }) => {
                if bpm <= 0.0 {
                    bpm = found;
                }
                if first < 0.0 {
                    first = (first_beat * 100.0).round() / 100.0;
                }
            }
            Err(e) if bpm <= 0.0 || e.cancelled => return Err(e),
            Err(_) => first = 0.0,
        }
    }
    export_loops(ctx, file, bpm, bars, first)
}

pub fn loop_call(ctx: &Ctx, action: &str, args: &Value) -> Result<Value> {
    need_ffmpeg()?;
    let file = arg_path(args)?;
    match action {
        "analyze" => Ok(serde_json::to_value(analysis::track(ctx, &file)?)?),
        "duration" => Ok(json!(ffmpeg::duration(ctx, &file))),
        "export" => {
            let bpm = args["bpm"].as_f64().unwrap_or(0.0);
            let first = args["firstBeat"].as_f64().unwrap_or(0.0).max(0.0);
            Ok(json!({ "path": p(&export_loops(ctx, &file, bpm, bars_of(args["bars"].as_u64()), first)?) }))
        }
        _ => bail!("Unknown action."),
    }
}

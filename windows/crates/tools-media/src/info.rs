//! Media Info. The Mac reads the file with AVFoundation; this asks ffprobe, which also reads
//! containers AVFoundation can't (Matroska, WebM, AVI, WMV…).

use crate::util::{file_len, need_ffmpeg};
use std::path::Path;
use toolshed_kit::{bail, ext, ffmpeg, format_bytes, paths, timecode, Ctx, FilesUi, Opts, Report, Result, Row, Ui, Value};

pub fn ui() -> Ui {
    let accepts = ext::join(&[ext::VIDEO, ext::AUDIO]);
    FilesUi::new(&accepts, "Show Info").inspect().single().requires("ffmpeg").own_view().ui()
}

/// The sections the Mac page shows: "General", then one per track.
pub fn sections(ctx: &Ctx, file: &Path) -> Result<Vec<(String, Vec<(String, String)>)>> {
    need_ffmpeg()?;
    let probed = match ffmpeg::probe_json(ctx, file, &["-show_format", "-show_streams"]) {
        Ok(v) => v,
        Err(e) if e.cancelled => return Err(e),
        Err(_) => bail!("{} isn't a video or audio file that can be read.", paths::name(file)),
    };
    let format = probed.get("format").cloned().unwrap_or(Value::Null);
    let streams = probed.get("streams").and_then(Value::as_array).cloned().unwrap_or_default();
    if streams.is_empty() {
        bail!("{} isn't a video or audio file that can be read.", paths::name(file));
    }
    let duration = number(format.get("duration")).unwrap_or(f64::NAN);
    let bytes = file_len(file);

    let mut general: Vec<(String, String)> = vec![
        ("File".into(), paths::name(file)),
        ("Size".into(), format_bytes(bytes)),
        ("Duration".into(), if duration.is_finite() { timecode::format(duration.round()) } else { "–".into() }),
        ("Container".into(), container(file, &format)),
    ];
    if duration > 0.0 {
        general.push(("Overall bitrate".into(), rate(bytes as f64 * 8.0 / duration)));
    }
    let mut out = vec![("General".to_string(), general)];

    for (n, stream) in streams.iter().enumerate() {
        let kind = text(stream, "codec_type");
        let mut rows: Vec<(String, String)> = vec![("Codec".into(), codec(stream))];
        let bitrate = number(stream.get("bit_rate")).or_else(|| {
            // Matroska keeps it in the track's statistics tags.
            let tags = stream.get("tags")?.as_object()?;
            tags.iter().find(|(k, _)| k.eq_ignore_ascii_case("BPS") || k.to_ascii_uppercase().starts_with("BPS-")).and_then(|(_, v)| number(Some(v)))
        });
        if let Some(bps) = bitrate.filter(|b| *b > 0.0) {
            rows.push(("Bitrate".into(), rate(bps)));
        }
        match kind.as_str() {
            "video" => {
                let (w, h) = (integer(stream, "width"), integer(stream, "height"));
                let turn = rotation(stream);
                let (w, h) = if turn.abs() % 180 == 90 { (h, w) } else { (w, h) };
                rows.push(("Resolution".into(), format!("{w} × {h}")));
                let cover = stream.get("disposition").and_then(|d| d.get("attached_pic")).and_then(Value::as_i64) == Some(1);
                if !cover {
                    if let Some(fps) = fraction(&text(stream, "avg_frame_rate")).or_else(|| fraction(&text(stream, "r_frame_rate"))) {
                        rows.push(("Frame rate".into(), format!("{} fps", three_digits(fps))));
                    }
                }
                if turn != 0 {
                    rows.push(("Rotation".into(), format!("{turn}°")));
                }
                out.push((format!("{} track {}", if cover { "Cover art" } else { "Video" }, n + 1), rows));
            }
            "audio" => {
                let sample_rate = number(stream.get("sample_rate")).unwrap_or(0.0);
                if sample_rate > 0.0 {
                    rows.push(("Sample rate".into(), format!("{} Hz", sample_rate as i64)));
                }
                match integer(stream, "channels") {
                    0 => {}
                    1 => rows.push(("Channels".into(), "Mono".into())),
                    2 => rows.push(("Channels".into(), "Stereo".into())),
                    c => rows.push(("Channels".into(), c.to_string())),
                }
                out.push((format!("Audio track {}", n + 1), rows));
            }
            other => {
                let mut name: String = other.to_string();
                if let Some(first) = name.get(..1) {
                    name = first.to_ascii_uppercase() + &name[1..];
                }
                if name.is_empty() {
                    name = "Other".into();
                }
                out.push((format!("{name} track {}", n + 1), rows));
            }
        }
    }
    Ok(out)
}

/// The report for the tool page. A row with no value is a heading over the rows after it.
pub fn inspect(ctx: &Ctx, file: &Path, _opts: &Opts) -> Result<Report> {
    let mut rows = Vec::new();
    for (section, values) in sections(ctx, file)? {
        rows.push(Row { label: section, value: String::new(), secret: false });
        rows.extend(values.into_iter().map(|(label, value)| Row { label, value, secret: false }));
    }
    Ok(Report { text: String::new(), rows })
}

fn text(v: &Value, key: &str) -> String {
    v.get(key).and_then(Value::as_str).unwrap_or("").to_string()
}

fn integer(v: &Value, key: &str) -> i64 {
    number(v.get(key)).map(|n| n as i64).unwrap_or(0)
}

/// ffprobe writes most numbers as text.
fn number(v: Option<&Value>) -> Option<f64> {
    match v? {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse::<f64>().ok().filter(|n| n.is_finite()),
        _ => None,
    }
}

/// "30000/1001" → 29.97. `None` for "0/0".
fn fraction(s: &str) -> Option<f64> {
    let (n, d) = s.split_once('/')?;
    let (n, d): (f64, f64) = (n.parse().ok()?, d.parse().ok()?);
    (n > 0.0 && d > 0.0).then(|| n / d)
}

/// How far the picture is turned for display, the way the Mac reports it (clockwise).
fn rotation(stream: &Value) -> i64 {
    let mut turn = stream.get("tags").and_then(|t| t.get("rotate")).and_then(Value::as_str).and_then(|r| r.parse::<f64>().ok()).unwrap_or(0.0);
    if let Some(list) = stream.get("side_data_list").and_then(Value::as_array) {
        for data in list {
            // The display matrix counts anticlockwise.
            if let Some(r) = data.get("rotation").and_then(Value::as_f64) {
                turn = -r;
            }
        }
    }
    let mut turn = (turn as i64) % 360;
    if turn > 180 {
        turn -= 360;
    } else if turn <= -180 {
        turn += 360;
    }
    turn
}

fn codec(stream: &Value) -> String {
    let name = text(stream, "codec_name");
    let tag = text(stream, "codec_tag_string");
    let known = match tag.as_str() {
        "apch" => "ProRes 422 HQ",
        "apcn" => "ProRes 422",
        "apcs" => "ProRes 422 LT",
        "apco" => "ProRes 422 Proxy",
        "ap4h" => "ProRes 4444",
        "ap4x" => "ProRes 4444 XQ",
        _ => match name.as_str() {
            "h264" => "H.264",
            "hevc" => "HEVC (H.265)",
            "vvc" => "VVC (H.266)",
            "av1" => "AV1",
            "vp9" => "VP9",
            "vp8" => "VP8",
            "prores" => "ProRes",
            "mpeg4" => "MPEG-4",
            "mpeg2video" => "MPEG-2",
            "mpeg1video" => "MPEG-1",
            "mjpeg" => "Motion JPEG",
            "theora" => "Theora",
            "wmv1" | "wmv2" | "wmv3" | "vc1" => "Windows Media Video",
            "dnxhd" => "DNxHD",
            "png" => "PNG",
            "gif" => "GIF",
            "aac" => "AAC",
            "mp3" => "MP3",
            "mp2" => "MP2",
            "alac" => "Apple Lossless",
            "flac" => "FLAC",
            "opus" => "Opus",
            "vorbis" => "Vorbis",
            "ac3" => "Dolby Digital (AC-3)",
            "eac3" => "Dolby Digital Plus (E-AC-3)",
            "dts" => "DTS",
            "wmav1" | "wmav2" | "wmapro" | "wmalossless" => "Windows Media Audio",
            "subrip" => "SubRip",
            "ass" => "ASS",
            "webvtt" => "WebVTT",
            "mov_text" => "Timed text",
            n if n.starts_with("pcm_") => "PCM",
            _ => "",
        },
    };
    // The four-character code, when the container has one ("avc1", "mp4a").
    let tag = tag.trim();
    let has_tag = !tag.is_empty() && !tag.starts_with('[') && tag.chars().all(|c| c.is_ascii_graphic() || c == ' ');
    match (known.is_empty(), has_tag) {
        (false, true) => format!("{known} ({tag})"),
        (false, false) => known.to_string(),
        (true, true) if name.is_empty() => tag.to_string(),
        (true, true) => format!("{name} ({tag})"),
        (true, false) if name.is_empty() => "Unknown".into(),
        (true, false) => name,
    }
}

fn container(file: &Path, format: &Value) -> String {
    let named = match paths::extension(file).as_str() {
        "mp4" | "m4v" => "MPEG-4 video",
        "mov" => "QuickTime movie",
        "m4a" | "m4b" => "MPEG-4 audio",
        "3gp" => "3GPP video",
        "mkv" => "Matroska video",
        "webm" => "WebM video",
        "mp3" => "MP3 audio",
        "wav" => "WAV audio",
        "aiff" | "aif" => "AIFF audio",
        "flac" => "FLAC audio",
        "ogg" | "oga" => "Ogg audio",
        "opus" => "Opus audio",
        "avi" => "AVI video",
        "wmv" => "Windows Media video",
        "wma" => "Windows Media audio",
        _ => "",
    };
    if !named.is_empty() {
        return named.to_string();
    }
    let long = text(format, "format_long_name");
    if long.is_empty() {
        text(format, "format_name")
    } else {
        long
    }
}

pub fn rate(bps: f64) -> String {
    if bps >= 1_000_000.0 {
        format!("{:.2} Mbps", bps / 1_000_000.0)
    } else {
        format!("{:.0} kbps", bps / 1000.0)
    }
}

/// Three significant digits, like C's `%.3g` for everyday frame rates: 30, 59.9, 24, 12.5.
fn three_digits(v: f64) -> String {
    if !(v.is_finite() && v > 0.0) {
        return "0".into();
    }
    let decimals = (2 - v.log10().floor() as i32).clamp(0, 6) as usize;
    let s = format!("{v:.decimals$}");
    if s.contains('.') {
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    } else {
        s
    }
}

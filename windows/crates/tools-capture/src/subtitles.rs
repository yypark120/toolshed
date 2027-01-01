//! Subtitle cues: reading .srt and .vtt files, writing .srt, and putting cues into a video with
//! FFmpeg. Shared by Transcribe and Add Subtitles. Ported from `enum Subtitles` in
//! `VideoEffectTools.swift`.

use regex::Regex;
use std::path::Path;
use std::sync::OnceLock;
use toolshed_kit::{bail, ffmpeg, paths, timecode, Ctx, Result};

#[derive(Debug, Clone, PartialEq)]
pub struct Cue {
    pub start: f64,
    pub end: f64,
    pub text: String,
}

impl Cue {
    pub fn new(start: f64, end: f64, text: &str) -> Cue {
        Cue { start, end, text: text.into() }
    }
}

/// One recognized word: when it starts, how long it lasts, and the word.
pub type Word = (f64, f64, String);

/// Groups timed words into cues of up to ~8 words / 4 seconds.
pub fn cues(words: &[Word]) -> Vec<Cue> {
    let mut cues: Vec<(f64, f64, Vec<&str>)> = Vec::new();
    for (start, duration, word) in words {
        match cues.last_mut() {
            Some(last) if last.2.len() < 8 && start + duration - last.0 < 4.0 => {
                last.1 = start + duration;
                last.2.push(word);
            }
            _ => cues.push((*start, start + duration, vec![word])),
        }
    }
    cues.into_iter().map(|(start, end, words)| Cue { start, end, text: words.join(" ") }).collect()
}

fn stamp(t: f64, decimal: &str) -> String {
    let t = if t.is_finite() { t.max(0.0) } else { 0.0 };
    let ms = (t * 1000.0).round() as u64;
    format!("{:02}:{:02}:{:02}{decimal}{:03}", ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60, ms % 1000)
}

/// The cues as an .srt file.
pub fn srt(cues: &[Cue]) -> String {
    srt_with(cues, ",")
}

fn srt_with(cues: &[Cue], decimal: &str) -> String {
    cues.iter()
        .enumerate()
        .map(|(i, c)| format!("{}\n{} --> {}\n{}\n", i + 1, stamp(c.start, decimal), stamp(c.end, decimal), c.text))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Reads a subtitle file. Older SRTs often aren't UTF-8, so other encodings are detected.
pub fn read(path: &Path) -> Result<Vec<Cue>> {
    let data = std::fs::read(path)?;
    Ok(parse(&decode(&data).ok_or_else(|| toolshed_kit::err!("The text in {} can't be read.", paths::name(path)))?))
}

fn decode(data: &[u8]) -> Option<String> {
    if let Ok(text) = std::str::from_utf8(data) {
        return Some(text.to_string());
    }
    if let Some((encoding, _)) = encoding_rs::Encoding::for_bom(data) {
        let (text, _, bad) = encoding.decode(data);
        return (!bad).then(|| text.into_owned());
    }
    // UTF-16 without a byte order mark: plain text has a zero in every other byte.
    if data.len() >= 4 && data.len() % 2 == 0 {
        let sample = &data[..data.len().min(4096) & !1];
        let zeros = |offset: usize| sample.iter().skip(offset).step_by(2).filter(|b| **b == 0).count();
        let half = sample.len() / 2;
        for (offset, encoding) in [(1, encoding_rs::UTF_16LE), (0, encoding_rs::UTF_16BE)] {
            if zeros(offset) * 10 >= half * 6 {
                let (text, bad) = encoding.decode_without_bom_handling(data);
                if !bad {
                    return Some(text.into_owned());
                }
            }
        }
    }
    let mut detector = chardetng::EncodingDetector::new();
    detector.feed(data, true);
    let encoding = detector.guess(None, true);
    let (text, bad) = encoding.decode_without_bom_handling(data);
    if !bad {
        return Some(text.into_owned());
    }
    // Every byte is a character in Windows-1252's superset, so this last resort always reads.
    let (text, bad) = encoding_rs::WINDOWS_1252.decode_without_bom_handling(data);
    (!bad).then(|| text.into_owned())
}

fn re(cell: &'static OnceLock<Regex>, pattern: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pattern).expect("built-in pattern"))
}

/// Reads SRT or WebVTT. Styling is dropped; cues without text are skipped.
pub fn parse(content: &str) -> Vec<Cue> {
    static NEWLINES: OnceLock<Regex> = OnceLock::new();
    static TIMING: OnceLock<Regex> = OnceLock::new();
    let text = content.replace('\u{FEFF}', "");
    let text = re(&NEWLINES, r"\r*\n|\r").replace_all(&text, "\n");
    let is_vtt = text.starts_with("WEBVTT");
    let timing_line = re(&TIMING, r"\d[:.,]\d.*-->");

    let mut cues = Vec::new();
    let mut times: Option<(f64, f64)> = None;
    let mut body: Vec<&str> = Vec::new();
    fn finish(cues: &mut Vec<Cue>, times: &mut Option<(f64, f64)>, body: &mut Vec<&str>) {
        let shown = plain_text(&body.join("\n"));
        if let Some((start, end)) = *times {
            if end > start && !shown.is_empty() {
                cues.push(Cue { start, end, text: shown });
            }
        }
        *times = None;
        body.clear();
    }

    for line in text.split('\n').map(str::trim) {
        // In SRT an arrow can also be dialogue; a line with a time before the arrow is a timing
        // line, even a broken one.
        if line.contains("-->") && (is_vtt || timing_line.is_match(line)) {
            // The line above is this cue's number or name, not the end of the previous cue's text.
            if let Some(last) = body.last() {
                let before_is_blank = body.len() >= 2 && body[body.len() - 2].is_empty();
                if !last.is_empty() && (last.bytes().all(|b| b.is_ascii_digit()) || before_is_blank) {
                    body.pop();
                }
            }
            finish(&mut cues, &mut times, &mut body);
            times = timing(line);
        } else if is_vtt && line.is_empty() {
            // What follows may be a comment. In SRT it can only be more of the same cue.
            finish(&mut cues, &mut times, &mut body);
        } else if times.is_some() {
            body.push(line);
        }
    }
    finish(&mut cues, &mut times, &mut body);
    cues
}

fn timing(line: &str) -> Option<(f64, f64)> {
    let parts: Vec<&str> = line.split("-->").collect();
    if parts.len() != 2 {
        return None;
    }
    let start = time(parts[0])?;
    // Anything after the end time is position settings.
    let end = time(parts[1].split_whitespace().next().unwrap_or(""))?;
    Some((start, end))
}

/// "00:01:02,500", "01:02.500" or "1:02" → seconds.
pub fn time(s: &str) -> Option<f64> {
    let t = s.trim().replace(',', ".");
    if t.is_empty() || !t.chars().all(|c| c.is_ascii_digit() || c == ':' || c == '.') {
        return None;
    }
    timecode::parse(&t)
}

/// Cue text as a player shows it, without styling codes or blank lines.
fn plain_text(s: &str) -> String {
    static ASS: OnceLock<Regex> = OnceLock::new();
    static BR: OnceLock<Regex> = OnceLock::new();
    static STYLE: OnceLock<Regex> = OnceLock::new();
    static TAG: OnceLock<Regex> = OnceLock::new();
    // {\an8} from ASS, {y:i} from MicroDVD
    let bare = re(&ASS, r"\{\\[^}]*\}|\{[CcFfoPSsYy]:[^}\n]*\}").replace_all(s, "");
    let bare = re(&BR, r"(?i)<br\s*/?>").replace_all(&bare, "\n");
    // also "< i >", which translation tools leave
    let bare = re(&STYLE, r"(?i)<\s*/?\s*(?:[bisu]|font(?:\s[^<>]*)?)\s*>").replace_all(&bare, "");
    // <v Ann>, <c.yellow>, <00:01.000>; not "<3"
    let bare = re(&TAG, r"</?[A-Za-z][A-Za-z0-9_]*(?:[\s./][^<>]*)?>|<\d+:[\d:.]+>").replace_all(&bare, "");
    // After the tags, so an escaped "&lt;i&gt;" stays as text.
    let decoded = unescape_entities(&bare);
    decoded.split('\n').map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join("\n")
}

fn entity(name: &str) -> Option<char> {
    Some(match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => '\u{A0}',
        "lrm" => '\u{200E}',
        "rlm" => '\u{200F}',
        "hellip" => '…',
        "ndash" => '–',
        "mdash" => '—',
        "lsquo" => '‘',
        "rsquo" => '’',
        "ldquo" => '“',
        "rdquo" => '”',
        "laquo" => '«',
        "raquo" => '»',
        "iexcl" => '¡',
        "iquest" => '¿',
        "copy" => '©',
        "reg" => '®',
        "trade" => '™',
        "deg" => '°',
        _ => {
            let number = name.strip_prefix('#')?;
            let code = match number.strip_prefix(['x', 'X']) {
                Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                None => number.parse().ok()?,
            };
            char::from_u32(code).filter(|c| *c != '\0')?
        }
    })
}

/// One pass, so "&amp;lt;" becomes "&lt;". Anything that isn't a known entity stays as it is.
fn unescape_entities(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        let after = &rest[at + 1..];
        let known = after
            .char_indices()
            .take(12)
            .find(|(_, c)| *c == ';')
            .and_then(|(end, _)| entity(&after[..end]).map(|c| (c, end)));
        match known {
            Some((c, end)) => {
                out.push(c);
                rest = &after[end + 1..];
            }
            None => {
                out.push('&');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

// MARK: Into a video

/// The caption sizes on the Add Subtitles page.
pub fn text_scale(size: &str) -> f64 {
    match size {
        "small" => 0.8,
        "large" => 1.3,
        _ => 1.0,
    }
}

fn ass_time(t: f64) -> String {
    let cs = (if t.is_finite() { t.max(0.0) } else { 0.0 } * 100.0).round() as u64;
    format!("{}:{:02}:{:02}.{:02}", cs / 360_000, cs / 6000 % 60, cs / 100 % 60, cs % 100)
}

/// Cue text as an ASS dialogue line: braces and backslashes must not start an override code.
fn ass_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 8);
    for c in text.chars() {
        match c {
            '\n' => out.push_str("\\N"),
            // A word joiner after the backslash keeps "\N" in dialogue from becoming a line break.
            '\\' => out.push_str("\\\u{2060}"),
            '{' => out.push_str("\\{"),
            '}' => out.push_str("\\}"),
            _ => out.push(c),
        }
    }
    out
}

/// The cues as an ASS script laid out in the video's own pixels, in the Mac app's caption style:
/// white semibold text on a dark translucent box, centered near the bottom.
pub fn ass(cues: &[Cue], width: u32, height: u32, text_scale: f64) -> String {
    let (w, h) = (width.max(2) as f64, height.max(2) as f64);
    let font = (w.min(h) * 0.055 * text_scale).max(12.0);
    // ASS sizes a font by its line height, which for Segoe UI is 1.33 × the point size.
    let size = (font * 1.33).round();
    let pad = (font * 0.4).ceil();
    let side = (w * 0.08 + pad).round();
    let bottom = (h * 0.07 + pad * 0.6).round();
    let mut out = format!(
        "[Script Info]\nScriptType: v4.00+\nPlayResX: {width}\nPlayResY: {height}\nWrapStyle: 1\nScaledBorderAndShadow: yes\n\n\
         [V4+ Styles]\n\
         Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
         Style: Default,Segoe UI Semibold,{size},&H00FFFFFF,&H00FFFFFF,&H61000000,&H61000000,0,0,0,0,100,100,0,0,4,0,{pad},2,{side},{side},{bottom},1\n\n\
         [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n"
    );
    for cue in cues {
        out.push_str(&format!("Dialogue: 0,{},{},Default,,0,0,0,,{}\n", ass_time(cue.start), ass_time(cue.end), ass_text(&cue.text)));
    }
    out
}

/// Draws the cues into the picture. The Mac does this with AVFoundation; here FFmpeg's libass
/// filter does, so it needs FFmpeg.
pub fn burn(ctx: &Ctx, cues: &[Cue], input: &Path, out: &Path, text_scale: f64) -> Result<()> {
    if !ffmpeg::has_video(ctx, input) {
        bail!("No video track found.");
    }
    let Some((width, height)) = ffmpeg::video_size(ctx, input) else { bail!("No video track found.") };
    // The script sits in a scratch folder FFmpeg runs in, so the filter needs no path at all: a
    // Windows path in a filter argument would need its colon and backslashes escaped twice.
    let dir = paths::temp_dir()?;
    let result = (|| {
        std::fs::write(dir.join("captions.ass"), ass(cues, width, height, text_scale))?;
        let input_s = input.to_string_lossy();
        let out_s = out.to_string_lossy();
        let mut args: Vec<&str> = vec!["-i", &input_s, "-map", "0:v:0", "-map", "0:a?", "-vf", "subtitles=captions.ass"];
        let video = crate::encoder::h264(ctx);
        args.extend(video.iter().map(String::as_str));
        args.extend(["-pix_fmt", "yuv420p"]);
        // Sound that already fits the container is kept as it is.
        if matches!(audio_codec(ctx, input).as_str(), "aac" | "mp3" | "alac") {
            args.extend(["-c:a", "copy"]);
        } else {
            args.extend(["-c:a", "aac", "-b:a", "192k"]);
        }
        args.extend(["-movflags", "+faststart", &out_s]);
        ffmpeg::run_in(ctx, &args, Some(&dir))
    })();
    let _ = std::fs::remove_dir_all(&dir);
    result
}

fn audio_codec(ctx: &Ctx, input: &Path) -> String {
    ffmpeg::probe_json(ctx, input, &["-select_streams", "a:0", "-show_entries", "stream=codec_name"])
        .ok()
        .and_then(|v| v["streams"][0]["codec_name"].as_str().map(str::to_string))
        .unwrap_or_default()
}

/// A "<" that FFmpeg and players would take for the start of a tag: one followed by a letter,
/// with an optional slash and spaces between.
fn guard_tags(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 4);
    let mut rest = text.chars().peekable();
    while let Some(c) = rest.next() {
        out.push(c);
        if c == '<' {
            let mut ahead = rest.clone().skip_while(|c| c.is_whitespace()).peekable();
            if ahead.peek() == Some(&'/') {
                ahead.next();
            }
            if ahead.peek().is_some_and(|c| c.is_alphanumeric() || *c == '_') {
                out.push('\u{2060}');
            }
        }
    }
    out
}

/// Adds the cues as a subtitle track viewers can switch on and off.
pub fn embed(ctx: &Ctx, cues: &[Cue], input: &Path, out: &Path) -> Result<()> {
    // Text can hold a plain "<", which FFmpeg and players would take for a tag. WebM stores
    // WebVTT, which has escapes for it; SRT has none, so an invisible word joiner after the "<"
    // keeps FFmpeg from dropping it.
    let is_webm = paths::extension(out) == "webm";
    let safe: Vec<Cue> = cues
        .iter()
        .map(|cue| Cue {
            start: cue.start,
            end: cue.end,
            text: if is_webm { cue.text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;") } else { guard_tags(&cue.text) },
        })
        .collect();
    let dir = paths::temp_dir()?;
    let file = dir.join(if is_webm { "captions.vtt" } else { "captions.srt" });
    let result = (|| {
        std::fs::write(&file, if is_webm { format!("WEBVTT\n\n{}", srt_with(&safe, ".")) } else { srt(&safe) })?;
        let (input_s, file_s, out_s) = (input.to_string_lossy(), file.to_string_lossy(), out.to_string_lossy());
        ffmpeg::run(
            ctx,
            &[
                "-i", &input_s, "-i", &file_s, "-map", "0:v", "-map", "0:a?", "-map", "1:0",
                "-c:v", "copy", "-c:a", "copy", "-c:s", if is_webm { "copy" } else { "mov_text" },
                "-metadata:s:s:0", "title=Subtitles", "-disposition:s:0", "default", &out_s,
            ],
        )
    })();
    let _ = std::fs::remove_dir_all(&dir);
    result
}

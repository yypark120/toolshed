//! Speech to text on this PC, shared by Transcribe and Add Subtitles. The Mac app uses Apple's
//! on-device recognizer. Here there are two engines:
//!
//! * **Whisper** (whisper.cpp, through FFmpeg's `whisper` filter): punctuation, ~99 languages,
//!   uses the graphics card when it can. Needs a model file, fetched on first use.
//! * **Windows** dictation (`System.Speech`): nothing to download, no punctuation, only the
//!   languages Windows has recognizers for, noticeably less accurate.
//!
//! Both give every word with its time, which is what subtitles and retiming need.

use crate::models;
use crate::subtitles::Word;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use toolshed_kit::{bail, ffmpeg, paths, shell, Ctx, Result, ToolError};

pub struct Request<'a> {
    /// "auto", "whisper" or "windows".
    pub engine: &'a str,
    /// A model id, or "auto".
    pub model: &'a str,
    /// A locale or language code ("en-US", "fr"), "auto" to detect it, or "" for the PC's.
    pub language: &'a str,
    /// Fetch the model if it isn't there.
    pub download: bool,
}

#[derive(Debug, Clone)]
pub struct Transcript {
    pub words: Vec<Word>,
    pub engine: &'static str,
    pub model: Option<&'static str>,
    pub language: String,
}

impl Transcript {
    pub fn text(&self) -> String {
        join(self.words.iter().map(|w| w.2.as_str()))
    }
}

/// A character of a script written without spaces between words.
pub(crate) fn unspaced(c: char) -> bool {
    matches!(c as u32, 0x3000..=0x30FF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0xFF00..=0xFF65)
}

/// Words put back into running text: with spaces, except between Chinese or Japanese characters.
pub fn join<'a>(words: impl Iterator<Item = &'a str>) -> String {
    let mut out = String::new();
    for word in words {
        if let (Some(a), Some(b)) = (out.chars().last(), word.chars().next()) {
            if !(unspaced(a) && unspaced(b)) {
                out.push(' ');
            }
        }
        out.push_str(word);
    }
    out
}

/// The PC's language, like "en-US".
pub fn system_language() -> String {
    let mut name = [0u16; 85];
    // SAFETY: the buffer is the documented maximum length for a locale name.
    let n = unsafe { windows::Win32::Globalization::GetUserDefaultLocaleName(&mut name) };
    if n > 1 {
        String::from_utf16_lossy(&name[..n as usize - 1])
    } else {
        "en-US".into()
    }
}

/// The two- or three-letter code Whisper wants for a locale.
pub fn whisper_language(language: &str) -> String {
    let language = if language.is_empty() { system_language() } else { language.to_string() };
    let code = language.split(['-', '_']).next().unwrap_or("en").to_ascii_lowercase();
    let code = match code.as_str() {
        "auto" => "auto",
        "nb" => "no",
        "fil" => "tl",
        "iw" => "he",
        "in" => "id",
        other if !other.is_empty() && other.len() <= 3 && other.chars().all(|c| c.is_ascii_lowercase()) => other,
        _ => "auto",
    };
    code.to_string()
}

static FILTER: Mutex<Option<(PathBuf, bool)>> = Mutex::new(None);

/// Whether the installed FFmpeg was built with Whisper (the "full" builds are).
pub fn has_whisper(ctx: &Ctx) -> bool {
    let Some(ffmpeg) = ffmpeg::path() else { return false };
    if let Some((path, has)) = FILTER.lock().ok().and_then(|g| g.clone()) {
        if path == ffmpeg {
            return has;
        }
    }
    let Ok(out) = shell::capture(ctx, &ffmpeg, &["-hide_banner", "-h", "filter=whisper"], shell::Options { allow_failure: true, ..Default::default() })
    else {
        return false;
    };
    let has = out.text().contains("Filter whisper");
    if let Ok(mut guard) = FILTER.lock() {
        *guard = Some((ffmpeg, has));
    }
    has
}

pub fn transcribe(ctx: &Ctx, input: &Path, request: &Request) -> Result<Transcript> {
    if ffmpeg::path().is_none() {
        bail!("FFmpeg isn't installed: {}", toolshed_kit::pkg::install_command("ffmpeg"));
    }
    if !input.is_file() {
        bail!("{} can't be found.", paths::name(input));
    }
    if !ffmpeg::has_audio(ctx, input) {
        bail!("No audio track found.");
    }
    let whisper = match request.engine {
        "windows" => false,
        "whisper" => {
            if !has_whisper(ctx) {
                bail!("This copy of FFmpeg has no Whisper support. Install the full build: {}", toolshed_kit::pkg::install_command("ffmpeg"));
            }
            true
        }
        _ => has_whisper(ctx),
    };
    // The model is fetched before anything else, so a missing one is reported at once.
    let model = if whisper {
        let model = models::resolve(request.model)?;
        let had = models::installed(model).is_some();
        let path = models::ensure(&ctx.slice(0.0, if had { 0.0 } else { 0.5 }), model, request.download)?;
        Some((model, path, if had { 0.0 } else { 0.5 }))
    } else {
        None
    };
    let dir = paths::temp_dir()?;
    let result = (|| match &model {
        Some((model, path, from)) => {
            let ctx = ctx.slice(*from, 1.0);
            let language = whisper_language(request.language);
            let words = run_whisper(&ctx, input, path, &language, &dir)?;
            Ok(Transcript { words, engine: "whisper", model: Some(model.id), language })
        }
        None => {
            let language = match request.language {
                "" | "auto" => system_language(),
                other => other.to_string(),
            };
            let words = run_windows(ctx, input, &language, &dir)?;
            Ok(Transcript { words, engine: "windows", model: None, language })
        }
    })();
    let _ = std::fs::remove_dir_all(&dir);
    result
}

/// The sound as 16 kHz mono 16-bit samples, which both engines work on.
fn decode(ctx: &Ctx, input: &Path, dir: &Path, format: &str, out: &str) -> Result<PathBuf> {
    let out = dir.join(out);
    let input_s = input.to_string_lossy();
    let out_s = out.to_string_lossy();
    ffmpeg::run(ctx, &["-i", &input_s, "-vn", "-sn", "-dn", "-ac", "1", "-ar", "16000", "-c:a", "pcm_s16le", "-f", format, &out_s])?;
    Ok(out)
}

// MARK: Whisper

const RATE: usize = 16_000;
/// 100 ms, the step silence is looked for in and the size of the frames FFmpeg hands the filter.
const STEP: usize = 1_600;
/// Seconds of audio Whisper is given at a time.
pub const WINDOW_SECONDS: usize = 25;
/// How far back from the end of a window to look for a pause to cut in.
const SEARCH_SECONDS: usize = 7;
/// RMS (of 32768) under which a stretch is silence: about -60 dBFS.
const SILENCE: f32 = 33.0;

fn rms(samples: &[i16]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum: f64 = samples.iter().map(|&s| (s as f64) * (s as f64)).sum();
    (sum / samples.len() as f64).sqrt() as f32
}

/// Splits audio into pieces no longer than the window, cutting in the quietest spot near the end of
/// each so words aren't cut in half, and leaving out the silent ones (Whisper makes words up when
/// given silence). Returns `(first sample, one past the last)`.
pub fn pieces(samples: &[i16]) -> Vec<(usize, usize)> {
    let levels: Vec<f32> = samples.chunks(STEP).map(rms).collect();
    let window = WINDOW_SECONDS * RATE / STEP;
    let search = SEARCH_SECONDS * RATE / STEP;
    let mut out = Vec::new();
    let mut from = 0;
    while from < levels.len() {
        let to = if levels.len() - from <= window {
            levels.len()
        } else {
            let quiet = |i: usize| levels[i - 1] + levels[i] + levels.get(i + 1).copied().unwrap_or(levels[i]);
            let mut best = from + window - 1;
            // Later spots win ties, so pieces stay as long as they can.
            for i in (from + window - search..from + window - 1).rev() {
                if quiet(i) < quiet(best) {
                    best = i;
                }
            }
            best + 1
        };
        // Silence at either end is left out too, but for a breath of it.
        let heard = |l: &f32| *l >= SILENCE;
        if let (Some(first), Some(last)) = (levels[from..to].iter().position(heard), levels[from..to].iter().rposition(heard)) {
            let start = from + first.saturating_sub(3);
            let end = (from + last + 4).min(to);
            out.push((start * STEP, (end * STEP).min(samples.len())));
        }
        from = to;
    }
    out
}

fn write_wav(path: &Path, samples: &[i16], pieces: &[(usize, usize)]) -> Result<()> {
    let window = WINDOW_SECONDS * RATE;
    let total = pieces.len() * window;
    let data = u32::try_from(total * 2).map_err(|_| ToolError::msg("That recording is too long to transcribe in one go."))?;
    let mut f = std::io::BufWriter::new(std::fs::File::create(path)?);
    f.write_all(b"RIFF")?;
    f.write_all(&(36 + data).to_le_bytes())?;
    f.write_all(b"WAVEfmt ")?;
    f.write_all(&16u32.to_le_bytes())?;
    f.write_all(&1u16.to_le_bytes())?; // PCM
    f.write_all(&1u16.to_le_bytes())?; // mono
    f.write_all(&(RATE as u32).to_le_bytes())?;
    f.write_all(&(RATE as u32 * 2).to_le_bytes())?;
    f.write_all(&2u16.to_le_bytes())?;
    f.write_all(&16u16.to_le_bytes())?;
    f.write_all(b"data")?;
    f.write_all(&data.to_le_bytes())?;
    let mut buf = Vec::with_capacity(window * 2);
    for &(from, to) in pieces {
        buf.clear();
        buf.extend(samples[from..to].iter().flat_map(|s| s.to_le_bytes()));
        buf.resize(window * 2, 0);
        f.write_all(&buf)?;
    }
    f.flush()?;
    Ok(())
}

/// A value inside an FFmpeg filter graph is unescaped twice (once for the graph, once for the
/// filter's options), so it is escaped for the options and then quoted for the graph.
pub fn filter_value(path: &Path) -> String {
    let s = path.to_string_lossy().replace('\\', "/");
    let inner = s.replace(':', "\\:").replace('\'', "\\'");
    format!("'{}'", inner.replace('\'', "'\\''"))
}

/// One line of the filter's JSON. It writes text as it is, so quotes aren't escaped and this reads
/// around them instead of using a JSON parser.
fn parse_segments(text: &str) -> Vec<(u64, u64, String)> {
    text.split("{\"start\":")
        .filter_map(|piece| {
            let (start, rest) = piece.split_once(",\"end\":")?;
            let (end, rest) = rest.split_once(",\"text\":\"")?;
            let body = &rest[..rest.rfind("\",\"language\":\"")?];
            Some((start.trim().parse().ok()?, end.trim().parse().ok()?, body.replace('\n', " ").trim().to_string()))
        })
        .collect()
}

/// Puts the filter's times (in the padded file) back on the recording's clock.
fn place(segments: Vec<(u64, u64, String)>, pieces: &[(usize, usize)]) -> Vec<Word> {
    let window = (WINDOW_SECONDS * 1000) as u64;
    let mut words = Vec::new();
    let mut in_note = false;
    for (start, end, text) in segments {
        // "[BLANK_AUDIO]", "[Music]": notes about the sound, not speech. They arrive in parts.
        if in_note || text.starts_with('[') {
            in_note = !text.contains(']');
            continue;
        }
        if text.is_empty() || text.chars().all(|c| c == '♪' || c == '*' || c.is_whitespace()) {
            continue;
        }
        let index = (start / window) as usize;
        let Some(&(from, to)) = pieces.get(index) else { continue };
        let offset = index as u64 * window;
        let length = ((to - from) * 1000 / RATE) as u64;
        let at = start - offset;
        // Anything said to happen in the padding was made up.
        if at >= length + 200 {
            continue;
        }
        let base = (from * 1000 / RATE) as u64;
        let at = at.min(length);
        let until = end.saturating_sub(offset).clamp(at, length);
        let duration = (until - at).max(50);
        words.push(((base + at) as f64 / 1000.0, duration as f64 / 1000.0, text));
    }
    words
}

fn run_whisper(ctx: &Ctx, input: &Path, model: &Path, language: &str, dir: &Path) -> Result<Vec<Word>> {
    let raw = decode(&ctx.slice(0.0, 0.1), input, dir, "s16le", "sound.pcm")?;
    let samples: Vec<i16> = std::fs::read(&raw)?.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect();
    let _ = std::fs::remove_file(&raw);
    let pieces = pieces(&samples);
    if pieces.is_empty() {
        return Ok(Vec::new());
    }
    let wav = dir.join("pieces.wav");
    write_wav(&wav, &samples, &pieces)?;
    drop(samples);
    ctx.check()?;

    let output = dir.join("words.jsonl");
    let wav_s = wav.to_string_lossy().into_owned();
    let run = |gpu: bool| {
        let _ = std::fs::remove_file(&output);
        let filter = format!(
            "asetnsamples=n={STEP}:p=0,whisper=model={}:language={language}:queue={WINDOW_SECONDS}:destination=words.jsonl:format=json:max_len=1:use_gpu={gpu}",
            filter_value(model)
        );
        ffmpeg::run_in(&ctx.slice(0.1, 1.0), &["-i", &wav_s, "-af", &filter, "-f", "null", "-"], Some(dir))
    };
    match run(true) {
        Ok(()) => {}
        Err(e) if e.cancelled => return Err(e),
        // A graphics driver that can't run it shouldn't stop the transcription.
        Err(_) => run(false).map_err(|e| {
            if e.cancelled {
                e
            } else {
                ToolError::msg(format!("Speech recognition failed.\n{}", e.message))
            }
        })?,
    }
    let text = std::fs::read(&output).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
    Ok(place(parse_segments(&text), &pieces))
}

// MARK: Windows dictation

const SCRIPT: &str = r#"
param([string]$Path, [string]$Culture)
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = New-Object System.Text.UTF8Encoding $false
Add-Type -AssemblyName System.Speech
$all = [System.Speech.Recognition.SpeechRecognitionEngine]::InstalledRecognizers()
$pick = $all | Where-Object { $_.Culture.Name -eq $Culture } | Select-Object -First 1
if (-not $pick) {
    $two = $Culture.Split('-')[0]
    $pick = $all | Where-Object { $_.Culture.TwoLetterISOLanguageName -eq $two } | Select-Object -First 1
}
if (-not $pick) { Write-Output 'NOLANG'; exit 0 }
$engine = New-Object System.Speech.Recognition.SpeechRecognitionEngine($pick)
$engine.LoadGrammar((New-Object System.Speech.Recognition.DictationGrammar))
$engine.SetInputToWaveFile($Path)
$inv = [Globalization.CultureInfo]::InvariantCulture
$null = Register-ObjectEvent -InputObject $engine -EventName SpeechRecognized -SourceIdentifier heard
$null = Register-ObjectEvent -InputObject $engine -EventName RecognizeCompleted -SourceIdentifier done
# One continuous session: only then are phrase positions measured from the start of the file.
$engine.RecognizeAsync([System.Speech.Recognition.RecognizeMode]::Multiple)
while ($true) {
    $event = Wait-Event -Timeout 900
    if ($event -eq $null) { throw 'Windows speech recognition stopped responding.' }
    Remove-Event -EventIdentifier $event.EventIdentifier
    if ($event.SourceIdentifier -eq 'done') {
        if ($event.SourceEventArgs.Error) { throw $event.SourceEventArgs.Error }
        break
    }
    $result = $event.SourceEventArgs.Result
    # Word positions are measured from the start of their phrase.
    $from = $result.Audio.AudioPosition.TotalSeconds
    foreach ($word in $result.Words) {
        try {
            $audio = $result.GetAudioForWordRange($word, $word)
            Write-Output ([string]::Format($inv, "W|{0}|{1}|{2}", $from + $audio.AudioPosition.TotalSeconds, $audio.Duration.TotalSeconds, $word.Text))
        } catch {}
    }
}
"#;

fn run_windows(ctx: &Ctx, input: &Path, language: &str, dir: &Path) -> Result<Vec<Word>> {
    let wav = decode(&ctx.slice(0.0, 0.2), input, dir, "wav", "sound.wav")?;
    let seconds = std::fs::metadata(&wav).map(|m| m.len().saturating_sub(44) as f64 / (RATE as f64 * 2.0)).unwrap_or(0.0);
    let script = dir.join("dictate.ps1");
    std::fs::write(&script, SCRIPT)?;
    let (script_s, wav_s) = (script.to_string_lossy(), wav.to_string_lossy());
    let on_line = |line: &str| {
        if let Some(at) = line.split('|').nth(1).and_then(|v| v.parse::<f64>().ok()) {
            if seconds > 0.0 {
                ctx.progress(0.2 + 0.8 * (at / seconds));
            }
        }
    };
    let out = shell::capture(
        ctx,
        "powershell.exe",
        &["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File", &script_s, "-Path", &wav_s, "-Culture", language],
        shell::Options { on_line: Some(&on_line), ..Default::default() },
    )
    .map_err(|e| if e.cancelled { e } else { ToolError::msg(format!("Windows speech recognition failed.\n{}", e.message)) })?
    .text();
    if out.lines().any(|l| l.trim() == "NOLANG") {
        bail!("Windows has no speech recognizer for {language}. Add the language in Settings → Time & language → Language & region, or use the Whisper engine.");
    }
    Ok(out
        .lines()
        .filter_map(|line| {
            let mut parts = line.trim_end().splitn(4, '|');
            if parts.next()? != "W" {
                return None;
            }
            let start: f64 = parts.next()?.parse().ok()?;
            let duration: f64 = parts.next()?.parse().ok()?;
            let word = parts.next()?.trim();
            (!word.is_empty()).then(|| (start, duration, word.to_string()))
        })
        .collect())
}

/// The locales Windows has dictation recognizers for.
pub fn windows_languages(ctx: &Ctx) -> Vec<String> {
    let script = "Add-Type -AssemblyName System.Speech; [System.Speech.Recognition.SpeechRecognitionEngine]::InstalledRecognizers() | ForEach-Object { $_.Culture.Name }";
    shell::powershell(ctx, script)
        .map(|out| out.lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_string).collect())
        .unwrap_or_default()
}

/// The languages offered for Whisper, as `(code, name)`.
pub const LANGUAGES: &[(&str, &str)] = &[
    ("auto", "Detect automatically"),
    ("af", "Afrikaans"), ("ar", "Arabic"), ("hy", "Armenian"), ("az", "Azerbaijani"), ("be", "Belarusian"), ("bn", "Bengali"),
    ("bs", "Bosnian"), ("bg", "Bulgarian"), ("ca", "Catalan"), ("zh", "Chinese"), ("hr", "Croatian"), ("cs", "Czech"),
    ("da", "Danish"), ("nl", "Dutch"), ("en", "English"), ("et", "Estonian"), ("fi", "Finnish"), ("fr", "French"),
    ("gl", "Galician"), ("de", "German"), ("el", "Greek"), ("gu", "Gujarati"), ("he", "Hebrew"), ("hi", "Hindi"),
    ("hu", "Hungarian"), ("is", "Icelandic"), ("id", "Indonesian"), ("it", "Italian"), ("ja", "Japanese"), ("kn", "Kannada"),
    ("kk", "Kazakh"), ("ko", "Korean"), ("lv", "Latvian"), ("lt", "Lithuanian"), ("mk", "Macedonian"), ("ms", "Malay"),
    ("ml", "Malayalam"), ("mr", "Marathi"), ("ne", "Nepali"), ("no", "Norwegian"), ("fa", "Persian"), ("pl", "Polish"),
    ("pt", "Portuguese"), ("pa", "Punjabi"), ("ro", "Romanian"), ("ru", "Russian"), ("sr", "Serbian"), ("sk", "Slovak"),
    ("sl", "Slovenian"), ("es", "Spanish"), ("sw", "Swahili"), ("sv", "Swedish"), ("tl", "Tagalog"), ("ta", "Tamil"),
    ("te", "Telugu"), ("th", "Thai"), ("tr", "Turkish"), ("uk", "Ukrainian"), ("ur", "Urdu"), ("vi", "Vietnamese"), ("cy", "Welsh"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn segments_with_quotes_are_read() {
        let s = "{\"start\":220,\"end\":610,\"text\":\"\"Hi\" \\ there\",\"language\":\"en\"}\n";
        assert_eq!(parse_segments(s), vec![(220, 610, "\"Hi\" \\ there".to_string())]);
        assert!(parse_segments("garbage").is_empty());
    }

    #[test]
    fn times_are_put_back_and_notes_dropped() {
        // Two pieces: 0–10 s and 40–45 s of the recording.
        let pieces = [(0, 10 * RATE), (40 * RATE, 45 * RATE)];
        let seg = |a: u64, b: u64, t: &str| (a, b, t.to_string());
        let words = place(
            vec![seg(500, 900, "one"), seg(12_000, 13_000, "invented"), seg(25_000, 25_000, "[BLANK"), seg(25_000, 25_100, "_AUDIO]"), seg(26_000, 26_500, "two")],
            &pieces,
        );
        assert_eq!(words, vec![(0.5, 0.4, "one".to_string()), (41.0, 0.5, "two".to_string())]);
    }

    #[test]
    fn cuts_in_pauses_and_skips_silence() {
        // 60 s of tone with a pause at 22 s, then 30 s of silence.
        let mut samples = vec![3000i16; 60 * RATE];
        samples[22 * RATE..23 * RATE].fill(0);
        samples.extend(vec![0i16; 30 * RATE]);
        let pieces = pieces(&samples);
        assert!(pieces.iter().all(|&(a, b)| b - a <= WINDOW_SECONDS * RATE), "{pieces:?}");
        let first = pieces[0].1 as f64 / RATE as f64;
        assert!((22.0..=23.0).contains(&first), "first cut at {first}");
        assert!(pieces.last().unwrap().1 <= 72 * RATE, "silent tail kept: {pieces:?}");
        assert!(super::pieces(&vec![0i16; 5 * RATE]).is_empty());
    }

    #[test]
    fn joins_words_by_script() {
        assert_eq!(join(["Hello", "there."].into_iter()), "Hello there.");
        assert_eq!(join(["こん", "にちは", "world"].into_iter()), "こんにちは world");
        assert_eq!(whisper_language("en-US"), "en");
        assert_eq!(whisper_language("auto"), "auto");
        assert_eq!(whisper_language("nb-NO"), "no");
        assert_eq!(whisper_language("x:queue=1"), "auto");
    }
}

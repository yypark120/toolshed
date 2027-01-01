//! Text to Speech: every voice Windows has installed, plus optional offline neural voices
//! (Piper), read aloud or saved as M4A, MP3 or WAV.
//!
//! The page is a custom view. Actions:
//! - `voices` → `{voices: [{id, name, language, languageName, engine, installed, size, license}], default}`
//! - `speak {text, voice?, rate?, volume?}` → `{finished}`; emits `speaking {index, total, start, end}`
//!   (`start`/`end` are the character range being read). Returns when the reading ends or is stopped.
//! - `stop` → `{}`
//! - `save {text, voice?, rate?, path}` → `{path, bytes, seconds}`; the extension picks the format.
//! - `load {path}` → `{text, name}`
//! - `download {voice}` → `{}` (a neural voice and, the first time, the Piper program)
//! - `remove {voice}` → `{}`
//! - `add_voices` → `{}` (opens the Windows speech settings)

use crate::fetch::{self, Remote};
use serde::Deserialize;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::OnceLock;
use std::time::{Duration, Instant};
use toolshed_kit::{bail, err, format_bytes, json, paths, shell, Ctx, CustomUi, Result, ToolError, Ui, Value};
use unicode_segmentation::UnicodeSegmentation;
use windows::core::{h, w, Interface, GUID, HSTRING, PCWSTR, PWSTR};
use windows::Foundation::TypedEventHandler;
use windows::Media::Core::MediaSource;
use windows::Media::MediaProperties::{AudioEncodingQuality, MediaEncodingProfile};
use windows::Media::Playback::MediaPlayer;
use windows::Media::SpeechSynthesis::{SpeechSynthesizer, VoiceInformation};
use windows::Media::Transcoding::MediaTranscoder;
use windows::Storage::Streams::{DataReader, DataWriter, IRandomAccessStream, InMemoryRandomAccessStream};
use windows::Win32::Globalization::{GetUserDefaultLocaleName, LCIDToLocaleName};
use windows::Win32::Media::Audio::{WAVEFORMATEX, WAVE_FORMAT_PCM};
use windows::Win32::Media::Speech::{
    ISpObjectToken, ISpObjectTokenCategory, ISpStream, ISpVoice, SpObjectTokenCategory, SpStream, SpVoice,
    SPCAT_VOICES, SPF_IS_NOT_XML, SPFM_CREATE_ALWAYS,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED,
};

const PIPER_DIR: &str = "piper-2023.11.14-2";
const PIPER_URL: &str = "https://github.com/rhasspy/piper/releases/download/2023.11.14-2/piper_windows_amd64.zip";
const PIPER_SIZE: u64 = 22_477_236;
const PIPER_SHA256: &str = "f3c58906402b24f3a96d92145f58acba6d86c9b5db896d207f78dc80811efcea";

pub fn ui() -> Ui {
    CustomUi::new("text-to-speech").accepts(&["txt", "md", "log"]).ui()
}

pub fn call(ctx: &Ctx, action: &str, args: &Value) -> Result<Value> {
    let arg = |key: &str| args.get(key).and_then(Value::as_str).unwrap_or("");
    let rate = args.get("rate").and_then(Value::as_f64).unwrap_or(1.0).clamp(0.5, 2.0);
    match action {
        "voices" => {
            let voices = voices();
            let default = default_voice(&voices).map(|v| v.id.clone()).unwrap_or_default();
            let list: Vec<Value> = voices.iter().map(Voice::to_json).collect();
            Ok(json!({ "voices": list, "default": default }))
        }
        "speak" => {
            let volume = args.get("volume").and_then(Value::as_f64).unwrap_or(1.0).clamp(0.0, 1.0);
            let finished = speak(ctx, arg("text"), &choose(arg("voice"))?, rate, volume)?;
            Ok(json!({ "finished": finished }))
        }
        "stop" => {
            STOP.fetch_add(1, Ordering::SeqCst);
            Ok(json!({}))
        }
        "save" => {
            if arg("path").is_empty() {
                bail!("Choose where to save the audio.");
            }
            let out = PathBuf::from(arg("path"));
            let (bytes, seconds) = save(ctx, arg("text"), &choose(arg("voice"))?, rate, &out)?;
            Ok(json!({ "path": out, "bytes": bytes, "seconds": seconds }))
        }
        "load" => {
            let path = Path::new(arg("path"));
            let text = toolshed_tools_dev::diff::read_text(path)?;
            Ok(json!({ "text": text, "name": paths::name(path) }))
        }
        "download" => {
            let voice = neural(arg("voice"))?;
            download(ctx, voice)?;
            Ok(json!({}))
        }
        "remove" => {
            let voice = neural(arg("voice"))?;
            for file in voice.remotes() {
                if file.dest.exists() {
                    std::fs::remove_file(&file.dest)?;
                }
                if file.dest.to_string_lossy().ends_with(".onnx.json") {
                    if let Some(dir) = file.dest.parent() {
                        remove_compat_configs(dir, config_stem(&file.dest), None);
                    }
                }
            }
            Ok(json!({}))
        }
        "add_voices" => {
            shell::command("explorer").arg("ms-settings:speech").spawn()?;
            Ok(json!({}))
        }
        _ => bail!("Unknown action {action}."),
    }
}

// Voices

#[derive(Debug, Deserialize)]
struct Neural {
    id: String,
    name: String,
    language: String,
    license: String,
    repo: String,
    rev: String,
    files: Vec<NeuralFile>,
}

#[derive(Debug, Deserialize)]
struct NeuralFile {
    path: String,
    size: u64,
    sha256: String,
}

impl Neural {
    fn remotes(&self) -> Vec<Remote> {
        let folder = fetch::root().join("voices").join("piper");
        self.files
            .iter()
            .map(|f| Remote {
                url: format!("https://huggingface.co/{}/resolve/{}/{}", self.repo, self.rev, f.path),
                dest: folder.join(f.path.rsplit('/').next().unwrap_or(&f.path)),
                size: f.size,
                sha256: f.sha256.clone(),
            })
            .collect()
    }

    fn installed(&self) -> bool {
        piper_exe().is_file() && self.remotes().iter().all(Remote::present)
    }

    fn download_size(&self) -> u64 {
        let engine = if piper_exe().is_file() { 0 } else { PIPER_SIZE };
        engine + fetch::missing_bytes(&self.remotes())
    }
}

fn catalogue() -> &'static [Neural] {
    #[derive(Deserialize)]
    struct Manifest {
        voices: Vec<Neural>,
    }
    static VOICES: OnceLock<Vec<Neural>> = OnceLock::new();
    VOICES.get_or_init(|| serde_json::from_str::<Manifest>(include_str!("packs.json")).map(|m| m.voices).unwrap_or_default())
}

fn neural(id: &str) -> Result<&'static Neural> {
    let id = id.strip_prefix("piper:").unwrap_or(id);
    catalogue().iter().find(|v| v.id == id).ok_or_else(|| err!("That voice isn't one Toolshed can download."))
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Engine {
    Windows,
    Sapi,
    Piper,
}

#[derive(Debug, Clone)]
struct Voice {
    /// `win:`, `sapi:` or `piper:` and the engine's own id.
    id: String,
    name: String,
    language: String,
    engine: Engine,
    installed: bool,
    size: u64,
    license: String,
}

impl Voice {
    fn to_json(&self) -> Value {
        json!({
            "id": self.id,
            "name": self.name,
            "language": self.language,
            "languageName": language_name(&self.language),
            "engine": match self.engine { Engine::Windows => "windows", Engine::Sapi => "sapi", Engine::Piper => "neural" },
            "installed": self.installed,
            "size": if self.installed { String::new() } else { format_bytes(self.size) },
            "license": self.license,
            // The first neural voice also brings the Piper program that runs it.
            "engineNeeded": self.engine == Engine::Piper && !piper_exe().is_file(),
        })
    }

    fn key(&self) -> &str {
        self.id.split_once(':').map_or(&self.id, |(_, key)| key)
    }
}

fn language_name(tag: &str) -> String {
    windows::Globalization::Language::CreateLanguage(&HSTRING::from(tag))
        .and_then(|l| l.DisplayName())
        .map(|n| n.to_string())
        .unwrap_or_else(|_| tag.to_string())
}

fn user_locale() -> String {
    let mut name = [0u16; 85];
    // SAFETY: the buffer has the documented maximum length.
    let len = unsafe { GetUserDefaultLocaleName(&mut name) };
    if len > 1 {
        String::from_utf16_lossy(&name[..len as usize - 1])
    } else {
        "en-US".into()
    }
}

fn primary(tag: &str) -> &str {
    tag.split(['-', '_']).next().unwrap_or(tag)
}

fn windows_voices() -> windows::core::Result<Vec<Voice>> {
    let mut out = Vec::new();
    for voice in SpeechSynthesizer::AllVoices()? {
        out.push(Voice {
            id: format!("win:{}", voice.Id()?),
            name: voice.DisplayName()?.to_string(),
            language: voice.Language()?.to_string(),
            engine: Engine::Windows,
            installed: true,
            size: 0,
            license: String::new(),
        });
    }
    Ok(out)
}

/// Every voice, the user's language first, then installed ones, then by language and name.
fn voices() -> Vec<Voice> {
    let mut out = windows_voices().unwrap_or_default();
    // Third-party voices often register only with SAPI 5. Windows' own "Desktop" voices are the
    // same people again, so they are left out.
    for voice in on_com_thread(sapi_voices).unwrap_or_default() {
        if !out.iter().any(|v| v.name == voice.name.trim_end_matches(" Desktop")) {
            out.push(voice);
        }
    }
    out.extend(catalogue().iter().map(|v| Voice {
        id: format!("piper:{}", v.id),
        name: format!("{} (neural)", v.name),
        language: v.language.clone(),
        engine: Engine::Piper,
        installed: v.installed(),
        size: v.download_size(),
        license: v.license.clone(),
    }));
    let locale = user_locale();
    out.sort_by_key(|v| {
        (primary(&v.language) != primary(&locale), !v.installed, v.language.clone(), v.name.clone())
    });
    out
}

/// The voice Windows is set to, if it speaks the user's language; otherwise the first that does.
fn default_voice(voices: &[Voice]) -> Option<&Voice> {
    let locale = user_locale();
    let windows_default = SpeechSynthesizer::DefaultVoice().and_then(|v| v.Id()).map(|id| format!("win:{id}")).ok();
    let speaks = |v: &&Voice| v.installed && primary(&v.language) == primary(&locale);
    voices
        .iter()
        .filter(speaks)
        .find(|v| Some(&v.id) == windows_default.as_ref())
        .or_else(|| voices.iter().find(speaks))
        .or_else(|| voices.iter().find(|v| Some(&v.id) == windows_default.as_ref()))
        .or_else(|| voices.iter().find(|v| v.installed))
}

fn choose(id: &str) -> Result<Voice> {
    let voices = voices();
    let found = if id.is_empty() { default_voice(&voices) } else { voices.iter().find(|v| v.id == id) };
    let Some(voice) = found else {
        bail!("That voice isn't available. Add voices in Settings → Time & language → Speech.");
    };
    if !voice.installed {
        bail!("Download the {} voice before using it.", voice.name);
    }
    Ok(voice.clone())
}

// Piper

fn piper_home() -> PathBuf {
    fetch::root().join("runtime").join(PIPER_DIR)
}

fn piper_exe() -> PathBuf {
    piper_home().join("piper").join("piper.exe")
}

fn config_stem(path: &Path) -> &str {
    let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("config.onnx.json");
    name.strip_suffix(".onnx.json").unwrap_or(name)
}

fn compat_config_path(config_dest: &Path, sha256: &str) -> PathBuf {
    let tag = &sha256[..sha256.len().min(8)];
    config_dest.with_file_name(format!("{}.{tag}.piper.json", config_stem(config_dest)))
}

fn remove_compat_configs(dir: &Path, stem: &str, keep: Option<&Path>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let prefix = format!("{stem}.");
    for entry in entries.flatten() {
        let path = entry.path();
        if keep.is_some_and(|k| k == path) {
            continue;
        }
        let Some(name) = path.file_name().and_then(|s| s.to_str()) else { continue };
        if name.starts_with(&prefix) && name.ends_with(".piper.json") {
            let _ = std::fs::remove_file(&path);
        }
    }
}

/// Removes `phoneme_id_map` keys longer than one Unicode scalar value, which Piper 2023.11.14-2
/// rejects. Returns `None` when the map already has only single-codepoint keys.
pub fn strip_multichar_phonemes(raw: &[u8]) -> Result<Option<Vec<u8>>> {
    let mut doc: Value = serde_json::from_slice(raw)
        .map_err(|e| err!("The voice configuration couldn't be read: {e}"))?;
    let Some(map) = doc.get_mut("phoneme_id_map").and_then(Value::as_object_mut) else {
        return Ok(None);
    };
    let before = map.len();
    map.retain(|k, _| k.chars().count() <= 1);
    if map.len() == before {
        return Ok(None);
    }
    Ok(Some(serde_json::to_vec(&doc)?))
}

/// Verifies `config_remote` against its pinned hash and writes a Piper-compatible copy when its
/// `phoneme_id_map` contains multi-codepoint keys.
pub fn ensure_compat_config(config_remote: &Remote) -> Result<Option<PathBuf>> {
    let compat = compat_config_path(&config_remote.dest, &config_remote.sha256);
    if compat.is_file() {
        return Ok(Some(compat));
    }
    fetch::verify(config_remote)?;
    let raw = std::fs::read(&config_remote.dest)?;
    let stem = config_stem(&config_remote.dest);
    let folder = config_remote.dest.parent();
    let Some(filtered) = strip_multichar_phonemes(&raw)? else {
        if let Some(dir) = folder {
            remove_compat_configs(dir, stem, None);
        }
        return Ok(None);
    };
    if let Some(dir) = folder {
        remove_compat_configs(dir, stem, Some(&compat));
    }
    let part = fetch::part_path(&compat);
    let written = std::fs::write(&part, &filtered).and_then(|()| std::fs::rename(&part, &compat));
    if let Err(e) = written {
        let _ = std::fs::remove_file(&part);
        return Err(e.into());
    }
    Ok(Some(compat))
}

fn download(ctx: &Ctx, voice: &Neural) -> Result<()> {
    let files = voice.remotes();
    // An existing file with the right size could still be from another pin or corrupt; check its
    // hash before skipping it, and let `fetch::download` re-fetch anything `verify` removes.
    for file in files.iter().filter(|f| f.present()) {
        if let Err(e) = fetch::verify(file) {
            if file.dest.exists() {
                return Err(e);
            }
        }
    }
    if let Some(cfg) = files.iter().find(|r| r.dest.to_string_lossy().ends_with(".onnx.json")) {
        if let Some(dir) = cfg.dest.parent() {
            remove_compat_configs(dir, config_stem(&cfg.dest), None);
        }
    }
    let engine = if piper_exe().is_file() { 0 } else { PIPER_SIZE };
    let split = engine as f64 / (engine + fetch::missing_bytes(&files)).max(1) as f64;
    if engine > 0 {
        let home = piper_home();
        let runtime = fetch::root().join("runtime");
        let archive = runtime.join("piper_windows_amd64.zip");
        let remote = Remote { url: PIPER_URL.into(), dest: archive.clone(), size: PIPER_SIZE, sha256: PIPER_SHA256.into() };
        fetch::download(&ctx.slice(0.0, split), std::slice::from_ref(&remote))?;
        fetch::verify(&remote)?;
        // Unpacked beside the final folder and renamed, so a half-unpacked engine is never used.
        let partial = runtime.join(format!("{PIPER_DIR}.partial"));
        let _ = std::fs::remove_dir_all(&partial);
        let unpacked = fetch::unzip(&archive, |name| Some(partial.join(name)));
        let _ = std::fs::remove_file(&archive);
        if let Err(e) = unpacked {
            let _ = std::fs::remove_dir_all(&partial);
            return Err(e);
        }
        let _ = std::fs::remove_dir_all(&home);
        std::fs::rename(&partial, &home)?;
    }
    fetch::download(&ctx.slice(split, 1.0), &files)?;
    if let Some(cfg) = files.iter().find(|r| r.dest.to_string_lossy().ends_with(".onnx.json")) {
        ensure_compat_config(cfg)?;
    }
    Ok(())
}

/// Piper treats every input line as its own recording, so the text goes in as one line, with a
/// full stop where a line ended without punctuation to keep the pause.
fn one_line(text: &str) -> String {
    let mut out = String::new();
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(line);
        if line.chars().next_back().is_some_and(char::is_alphanumeric) {
            out.push('.');
        }
    }
    out
}

fn piper_wav(stop: &dyn Fn() -> bool, voice: &Voice, text: &str, rate: f64) -> Result<Vec<u8>> {
    let neural = neural(&voice.id)?;
    let remotes = neural.remotes();
    let model = remotes.iter().map(|r| &r.dest).find(|p| paths::extension(p) == "onnx").cloned();
    let model = model.ok_or_else(|| err!("That voice has no model file."))?;
    let folder = model.parent().ok_or_else(|| err!("That voice has no model file."))?.to_path_buf();
    let config = remotes
        .iter()
        .find(|r| r.dest.to_string_lossy().ends_with(".onnx.json"))
        .map(ensure_compat_config)
        .transpose()?
        .flatten();
    // Piper reads its arguments in the system code page, so it gets plain file names relative to
    // the voices folder rather than paths that may contain other characters.
    static TAKE: AtomicU64 = AtomicU64::new(0);
    let out = format!(".take-{}-{}.wav", std::process::id(), TAKE.fetch_add(1, Ordering::Relaxed));
    let mut command = shell::command(piper_exe());
    command.current_dir(&folder).arg("--model").arg(paths::name(&model));
    if let Some(cfg) = &config {
        command.arg("--config").arg(paths::name(cfg));
    }
    let mut child = command
        .arg("--output_file")
        .arg(&out)
        .arg("--length_scale")
        .arg(format!("{:.3}", 1.0 / rate))
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| err!("Couldn't start the neural voice: {e}"))?;
    // Written from another thread: a long text can fill the pipe before Piper reads it.
    let mut stdin = child.stdin.take().ok_or_else(|| err!("Couldn't start the neural voice."))?;
    let line = one_line(text);
    let writer = std::thread::spawn(move || {
        let _ = writeln!(stdin, "{line}");
    });
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if stop() {
            let _ = child.kill();
            let _ = child.wait();
            let _ = std::fs::remove_file(folder.join(&out));
            return Err(ToolError::cancelled());
        }
        std::thread::sleep(Duration::from_millis(30));
    };
    let _ = writer.join();
    let bytes = std::fs::read(folder.join(&out));
    let _ = std::fs::remove_file(folder.join(&out));
    match bytes {
        Ok(bytes) if status.success() && bytes.len() > 44 => Ok(bytes),
        _ => bail!("The neural voice couldn't read this text."),
    }
}

// Windows voices

fn stream_bytes(stream: &IRandomAccessStream) -> windows::core::Result<Vec<u8>> {
    let size = stream.Size()? as u32;
    let reader = DataReader::CreateDataReader(&stream.GetInputStreamAt(0)?)?;
    reader.LoadAsync(size)?.get()?;
    let mut bytes = vec![0u8; size as usize];
    reader.ReadBytes(&mut bytes)?;
    Ok(bytes)
}

fn memory_stream(bytes: &[u8]) -> windows::core::Result<InMemoryRandomAccessStream> {
    let stream = InMemoryRandomAccessStream::new()?;
    let writer = DataWriter::CreateDataWriter(&stream.GetOutputStreamAt(0)?)?;
    writer.WriteBytes(bytes)?;
    writer.StoreAsync()?.get()?;
    writer.DetachStream()?;
    stream.Seek(0)?;
    Ok(stream)
}

fn winrt_wav(voice: &Voice, text: &str, rate: f64) -> windows::core::Result<Vec<u8>> {
    let synth = SpeechSynthesizer::new()?;
    let all = SpeechSynthesizer::AllVoices()?;
    let chosen: Option<VoiceInformation> = all.into_iter().find(|v| v.Id().is_ok_and(|id| id == voice.key()));
    if let Some(info) = chosen {
        synth.SetVoice(&info)?;
    }
    synth.Options()?.SetSpeakingRate(rate)?;
    let stream = synth.SynthesizeTextToStreamAsync(&HSTRING::from(text))?.get()?;
    stream_bytes(&stream.cast()?)
}

// SAPI 5 voices

fn on_com_thread<T: Send>(work: impl FnOnce() -> windows::core::Result<T> + Send) -> Result<T> {
    std::thread::scope(|scope| {
        scope
            .spawn(|| {
                // SAFETY: this thread is ours; COM is initialized and torn down on it.
                unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.ok()?;
                let result = work();
                unsafe { CoUninitialize() };
                result
            })
            .join()
            .map_err(|_| err!("The speech engine stopped unexpectedly."))?
            .map_err(|e| err!("The speech engine reported a problem: {}", e.message()))
    })
}

/// Copies and frees a string COM allocated.
fn take(text: PWSTR) -> String {
    // SAFETY: a null-terminated string from SAPI, freed once.
    unsafe {
        let owned = text.to_string().unwrap_or_default();
        CoTaskMemFree(Some(text.0 as *const _));
        owned
    }
}

fn sapi_tokens() -> windows::core::Result<Vec<ISpObjectToken>> {
    // SAFETY: plain COM calls on an initialized thread.
    unsafe {
        let category: ISpObjectTokenCategory = CoCreateInstance(&SpObjectTokenCategory, None, CLSCTX_ALL)?;
        category.SetId(SPCAT_VOICES, false)?;
        let list = category.EnumTokens(PCWSTR::null(), PCWSTR::null())?;
        let mut count = 0;
        list.GetCount(&mut count)?;
        (0..count).map(|i| list.Item(i)).collect()
    }
}

fn locale_of(lcid_hex: &str) -> String {
    let first = lcid_hex.split(';').next().unwrap_or("");
    let lcid = u32::from_str_radix(first, 16).unwrap_or(0);
    let mut name = [0u16; 85];
    // SAFETY: the buffer has the documented maximum length.
    let len = unsafe { LCIDToLocaleName(lcid, Some(&mut name), 0) };
    if lcid != 0 && len > 1 {
        String::from_utf16_lossy(&name[..len as usize - 1])
    } else {
        String::new()
    }
}

fn sapi_voices() -> windows::core::Result<Vec<Voice>> {
    let mut out = Vec::new();
    for token in sapi_tokens()? {
        // SAFETY: plain COM calls; returned strings are freed by `take`.
        unsafe {
            let id = take(token.GetId()?);
            let Ok(attributes) = token.OpenKey(w!("Attributes")) else { continue };
            let read = |key: PCWSTR| attributes.GetStringValue(key).map(take).unwrap_or_default();
            let name = read(w!("Name"));
            if name.is_empty() {
                continue;
            }
            out.push(Voice {
                id: format!("sapi:{id}"),
                name,
                language: locale_of(&read(w!("Language"))),
                engine: Engine::Sapi,
                installed: true,
                size: 0,
                license: String::new(),
            });
        }
    }
    Ok(out)
}

/// The GUID that tells `ISpStream` its format is a `WAVEFORMATEX` (`SPDFID_WaveFormatEx`).
const WAVE_FORMAT: GUID = GUID::from_u128(0xc31adbae_527f_4ff5_a230_f62bb61ff70c);

fn sapi_wav(voice: &Voice, text: &str, rate: f64) -> Result<Vec<u8>> {
    let scratch = paths::temp_dir()?;
    let file = scratch.join("speech.wav");
    let wide = HSTRING::from(file.as_os_str());
    let spoken = on_com_thread(|| {
        let token = sapi_tokens()?.into_iter().find(|t| {
            // SAFETY: the returned string is freed by `take`.
            unsafe { t.GetId() }.map(take).is_ok_and(|id| id == voice.key())
        });
        // SAFETY: plain COM calls on an initialized thread; the format outlives the call.
        unsafe {
            let speaker: ISpVoice = CoCreateInstance(&SpVoice, None, CLSCTX_ALL)?;
            if let Some(token) = &token {
                speaker.SetVoice(token)?;
            }
            // SAPI's rate runs −10…10, where 10 is three times normal speed.
            speaker.SetRate((10.0 * rate.ln() / 3f64.ln()).round() as i32)?;
            let format = WAVEFORMATEX {
                wFormatTag: WAVE_FORMAT_PCM as u16,
                nChannels: 1,
                nSamplesPerSec: 22050,
                nAvgBytesPerSec: 44100,
                nBlockAlign: 2,
                wBitsPerSample: 16,
                cbSize: 0,
            };
            let stream: ISpStream = CoCreateInstance(&SpStream, None, CLSCTX_ALL)?;
            stream.BindToFile(&wide, SPFM_CREATE_ALWAYS, Some(&WAVE_FORMAT), Some(&format), 0)?;
            speaker.SetOutput(&stream, true)?;
            speaker.Speak(&HSTRING::from(text), SPF_IS_NOT_XML.0 as u32, None)?;
            stream.Close()
        }
    })
    .and_then(|()| Ok(std::fs::read(&file)?));
    let _ = std::fs::remove_dir_all(&scratch);
    spoken
}

/// The text as a WAV recording.
fn synthesize(stop: &dyn Fn() -> bool, voice: &Voice, text: &str, rate: f64) -> Result<Vec<u8>> {
    match voice.engine {
        Engine::Windows => winrt_wav(voice, text, rate).map_err(|e| err!("Windows couldn't read this with {}: {}", voice.name, e.message())),
        Engine::Sapi => sapi_wav(voice, text, rate),
        Engine::Piper => piper_wav(stop, voice, text, rate),
    }
}

/// Length of a PCM WAV recording in seconds.
pub fn wav_seconds(wav: &[u8]) -> f64 {
    let mut at = 12;
    let mut per_second = 0u32;
    while at + 8 <= wav.len() {
        let size = u32::from_le_bytes([wav[at + 4], wav[at + 5], wav[at + 6], wav[at + 7]]) as usize;
        let body = at + 8;
        match &wav[at..at + 4] {
            b"fmt " if body + 12 <= wav.len() => {
                per_second = u32::from_le_bytes([wav[body + 8], wav[body + 9], wav[body + 10], wav[body + 11]]);
            }
            b"data" if per_second > 0 => {
                return size.min(wav.len() - body) as f64 / f64::from(per_second);
            }
            _ => {}
        }
        at = body.saturating_add(size).saturating_add(size % 2);
    }
    0.0
}

/// Sentences grouped into pieces, so reading starts before the whole text has been synthesized.
/// Returns byte ranges of `text`. The first piece is short to start sooner.
pub fn chunks(text: &str) -> Vec<(usize, usize)> {
    const LONGEST: usize = 900;
    let mut sentences = Vec::new();
    for (start, sentence) in text.split_sentence_bound_indices() {
        let mut from = 0;
        while sentence.len() - from > LONGEST {
            let mut cut = from + LONGEST;
            while !sentence.is_char_boundary(cut) {
                cut -= 1;
            }
            cut = sentence[from..cut].rfind(char::is_whitespace).map_or(cut, |i| from + i + 1);
            sentences.push((start + from, start + cut));
            from = cut;
        }
        sentences.push((start + from, start + sentence.len()));
    }
    let mut out: Vec<(usize, usize)> = Vec::new();
    for (start, end) in sentences {
        let limit = if out.len() <= 1 { 200 } else { 500 };
        match out.last_mut() {
            Some(last) if end - last.0 <= limit => last.1 = end,
            _ => out.push((start, end)),
        }
    }
    out.retain(|&(a, b)| text[a..b].chars().any(char::is_alphanumeric));
    out
}

/// Bumped by `stop`; a reading ends when it changes.
static STOP: AtomicU64 = AtomicU64::new(0);

/// Plays one recording. Returns false if stopped.
fn play(player: &MediaPlayer, wav: &[u8], stop: &dyn Fn() -> bool) -> windows::core::Result<bool> {
    let stream = memory_stream(wav)?;
    let (done, ended) = mpsc::channel::<bool>();
    let failed = done.clone();
    let on_end = player.MediaEnded(&TypedEventHandler::new(move |_, _| {
        let _ = done.send(true);
        Ok(())
    }))?;
    let on_fail = player.MediaFailed(&TypedEventHandler::new(move |_, _| {
        let _ = failed.send(false);
        Ok(())
    }))?;
    player.SetSource(&MediaSource::CreateFromStream(&stream, h!("audio/wav"))?)?;
    player.Play()?;
    let deadline = Instant::now() + Duration::from_secs_f64(wav_seconds(wav) + 5.0);
    let outcome = loop {
        if stop() {
            player.Pause()?;
            break Ok(false);
        }
        match ended.recv_timeout(Duration::from_millis(40)) {
            Ok(true) => break Ok(true),
            Ok(false) => break Err(windows::core::Error::new(windows::core::HRESULT(0x8000_4005_u32 as i32), "playback failed")),
            Err(_) if Instant::now() > deadline => break Ok(true),
            Err(_) => {}
        }
    };
    player.RemoveMediaEnded(on_end)?;
    player.RemoveMediaFailed(on_fail)?;
    outcome
}

fn speak(ctx: &Ctx, text: &str, voice: &Voice, rate: f64, volume: f64) -> Result<bool> {
    let pieces = chunks(text);
    if pieces.is_empty() {
        bail!("Type some text to read first.");
    }
    // A new reading replaces the one in progress.
    let mine = STOP.fetch_add(1, Ordering::SeqCst) + 1;
    let cancel = ctx.cancel_flag();
    let stopped = move || STOP.load(Ordering::SeqCst) != mine || cancel.load(Ordering::Relaxed);
    let playback = |e: windows::core::Error| err!("Couldn't play the speech: {}", e.message());
    let player = MediaPlayer::new().map_err(playback)?;
    player.SetVolume(volume).map_err(playback)?;
    if let Ok(manager) = player.CommandManager() {
        let _ = manager.SetIsEnabled(false);
    }
    let result = std::thread::scope(|scope| {
        // One piece ahead: the next is synthesized while this one plays.
        let (ready, next) = mpsc::sync_channel::<(usize, Result<Vec<u8>>)>(1);
        let (pieces_ref, stopped_ref) = (&pieces, &stopped);
        scope.spawn(move || {
            for (i, &(a, b)) in pieces_ref.iter().enumerate() {
                if stopped_ref() {
                    break;
                }
                let wav = synthesize(stopped_ref, voice, &text[a..b], rate);
                let failed = wav.is_err();
                if ready.send((i, wav)).is_err() || failed {
                    break;
                }
            }
        });
        let outcome = (|| {
            for (i, wav) in next.iter() {
                if stopped() {
                    return Ok(false);
                }
                let wav = wav?;
                let (a, b) = pieces[i];
                // The page highlights in characters (UTF-16 units, as JavaScript counts).
                let start = text[..a].encode_utf16().count();
                let end = start + text[a..b].encode_utf16().count();
                ctx.emit("speaking", json!({ "index": i, "total": pieces.len(), "start": start, "end": end }));
                if !play(&player, &wav, &stopped).map_err(playback)? {
                    return Ok(false);
                }
            }
            Ok(!stopped())
        })();
        drop(next);
        outcome
    });
    let _ = player.Close();
    match result {
        // Stopping is not an error, even when it interrupted a synthesis.
        Err(_) if stopped() => Ok(false),
        other => other,
    }
}

fn transcode(wav: &[u8], mp3: bool) -> windows::core::Result<Vec<u8>> {
    let input = memory_stream(wav)?;
    let output = InMemoryRandomAccessStream::new()?;
    let quality = AudioEncodingQuality::High;
    let profile = if mp3 { MediaEncodingProfile::CreateMp3(quality)? } else { MediaEncodingProfile::CreateM4a(quality)? };
    let audio = profile.Audio()?;
    audio.SetChannelCount(1)?;
    audio.SetSampleRate(44100)?;
    audio.SetBitrate(96_000)?;
    let prepared = MediaTranscoder::new()?.PrepareStreamTranscodeAsync(&input, &output, &profile)?.get()?;
    prepared.TranscodeAsync()?.get()?;
    stream_bytes(&output.cast()?)
}

/// Writes the reading to `out`. Returns its size and length.
fn save(ctx: &Ctx, text: &str, voice: &Voice, rate: f64, out: &Path) -> Result<(u64, f64)> {
    if !text.chars().any(char::is_alphanumeric) {
        bail!("Type some text to read first.");
    }
    let format = paths::extension(out);
    if !matches!(format.as_str(), "m4a" | "mp3" | "wav") {
        bail!("Save the audio as .m4a, .mp3 or .wav.");
    }
    let cancel = ctx.cancel_flag();
    let wav = synthesize(&move || cancel.load(Ordering::Relaxed), voice, text, rate)?;
    ctx.check()?;
    let seconds = wav_seconds(&wav);
    let data = match format.as_str() {
        "wav" => wav,
        other => transcode(&wav, other == "mp3").map_err(|e| {
            err!("Windows couldn't encode the {} file: {}. Save as .wav instead.", other.to_uppercase(), e.message())
        })?,
    };
    ctx.check()?;
    // Written beside the destination and renamed, so a failure never leaves half a file.
    let mut part = out.as_os_str().to_owned();
    part.push(".part");
    let part = PathBuf::from(part);
    let written = std::fs::write(&part, &data).and_then(|()| std::fs::rename(&part, out));
    if let Err(e) = written {
        let _ = std::fs::remove_file(&part);
        bail!("Couldn't save {}: {e}", paths::name(out));
    }
    Ok((data.len() as u64, seconds))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_multi_codepoint_phonemes_and_keeps_single_unicode() {
        let raw = br#"{
            "num_symbols": 256,
            "phoneme_id_map": {
                "a": [14],
                "\u0259": [56],
                "a\u026a": [161],
                "a\u028a": [162],
                "\u0254\u026a": [163],
                "e\u026a": [164],
                "o\u028a": [165]
            }
        }"#;
        let filtered = strip_multichar_phonemes(raw).unwrap().expect("expected stripped config");
        let parsed: Value = serde_json::from_slice(&filtered).unwrap();
        let map = parsed["phoneme_id_map"].as_object().unwrap();
        assert_eq!(map.len(), 2);
        assert_eq!(map["a"], json!([14]));
        assert_eq!(map["ə"], json!([56]));
        assert!(!map.contains_key("aɪ"));
        assert!(strip_multichar_phonemes(&filtered).unwrap().is_none());
    }

    #[test]
    fn compat_config_verifies_hash_and_replaces_stale_copy() {
        use sha2::{Digest, Sha256};

        let dir = std::env::temp_dir().join(format!("toolshed-piper-cfg-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let dest = dir.join("de_DE-thorsten-medium.onnx.json");
        let raw = br#"{"phoneme_id_map":{"a":[14],"\u0283":[33],"a\u026a":[161],"o\u028a":[165]}}"#;
        std::fs::write(&dest, raw).unwrap();
        let sha: String = Sha256::digest(raw).iter().map(|b| format!("{b:02x}")).collect();

        // A stale copy from an older pin must be cleaned up and never reused.
        let stale = dir.join("de_DE-thorsten-medium.00000000.piper.json");
        std::fs::write(&stale, b"{}").unwrap();

        // A hash mismatch must reject and delete the downloaded config before writing anything.
        let bad = Remote { url: String::new(), dest: dest.clone(), size: raw.len() as u64, sha256: "f".repeat(64) };
        assert!(ensure_compat_config(&bad).unwrap_err().message.contains("checksum"));
        assert!(!dest.exists());
        assert!(!compat_config_path(&dest, &bad.sha256).exists());

        // After re-writing the verified config (simulating recovery after an interrupted download),
        // the corrected copy is created without multi-codepoint keys and stale copies are removed.
        std::fs::write(&dest, raw).unwrap();
        let good = Remote { url: String::new(), dest: dest.clone(), size: raw.len() as u64, sha256: sha };
        let compat = ensure_compat_config(&good).unwrap().expect("compat config written");
        assert!(compat.is_file());
        assert!(!stale.exists());
        let doc: Value = serde_json::from_slice(&std::fs::read(&compat).unwrap()).unwrap();
        let map = doc["phoneme_id_map"].as_object().unwrap();
        assert_eq!(map.len(), 2);
        assert!(map.contains_key("ʃ"));
        assert!(!map.contains_key("aɪ"));
        assert!(!map.contains_key("oʊ"));
        // Idempotent across restarts.
        assert_eq!(ensure_compat_config(&good).unwrap().as_deref(), Some(compat.as_path()));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn piper_gets_one_line_with_pauses_kept() {
        assert_eq!(one_line("Title\n\n  First line.\nSecond, \nlast one "), "Title. First line. Second, last one.");
    }

    /// The SAPI 5 route, which the voice list only uses for voices Windows' newer API lacks.
    #[test]
    fn sapi_voice_reads_to_wav() {
        let Some(voice) = on_com_thread(sapi_voices).unwrap().into_iter().next() else {
            println!("skipped: no SAPI 5 voice is installed");
            return;
        };
        assert!(!voice.language.is_empty(), "{voice:?}");
        let wav = sapi_wav(&voice, "This is a test of the older speech engine.", 1.0).unwrap();
        let fast = sapi_wav(&voice, "This is a test of the older speech engine.", 2.0).unwrap();
        println!("{}: {:.2}s, at 2x {:.2}s", voice.name, wav_seconds(&wav), wav_seconds(&fast));
        assert!(wav_seconds(&wav) > 1.0 && wav_seconds(&fast) < wav_seconds(&wav));
    }
}

//! Translate, on this PC. Windows has no offline translation API, so this runs open models with
//! ONNX Runtime: Helsinki-NLP's OPUS-MT (Apache 2.0, about 120 MB per direction) for most pairs,
//! and Meta's M2M100 418M (MIT, about 640 MB, every pair at once) for the ones OPUS-MT has no
//! compact model for. The language of the text is detected by Windows itself. Models are
//! downloaded only when the user asks, and nothing typed ever leaves the PC.

use crate::fetch::{self, Remote};
use crate::spm::{language_token, SentencePieceBpe};
use ort::environment::Environment;
use ort::session::{builder::GraphOptimizationLevel, Session, SessionInputValue};
use ort::value::{DynValue, Tensor};
use serde::Deserialize;
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use tokenizers::Tokenizer;
use toolshed_kit::{bail, err, format_bytes, json, opt_str, Ctx, CustomUi, Opts, Result, TextOut, Ui, Value};
use unicode_normalization::UnicodeNormalization;
use unicode_segmentation::UnicodeSegmentation;

/// The languages the Mac's Translate offers.
pub const LANGUAGES: &[(&str, &str)] = &[
    ("ar", "Arabic"), ("zh", "Chinese"), ("nl", "Dutch"), ("en", "English"), ("fr", "French"), ("de", "German"), ("hi", "Hindi"),
    ("id", "Indonesian"), ("it", "Italian"), ("ja", "Japanese"), ("ko", "Korean"), ("pl", "Polish"), ("pt", "Portuguese"),
    ("ru", "Russian"), ("es", "Spanish"), ("th", "Thai"), ("tr", "Turkish"), ("uk", "Ukrainian"), ("vi", "Vietnamese"),
];

const ORT_VERSION: &str = "1.32.0";
const ORT_SIZE: u64 = 96_945_131;
const ORT_SHA256: &str = "aaa1d04fcf86bd31e84b90bc0cbde80e632bd0720dcc5d8ba05c4fe45c09d127";
const M2M: &str = "m2m100";
/// Hypotheses kept while decoding. OPUS-MT's own default is 4; M2M100 is large, so it gets 2.
const OPUS_BEAMS: usize = 4;
const M2M_BEAMS: usize = 2;
/// Loaded models kept ready (a pivot through English needs two).
const KEPT_LOADED: usize = 2;

// MARK: What can be downloaded

#[derive(Deserialize)]
struct Entry {
    path: String,
    size: u64,
    sha256: String,
}

#[derive(Deserialize)]
struct Pack {
    repo: String,
    rev: String,
    files: Vec<Entry>,
}

#[derive(Deserialize)]
struct Manifest {
    opus: BTreeMap<String, Pack>,
    m2m100: Pack,
}

fn manifest() -> &'static Manifest {
    static MANIFEST: OnceLock<Manifest> = OnceLock::new();
    // The file is part of the program, and a test reads it.
    MANIFEST.get_or_init(|| serde_json::from_str(include_str!("packs.json")).expect("packs.json"))
}

fn pack(id: &str) -> Option<&'static Pack> {
    if id == M2M {
        Some(&manifest().m2m100)
    } else {
        manifest().opus.get(id)
    }
}

fn pack_dir(id: &str) -> PathBuf {
    let folder = if id == M2M { "m2m100_418M".to_string() } else { format!("opus-mt-{id}") };
    fetch::root().join("models").join(folder)
}

fn pack_files(id: &str) -> Vec<Remote> {
    let Some(pack) = pack(id) else { return Vec::new() };
    pack.files
        .iter()
        .map(|f| Remote {
            url: format!("https://huggingface.co/{}/resolve/{}/{}", pack.repo, pack.rev, f.path),
            dest: pack_dir(id).join(f.path.rsplit('/').next().unwrap_or(&f.path)),
            size: f.size,
            sha256: f.sha256.clone(),
        })
        .collect()
}

fn runtime_dll() -> PathBuf {
    fetch::root().join("runtime").join(format!("onnxruntime-{ORT_VERSION}")).join("onnxruntime.dll")
}

fn runtime_archive() -> Remote {
    Remote {
        url: format!("https://github.com/microsoft/onnxruntime/releases/download/v{ORT_VERSION}/onnxruntime-win-x64-{ORT_VERSION}.zip"),
        dest: fetch::root().join("runtime").join(format!("onnxruntime-{ORT_VERSION}.zip")),
        size: ORT_SIZE,
        sha256: ORT_SHA256.into(),
    }
}

fn install_runtime(ctx: &Ctx) -> Result<()> {
    if runtime_dll().is_file() {
        return Ok(());
    }
    let archive = runtime_archive();
    fetch::download(ctx, std::slice::from_ref(&archive))?;
    fetch::verify(&archive)?;
    let folder = runtime_dll().parent().map(PathBuf::from).unwrap_or_default();
    // The DLL last: its presence is what marks the runtime as installed.
    for wanted in ["LICENSE", "ThirdPartyNotices.txt", "lib/onnxruntime_providers_shared.dll", "lib/onnxruntime.dll"] {
        fetch::unzip(&archive.dest, |name| {
            name.ends_with(&format!("/{wanted}")).then(|| folder.join(wanted.rsplit('/').next().unwrap_or(wanted)))
        })?;
    }
    let _ = std::fs::remove_file(&archive.dest);
    if !runtime_dll().is_file() {
        bail!("The translation engine's download didn't contain what was expected.");
    }
    Ok(())
}

// MARK: Which models a pair needs

#[derive(Debug, Clone, PartialEq)]
pub struct Step {
    /// A `packs.json` key ("en-es"), or "m2m100".
    pub pack: String,
    pub from: String,
    pub to: String,
}

pub fn known(code: &str) -> bool {
    LANGUAGES.iter().any(|(c, _)| *c == code)
}

pub fn language_name(code: &str) -> &str {
    LANGUAGES.iter().find(|(c, _)| *c == code).map_or(code, |(_, n)| n)
}

/// A direct OPUS-MT model, else two through English, else M2M100.
pub fn plan(from: &str, to: &str) -> Vec<Step> {
    let step = |pack: &str, from: &str, to: &str| Step { pack: pack.into(), from: from.into(), to: to.into() };
    if from == to {
        return Vec::new();
    }
    let has = |a: &str, b: &str| manifest().opus.contains_key(&format!("{a}-{b}"));
    if has(from, to) {
        return vec![step(&format!("{from}-{to}"), from, to)];
    }
    if from != "en" && to != "en" && has(from, "en") && has("en", to) {
        return vec![step(&format!("{from}-en"), from, "en"), step(&format!("en-{to}"), "en", to)];
    }
    vec![step(M2M, from, to)]
}

/// The files still to download for a pair: (what it is, bytes, licence).
pub fn downloads(steps: &[Step]) -> Vec<(String, u64, &'static str)> {
    let mut out = Vec::new();
    if steps.is_empty() {
        return out;
    }
    if !runtime_dll().is_file() {
        out.push(("Translation engine (ONNX Runtime)".to_string(), ORT_SIZE, "MIT"));
    }
    for step in steps {
        let bytes = fetch::missing_bytes(&pack_files(&step.pack));
        if bytes == 0 {
            continue;
        }
        let (name, license) = if step.pack == M2M {
            ("All-languages model (M2M100 418M)".to_string(), "MIT")
        } else {
            (format!("{} → {} (OPUS-MT)", language_name(&step.from), language_name(&step.to)),
             // Three of the models are published under CC BY 4.0 as well, which asks for credit.
             if matches!(step.pack.as_str(), "en-de" | "zh-en" | "ru-en") { "Apache 2.0, CC BY 4.0" } else { "Apache 2.0" })
        };
        if !out.iter().any(|(n, _, _)| *n == name) {
            out.push((name, bytes, license));
        }
    }
    out
}

pub fn download(ctx: &Ctx, steps: &[Step]) -> Result<()> {
    if steps.is_empty() {
        return Ok(());
    }
    let files: Vec<Remote> = steps.iter().flat_map(|s| pack_files(&s.pack)).collect();
    let models = fetch::missing_bytes(&files);
    let engine = if runtime_dll().is_file() { 0 } else { ORT_SIZE };
    let share = engine as f64 / (engine + models).max(1) as f64;
    install_runtime(&ctx.slice(0.0, share))?;
    fetch::download(&ctx.slice(share, 1.0), &files)?;
    ctx.progress(1.0);
    Ok(())
}

// MARK: The language of the text

/// Windows' own language detection (Extended Linguistic Services); offline.
#[cfg(windows)]
fn detected_codes(text: &str) -> windows::core::Result<Vec<String>> {
    use windows::Win32::Globalization::*;
    let mut guid = ELS_GUID_LANGUAGE_DETECTION;
    let options = MAPPING_ENUM_OPTIONS { Size: std::mem::size_of::<MAPPING_ENUM_OPTIONS>(), pGuid: &mut guid, ..Default::default() };
    let wide: Vec<u16> = text.encode_utf16().take(4000).collect();
    let mut codes = Vec::new();
    // SAFETY: the structures carry their sizes, the text outlives the call, and what Windows
    // allocates is read before it is freed.
    unsafe {
        let mut services = std::ptr::null_mut();
        let mut count = 0;
        MappingGetServices(Some(&options), &mut services, &mut count)?;
        if count > 0 {
            let mut bag = MAPPING_PROPERTY_BAG { Size: std::mem::size_of::<MAPPING_PROPERTY_BAG>(), ..Default::default() };
            let recognized = MappingRecognizeText(services, &wide, 0, None, &mut bag);
            if recognized.is_ok() && bag.dwRangesCount > 0 {
                let range = &*bag.prgResultRanges;
                // A list of language tags, each ending in NUL.
                let data = std::slice::from_raw_parts(range.pData as *const u16, range.dwDataSize as usize / 2);
                codes = data.split(|&c| c == 0).filter(|s| !s.is_empty()).map(String::from_utf16_lossy).collect();
            }
            if recognized.is_ok() {
                let _ = MappingFreePropertyBag(&bag);
            }
        }
        let _ = MappingFreeServices(services);
    }
    Ok(codes)
}

#[cfg(not(windows))]
fn detected_codes(_text: &str) -> std::result::Result<Vec<String>, std::fmt::Error> {
    Ok(Vec::new())
}

pub fn detect(text: &str) -> Option<&'static str> {
    if text.trim().is_empty() {
        return None;
    }
    detected_codes(text).ok()?.iter().find_map(|tag| {
        let primary = tag.split('-').next().unwrap_or(tag);
        LANGUAGES.iter().find(|(c, _)| *c == primary).map(|(c, _)| *c)
    })
}

/// The language Windows itself is shown in, if it is one we translate to.
fn system_language() -> &'static str {
    #[cfg(windows)]
    {
        let mut name = [0u16; 85];
        // SAFETY: the buffer has the documented maximum length.
        let len = unsafe { windows::Win32::Globalization::GetUserDefaultLocaleName(&mut name) };
        if len > 1 {
            let tag = String::from_utf16_lossy(&name[..len as usize - 1]);
            let primary = tag.split('-').next().unwrap_or("en").to_string();
            if let Some((code, _)) = LANGUAGES.iter().find(|(c, _)| *c == primary) {
                return code;
            }
        }
    }
    "en"
}

// MARK: Running a model

/// Text to token numbers and back.
enum Vocabulary {
    Opus(Box<Tokenizer>),
    M2m(Box<SentencePieceBpe>),
}

struct Model {
    encoder: Session,
    decoder: Session,
    vocabulary: Vocabulary,
    layers: usize,
    heads: usize,
    head_dim: usize,
    start: i64,
    eos: i64,
    /// Never produced (OPUS-MT uses its padding token to start, and must not emit it).
    banned: Option<i64>,
}

fn config_number(config: &Value, key: &str) -> Result<i64> {
    config[key].as_i64().ok_or_else(|| err!("The downloaded model's settings are missing {key}. Remove it and download it again."))
}

fn session(environment: &Environment, path: PathBuf) -> Result<Session> {
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4);
    // Hyper-threads don't help this kind of arithmetic.
    let threads = (threads / 2).clamp(1, 8);
    let fail = |e: String| err!("Couldn't load the translation model: {e}");
    let mut builder = Session::builder(environment)
        .map_err(|e| fail(e.to_string()))?
        .with_optimization_level(GraphOptimizationLevel::All)
        .map_err(|e| fail(e.to_string()))?
        .with_intra_threads(threads)
        .map_err(|e| fail(e.to_string()))?;
    builder.commit_from_file(path).map_err(|e| fail(e.to_string()))
}

/// ONNX Runtime allows one environment per process, so it is made once and kept.
fn runtime() -> Result<&'static Environment> {
    static STARTED: OnceLock<Environment> = OnceLock::new();
    static STARTING: Mutex<()> = Mutex::new(());
    let _one_at_a_time = STARTING.lock().unwrap_or_else(|e| e.into_inner());
    if STARTED.get().is_none() {
        if !runtime_dll().is_file() {
            bail!("The translation engine isn't downloaded yet.");
        }
        let environment = ort::init_from(runtime_dll())
            .map_err(|e| err!("Couldn't start the translation engine: {e}"))?
            .with_telemetry(false)
            .build()
            .map_err(|e| err!("Couldn't start the translation engine: {e}"))?;
        let _ = STARTED.set(environment);
    }
    STARTED.get().ok_or_else(|| err!("Couldn't start the translation engine."))
}

/// The converted vocabulary files have an empty "precompiled" normalizer that the tokenizer
/// library can't load; the text is normalized here instead (see `translate`).
fn tokenizer(path: &std::path::Path) -> Result<Tokenizer> {
    let mut json: Value = serde_json::from_slice(&std::fs::read(path)?)?;
    if json["normalizer"]["type"] == "Precompiled" && json["normalizer"]["precompiled_charsmap"].is_null() {
        json["normalizer"] = Value::Null;
    }
    Tokenizer::from_bytes(serde_json::to_vec(&json)?).map_err(|e| err!("Couldn't read the model's vocabulary: {e}"))
}

/// Models in memory, most recently used last.
static LOADED: Mutex<Vec<(String, Arc<Mutex<Model>>)>> = Mutex::new(Vec::new());

fn load(id: &str) -> Result<Arc<Mutex<Model>>> {
    let mut loaded = LOADED.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(at) = loaded.iter().position(|(name, _)| name == id) {
        let found = loaded.remove(at);
        let model = found.1.clone();
        loaded.push(found);
        return Ok(model);
    }
    if fetch::missing_bytes(&pack_files(id)) > 0 {
        bail!("This language isn't downloaded yet.");
    }
    let environment = runtime()?;
    let dir = pack_dir(id);
    let config: Value = serde_json::from_slice(&std::fs::read(dir.join("config.json"))?)?;
    let vocabulary = if id == M2M {
        Vocabulary::M2m(Box::new(SentencePieceBpe::load(&dir.join("sentencepiece.bpe.model"), &dir.join("vocab.json"))?))
    } else {
        Vocabulary::Opus(Box::new(tokenizer(&dir.join("tokenizer.json"))?))
    };
    let heads = config_number(&config, "decoder_attention_heads")? as usize;
    let model = Model {
        encoder: session(environment, dir.join("encoder_model_quantized.onnx"))?,
        decoder: session(environment, dir.join("decoder_model_merged_quantized.onnx"))?,
        vocabulary,
        layers: config_number(&config, "decoder_layers")? as usize,
        heads,
        head_dim: config_number(&config, "d_model")? as usize / heads.max(1),
        start: config_number(&config, "decoder_start_token_id")?,
        eos: config_number(&config, "eos_token_id")?,
        banned: (id != M2M).then(|| config["pad_token_id"].as_i64()).flatten(),
    };
    let model = Arc::new(Mutex::new(model));
    if loaded.len() >= KEPT_LOADED {
        loaded.remove(0);
    }
    loaded.push((id.to_string(), model.clone()));
    Ok(model)
}

fn tensor<T: ort::value::PrimitiveTensorElementType + std::fmt::Debug + Clone + 'static>(
    shape: Vec<i64>,
    data: Vec<T>,
) -> Result<Tensor<T>> {
    Tensor::from_array((shape, data)).map_err(|e| err!("Translation failed: {e}"))
}

struct Beam {
    tokens: Vec<i64>,
    score: f32,
}

/// The best `n` next tokens of one beam, with their log probabilities.
fn best(logits: &[f32], banned: Option<i64>, n: usize) -> Vec<(i64, f32)> {
    let mut top: Vec<(i64, f32)> = Vec::with_capacity(n + 1);
    let max = logits.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let mut sum = 0.0f64;
    for (i, &v) in logits.iter().enumerate() {
        if Some(i as i64) == banned {
            continue;
        }
        sum += f64::from((v - max).exp());
        if top.len() < n || v > top[top.len() - 1].1 {
            let at = top.partition_point(|&(_, t)| t >= v);
            top.insert(at, (i as i64, v));
            top.truncate(n);
        }
    }
    let norm = max + sum.ln() as f32;
    top.into_iter().map(|(id, v)| (id, v - norm)).collect()
}

impl Model {
    /// Beam search over the model's cached decoder.
    fn generate(&mut self, ctx: &Ctx, source: &[i64], forced_first: Option<i64>, beams: usize) -> Result<Vec<i64>> {
        let fail = |e: ort::Error| err!("Translation failed: {e}");
        let len = source.len() as i64;
        let encoded = self
            .encoder
            .run(ort::inputs![
                "input_ids" => tensor(vec![1, len], source.to_vec())?,
                "attention_mask" => tensor(vec![1, len], vec![1i64; source.len()])?,
            ])
            .map_err(fail)?;
        let (shape, hidden) = encoded["last_hidden_state"].try_extract_tensor::<f32>().map_err(fail)?;
        let width = shape[shape.len() - 1];
        let states = tensor(vec![beams as i64, len, width], hidden.repeat(beams))?;
        let mask = tensor(vec![beams as i64, len], vec![1i64; source.len() * beams])?;
        drop(encoded);

        let (layers, heads, head_dim) = (self.layers, self.heads as i64, self.head_dim as i64);
        // Per layer: the decoder's own keys and values, reordered as beams are kept or dropped.
        let mut past: Vec<(i64, Vec<f32>)> = vec![(0, Vec::new()); layers * 2];
        // The attention over the source never changes after the first step.
        let mut cross: Vec<DynValue> = Vec::new();
        let mut running: Vec<Beam> =
            (0..beams).map(|i| Beam { tokens: vec![self.start], score: if i == 0 { 0.0 } else { f32::NEG_INFINITY } }).collect();
        let mut finished: Vec<(f32, Vec<i64>)> = Vec::new();
        let limit = (source.len() * 3 + 20).min(400);

        for step in 0..limit {
            ctx.check()?;
            let first = step == 0;
            let ids: Vec<i64> = running.iter().map(|b| b.tokens[b.tokens.len() - 1]).collect();
            let mut inputs: Vec<(Cow<str>, SessionInputValue)> = vec![
                ("input_ids".into(), tensor(vec![beams as i64, 1], ids)?.into()),
                ("encoder_hidden_states".into(), (&states).into()),
                ("encoder_attention_mask".into(), (&mask).into()),
                ("use_cache_branch".into(), tensor(vec![1], vec![!first])?.into()),
            ];
            for layer in 0..layers {
                for (part, kind) in ["key", "value"].into_iter().enumerate() {
                    let (cached, data) = &past[layer * 2 + part];
                    let own = tensor(vec![beams as i64, heads, *cached, head_dim], data.clone())?;
                    inputs.push((format!("past_key_values.{layer}.decoder.{kind}").into(), own.into()));
                    let name = format!("past_key_values.{layer}.encoder.{kind}").into();
                    if first {
                        let empty = tensor(vec![beams as i64, heads, 0, head_dim], Vec::<f32>::new())?;
                        inputs.push((name, empty.into()));
                    } else {
                        inputs.push((name, (&cross[layer * 2 + part]).into()));
                    }
                }
            }
            let mut out = self.decoder.run(inputs).map_err(fail)?;

            let (shape, logits) = out["logits"].try_extract_tensor::<f32>().map_err(fail)?;
            let (positions, vocabulary) = (shape[1] as usize, shape[2] as usize);
            let row = |beam: usize| &logits[(beam * positions + positions - 1) * vocabulary..][..vocabulary];

            // (score, beam it grew from, next token)
            let mut candidates: Vec<(f32, usize, i64)> = Vec::new();
            match forced_first {
                Some(token) if first => candidates.extend((0..beams).map(|i| (running[i].score, i, token))),
                _ => {
                    for (i, beam) in running.iter().enumerate() {
                        if beam.score.is_finite() {
                            candidates.extend(best(row(i), self.banned, beams * 2).into_iter().map(|(t, p)| (beam.score + p, i, t)));
                        }
                    }
                    candidates.sort_by(|a, b| b.0.total_cmp(&a.0));
                }
            }

            let mut next: Vec<Beam> = Vec::with_capacity(beams);
            let mut from: Vec<usize> = Vec::with_capacity(beams);
            for (rank, &(score, beam, token)) in candidates.iter().enumerate() {
                if token == self.eos {
                    if rank < beams {
                        // Longer hypotheses aren't penalized for being longer.
                        finished.push((score / running[beam].tokens.len() as f32, running[beam].tokens.clone()));
                    }
                } else {
                    let mut tokens = running[beam].tokens.clone();
                    tokens.push(token);
                    next.push(Beam { tokens, score });
                    from.push(beam);
                }
                if next.len() == beams {
                    break;
                }
            }
            if next.is_empty() {
                break;
            }
            // Dead beams still need a row in the batch.
            while next.len() < beams {
                next.push(Beam { tokens: next[0].tokens.clone(), score: f32::NEG_INFINITY });
                from.push(from[0]);
            }

            for layer in 0..layers {
                for (part, kind) in ["key", "value"].into_iter().enumerate() {
                    let at = layer * 2 + part;
                    let (shape, data) = out[format!("present.{layer}.decoder.{kind}").as_str()]
                        .try_extract_tensor::<f32>()
                        .map_err(fail)?;
                    let (cached, per_beam) = (shape[2], data.len() / beams);
                    let mut reordered = Vec::with_capacity(data.len());
                    for &b in &from {
                        reordered.extend_from_slice(&data[b * per_beam..][..per_beam]);
                    }
                    past[at] = (cached, reordered);
                }
            }
            if first {
                for layer in 0..layers {
                    for kind in ["key", "value"] {
                        let value = out
                            .remove(format!("present.{layer}.encoder.{kind}"))
                            .ok_or_else(|| err!("Translation failed: the model's output is incomplete."))?;
                        cross.push(value);
                    }
                }
            }
            running = next;

            if finished.len() >= beams {
                let worst_kept = {
                    finished.sort_by(|a, b| b.0.total_cmp(&a.0));
                    finished.truncate(beams);
                    finished[beams - 1].0
                };
                if running[0].score / running[0].tokens.len() as f32 <= worst_kept {
                    break;
                }
            }
            // A model stuck on one word.
            let t = &running[0].tokens;
            if t.len() > 12 && t[t.len() - 10..].windows(2).all(|w| w[0] == w[1]) {
                break;
            }
        }

        if finished.is_empty() {
            let b = &running[0];
            finished.push((b.score / b.tokens.len() as f32, b.tokens.clone()));
        }
        finished.sort_by(|a, b| b.0.total_cmp(&a.0));
        let mut tokens = finished.remove(0).1;
        tokens.remove(0); // the start token
        Ok(tokens)
    }

    fn encode(&self, step: &Step, sentence: &str) -> Result<Vec<i64>> {
        match &self.vocabulary {
            // The source language comes first, the end token last.
            Vocabulary::M2m(spm) => {
                let from = language_token(&step.from).ok_or_else(|| err!("This model has no language {}.", step.from))?;
                Ok(std::iter::once(from).chain(spm.encode(sentence)).chain([self.eos]).collect())
            }
            Vocabulary::Opus(tokenizer) => {
                // What SentencePiece's own normalizer would do: full-width letters and the like.
                let sentence: String = sentence.nfkc().collect();
                let encoding = tokenizer.encode(sentence, true).map_err(|e| err!("Couldn't read that text: {e}"))?;
                let mut ids: Vec<i64> = encoding.get_ids().iter().map(|&i| i64::from(i)).collect();
                // Some OPUS-MT models cover several languages and are told which one to write
                // by a token at the start (pt_br is the Brazilian Portuguese the Mac offers).
                let target = match step.pack.as_str() {
                    "en-zh" => Some(">>cmn_Hans<<"),
                    "en-ar" => Some(">>ara<<"),
                    "en-pt" => Some(">>pt_br<<"),
                    _ => None,
                };
                if let Some(token) = target {
                    let id = tokenizer.token_to_id(token).ok_or_else(|| err!("This model has no language {token}."))?;
                    ids.insert(0, i64::from(id));
                }
                Ok(ids)
            }
        }
    }

    fn decode(&self, ids: &[i64]) -> Result<String> {
        match &self.vocabulary {
            Vocabulary::M2m(spm) => Ok(spm.decode(ids)),
            Vocabulary::Opus(tokenizer) => {
                let ids: Vec<u32> = ids.iter().filter_map(|&i| u32::try_from(i).ok()).collect();
                let text = tokenizer.decode(&ids, true).map_err(|e| err!("Translation failed: {e}"))?;
                Ok(text.trim().to_string())
            }
        }
    }

    fn translate(&mut self, ctx: &Ctx, step: &Step, sentence: &str) -> Result<String> {
        let mut ids = self.encode(step, sentence)?;
        if ids.len() > 500 {
            ids.truncate(499);
            ids.push(self.eos);
        }
        let m2m = matches!(self.vocabulary, Vocabulary::M2m(_));
        let forced = if m2m { language_token(&step.to) } else { None };
        let out = self.generate(ctx, &ids, forced, if m2m { M2M_BEAMS } else { OPUS_BEAMS })?;
        self.decode(&out)
    }
}

// MARK: Translating

/// Sentences, with very long ones cut at spaces so they fit the model.
fn pieces(line: &str) -> Vec<String> {
    const LONGEST: usize = 600;
    let mut out = Vec::new();
    for sentence in line.split_sentence_bounds() {
        let mut current = String::new();
        for word in sentence.split_inclusive(char::is_whitespace) {
            if !current.is_empty() && current.len() + word.len() > LONGEST {
                out.push(std::mem::take(&mut current));
            }
            current.push_str(word);
            // Text without spaces (Chinese, Thai) is cut by length alone.
            while current.len() > LONGEST * 2 {
                let cut = (1..=LONGEST).rev().find(|&i| current.is_char_boundary(i)).unwrap_or(current.len());
                out.push(current.drain(..cut).collect());
            }
        }
        out.push(current);
    }
    out.retain(|s| !s.trim().is_empty());
    out
}

/// Translates line by line and sentence by sentence, keeping the line breaks.
pub fn translate(ctx: &Ctx, text: &str, from: &str, to: &str) -> Result<String> {
    if !known(from) || !known(to) {
        bail!("Choose two of the listed languages.");
    }
    let mut current = text.replace("\r\n", "\n");
    let steps = plan(from, to);
    let count = steps.len().max(1);
    for (number, step) in steps.iter().enumerate() {
        let model = load(&step.pack)?;
        let mut model = model.lock().unwrap_or_else(|e| e.into_inner());
        let lines: Vec<Vec<String>> = current.split('\n').map(pieces).collect();
        let total = lines.iter().map(Vec::len).sum::<usize>().max(1);
        let mut done = 0;
        let mut out = Vec::with_capacity(lines.len());
        for line in &lines {
            let mut translated = Vec::with_capacity(line.len());
            for sentence in line {
                // A line of punctuation or numbers needs no model.
                let result = if sentence.chars().any(char::is_alphabetic) {
                    model.translate(ctx, step, sentence.trim())?
                } else {
                    sentence.trim().to_string()
                };
                translated.push(result);
                done += 1;
                ctx.progress((number as f64 + done as f64 / total as f64) / count as f64);
            }
            out.push(translated.join(if matches!(step.to.as_str(), "zh" | "ja") { "" } else { " " }));
        }
        current = out.join("\n");
    }
    Ok(current)
}

// MARK: The page and the command line

struct Request {
    from: &'static str,
    to: &'static str,
    detected: bool,
}

fn code(value: &str) -> Option<&'static str> {
    LANGUAGES.iter().find(|(c, _)| *c == value).map(|(c, _)| *c)
}

/// `from` "" or "auto" detects the language; `to` defaults to Windows' own language.
fn request(args: &Value) -> Result<Request> {
    let to = match opt_str(args, "to") {
        "" => system_language(),
        other => code(other).ok_or_else(|| err!("Translate doesn't offer the language \"{other}\"."))?,
    };
    match opt_str(args, "from") {
        "" | "auto" => match detect(opt_str(args, "text")) {
            Some(from) => Ok(Request { from, to, detected: true }),
            None => bail!("Couldn't tell which language that is. Choose it under From."),
        },
        other => match code(other) {
            Some(from) => Ok(Request { from, to, detected: false }),
            None => bail!("Translate doesn't offer the language \"{other}\"."),
        },
    }
}

fn describe(request: &Request) -> Value {
    let missing = downloads(&plan(request.from, request.to));
    let total: u64 = missing.iter().map(|m| m.1).sum();
    json!({
        "from": request.from,
        "to": request.to,
        "detected": request.detected,
        "ready": missing.is_empty(),
        "bytes": total,
        "size": format_bytes(total),
        "downloads": missing.iter().map(|(name, bytes, license)| json!({ "name": name, "bytes": bytes, "license": license })).collect::<Vec<_>>(),
    })
}

fn installed() -> Vec<Value> {
    let mut ids: Vec<&str> = manifest().opus.keys().map(String::as_str).collect();
    ids.push(M2M);
    ids.into_iter()
        .filter_map(|id| {
            let files = pack_files(id);
            if fetch::missing_bytes(&files) > 0 {
                return None;
            }
            let name = match id.split_once('-') {
                Some((a, b)) => format!("{} → {}", language_name(a), language_name(b)),
                None => "All languages (M2M100)".into(),
            };
            let bytes: u64 = files.iter().map(|f| f.size).sum();
            Some(json!({ "pack": id, "name": name, "size": format_bytes(bytes) }))
        })
        .collect()
}

pub fn ui() -> Ui {
    CustomUi::new("translate").accepts(&["txt", "md"]).ui()
}

/// Actions: `languages`; `detect` {text}; `check` {from, to, text} → what would be downloaded;
/// `download` {from, to, text}; `translate` {from, to, text}; `installed`; `remove` {pack}.
pub fn call(ctx: &Ctx, action: &str, args: &Value) -> Result<Value> {
    match action {
        "languages" => Ok(json!({
            "languages": LANGUAGES.iter().map(|(c, n)| json!({ "code": c, "name": n })).collect::<Vec<_>>(),
            "default_target": system_language(),
        })),
        "detect" => {
            let found = detect(opt_str(args, "text"));
            Ok(json!({ "code": found, "name": found.map(language_name) }))
        }
        "check" => Ok(describe(&request(args)?)),
        "download" => {
            let wanted = request(args)?;
            download(ctx, &plan(wanted.from, wanted.to))?;
            Ok(describe(&wanted))
        }
        "translate" => {
            let text = opt_str(args, "text");
            if text.trim().is_empty() {
                return Ok(json!({ "ready": true, "text": "" }));
            }
            let wanted = request(args)?;
            let mut out = describe(&wanted);
            // Downloading is the user's call: say what's needed instead.
            if out["ready"] == true {
                out["text"] = json!(translate(ctx, text, wanted.from, wanted.to)?);
            }
            Ok(out)
        }
        "installed" => Ok(json!({ "packs": installed() })),
        "remove" => {
            let id = opt_str(args, "pack");
            if pack(id).is_none() {
                bail!("There's no model called {id}.");
            }
            LOADED.lock().unwrap_or_else(|e| e.into_inner()).retain(|(name, _)| name != id);
            for file in pack_files(id) {
                if file.dest.is_file() {
                    std::fs::remove_file(&file.dest).map_err(|e| err!("Couldn't remove it (is a translation running?): {e}"))?;
                }
            }
            let _ = std::fs::remove_dir(pack_dir(id));
            Ok(json!({ "packs": installed() }))
        }
        other => bail!("Unknown action {other}."),
    }
}

/// The command line's form. It never downloads.
pub fn run(input: &str, opts: &Opts) -> TextOut {
    if input.trim().is_empty() {
        return TextOut::default();
    }
    let mut args = opts.clone();
    if !args.is_object() {
        args = json!({});
    }
    args["text"] = json!(input);
    match call(&Ctx::silent(), "translate", &args) {
        Ok(v) if v["ready"] == true => TextOut::text(v["text"].as_str().unwrap_or("")),
        Ok(v) => TextOut::error(format!(
            "Download this language in Toolshed's Translate page first ({}).",
            v["size"].as_str().unwrap_or("")
        )),
        Err(e) => TextOut::error(e.message),
    }
}

//! The Transcribe page: recognize a recording, let the transcript be edited, and save it as .txt or
//! .srt. Port of `TranscribeTool` in `CreativeTools.swift`.

use crate::models;
use crate::speech::{self, Request};
use crate::subtitles::{self, Word};
use std::path::PathBuf;
use toolshed_kit::{bail, json, opt_bool, opt_path, opt_str, paths, Ctx, Result, Value};

/// The pieces of text that are matched up when retiming: words, and for Chinese and Japanese
/// (written without spaces) single characters, each keeping the punctuation after it.
fn tokens(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for word in text.split_whitespace() {
        let mut current = String::new();
        for c in word.chars() {
            let before = current.chars().rev().find(|p| p.is_alphanumeric());
            if c.is_alphanumeric() && before.is_some_and(|p| speech::unspaced(p) || speech::unspaced(c)) {
                out.push(std::mem::take(&mut current));
            }
            current.push(c);
        }
        out.push(current);
    }
    out
}

/// What two tokens are compared by: capitals and punctuation don't make a different word.
fn key(token: &str) -> String {
    let bare: String = token.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect();
    if bare.is_empty() {
        token.to_string()
    } else {
        bare
    }
}

/// Gives the edited transcript the original timings. Unchanged words keep theirs, new text takes
/// the timing of what it replaced, and insertions join the word before them. (The Mac matches
/// single characters, which can split an edited word between two cues.)
pub fn retimed(words: &[Word], edited: &str) -> Vec<Word> {
    if words.is_empty() {
        return Vec::new();
    }
    let old: Vec<(String, usize)> = words.iter().enumerate().flat_map(|(i, w)| tokens(&w.2).into_iter().map(move |t| (key(&t), i))).collect();
    let new = tokens(edited);
    let old_keys: Vec<&str> = old.iter().map(|o| o.0.as_str()).collect();
    let new_keys: Vec<String> = new.iter().map(|t| key(t)).collect();
    let new_keys: Vec<&str> = new_keys.iter().map(String::as_str).collect();
    let mut given: Vec<Vec<&str>> = vec![Vec::new(); words.len()];
    for op in similar::capture_diff_slices(similar::Algorithm::Myers, &old_keys, &new_keys) {
        let (from, to) = (op.old_range(), op.new_range());
        for (k, j) in to.clone().enumerate() {
            let word = if !from.is_empty() {
                old.get(from.start + k * from.len() / to.len()).map(|o| o.1)
            } else {
                // Inserted: with the word before, or the first one at the very start.
                old.get(from.start.saturating_sub(1)).map(|o| o.1)
            };
            if let Some(word) = word {
                given[word].push(&new[j]);
            }
        }
    }
    words
        .iter()
        .zip(given)
        .filter_map(|(w, parts)| (!parts.is_empty()).then(|| (w.0, w.1, speech::join(parts.into_iter()))))
        .collect()
}

fn words_json(words: &[Word]) -> Value {
    words.iter().map(|w| json!([w.0, w.1, w.2])).collect()
}

fn words_from(value: &Value) -> Vec<Word> {
    value
        .as_array()
        .map(|list| list.iter().filter_map(|w| Some((w.get(0)?.as_f64()?, w.get(1)?.as_f64()?, w.get(2)?.as_str()?.to_string()))).collect())
        .unwrap_or_default()
}

fn status(ctx: &Ctx) -> Value {
    let models: Vec<Value> = models::MODELS
        .iter()
        .map(|m| {
            json!({
                "id": m.id,
                "name": m.name,
                "file": m.file,
                "bytes": m.bytes,
                "size": toolshed_kit::format_bytes(m.bytes),
                "installed": models::installed(m).is_some(),
                "license": "MIT",
                "url": models::url(m),
            })
        })
        .collect();
    let whisper = speech::has_whisper(ctx);
    json!({
        "ffmpeg": toolshed_kit::ffmpeg::path().is_some(),
        "whisper": whisper,
        "models": models,
        "defaultModel": models::DEFAULT_MODEL,
        "modelsFolder": models::folder().to_string_lossy(),
        "languages": speech::LANGUAGES.iter().map(|(c, n)| json!({ "code": c, "name": n })).collect::<Vec<_>>(),
        "windowsLanguages": speech::windows_languages(ctx),
        "defaultLanguage": speech::whisper_language(""),
        "systemLanguage": speech::system_language(),
    })
}

fn source(args: &Value) -> Result<PathBuf> {
    match opt_path(args, "path").or_else(|| opt_path(args, "source")) {
        Some(p) => Ok(p),
        None => bail!("Choose a recording first."),
    }
}

pub fn call(ctx: &Ctx, action: &str, args: &Value) -> Result<Value> {
    match action {
        "status" => Ok(status(ctx)),
        "download_model" => {
            let model = models::resolve(opt_str(args, "model"))?;
            let path = models::ensure(ctx, model, true)?;
            Ok(json!({ "model": model.id, "path": path.to_string_lossy() }))
        }
        "delete_model" => {
            let model = models::find(opt_str(args, "model"))?;
            if let Some(path) = models::installed(model) {
                std::fs::remove_file(path)?;
            }
            Ok(json!({}))
        }
        "transcribe" => {
            let input = source(args)?;
            let request = Request {
                engine: opt_str(args, "engine"),
                model: opt_str(args, "model"),
                language: opt_str(args, "language"),
                download: opt_bool(args, "download"),
            };
            let transcript = speech::transcribe(ctx, &input, &request)?;
            if transcript.words.is_empty() {
                bail!("No speech was recognized.");
            }
            Ok(json!({
                "text": transcript.text(),
                "words": words_json(&transcript.words),
                "engine": transcript.engine,
                "model": transcript.model,
                "language": transcript.language,
            }))
        }
        "save" => {
            let input = source(args)?;
            let text = opt_str(args, "text");
            let (ext, content) = match opt_str(args, "format") {
                "srt" => {
                    let mut words = words_from(args.get("words").unwrap_or(&Value::Null));
                    let recognized = opt_str(args, "recognized");
                    let recognized = if recognized.is_empty() { speech::join(words.iter().map(|w| w.2.as_str())) } else { recognized.to_string() };
                    if text != recognized && args.get("text").is_some() {
                        words = retimed(&words, text);
                    }
                    if words.is_empty() {
                        bail!("There are no timed words to make subtitles from.");
                    }
                    ("srt", subtitles::srt(&subtitles::cues(&words)))
                }
                _ => ("txt", text.to_string()),
            };
            let out = paths::beside(&input, "", Some(ext));
            std::fs::write(&out, content)?;
            Ok(json!({ "path": out.to_string_lossy() }))
        }
        _ => bail!("Transcribe can't do “{action}”."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edited_transcript_keeps_timings() {
        let spoken = vec![(0.0, 1.0, "the".to_string()), (1.0, 1.0, "cat".to_string()), (2.0, 1.0, "sat".to_string())];
        let shown = |s: &str| retimed(&spoken, s).iter().map(|w| format!("{:?}:{}", w.0, w.2)).collect::<Vec<_>>().join(" ");
        assert_eq!(shown("The dog sat."), "0.0:The 1.0:dog 2.0:sat.");
        assert_eq!(shown("the sat"), "0.0:the 2.0:sat");
        assert_eq!(shown(""), "");
        assert_eq!(shown("the cat sat"), "0.0:the 1.0:cat 2.0:sat");
        assert_eq!(shown("Well, the big cat sat down"), "0.0:Well, the big 1.0:cat 2.0:sat down");
        // An edited word stays whole and keeps its own time.
        assert_eq!(shown("the wolf sat"), "0.0:the 1.0:wolf 2.0:sat");
        assert!(retimed(&[], "anything").is_empty());
        let japanese = vec![(0.0, 1.0, "こんにちは".to_string()), (1.0, 1.0, "世界".to_string())];
        let got: Vec<(f64, String)> = retimed(&japanese, "こんにちは、新世界").into_iter().map(|w| (w.0, w.2)).collect();
        assert_eq!(speech::join(got.iter().map(|g| g.1.as_str())), "こんにちは、新世界");
        assert_eq!(got.len(), 2);
    }
}

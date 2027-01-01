//! M2M100's tokenizer: a SentencePiece model of the BPE kind, which the `tokenizers` crate can't
//! run. Text is normalized with the model's own character map, split by repeatedly merging the
//! best-ranked pair of neighbours, and numbered with the model's `vocab.json`.

use spm_precompiled::Precompiled;
use std::collections::HashMap;
use std::path::Path;
use toolshed_kit::{err, Result};

pub struct SentencePieceBpe {
    /// Piece → rank score; a higher score merges first.
    ranks: HashMap<String, f32>,
    ids: HashMap<String, i64>,
    pieces: HashMap<i64, String>,
    normalizer: Option<Precompiled>,
}

const UNKNOWN: i64 = 3;

fn broken() -> toolshed_kit::ToolError {
    err!("The downloaded vocabulary is damaged. Remove the model and download it again.")
}

fn varint(bytes: &[u8], at: &mut usize) -> Option<u64> {
    let mut n = 0u64;
    for shift in (0..64).step_by(7) {
        let byte = *bytes.get(*at)?;
        *at += 1;
        n |= u64::from(byte & 127) << shift;
        if byte < 128 {
            return Some(n);
        }
    }
    None
}

/// The length-delimited and 32-bit fields of a protobuf message: (field number, bytes).
fn fields(bytes: &[u8]) -> Option<Vec<(u64, &[u8])>> {
    let mut at = 0;
    let mut out = Vec::new();
    while at < bytes.len() {
        let key = varint(bytes, &mut at)?;
        let len = match key & 7 {
            0 => {
                varint(bytes, &mut at)?;
                continue;
            }
            1 => 8,
            2 => usize::try_from(varint(bytes, &mut at)?).ok()?,
            5 => 4,
            _ => return None,
        };
        let end = at.checked_add(len)?;
        out.push((key >> 3, bytes.get(at..end)?));
        at = end;
    }
    Some(out)
}

impl SentencePieceBpe {
    pub fn load(model: &Path, vocab: &Path) -> Result<Self> {
        let bytes = std::fs::read(model)?;
        let mut ranks = HashMap::new();
        let mut normalizer = None;
        for (number, body) in fields(&bytes).ok_or_else(broken)? {
            match number {
                // A piece: its text (1) and score (2).
                1 => {
                    let mut text = "";
                    let mut score = 0.0;
                    for (field, value) in fields(body).ok_or_else(broken)? {
                        match field {
                            1 => text = std::str::from_utf8(value).map_err(|_| broken())?,
                            2 => score = f32::from_le_bytes(value.try_into().map_err(|_| broken())?),
                            _ => {}
                        }
                    }
                    ranks.insert(text.to_string(), score);
                }
                // The normalizer's compiled character map (2).
                3 => {
                    for (field, value) in fields(body).ok_or_else(broken)? {
                        if field == 2 && !value.is_empty() {
                            normalizer = Some(Precompiled::from(value).map_err(|_| broken())?);
                        }
                    }
                }
                _ => {}
            }
        }
        let ids: HashMap<String, i64> = serde_json::from_slice(&std::fs::read(vocab)?)?;
        let pieces = ids.iter().map(|(piece, &id)| (id, piece.clone())).collect();
        Ok(SentencePieceBpe { ranks, ids, pieces, normalizer })
    }

    fn pieces_of(&self, text: &str) -> Vec<String> {
        let normalized = match &self.normalizer {
            Some(n) => n.normalize_string(text),
            None => text.to_string(),
        };
        // Words are marked with "▁" instead of spaces.
        let mut symbols: Vec<String> =
            normalized.split_whitespace().flat_map(|word| std::iter::once('▁').chain(word.chars()).map(String::from)).collect();
        loop {
            let mut best: Option<(f32, &str, &str)> = None;
            for pair in symbols.windows(2) {
                let joined = format!("{}{}", pair[0], pair[1]);
                if let Some(&score) = self.ranks.get(&joined) {
                    if best.is_none_or(|b| score > b.0) {
                        best = Some((score, &pair[0], &pair[1]));
                    }
                }
            }
            let Some((_, left, right)) = best else { return symbols };
            let (left, right) = (left.to_string(), right.to_string());
            let mut merged = Vec::with_capacity(symbols.len());
            let mut i = 0;
            while i < symbols.len() {
                if i + 1 < symbols.len() && symbols[i] == left && symbols[i + 1] == right {
                    merged.push(format!("{left}{right}"));
                    i += 2;
                } else {
                    merged.push(std::mem::take(&mut symbols[i]));
                    i += 1;
                }
            }
            symbols = merged;
        }
    }

    pub fn encode(&self, text: &str) -> Vec<i64> {
        self.pieces_of(text).iter().map(|p| self.ids.get(p).copied().unwrap_or(UNKNOWN)).collect()
    }

    /// Ids 0…3 are control tokens; language tokens are beyond the vocabulary. Neither is text.
    pub fn decode(&self, ids: &[i64]) -> String {
        let joined: String = ids.iter().filter(|&&i| i > UNKNOWN).filter_map(|i| self.pieces.get(i)).map(String::as_str).collect();
        joined.replace('▁', " ").trim().to_string()
    }
}

/// The token that names a language to M2M100: 128004 plus its place in the model's list.
pub fn language_token(code: &str) -> Option<i64> {
    let place = [
        ("ar", 2), ("de", 16), ("en", 18), ("es", 19), ("fr", 24), ("hi", 32), ("id", 37), ("it", 41), ("ja", 42), ("ko", 48),
        ("nl", 63), ("pl", 69), ("pt", 71), ("ru", 73), ("th", 86), ("tr", 89), ("uk", 90), ("vi", 93), ("zh", 98),
    ]
    .iter()
    .find(|(c, _)| *c == code)?
    .1;
    Some(128_004 + place)
}

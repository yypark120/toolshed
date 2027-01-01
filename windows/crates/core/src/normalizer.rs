use crate::Synonyms;
use std::collections::{HashMap, HashSet};
use unicode_normalization::{char::is_combining_mark, UnicodeNormalization};

/// Turns free text ("I need to make this vid smaller") into canonical stems
/// (["compress", "video"]). Applied identically to queries and catalog phrases,
/// so both sides always agree.
pub struct TextNormalizer {
    /// Keyed by first token; each group is longest pattern first.
    multiword: HashMap<String, Vec<(Vec<String>, String)>>,
    words: HashMap<String, String>,
}

const STOPWORDS: &[&str] = &[
    "i", "im", "me", "my", "mine", "we", "our", "us", "you", "your", "he", "she", "they", "them",
    "need", "needs", "want", "wanna", "wants", "would", "like", "to", "how", "do", "does", "did",
    "can", "could", "should", "please", "pls", "help", "a", "an", "the", "this", "that", "these",
    "those", "it", "its", "is", "are", "was", "were", "be", "been", "am", "of", "for", "on", "in",
    "at", "with", "from", "into", "onto", "and", "or", "so", "just", "some", "any", "there", "here",
    "what", "whats", "which", "who", "where", "when", "why", "get", "got", "make", "made", "let",
    "lets", "try", "trying", "way", "quick", "quickly", "easily", "easy", "really", "very", "thing",
    "things", "stuff", "something", "s", "t", "m", "ll", "re", "ve", "d", "up", "out", "by", "as",
    "using", "use", "will", "going", "gonna", "have", "has", "had", "tool", "bunch",
];

const IRREGULAR: &[(&str, &str)] = &[
    ("making", "make"), ("took", "take"), ("taken", "take"), ("said", "say"),
    ("shrank", "compress"), ("shrunk", "compress"), ("children", "kid"), ("people", "person"),
    ("videos", "video"), ("audios", "audio"), ("photos", "image"), ("copies", "copy"), ("copied", "copy"),
];

const KEEP_AS_IS: &[&str] = &[
    "string", "everything", "nothing", "ring", "bring", "spring", "during", "ping",
    "speed", "feed", "seed", "embed", "always", "macos", "news", "lens", "less", "unless",
    "class", "pass", "glass", "process", "address", "access", "series", "species", "chess",
    "plus", "status", "canvas", "atlas", "alias",
];

pub type Direction = (HashSet<String>, HashSet<String>);

impl TextNormalizer {
    pub fn new(synonyms: &Synonyms) -> Self {
        let mut patterns: Vec<(Vec<String>, String)> = synonyms
            .multiword
            .iter()
            .map(|(k, v)| (Self::raw_tokens(k), v.clone()))
            .filter(|(p, _)| !p.is_empty())
            .collect();
        // Longest first; ties in a fixed order so results don't vary between runs.
        patterns.sort_by(|a, b| b.0.len().cmp(&a.0.len()).then_with(|| a.0.cmp(&b.0)));
        let mut multiword: HashMap<String, Vec<(Vec<String>, String)>> = HashMap::new();
        for p in patterns {
            multiword.entry(p.0[0].clone()).or_default().push(p);
        }
        TextNormalizer { multiword, words: synonyms.words.clone() }
    }

    /// Lowercase, strip accents, split on anything that isn't a letter or digit.
    pub fn raw_tokens(text: &str) -> Vec<String> {
        let folded: String = text
            .nfd()
            .filter(|c| !is_combining_mark(*c))
            .flat_map(char::to_lowercase)
            .filter(|c| *c != '\'' && *c != '’')
            .collect();
        let mut out = Vec::new();
        for token in folded.split(|c: char| !(c.is_alphabetic() || c.is_numeric())).filter(|t| !t.is_empty()) {
            // "25mb" → "25", "mb" so size units match on their own.
            let unit = ["mb", "kb", "gb"].into_iter().find(|u| {
                token.ends_with(u) && token.len() > u.len() && token[..token.len() - u.len()].chars().all(char::is_numeric)
            });
            match unit {
                Some(u) => {
                    out.push(token[..token.len() - u.len()].to_string());
                    out.push(u.to_string());
                }
                None => out.push(token.to_string()),
            }
        }
        out
    }

    /// For "pdf to jpg"-style queries: stems before and after the last "to"/"into"
    /// that has meaningful words on both sides, or "make a pdf from photos" the other
    /// way round. None when there's no direction.
    pub fn direction(&self, text: &str) -> Option<Direction> {
        let raw = Self::raw_tokens(text);
        for i in (0..raw.len()).rev() {
            if raw[i] == "to" || raw[i] == "into" {
                let from: HashSet<String> = self.stems(&raw[..i].join(" ")).into_iter().collect();
                let to: HashSet<String> = self.stems(&raw[i + 1..].join(" ")).into_iter().collect();
                if !from.is_empty() && !to.is_empty() {
                    return Some((from, to));
                }
            }
        }
        // Only after "make"/"create": "remove background from a photo" has no direction.
        if let Some(i) = raw.iter().rposition(|t| t == "from") {
            if let Some(verb) = raw[..i].iter().position(|t| t == "make" || t == "create") {
                let to: HashSet<String> = self.stems(&raw[verb + 1..i].join(" ")).into_iter().collect();
                let from: HashSet<String> = self.stems(&raw[i + 1..].join(" ")).into_iter().collect();
                if !from.is_empty() && !to.is_empty() {
                    return Some((from, to));
                }
            }
        }
        None
    }

    /// Full pipeline: tokens → multiword synonyms → word synonyms → stopwords → stems.
    pub fn stems(&self, text: &str) -> Vec<String> {
        let raw = Self::raw_tokens(text);
        let mut merged: Vec<String> = Vec::new();
        let mut i = 0;
        'outer: while i < raw.len() {
            if let Some(group) = self.multiword.get(&raw[i]) {
                for (pattern, replacement) in group {
                    if i + pattern.len() <= raw.len() && raw[i..i + pattern.len()] == pattern[..] {
                        merged.push(replacement.clone());
                        i += pattern.len();
                        continue 'outer;
                    }
                }
            }
            merged.push(raw[i].clone());
            i += 1;
        }
        merged
            .into_iter()
            .map(|w| self.words.get(&w).cloned().unwrap_or(w))
            .filter(|w| !STOPWORDS.contains(&w.as_str()))
            .map(|w| Self::stem(&w))
            .collect()
    }

    /// A deliberately tiny stemmer: it only needs to be consistent, not linguistically perfect.
    pub fn stem(word: &str) -> String {
        if let Some((_, mapped)) = IRREGULAR.iter().find(|(w, _)| *w == word) {
            return mapped.to_string();
        }
        let chars: Vec<char> = word.chars().collect();
        if chars.len() <= 3 || chars[0].is_numeric() || KEEP_AS_IS.contains(&word) {
            return word.to_string();
        }
        let mut w: Vec<char> = chars;
        let ends = |w: &[char], s: &str| {
            let s: Vec<char> = s.chars().collect();
            w.len() >= s.len() && w[w.len() - s.len()..] == s[..]
        };
        if ends(&w, "ies") && w.len() > 4 {
            w.truncate(w.len() - 3);
            w.push('y');
        } else if ends(&w, "sses") {
            w.truncate(w.len() - 2);
        } else if ["ches", "shes", "xes", "zes"].iter().any(|s| ends(&w, s)) {
            w.truncate(w.len() - 2);
        } else if ends(&w, "s") && !ends(&w, "ss") && !ends(&w, "us") && w.len() > 3 {
            w.pop();
        }

        if ends(&w, "ing") && w.len() > 5 {
            w.truncate(w.len() - 3);
            w = Self::undouble(w);
        } else if ends(&w, "ed") && !ends(&w, "eed") && w.len() > 4 {
            w.truncate(w.len() - 2);
            w = Self::undouble(w);
        }

        if ends(&w, "e") && w.len() > 3 {
            w.pop();
        }
        w.into_iter().collect()
    }

    /// "trimm" → "trim", "stopp" → "stop" (but leave "compress", "fill", "add").
    fn undouble(mut w: Vec<char>) -> Vec<char> {
        let n = w.len();
        if n > 3 && w[n - 1] == w[n - 2] && !"slzaeiou".contains(w[n - 1]) {
            w.pop();
        }
        w
    }
}

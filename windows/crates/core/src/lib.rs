//! Catalog loading and the offline "I need to…" search engine, ported from `Sources/ToolshedCore`.

mod catalog;
mod normalizer;
mod search;
pub mod uti;

pub use catalog::{Catalog, Category, Synonyms, Tool, CATEGORIES};
pub use normalizer::TextNormalizer;
pub use search::{IntentSearch, SearchResult};

/// Names that keep their capital inside a sentence-case label.
const PROPER: &[&str] = &[
    "Word", "Excel", "PowerPoint", "Markdown", "Windows", "Mac", "Unix", "Toolshed", "Ghostscript", "Bluetooth", "Lorem",
    "English", "Korean", "Spanish", "French", "German", "Japanese", "Chinese", "Italian", "Portuguese", "Russian", "Arabic", "Hindi", "Unicode", "Morse", "Roman",
    "Microsoft", "Edge", "Chrome", "Firefox", "Explorer's", "Finder", "Apple", "Google", "Dolby", "Opus", "Matroska", "Ethernet", "Internet",
];

/// Names of more than one word, put back after the pass below.
const PHRASES: &[&str] = &["File Explorer", "Recycle Bin", "Control Panel", "Task Manager", "Quick Look", "Send To"];

/// "Compress Video" → "Compress video". The shared catalog and the tools' option labels are in
/// title case, as on the Mac; Windows guidance is sentence case for all UI text, titles included.
/// Acronyms and mixed-case words ("PDF", "GIFs", "Wi-Fi", "Base64") are left alone, and so is any
/// word after a full stop, colon or opening bracket.
pub fn sentence_case(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut sentence_start = true;
    for (index, word) in text.split(' ').enumerate() {
        if index > 0 {
            out.push(' ');
        }
        let core = word.trim_matches(|c: char| !c.is_alphanumeric());
        let mut chars = core.chars();
        let titled = matches!(chars.next(), Some(first) if first.is_uppercase()) && core.len() > 1 && chars.all(|c| c.is_lowercase());
        let starts_bracket = word.starts_with(['(', '[', '“', '"']);
        if titled && !sentence_start && !starts_bracket && !PROPER.contains(&core) {
            let at = word.find(core).unwrap_or(0);
            out.push_str(&word[..at]);
            let mut rest = word[at..].chars();
            if let Some(first) = rest.next() {
                out.extend(first.to_lowercase());
                out.push_str(rest.as_str());
            }
        } else {
            out.push_str(word);
        }
        sentence_start = word.ends_with(['.', ':', '!', '?', '·', '—', '/']) || word == "–" || word == "-";
    }
    for phrase in PHRASES {
        let lower = phrase.to_lowercase();
        let mut from = 0;
        while let Some(at) = out[from..].to_lowercase().find(&lower) {
            let at = from + at;
            if out.is_char_boundary(at) && out.is_char_boundary(at + phrase.len()) {
                out.replace_range(at..at + phrase.len(), phrase);
            }
            from = at + phrase.len();
            if from >= out.len() {
                break;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::sentence_case;

    #[test]
    fn sentence_case_keeps_names_and_acronyms() {
        for (from, to) in [
            ("Compress Video", "Compress video"),
            ("Merge PDFs", "Merge PDFs"),
            ("Video to GIF", "Video to GIF"),
            ("Web Page to PDF", "Web page to PDF"),
            ("Convert to Word", "Convert to Word"),
            ("Wi-Fi Password", "Wi-Fi password"),
            ("Text & Speech", "Text & speech"),
            ("Base64 Encode", "Base64 encode"),
            ("Show in File Explorer", "Show in File Explorer"),
            ("Move to Recycle Bin", "Move to Recycle Bin"),
            ("Quality: High Detail", "Quality: High detail"),
            ("Keep Awake", "Keep awake"),
            ("JSON Formatter", "JSON formatter"),
            ("Crop & Rotate Video", "Crop & rotate video"),
        ] {
            assert_eq!(sentence_case(from), to, "{from}");
        }
    }
}

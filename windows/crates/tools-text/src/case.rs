//! Change Case.

use toolshed_kit::{opt_str, Field, Opts, TextOut, TextUi, Ui};
use toolshed_tools_dev::chars::graphemes;
use unicode_properties::{GeneralCategoryGroup, UnicodeGeneralCategory};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Style {
    Upper,
    Lower,
    Title,
    Sentence,
    Camel,
    Pascal,
    Snake,
    Kebab,
    Constant,
}

const STYLES: [(&str, &str, Style); 9] = [
    ("upper", "UPPERCASE", Style::Upper),
    ("lower", "lowercase", Style::Lower),
    ("title", "Title Case", Style::Title),
    ("sentence", "Sentence case", Style::Sentence),
    ("camel", "camelCase", Style::Camel),
    ("pascal", "PascalCase", Style::Pascal),
    ("snake", "snake_case", Style::Snake),
    ("kebab", "kebab-case", Style::Kebab),
    ("constant", "CONSTANT_CASE", Style::Constant),
];

const SMALL_WORDS: &[&str] = &[
    "a", "an", "the", "and", "but", "or", "nor", "for", "so", "yet", "as", "at", "by", "in", "of", "off", "on", "per", "to", "up",
    "via", "vs", "from", "into", "with",
];

// Swift maps each code point on its own (no special rule for a final Greek sigma).
fn lower(s: &str) -> String {
    s.chars().flat_map(char::to_lowercase).collect()
}

fn upper(s: &str) -> String {
    s.chars().flat_map(char::to_uppercase).collect()
}

fn is_letter(g: &str) -> bool {
    g.starts_with(char::is_alphabetic)
}

fn is_number(g: &str) -> bool {
    g.starts_with(char::is_numeric)
}

fn is_upper(g: &str) -> bool {
    g.starts_with(char::is_uppercase)
}

fn is_lower(g: &str) -> bool {
    g.starts_with(char::is_lowercase)
}

/// Converts each line separately, so lists keep their line breaks.
pub fn convert(text: &str, style: Style) -> String {
    match style {
        Style::Upper => upper(text),
        Style::Lower => lower(text),
        Style::Sentence => sentence(text),
        _ => text.split('\n').map(|l| line(l, style)).collect::<Vec<_>>().join("\n"),
    }
}

fn capitalize_first_letter(w: &str) -> String {
    let mut at = 0;
    for g in graphemes(w) {
        if is_letter(g) {
            return format!("{}{}{}", &w[..at], upper(g), &w[at + g.len()..]);
        }
        at += g.len();
    }
    w.to_string()
}

fn line(line: &str, style: Style) -> String {
    if style == Style::Title {
        // A shouted line has no mixed-case words worth keeping.
        let shouted = line.split(' ').filter(|w| !w.is_empty()).count() > 1 && !graphemes(line).any(is_lower);
        let line = if shouted { lower(line) } else { line.to_string() };
        // Keep spacing and punctuation; change only the letters of each word.
        let parts: Vec<&str> = line.split(' ').collect();
        let first = parts.iter().position(|w| !w.is_empty()).unwrap_or(0);
        let last = parts.iter().rposition(|w| !w.is_empty()).unwrap_or(0);
        return parts
            .iter()
            .enumerate()
            .map(|(i, w)| {
                let small = lower(w);
                let bare = small.trim_matches(|c: char| c.general_category_group() == GeneralCategoryGroup::Punctuation);
                if i != first && i != last && SMALL_WORDS.contains(&bare) {
                    return small;
                }
                // Leave words that already mix cases (iPhone, McDonald, NASA) alone.
                if graphemes(w).skip(1).any(is_upper) {
                    return w.to_string();
                }
                capitalize_first_letter(&small)
            })
            .collect::<Vec<_>>()
            .join(" ");
    }
    let words: Vec<String> = words(line).iter().map(|w| lower(w)).collect();
    let Some((first, rest)) = words.split_first() else { return line.to_string() };
    match style {
        Style::Camel => first.clone() + &rest.iter().map(|w| capitalize_first_letter(w)).collect::<String>(),
        Style::Pascal => words.iter().map(|w| capitalize_first_letter(w)).collect(),
        Style::Snake => words.join("_"),
        Style::Kebab => words.join("-"),
        Style::Constant => upper(&words.join("_")),
        _ => line.to_string(),
    }
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c.general_category_group() == GeneralCategoryGroup::Mark
}

/// A lowercase "i" standing alone becomes "I", but not in "i.e.".
fn capitalize_i(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut previous = None;
    let mut rest = text.chars();
    while let Some(c) = rest.next() {
        let mut c_out = c;
        if c == 'i' && !previous.is_some_and(is_word_char) {
            let mut ahead = rest.clone();
            let next = ahead.next();
            let dotted = next == Some('.') && ahead.next().is_some_and(char::is_alphabetic);
            if !next.is_some_and(is_word_char) && !dotted {
                c_out = 'I';
            }
        }
        out.push(c_out);
        previous = Some(c);
    }
    out
}

fn sentence(text: &str) -> String {
    // A sentence ends at .!? only when a space follows, so "3.5" and "file.txt" stay whole.
    let lowered = lower(text);
    let mut out = String::with_capacity(lowered.len());
    let (mut start, mut ended) = (true, false);
    let mut word = String::new();
    for ch in graphemes(&lowered) {
        let blank = ch.starts_with(char::is_whitespace);
        if ch.ends_with('\n') || (ended && blank) {
            start = true;
        }
        if is_letter(ch) || is_number(ch) {
            ended = false;
        }
        if ch == "!" || ch == "?" {
            ended = true;
        }
        // Not after "i.e.", "e.g." or "vs.".
        if ch == "." {
            ended = !(word.contains('.') || word == "vs");
        }
        if blank {
            word.clear();
        } else {
            word.push_str(ch);
        }
        if start && is_letter(ch) {
            out.push_str(&upper(ch));
            start = false;
            continue;
        }
        out.push_str(ch);
    }
    capitalize_i(&out)
}

/// Splits "parseHTMLFile v2_name-x" into ["parse", "HTML", "File", "v2", "name", "x"].
pub fn words(s: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut current = String::new();
    let mut previous = "";
    let chars: Vec<&str> = graphemes(s).collect();
    for (i, &c) in chars.iter().enumerate() {
        if !(is_letter(c) || is_number(c)) {
            if !current.is_empty() {
                words.push(std::mem::take(&mut current));
            }
            continue;
        }
        if !current.is_empty() {
            let next_lower = chars.get(i + 1).is_some_and(|n| is_lower(n));
            // aB → a|B, and ABc → A|Bc (the end of an acronym).
            if (is_lower(previous) && is_upper(c)) || (is_upper(previous) && is_upper(c) && next_lower) {
                words.push(std::mem::take(&mut current));
            }
        }
        current.push_str(c);
        previous = c;
    }
    if !current.is_empty() {
        words.push(current);
    }
    words
}

pub fn ui() -> Ui {
    let choices: Vec<(&str, &str)> = STYLES.iter().map(|(v, l, _)| (*v, *l)).collect();
    TextUi::new().accepts(&["txt", "md"]).options(vec![Field::select("style", "Case", &choices, "title")]).ui()
}

pub fn run(input: &str, opts: &Opts) -> TextOut {
    let style = STYLES.iter().find(|s| s.0 == opt_str(opts, "style")).map_or(Style::Title, |s| s.2);
    TextOut::text(convert(input, style))
}

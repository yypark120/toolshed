//! Word Counter.

use toolshed_kit::{Opts, TextOut, TextUi, Ui};
use toolshed_tools_dev::chars::{self, graphemes};
use unicode_segmentation::UnicodeSegmentation;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Counts {
    pub words: usize,
    pub characters: usize,
    pub no_spaces: usize,
    pub sentences: usize,
    pub paragraphs: usize,
}

/// A character counts as a space if its first code point does, as in Swift.
fn is_blank(g: &str) -> bool {
    g.starts_with(char::is_whitespace)
}

pub fn count(text: &str) -> Counts {
    let mut words = 0;
    // Whether the current run of non-blank characters has a letter or number yet.
    let mut counted = false;
    let (mut characters, mut no_spaces) = (0, 0);
    for g in graphemes(text) {
        characters += 1;
        if is_blank(g) {
            counted = false;
            continue;
        }
        no_spaces += 1;
        if !counted && g.starts_with(char::is_alphanumeric) {
            counted = true;
            words += 1;
        }
    }
    let sentences = text.split_sentence_bounds().filter(|s| s.contains(char::is_alphabetic)).count();
    let paragraphs = text.split(chars::is_newline).filter(|l| !chars::trim_spaces(l).is_empty()).count();
    Counts { words, characters, no_spaces, sentences, paragraphs }
}

/// Reading at 238 words a minute.
pub fn reading_time(words: usize) -> String {
    let minutes = words as f64 / 238.0;
    if minutes < 1.0 {
        "<1 min".into()
    } else {
        format!("{} min", minutes.round() as u64)
    }
}

pub fn ui() -> Ui {
    TextUi::new().labels("Text", "Counts").accepts(&["txt", "md"]).ui()
}

pub fn run(input: &str, _opts: &Opts) -> TextOut {
    let c = count(input);
    let n = |v: usize| chars::grouped(v as u64);
    TextOut::rows(vec![
        ("Words", n(c.words)),
        ("Characters", n(c.characters)),
        ("No spaces", n(c.no_spaces)),
        ("Sentences", n(c.sentences)),
        ("Paragraphs", n(c.paragraphs)),
        ("Reading time", reading_time(c.words)),
    ])
}

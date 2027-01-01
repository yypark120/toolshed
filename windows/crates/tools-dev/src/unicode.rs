//! Unicode Inspector: each code point's character, number, name and UTF-8 bytes.

use crate::chars;
use std::fmt::Write as _;
use toolshed_kit::{escape_html, Opts, TextOut, TextUi, Ui};
use unicode_properties::{GeneralCategory, UnicodeGeneralCategory};

const SHOWN: usize = 400;

pub struct Entry {
    /// "␣" for characters you can't see.
    pub glyph: String,
    pub invisible: bool,
    pub code: String,
    pub name: String,
    pub utf8: String,
}

pub fn entry(c: char) -> Entry {
    let invisible = c.general_category() == GeneralCategory::Format || c.is_whitespace();
    let mut buffer = [0u8; 4];
    let bytes: Vec<String> = c.encode_utf8(&mut buffer).bytes().map(|b| format!("{b:02X}")).collect();
    Entry {
        glyph: if invisible { "␣".into() } else { c.to_string() },
        invisible,
        code: format!("U+{:04X}", c as u32),
        name: unicode_names2::name(c).map(|n| n.to_string()).unwrap_or_else(|| "–".into()),
        utf8: bytes.join(" "),
    }
}

pub fn ui() -> Ui {
    TextUi::new().labels("Text", "Code points").accepts(&["txt"]).sample("Hello 👋🏽\u{200B}!").ui()
}

pub fn run(input: &str, _opts: &Opts) -> TextOut {
    let title = format!("{} code points in {} characters", input.chars().count(), chars::count(input));
    let mut plain = title.clone();
    let mut html = format!("<div class=\"dim\">{title}</div><table>");
    for c in input.chars().take(SHOWN) {
        let e = entry(c);
        let _ = write!(plain, "\n{}\t{}\t{}\t{}", e.glyph, e.code, e.name, e.utf8);
        let glyph = escape_html(&e.glyph);
        let glyph = if e.invisible { format!("<span class=\"hl\">{glyph}</span>") } else { glyph };
        let _ = write!(
            html,
            "<tr><td>{glyph}</td><td>{}</td><td>{}</td><td class=\"dim\">{}</td></tr>",
            e.code,
            escape_html(&e.name),
            e.utf8
        );
    }
    html.push_str("</table>");
    if input.chars().nth(SHOWN).is_some() {
        let _ = write!(html, "<div class=\"dim\">Showing the first {SHOWN}.</div>");
    }
    TextOut::text(plain).with_html(html)
}

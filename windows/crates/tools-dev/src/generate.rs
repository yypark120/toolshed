//! UUID Generator, Lorem Ipsum and Password Generator.

use crate::chars::{random_below, random_bytes, SeededRandom};
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};
use toolshed_kit::{opt_bool, opt_i64, opt_str, Field, Opts, Row, TextOut, TextUi, Ui};

/// A toggle that is on unless the caller says otherwise.
fn on(opts: &Opts, key: &str) -> bool {
    opts.get(key).is_none() || opt_bool(opts, key)
}

// MARK: UUID

fn format_uuid(bytes: [u8; 16], uppercase: bool) -> String {
    const LOWER: &[u8; 16] = b"0123456789abcdef";
    const UPPER: &[u8; 16] = b"0123456789ABCDEF";
    let digits = if uppercase { UPPER } else { LOWER };
    let mut s = String::with_capacity(36);
    for (i, b) in bytes.iter().enumerate() {
        if matches!(i, 4 | 6 | 8 | 10) {
            s.push('-');
        }
        s.push(digits[(b >> 4) as usize] as char);
        s.push(digits[(b & 15) as usize] as char);
    }
    s
}

pub fn uuid(v7: bool, uppercase: bool) -> Result<String, String> {
    let mut bytes = [0u8; 16];
    random_bytes(&mut bytes)?;
    if v7 {
        let ms = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
        bytes[..6].copy_from_slice(&ms.to_be_bytes()[2..]);
    }
    bytes[6] = (bytes[6] & 0x0F) | if v7 { 0x70 } else { 0x40 };
    bytes[8] = (bytes[8] & 0x3F) | 0x80;
    Ok(format_uuid(bytes, uppercase))
}

pub fn uuid_ui() -> Ui {
    TextUi::new()
        .generator()
        .labels("", "UUIDs")
        .options(vec![
            Field::number("count", "Count", 1.0, 500.0, 1.0, 5.0, ""),
            Field::segmented("version", "Version", &[("v4", "v4 (random)"), ("v7", "v7 (time-ordered)")], "v4"),
            Field::toggle("uppercase", "Uppercase", false),
        ])
        .ui()
}

pub fn uuid_run(_input: &str, opts: &Opts) -> TextOut {
    let count = opt_i64(opts, "count", 5).clamp(1, 500);
    let v7 = opt_str(opts, "version") == "v7";
    match (0..count).map(|_| uuid(v7, opt_bool(opts, "uppercase"))).collect::<Result<Vec<_>, _>>() {
        Ok(list) => TextOut::text(list.join("\n")),
        Err(e) => TextOut::error(e),
    }
}

// MARK: Lorem ipsum

const WORDS: &str = "lorem ipsum dolor sit amet consectetur adipiscing elit sed do eiusmod tempor incididunt ut labore et dolore magna aliqua enim ad minim veniam quis nostrud exercitation ullamco laboris nisi aliquip ex ea commodo consequat duis aute irure in reprehenderit voluptate velit esse cillum fugiat nulla pariatur excepteur sint occaecat cupidatat non proident sunt culpa qui officia deserunt mollit anim id est laborum";

/// Seed 0 opens with the classic "Lorem ipsum dolor sit amet…"; the same seed gives the same text
/// as the Mac app.
pub fn lorem(paragraphs: u64, seed: u64) -> String {
    let words: Vec<&str> = WORDS.split(' ').collect();
    let mut rng = SeededRandom::new(seed.wrapping_add(0x9E37_79B9_7F4A_7C15));
    (0..paragraphs)
        .map(|p| {
            (0..rng.between(4, 7))
                .map(|s| {
                    let n = rng.between(7, 14);
                    let mut picked: Vec<&str> = (0..n).map(|_| words[rng.below(words.len() as u64) as usize]).collect();
                    if p == 0 && s == 0 && seed == 0 {
                        picked = words[..8].to_vec();
                    }
                    let mut sentence = picked.join(" ");
                    if let Some(first) = sentence.get_mut(..1) {
                        first.make_ascii_uppercase();
                    }
                    sentence.push('.');
                    sentence
                })
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

pub fn lorem_ui() -> Ui {
    TextUi::new()
        .generator()
        .labels("", "Text")
        .options(vec![Field::number("paragraphs", "Paragraphs", 1.0, 50.0, 1.0, 3.0, "")])
        .ui()
}

pub fn lorem_run(_input: &str, opts: &Opts) -> TextOut {
    let seed = opt_i64(opts, "_nonce", 0) as u64;
    TextOut::text(lorem(opt_i64(opts, "paragraphs", 3).clamp(1, 50) as u64, seed))
}

// MARK: Password

pub fn passphrase_words() -> &'static [&'static str] {
    static LIST: OnceLock<Vec<&'static str>> = OnceLock::new();
    LIST.get_or_init(|| include_str!("passphrase_words.txt").split_whitespace().collect())
}

/// `words` words from the list and a two-digit number, joined with hyphens.
pub fn passphrase(words: u64) -> Result<String, String> {
    let list = passphrase_words();
    let mut parts = Vec::new();
    for _ in 0..words.clamp(3, 10) {
        parts.push(list[random_below(list.len() as u64)? as usize]);
    }
    Ok(format!("{}-{}", parts.join("-"), 10 + random_below(90)?))
}

pub fn password(length: u64, digits: bool, symbols: bool, avoid_similar: bool) -> Result<String, String> {
    let mut pool: Vec<char> = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ".chars().collect();
    if digits {
        pool.extend("0123456789".chars());
    }
    if symbols {
        pool.extend("!@#$%^&*-_=+?".chars());
    }
    if avoid_similar {
        pool.retain(|c| !"0O1lI".contains(*c));
    }
    (0..length.clamp(8, 64)).map(|_| Ok(pool[random_below(pool.len() as u64)? as usize])).collect()
}

pub fn password_ui() -> Ui {
    TextUi::new()
        .generator()
        .labels("", "Password")
        .options(vec![
            Field::segmented("mode", "Type", &[("characters", "Characters"), ("passphrase", "Passphrase")], "characters"),
            Field::slider("length", "Length", 8.0, 64.0, 1.0, 20.0, "characters").when("mode", &["characters"]),
            Field::slider("words", "Words", 3.0, 10.0, 1.0, 5.0, "words").when("mode", &["passphrase"]),
            Field::toggle("digits", "Numbers", true).when("mode", &["characters"]),
            Field::toggle("symbols", "Symbols", true).when("mode", &["characters"]),
            Field::toggle("avoid_similar", "Avoid look-alikes (0/O, 1/l/I)", true).when("mode", &["characters"]),
            Field::note("Generated with the system's secure random number generator. Never stored or logged."),
        ])
        .ui()
}

/// The password is a secret row only, so that copying it keeps it out of clipboard histories.
pub fn password_run(_input: &str, opts: &Opts) -> TextOut {
    let made = if opt_str(opts, "mode") == "passphrase" {
        passphrase(opt_i64(opts, "words", 5).max(0) as u64)
    } else {
        password(opt_i64(opts, "length", 20).max(0) as u64, on(opts, "digits"), on(opts, "symbols"), on(opts, "avoid_similar"))
    };
    match made {
        Ok(value) => TextOut { rows: vec![Row { label: "Password".into(), value, secret: true }], ..Default::default() },
        Err(e) => TextOut::error(e),
    }
}

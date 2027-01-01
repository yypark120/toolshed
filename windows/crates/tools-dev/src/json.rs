//! JSON Formatter, plus the reader and writer the CSV and JWT tools share. The writer reproduces
//! the layout of the Mac app (`JSONSerialization`): two-space indent, `"key" : value`, slashes
//! left unescaped, and numbers written in their shortest plain form.

use crate::chars;
use std::fmt::Write as _;
use toolshed_kit::{opt_bool, opt_str, Field, Opts, TextOut, TextUi, Ui};

#[derive(Debug, Clone, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    /// An integer, as its decimal digits, so long IDs survive.
    Int(String),
    Float(f64),
    Str(String),
    Array(Vec<Json>),
    Object(Vec<(String, Json)>),
}

const MAX_DEPTH: usize = 512;

struct Parser<'a> {
    src: &'a str,
    pos: usize,
    /// Allow comments, trailing commas, single quotes, bare keys, NaN and friends (JSON5).
    json5: bool,
    depth: usize,
}

type Parsed<T> = Result<T, String>;

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<char> {
        self.src[self.pos..].chars().next()
    }

    fn bump(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.pos += c.len_utf8();
        Some(c)
    }

    fn eat(&mut self, c: char) -> bool {
        if self.peek() == Some(c) {
            self.pos += c.len_utf8();
            true
        } else {
            false
        }
    }

    fn fail<T>(&self) -> Parsed<T> {
        let before = &self.src[..self.pos.min(self.src.len())];
        let line = before.matches('\n').count() + 1;
        let column = before.rsplit('\n').next().map(|l| l.chars().count()).unwrap_or(0) + 1;
        match self.peek() {
            None => Err("Unexpected end of file".into()),
            Some(c) => {
                let shown = if c.is_control() { format!("\\u{:04x}", c as u32) } else { c.to_string() };
                Err(format!("Unexpected character '{shown}' around line {line}, column {column}."))
            }
        }
    }

    fn skip_space(&mut self) -> Parsed<()> {
        loop {
            match self.peek() {
                Some(' ' | '\t' | '\n' | '\r') => {
                    self.bump();
                }
                Some(c) if self.json5 && (c.is_whitespace() || c == '\u{FEFF}') => {
                    self.bump();
                }
                Some('/') if self.json5 => {
                    let rest = &self.src[self.pos..];
                    if rest.starts_with("//") {
                        let end = rest.find(['\n', '\r', '\u{2028}', '\u{2029}']).unwrap_or(rest.len());
                        self.pos += end;
                    } else if let Some(body) = rest.strip_prefix("/*") {
                        match body.find("*/") {
                            Some(end) => self.pos += end + 4,
                            None => {
                                self.pos = self.src.len();
                                return self.fail();
                            }
                        }
                    } else {
                        return Ok(());
                    }
                }
                _ => return Ok(()),
            }
        }
    }

    fn value(&mut self) -> Parsed<Json> {
        self.skip_space()?;
        match self.peek() {
            Some('{') => self.nested(Self::object),
            Some('[') => self.nested(Self::array),
            Some('"') => self.string().map(Json::Str),
            Some('\'') if self.json5 => self.string().map(Json::Str),
            Some(c) if c == '-' || c == '+' || c == '.' || c.is_ascii_digit() => self.number(),
            Some(c) if c.is_ascii_alphabetic() => self.word(),
            _ => self.fail(),
        }
    }

    fn nested(&mut self, read: fn(&mut Self) -> Parsed<Json>) -> Parsed<Json> {
        if self.depth >= MAX_DEPTH {
            return Err("Too many nested arrays or objects.".into());
        }
        self.depth += 1;
        let v = read(self);
        self.depth -= 1;
        v
    }

    fn object(&mut self) -> Parsed<Json> {
        self.bump();
        let mut members: Vec<(String, Json)> = Vec::new();
        let mut index = std::collections::HashMap::new();
        loop {
            self.skip_space()?;
            if self.eat('}') {
                return Ok(Json::Object(members));
            }
            let key = match self.peek() {
                Some('"') => self.string()?,
                Some('\'') if self.json5 => self.string()?,
                Some(c) if self.json5 && (c.is_alphabetic() || c == '_' || c == '$') => {
                    let start = self.pos;
                    while self.peek().is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '$') {
                        self.bump();
                    }
                    self.src[start..self.pos].to_string()
                }
                _ => return self.fail(),
            };
            self.skip_space()?;
            if !self.eat(':') {
                return self.fail();
            }
            let value = self.value()?;
            // A repeated key keeps its first place and takes the last value.
            match index.get(&key) {
                Some(&i) => members[i] = (key, value),
                None => {
                    index.insert(key.clone(), members.len());
                    members.push((key, value));
                }
            }
            self.skip_space()?;
            if self.eat(',') {
                self.skip_space()?;
                if self.peek() == Some('}') && !self.json5 {
                    return self.fail();
                }
            } else if self.peek() != Some('}') {
                return self.fail();
            }
        }
    }

    fn array(&mut self) -> Parsed<Json> {
        self.bump();
        let mut items = Vec::new();
        loop {
            self.skip_space()?;
            if self.eat(']') {
                return Ok(Json::Array(items));
            }
            items.push(self.value()?);
            self.skip_space()?;
            if self.eat(',') {
                self.skip_space()?;
                if self.peek() == Some(']') && !self.json5 {
                    return self.fail();
                }
            } else if self.peek() != Some(']') {
                return self.fail();
            }
        }
    }

    fn hex4(&mut self, digits: usize) -> Parsed<u32> {
        let mut n = 0;
        for _ in 0..digits {
            match self.peek().and_then(|c| c.to_digit(16)) {
                Some(d) => {
                    n = n * 16 + d;
                    self.bump();
                }
                None => return self.fail(),
            }
        }
        Ok(n)
    }

    fn string(&mut self) -> Parsed<String> {
        let quote = match self.bump() {
            Some(q) => q,
            None => return self.fail(),
        };
        let mut out = String::new();
        loop {
            let Some(c) = self.peek() else { return self.fail() };
            if c == quote {
                self.bump();
                return Ok(out);
            }
            if c == '\\' {
                self.bump();
                let Some(e) = self.peek() else { return self.fail() };
                match e {
                    '"' | '\\' | '/' => out.push(e),
                    'b' => out.push('\u{8}'),
                    'f' => out.push('\u{c}'),
                    'n' => out.push('\n'),
                    'r' => out.push('\r'),
                    't' => out.push('\t'),
                    'u' => {
                        self.bump();
                        let mut code = self.hex4(4)?;
                        if (0xD800..0xDC00).contains(&code) && self.src[self.pos..].starts_with("\\u") {
                            let save = self.pos;
                            self.pos += 2;
                            let low = self.hex4(4)?;
                            if (0xDC00..0xE000).contains(&low) {
                                code = 0x10000 + ((code - 0xD800) << 10) + (low - 0xDC00);
                            } else {
                                self.pos = save;
                            }
                        }
                        match char::from_u32(code) {
                            Some(ch) => out.push(ch),
                            // Half of a surrogate pair isn't text.
                            None => return self.fail(),
                        }
                        continue;
                    }
                    'v' if self.json5 => out.push('\u{b}'),
                    '0' if self.json5 => out.push('\0'),
                    'x' if self.json5 => {
                        self.bump();
                        let code = self.hex4(2)?;
                        out.push(char::from_u32(code).unwrap_or('\u{FFFD}'));
                        continue;
                    }
                    // A backslash at the end of a line continues the string.
                    '\r' if self.json5 => {
                        self.bump();
                        self.eat('\n');
                        continue;
                    }
                    '\n' | '\u{2028}' | '\u{2029}' if self.json5 => {}
                    other if self.json5 && !other.is_ascii_digit() => out.push(other),
                    _ => return self.fail(),
                }
                self.bump();
                continue;
            }
            if c == '\n' || c == '\r' || (!self.json5 && (c as u32) < 0x20) {
                return self.fail();
            }
            out.push(c);
            self.bump();
        }
    }

    fn word(&mut self) -> Parsed<Json> {
        let start = self.pos;
        while self.peek().is_some_and(|c| c.is_ascii_alphanumeric() || c == '_') {
            self.bump();
        }
        Ok(match &self.src[start..self.pos] {
            "true" => Json::Bool(true),
            "false" => Json::Bool(false),
            "null" => Json::Null,
            "NaN" if self.json5 => Json::Float(f64::NAN),
            "Infinity" if self.json5 => Json::Float(f64::INFINITY),
            _ => {
                self.pos = start;
                return self.fail();
            }
        })
    }

    fn digits(&mut self) -> usize {
        let mut n = 0;
        while self.peek().is_some_and(|c| c.is_ascii_digit()) {
            self.bump();
            n += 1;
        }
        n
    }

    fn number(&mut self) -> Parsed<Json> {
        let start = self.pos;
        let negative = self.peek() == Some('-');
        if negative || (self.json5 && self.peek() == Some('+')) {
            self.bump();
        }
        if self.json5 {
            for (word, value) in [("Infinity", f64::INFINITY), ("NaN", f64::NAN)] {
                if self.src[self.pos..].starts_with(word) {
                    self.pos += word.len();
                    return Ok(Json::Float(if negative { -value } else { value }));
                }
            }
            if self.src[self.pos..].starts_with("0x") || self.src[self.pos..].starts_with("0X") {
                self.pos += 2;
                let from = self.pos;
                while self.peek().is_some_and(|c| c.is_ascii_hexdigit()) {
                    self.bump();
                }
                return match u128::from_str_radix(&self.src[from..self.pos], 16) {
                    Ok(n) => Ok(Json::Int(if negative && n != 0 { format!("-{n}") } else { n.to_string() })),
                    Err(_) => self.fail(),
                };
            }
        }
        let whole_start = self.pos;
        let whole = self.digits();
        if whole > 1 && self.src[whole_start..].starts_with('0') {
            self.pos = whole_start + 1;
            return self.fail();
        }
        let mut integer = true;
        let mut fraction = 0;
        if self.peek() == Some('.') {
            self.bump();
            integer = false;
            fraction = self.digits();
            if fraction == 0 && !self.json5 {
                return self.fail();
            }
        }
        if whole == 0 && (fraction == 0 || !self.json5) {
            return self.fail();
        }
        if matches!(self.peek(), Some('e' | 'E')) {
            self.bump();
            integer = false;
            if matches!(self.peek(), Some('+' | '-')) {
                self.bump();
            }
            if self.digits() == 0 {
                return self.fail();
            }
        }
        if integer {
            let digits = &self.src[whole_start..self.pos];
            return Ok(Json::Int(if negative && digits != "0" { format!("-{digits}") } else { digits.to_string() }));
        }
        match self.src[start..self.pos].parse::<f64>() {
            Ok(n) => Ok(Json::Float(n)),
            Err(_) => self.fail(),
        }
    }
}

/// Reads one JSON (or JSON5) value that fills the whole text.
pub fn parse(src: &str, json5: bool) -> Result<Json, String> {
    let mut p = Parser { src: src.strip_prefix('\u{FEFF}').unwrap_or(src), pos: 0, json5, depth: 0 };
    let value = p.value()?;
    p.skip_space()?;
    if p.pos < p.src.len() {
        return p.fail();
    }
    Ok(value)
}

impl Json {
    /// False if it holds NaN or Infinity, which JSON can't write.
    pub fn is_writable(&self) -> bool {
        match self {
            Json::Float(n) => n.is_finite(),
            Json::Array(a) => a.iter().all(Json::is_writable),
            Json::Object(o) => o.iter().all(|(_, v)| v.is_writable()),
            _ => true,
        }
    }
}

/// A double the way the Mac writes it: the shortest form that reads back the same, without an
/// exponent except for extreme sizes.
pub fn number(n: f64) -> String {
    if n != 0.0 && (n.abs() >= 1e100 || n.abs() <= 1e-100) {
        let s = format!("{n:e}");
        return match s.split_once('e') {
            Some((m, e)) if !e.starts_with('-') => format!("{m}e+{e}"),
            _ => s,
        };
    }
    format!("{n}")
}

pub struct Style {
    pub pretty: bool,
    pub sort_keys: bool,
    pub escape_slashes: bool,
}

pub fn write(value: &Json, style: &Style) -> String {
    let mut out = String::new();
    emit(&mut out, value, style, 0);
    out
}

fn quote(out: &mut String, s: &str, escape_slashes: bool) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '/' if escape_slashes => out.push_str("\\/"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

fn indent(out: &mut String, level: usize) {
    for _ in 0..level {
        out.push_str("  ");
    }
}

fn emit(out: &mut String, value: &Json, style: &Style, level: usize) {
    match value {
        Json::Null => out.push_str("null"),
        Json::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Json::Int(digits) => out.push_str(digits),
        Json::Float(n) => out.push_str(&number(*n)),
        Json::Str(s) => quote(out, s, style.escape_slashes),
        Json::Array(items) => {
            out.push('[');
            if style.pretty {
                out.push('\n');
            }
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                    if style.pretty {
                        out.push('\n');
                    }
                }
                if style.pretty {
                    indent(out, level + 1);
                }
                emit(out, item, style, level + 1);
            }
            // An empty list keeps a blank line, as on the Mac.
            if style.pretty {
                out.push('\n');
                indent(out, level);
            }
            out.push(']');
        }
        Json::Object(members) => {
            let mut order: Vec<&(String, Json)> = members.iter().collect();
            if style.sort_keys {
                order.sort_by(|a, b| chars::mac_compare(&a.0, &b.0, true, true, true));
            }
            out.push('{');
            if style.pretty {
                out.push('\n');
            }
            for (i, (key, item)) in order.into_iter().enumerate() {
                if i > 0 {
                    out.push(',');
                    if style.pretty {
                        out.push('\n');
                    }
                }
                if style.pretty {
                    indent(out, level + 1);
                }
                quote(out, key, style.escape_slashes);
                out.push_str(if style.pretty { " : " } else { ":" });
                emit(out, item, style, level + 1);
            }
            if style.pretty {
                out.push('\n');
                indent(out, level);
            }
            out.push('}');
        }
    }
}

// MARK: The tool

pub fn format(src: &str, pretty: bool, sort_keys: bool) -> (String, bool) {
    if chars::trim_all(src).is_empty() {
        return (String::new(), false);
    }
    match parse(src, true) {
        Ok(v) if !v.is_writable() => ("NaN and Infinity aren't allowed in JSON.".into(), true),
        Ok(v) => (write(&v, &Style { pretty, sort_keys, escape_slashes: false }), false),
        Err(e) => (e, true),
    }
}

pub fn ui() -> Ui {
    TextUi::new()
        .accepts(&["json", "json5", "txt"])
        .options(vec![
            Field::segmented("mode", "Format", &[("pretty", "Pretty"), ("minify", "Minify")], "pretty"),
            Field::toggle("sort_keys", "Sort keys", false),
        ])
        .ui()
}

pub fn run(input: &str, opts: &Opts) -> TextOut {
    let (output, error) = format(input, opt_str(opts, "mode") != "minify", opt_bool(opts, "sort_keys"));
    TextOut { output, error, ..Default::default() }
}

//! Base64 and URL Encode/Decode.

use base64::engine::{general_purpose, DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};
use base64::{alphabet, Engine};
use std::fmt::Write as _;
use toolshed_kit::{opt_bool, opt_str, Field, Opts, Row, TextOut, TextUi, Ui};

// MARK: Base64

/// Like Foundation, unused bits at the end of the text are ignored.
const DECODER: GeneralPurpose = GeneralPurpose::new(
    &alphabet::STANDARD,
    GeneralPurposeConfig::new().with_decode_allow_trailing_bits(true).with_decode_padding_mode(DecodePaddingMode::RequireCanonical),
);

/// Accepts standard or URL-safe Base64, with or without padding and whitespace.
pub fn base64_bytes(s: &str) -> Option<Vec<u8>> {
    let mut t: String = s
        .chars()
        .filter(|c| !c.is_whitespace())
        .map(|c| match c {
            '-' => '+',
            '_' => '/',
            c => c,
        })
        .collect();
    while t.len() % 4 != 0 {
        t.push('=');
    }
    DECODER.decode(t.as_bytes()).ok()
}

/// `None` means the text isn't valid Base64.
pub fn base64_convert(s: &str, decode: bool, url_safe: bool) -> Option<String> {
    if !decode {
        return Some(if url_safe {
            general_purpose::URL_SAFE_NO_PAD.encode(s.as_bytes())
        } else {
            general_purpose::STANDARD.encode(s.as_bytes())
        });
    }
    match base64_bytes(s) {
        Some(data) => Some(match String::from_utf8(data) {
            Ok(text) => text,
            Err(e) => format!("({} bytes of binary data)", e.as_bytes().len()),
        }),
        None => s.is_empty().then(String::new),
    }
}

pub fn base64_ui() -> Ui {
    TextUi::new()
        .options(vec![
            Field::segmented("direction", "Direction", &[("encode", "Encode"), ("decode", "Decode")], "encode"),
            Field::toggle("url_safe", "URL-safe", false),
        ])
        .ui()
}

pub fn base64_run(input: &str, opts: &Opts) -> TextOut {
    match base64_convert(input, opt_str(opts, "direction") == "decode", opt_bool(opts, "url_safe")) {
        Some(out) => TextOut::text(out),
        None => TextOut::error("Not valid Base64"),
    }
}

// MARK: URL encode / decode

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum UrlMode {
    Encode,
    EncodeUrl,
    Decode,
}

fn percent_encode(s: &str, keep_url_marks: bool) -> String {
    let mut out = String::with_capacity(s.len());
    for &b in s.as_bytes() {
        let plain = b.is_ascii_alphanumeric() || b"-._~".contains(&b) || (keep_url_marks && b":/?#[]@!$&'()*+,;=%".contains(&b));
        if plain {
            out.push(b as char);
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

fn hex(b: Option<&u8>) -> Option<u8> {
    b.and_then(|&b| (b as char).to_digit(16)).map(|d| d as u8)
}

/// `None` for a broken escape or for bytes that aren't UTF-8 text.
fn percent_decode(s: &str) -> Option<String> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            out.push(hex(bytes.get(i + 1))? * 16 + hex(bytes.get(i + 2))?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

pub fn url_convert(s: &str, mode: UrlMode, plus_is_space: bool) -> Option<String> {
    match mode {
        UrlMode::Encode => Some(percent_encode(s, false)),
        UrlMode::EncodeUrl => {
            // Existing %XX escapes stay; a "%" that doesn't start one is just a percent sign.
            let bytes = s.as_bytes();
            let mut fixed = Vec::with_capacity(bytes.len());
            for (i, &b) in bytes.iter().enumerate() {
                fixed.push(b);
                if b == b'%' && (hex(bytes.get(i + 1)).is_none() || hex(bytes.get(i + 2)).is_none()) {
                    fixed.extend_from_slice(b"25");
                }
            }
            Some(percent_encode(&String::from_utf8_lossy(&fixed), true))
        }
        UrlMode::Decode => {
            let t = if plus_is_space { s.replace('+', " ") } else { s.to_string() };
            percent_decode(&t).or_else(|| (!t.contains('%')).then(|| t.clone()))
        }
    }
}

/// Scheme, host, path, each query parameter (decoded) and fragment, for anything that looks like a URL.
pub fn url_parts(s: &str) -> Vec<(String, String)> {
    let t = s.trim();
    if t.contains('\n') {
        return Vec::new();
    }
    let Some((scheme, rest)) = t.split_once("://") else { return Vec::new() };
    let scheme_ok = scheme.starts_with(|c: char| c.is_ascii_alphabetic())
        && scheme.chars().all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c));
    if !scheme_ok {
        return Vec::new();
    }
    let (rest, fragment) = match rest.split_once('#') {
        Some((a, b)) => (a, Some(b)),
        None => (rest, None),
    };
    let (rest, query) = match rest.split_once('?') {
        Some((a, b)) => (a, Some(b)),
        None => (rest, None),
    };
    let (authority, path) = match rest.find('/') {
        Some(i) => rest.split_at(i),
        None => (rest, ""),
    };
    let authority = authority.rsplit_once('@').map(|(_, h)| h).unwrap_or(authority);
    // A port follows the last colon, but the colons inside [::1] are part of the host.
    let (host, port) = match authority.rfind(':') {
        Some(i) if !authority[i..].contains(']') => (&authority[..i], Some(&authority[i + 1..])),
        _ => (authority, None),
    };
    if host.contains(char::is_whitespace) {
        return Vec::new();
    }
    let decoded = |v: &str| percent_decode(v).unwrap_or_else(|| v.to_string());
    let mut rows = vec![("Scheme".to_string(), scheme.to_string()), ("Host".to_string(), decoded(host))];
    if let Some(port) = port.filter(|p| !p.is_empty()) {
        match port.parse::<u32>() {
            Ok(n) => rows.push(("Port".into(), n.to_string())),
            Err(_) => return Vec::new(),
        }
    }
    if !path.is_empty() {
        rows.push(("Path".into(), decoded(path)));
    }
    if let Some(query) = query.filter(|q| !q.is_empty()) {
        for (i, item) in query.split('&').enumerate() {
            let (name, value) = item.split_once('=').unwrap_or((item, ""));
            rows.push((format!("{}. {}", i + 1, decoded(name)), decoded(value)));
        }
    }
    if let Some(f) = fragment {
        rows.push(("Fragment".into(), decoded(f)));
    }
    rows
}

/// The parts of what was typed. They're read before decoding, so an encoded "&" or "=" stays
/// inside its value; a URL that was encoded as a whole is decoded first.
pub fn url_parts_of(input: &str, mode: UrlMode, plus_is_space: bool) -> Vec<(String, String)> {
    if mode != UrlMode::Decode {
        return url_parts(input);
    }
    let raw = url_parts(&if plus_is_space { input.replace('+', "%20") } else { input.to_string() });
    if raw.is_empty() {
        url_parts(&url_convert(input, UrlMode::Decode, plus_is_space).unwrap_or_default())
    } else {
        raw
    }
}

pub fn url_ui() -> Ui {
    TextUi::new()
        .options(vec![
            Field::segmented("mode", "Mode", &[("encode", "Encode"), ("encode_url", "Encode whole URL"), ("decode", "Decode")], "encode"),
            Field::toggle("plus_is_space", "Treat + as a space (form data)", true).when("mode", &["decode"]),
            Field::note("Encodes everything except letters, digits and - . _ ~ (for one query value or path part).").when("mode", &["encode"]),
            Field::note("Keeps the URL's structure (: / ? & = #) and encodes spaces, accents and other unsafe characters.").when("mode", &["encode_url"]),
            Field::note("Turns %20 and friends back into text.").when("mode", &["decode"]),
        ])
        .ui()
}

pub fn url_run(input: &str, opts: &Opts) -> TextOut {
    let mode = match opt_str(opts, "mode") {
        "encode_url" => UrlMode::EncodeUrl,
        "decode" => UrlMode::Decode,
        _ => UrlMode::Encode,
    };
    // The page sends every field; the command line may leave this one out.
    let plus = opts.get("plus_is_space").is_none() || opt_bool(opts, "plus_is_space");
    let mut out = match url_convert(input, mode, plus) {
        Some(v) => TextOut::text(v),
        None => TextOut::error("Not valid percent-encoding"),
    };
    out.rows = url_parts_of(input, mode, plus).into_iter().map(|(label, value)| Row { label, value, secret: false }).collect();
    out
}

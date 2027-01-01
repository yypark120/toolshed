//! JWT Decoder: shows a token's header and payload and when it expires. Nothing is verified and
//! nothing leaves the PC.

use crate::chars;
use crate::encode::base64_bytes;
use crate::json::{self, Json, Style};
use crate::time;
use toolshed_kit::{Field, Opts, TextOut, TextUi, Ui};

/// One part of the token as pretty-printed JSON with sorted keys.
pub fn decode(part: &str) -> Option<(String, Json)> {
    let text = String::from_utf8(base64_bytes(part)?).ok()?;
    let value = json::parse(&text, false).ok()?;
    if !matches!(value, Json::Object(_) | Json::Array(_)) {
        return None;
    }
    let pretty = json::write(&value, &Style { pretty: true, sort_keys: true, escape_slashes: false });
    Some((pretty, value))
}

fn claim(payload: &Json, key: &str) -> Option<f64> {
    let Json::Object(members) = payload else { return None };
    match &members.iter().find(|(k, _)| k == key)?.1 {
        Json::Int(digits) => digits.parse().ok(),
        Json::Float(n) => Some(*n),
        _ => None,
    }
}

pub fn ui() -> Ui {
    TextUi::new()
        .labels("Token", "Header and payload")
        .placeholder("Paste a JSON Web Token (a leading \"Bearer \" is fine)")
        .options(vec![Field::note("The signature isn't verified; decoding happens locally.")])
        .ui()
}

pub fn run(input: &str, _opts: &Opts) -> TextOut {
    if input.is_empty() {
        return TextOut::default();
    }
    let token = chars::trim_all(input).replace("Bearer ", "");
    let mut parts = token.split('.').filter(|p| !p.is_empty());
    let header = parts.next().and_then(decode);
    let payload = parts.next().and_then(decode);

    let mut sections = Vec::new();
    if header.is_none() || payload.is_none() {
        sections.push("That doesn't look like a JWT (header.payload.signature).".to_string());
    }
    if let Some((text, _)) = &header {
        sections.push(format!("Header\n{text}"));
    }
    if let Some((text, _)) = &payload {
        sections.push(format!("Payload\n{text}"));
    }
    let mut out = TextOut { output: sections.join("\n\n"), error: header.is_none() || payload.is_none(), ..Default::default() };
    if let Some((_, value)) = &payload {
        let now = time::now_seconds();
        for key in ["iat", "nbf", "exp"] {
            let Some(at) = claim(value, key) else { continue };
            let Some(mut date) = time::medium(at) else { continue };
            if key == "exp" {
                date.push_str(if at < now { "  (expired)" } else { "  (valid)" });
            }
            out = out.with_row(key, date);
        }
    }
    out
}

//! CSV ↔ JSON. The direction is picked from the first character, as on the Mac.

use crate::chars;
use crate::json::{self, Json, Style};
use toolshed_kit::{Opts, TextOut, TextUi, Ui};

pub fn parse_csv(text: &str) -> Vec<Vec<String>> {
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut row: Vec<String> = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut it = text.chars().peekable();
    while let Some(c) = it.next() {
        if quoted {
            if c == '"' {
                if it.peek() == Some(&'"') {
                    it.next();
                    field.push('"');
                } else {
                    quoted = false;
                }
            } else {
                field.push(c);
            }
            continue;
        }
        match c {
            '"' => quoted = true,
            ',' => row.push(std::mem::take(&mut field)),
            '\n' | '\r' => {
                if c == '\r' && it.peek() == Some(&'\n') {
                    it.next();
                }
                row.push(std::mem::take(&mut field));
                rows.push(std::mem::take(&mut row));
            }
            _ => field.push(c),
        }
    }
    if !field.is_empty() || !row.is_empty() {
        row.push(field);
        rows.push(row);
    }
    rows.retain(|r| !(r.len() == 1 && r[0].is_empty()));
    rows
}

/// Only text already written as a JSON number becomes one, so "02134", "+1" and long IDs stay
/// text, as do "nan" and "inf".
fn cell(v: &str) -> Json {
    let text = || Json::Str(v.to_string());
    let bytes = v.as_bytes();
    let digits = |from: usize| bytes[from..].iter().take_while(|b| b.is_ascii_digit()).count();
    let mut i = usize::from(bytes.first() == Some(&b'-'));
    let whole = digits(i);
    if whole == 0 || (whole > 1 && bytes[i] == b'0') {
        return text();
    }
    i += whole;
    if bytes.get(i) == Some(&b'.') {
        let n = digits(i + 1);
        if n == 0 {
            return text();
        }
        i += 1 + n;
    }
    if matches!(bytes.get(i), Some(b'e' | b'E')) {
        i += 1;
        if matches!(bytes.get(i), Some(b'+' | b'-')) {
            i += 1;
        }
        let n = digits(i);
        if n == 0 {
            return text();
        }
        i += n;
    }
    if i != bytes.len() || !(v.contains(['.', 'e', 'E']) || v.len() <= 15) {
        return text();
    }
    match v.parse::<f64>() {
        Ok(d) if d.is_finite() => {
            if d.fract() == 0.0 && d.abs() < 1e15 {
                Json::Int((d as i64).to_string())
            } else {
                Json::Float(d)
            }
        }
        _ => text(),
    }
}

pub fn csv_to_json(text: &str) -> (String, bool) {
    let rows = parse_csv(text);
    let Some((header, body)) = rows.split_first() else { return (String::new(), false) };
    // A repeated column name keeps the last column's value.
    let mut columns: Vec<(&String, usize)> = Vec::new();
    let mut seen = std::collections::HashMap::new();
    for (i, key) in header.iter().enumerate() {
        match seen.get(key) {
            Some(&at) => columns[at] = (key, i),
            None => {
                seen.insert(key, columns.len());
                columns.push((key, i));
            }
        }
    }
    columns.sort_by(|a, b| chars::mac_compare(a.0, b.0, true, true, true));
    let objects = body
        .iter()
        .map(|row| {
            Json::Object(columns.iter().map(|&(key, i)| (key.clone(), cell(row.get(i).map(String::as_str).unwrap_or("")))).collect())
        })
        .collect();
    // The columns are already in order, so the writer needn't sort every row again.
    (json::write(&Json::Array(objects), &Style { pretty: true, sort_keys: false, escape_slashes: false }), false)
}

pub fn json_to_csv(text: &str) -> (String, bool) {
    let Ok(value @ (Json::Array(_) | Json::Object(_))) = json::parse(text, false) else {
        return ("Invalid JSON.".into(), true);
    };
    let rows: Vec<Vec<(String, Json)>> = match value {
        Json::Object(o) => vec![o],
        Json::Array(items) => {
            let mut rows = Vec::with_capacity(items.len());
            for item in items {
                match item {
                    Json::Object(o) => rows.push(o),
                    _ => return ("Expected an array of objects.".into(), true),
                }
            }
            rows
        }
        _ => Vec::new(),
    };
    if rows.is_empty() {
        return ("Expected an array of objects.".into(), true);
    }
    let mut keys: Vec<&str> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for row in &rows {
        let mut names: Vec<&str> = row.iter().map(|(k, _)| k.as_str()).collect();
        names.sort_unstable();
        for name in names {
            if seen.insert(name) {
                keys.push(name);
            }
        }
    }
    fn escape(s: String) -> String {
        if s.contains([',', '"', '\n', '\r']) {
            format!("\"{}\"", s.replace('"', "\"\""))
        } else {
            s
        }
    }
    let compact = Style { pretty: false, sort_keys: false, escape_slashes: true };
    let mut lines = vec![keys.iter().map(|k| escape(k.to_string())).collect::<Vec<_>>().join(",")];
    for row in &rows {
        let by_name: std::collections::HashMap<&str, &Json> = row.iter().map(|(k, v)| (k.as_str(), v)).collect();
        let cells: Vec<String> = keys
            .iter()
            .map(|k| {
                escape(match by_name.get(k) {
                    None | Some(Json::Null) => String::new(),
                    Some(Json::Str(s)) => s.clone(),
                    Some(Json::Bool(b)) => b.to_string(),
                    Some(Json::Int(digits)) => digits.clone(),
                    Some(Json::Float(n)) => json::number(*n),
                    Some(nested) => json::write(nested, &compact),
                })
            })
            .collect();
        lines.push(cells.join(","));
    }
    (lines.join("\n"), false)
}

pub fn looks_like_json(text: &str) -> bool {
    chars::trim_all(text).starts_with(['[', '{'])
}

pub fn ui() -> Ui {
    TextUi::new()
        .labels("CSV or JSON (detected)", "Output")
        .accepts(&["csv", "json", "tsv", "txt"])
        .sample("name,age\nAda,36\nLinus,28")
        .ui()
}

pub fn run(input: &str, _opts: &Opts) -> TextOut {
    let json_in = looks_like_json(input);
    let (output, error) = if json_in { json_to_csv(input) } else { csv_to_json(input) };
    let out = TextOut { output, error, ..Default::default() };
    if input.is_empty() {
        out
    } else {
        out.with_row("Converted", if json_in { "JSON → CSV" } else { "CSV → JSON" })
    }
}

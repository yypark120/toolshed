//! Regex Tester: live highlighting, capture groups and replace.
//!
//! The Mac app uses ICU regular expressions; this uses `fancy-regex`, which covers the same
//! everyday syntax (classes, anchors, groups, named groups, lookaround, backreferences, atomic and
//! possessive groups) and gives up on a runaway pattern instead of hanging.

use fancy_regex::{Captures, Regex, RegexBuilder};
use toolshed_kit::{escape_html, opt_bool, opt_str, Field, Opts, TextOut, TextUi, Ui};

const PATTERN: &str = r"(\w+)@(\w+)\.com";
const SAMPLE: &str = "Contact ada@example.com or linus@kernel.com for details.";
/// Matches listed with their groups, as on the Mac.
const LISTED: usize = 50;
/// Matches highlighted and replaced before the tool stops looking.
const MOST: usize = 100_000;

pub fn compile(pattern: &str, case_insensitive: bool, multiline: bool) -> Option<Regex> {
    if pattern.is_empty() {
        return None;
    }
    RegexBuilder::new(pattern).case_insensitive(case_insensitive).multi_line(multiline).build().ok()
}

/// Expands a replacement the way `NSRegularExpression` does: `$1` is group 1, and a backslash
/// makes the next character literal.
pub fn expand(template: &str, caps: &Captures<'_, str>, groups: usize, out: &mut String) {
    let mut chars = template.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                if let Some(next) = chars.next() {
                    out.push(next);
                }
            }
            '$' => {
                if chars.peek() == Some(&'{') {
                    let mut rest = chars.clone();
                    rest.next();
                    let name: String = rest.by_ref().take_while(|&c| c != '}').collect();
                    let group = name.parse::<usize>().ok().map(|n| caps.get(n)).unwrap_or_else(|| caps.name(&name));
                    out.push_str(group.map_or("", |m| m.as_str()));
                    chars = rest;
                    continue;
                }
                let Some(first) = chars.peek().and_then(|c| c.to_digit(10)) else {
                    out.push('$');
                    continue;
                };
                chars.next();
                let mut number = first as usize;
                // Further digits belong to the number only while such a group exists.
                while let Some(d) = chars.peek().and_then(|c| c.to_digit(10)) {
                    let longer = number * 10 + d as usize;
                    if longer > groups {
                        break;
                    }
                    number = longer;
                    chars.next();
                }
                out.push_str(caps.get(number).map_or("", |m| m.as_str()));
            }
            c => out.push(c),
        }
    }
}

pub struct Found {
    pub count: usize,
    pub spans: Vec<(usize, usize)>,
    /// The first matches: the whole match, then each group (`None` if it took no part).
    pub listed: Vec<Vec<Option<String>>>,
    pub replaced: Option<String>,
    /// Why the search stopped early, if it did.
    pub stopped: Option<String>,
}

pub fn search(regex: &Regex, text: &str, replacement: &str) -> Found {
    let groups = regex.captures_len().saturating_sub(1);
    let mut found = Found { count: 0, spans: Vec::new(), listed: Vec::new(), replaced: None, stopped: None };
    let mut replaced = String::new();
    let mut last = 0;
    for caps in regex.captures_iter(text) {
        let caps = match caps {
            Ok(c) => c,
            Err(_) => {
                found.stopped = Some("This pattern takes too long on this text, so the search stopped early.".into());
                break;
            }
        };
        let Some(whole) = caps.get(0) else { continue };
        found.count += 1;
        found.spans.push((whole.start(), whole.end()));
        if found.listed.len() < LISTED {
            found.listed.push((0..=groups).map(|g| caps.get(g).map(|m| m.as_str().to_string())).collect());
        }
        if !replacement.is_empty() {
            replaced.push_str(&text[last..whole.start()]);
            expand(replacement, &caps, groups, &mut replaced);
            last = whole.end();
        }
        if found.count >= MOST {
            found.stopped = Some(format!("Stopped after {MOST} matches."));
            break;
        }
    }
    if !replacement.is_empty() {
        replaced.push_str(&text[last..]);
        found.replaced = Some(replaced);
    }
    found
}

fn highlight(text: &str, spans: &[(usize, usize)]) -> String {
    let mut out = String::with_capacity(text.len() + spans.len() * 26);
    let mut last = 0;
    for &(start, end) in spans {
        if start < last || end == start {
            continue;
        }
        out.push_str(&escape_html(&text[last..start]));
        out.push_str("<span class=\"hl\">");
        out.push_str(&escape_html(&text[start..end]));
        out.push_str("</span>");
        last = end;
    }
    out.push_str(&escape_html(&text[last..]));
    out
}

fn listing(listed: &[Vec<Option<String>>]) -> String {
    let mut out = String::new();
    for (i, groups) in listed.iter().enumerate() {
        out.push_str(&format!("{}. {}\n", i + 1, groups.first().and_then(Option::as_deref).unwrap_or("")));
        for (g, value) in groups.iter().enumerate().skip(1) {
            out.push_str(&format!("   group {g}: {}\n", value.as_deref().unwrap_or("–")));
        }
    }
    out.trim_end().to_string()
}

pub fn ui() -> Ui {
    TextUi::new()
        .labels("Test text", "Matches")
        .sample(SAMPLE)
        .options(vec![
            Field::text("pattern", "Pattern", PATTERN, "Regular expression"),
            Field::toggle("case_insensitive", "Ignore case", false),
            Field::toggle("multiline", "^ and $ match each line", true),
            Field::text("replacement", "Replace with", "", "Replacement ($1 for group 1)"),
        ])
        .ui()
}

pub fn run(input: &str, opts: &Opts) -> TextOut {
    let pattern = opts.get("pattern").and_then(|v| v.as_str()).unwrap_or(PATTERN);
    let multiline = opts.get("multiline").is_none() || opt_bool(opts, "multiline");
    let replacement = opt_str(opts, "replacement");
    let regex = compile(pattern, opt_bool(opts, "case_insensitive"), multiline);
    if regex.is_none() && !pattern.is_empty() {
        return TextOut::error("Invalid pattern");
    }
    let found = match &regex {
        Some(r) => search(r, input, replacement),
        None => Found { count: 0, spans: Vec::new(), listed: Vec::new(), replaced: None, stopped: None },
    };
    let summary = format!("{} match{}", found.count, if found.count == 1 { "" } else { "es" });
    let list = listing(&found.listed);

    let mut html = format!("<div class=\"dim\">{summary}</div>");
    if let Some(why) = &found.stopped {
        html.push_str(&format!("<div class=\"dim\">{}</div>", escape_html(why)));
    }
    let pre = |body: &str| format!("<div style=\"white-space:pre-wrap\">{body}</div>");
    // Past this size the highlighted copy only slows the page down.
    if input.len() <= 200_000 {
        html.push_str(&pre(&highlight(input, &found.spans)));
    }
    if !list.is_empty() {
        html.push_str(&format!("<hr>{}", pre(&escape_html(&list))));
    }
    if let Some(replaced) = &found.replaced {
        html.push_str(&format!("<hr><div class=\"dim\">Replaced</div>{}", pre(&escape_html(replaced))));
    }
    let output = match &found.replaced {
        Some(r) => r.clone(),
        None if list.is_empty() => summary,
        None => format!("{summary}\n\n{list}"),
    };
    TextOut::text(output).with_html(html)
}

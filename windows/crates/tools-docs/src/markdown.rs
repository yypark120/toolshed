//! The Mac's small Markdown → HTML converter: headings, lists, quotes, code, tables, links,
//! images and emphasis. Same rules, so the same text makes the same page.

use fancy_regex::{Captures, Regex};
use std::sync::OnceLock;

pub fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

fn regex(cell: &'static OnceLock<Regex>, pattern: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pattern).expect("a fixed pattern"))
}

macro_rules! re {
    ($pattern:literal) => {{
        static CELL: OnceLock<Regex> = OnceLock::new();
        regex(&CELL, $pattern)
    }};
}

fn group<'a>(captures: &Captures<'a, str>, n: usize) -> &'a str {
    captures.get(n).map(|m| m.as_str()).unwrap_or("")
}

/// Formatting inside a line.
pub fn inline(text: &str) -> String {
    let mut s = escape(text).replace('\u{1}', "");
    // Code, images and link addresses are set aside first, so the emphasis rules can't rewrite them.
    let mut kept: Vec<String> = Vec::new();
    let mut set_aside = |s: &mut String, pattern: &Regex, make: &dyn Fn(&Captures<str>, &mut dyn FnMut(String) -> String) -> String| {
        let mut out = String::new();
        let mut last = 0;
        for captures in pattern.captures_iter(s.as_str()).flatten() {
            let Some(whole) = captures.get(0) else { continue };
            out.push_str(&s[last..whole.start()]);
            let mut hold = |html: String| {
                kept.push(html);
                format!("\u{1}{}\u{1}", kept.len() - 1)
            };
            out.push_str(&make(&captures, &mut hold));
            last = whole.end();
        }
        out.push_str(&s[last..]);
        *s = out;
    };
    let attribute = |v: &str| v.replace('"', "&quot;");
    set_aside(&mut s, re!(r"`([^`]+)`"), &|c, hold| hold(format!("<code>{}</code>", group(c, 1))));
    set_aside(&mut s, re!(r"!\[([^\]]*)\]\(([^)\s]+)\)"), &|c, hold| {
        hold(format!("<img alt=\"{}\" src=\"{}\">", attribute(group(c, 1)), attribute(group(c, 2))))
    });
    set_aside(&mut s, re!(r"\[([^\]]+)\]\(([^)\s]+)\)"), &|c, hold| format!("<a href=\"{}\">{}</a>", hold(attribute(group(c, 2))), group(c, 1)));
    let rules: [(&Regex, &str); 5] = [
        (re!(r"\*\*([^*]+)\*\*"), "<strong>$1</strong>"),
        (re!(r"__([^_]+)__"), "<strong>$1</strong>"),
        (re!(r"(?<![*\w])\*([^*]+)\*(?!\w)"), "<em>$1</em>"),
        (re!(r"(?<![_\w])_([^_]+)_(?!\w)"), "<em>$1</em>"),
        (re!(r"~~([^~]+)~~"), "<del>$1</del>"),
    ];
    for (pattern, template) in rules {
        s = pattern.replace_all(&s, template).into_owned();
    }
    // Newest first: an image or link can hold code set aside before it.
    for (n, html) in kept.iter().enumerate().rev() {
        s = s.replace(&format!("\u{1}{n}\u{1}"), html);
    }
    s
}

fn cells(line: &str) -> Vec<String> {
    line.trim().trim_matches('|').split('|').map(|c| c.trim().to_string()).collect()
}

struct Page {
    out: Vec<String>,
    paragraph: Vec<String>,
    list: Option<&'static str>,
    table: Vec<Vec<String>>,
}

impl Page {
    fn flush_paragraph(&mut self) {
        if !self.paragraph.is_empty() {
            self.out.push(format!("<p>{}</p>", inline(&self.paragraph.join(" "))));
            self.paragraph.clear();
        }
    }

    fn close_list(&mut self) {
        if let Some(tag) = self.list.take() {
            self.out.push(format!("</{tag}>"));
        }
    }

    fn flush_table(&mut self) {
        let table = std::mem::take(&mut self.table);
        let Some(head) = table.first() else { return };
        let mut html = String::from("<table><thead><tr>");
        for cell in head {
            html.push_str(&format!("<th>{}</th>", inline(cell)));
        }
        html.push_str("</tr></thead><tbody>");
        // The second row is only a separator if it looks like one (|---|:--:|).
        let separated = table.len() > 1 && table[1].iter().all(|c| c.contains('-') && c.chars().all(|ch| "-: ".contains(ch)));
        for row in table.iter().skip(if separated { 2 } else { 1 }) {
            html.push_str("<tr>");
            for cell in row {
                html.push_str(&format!("<td>{}</td>", inline(cell)));
            }
            html.push_str("</tr>");
        }
        html.push_str("</tbody></table>");
        self.out.push(html);
    }

    fn open_list(&mut self, tag: &'static str) {
        if self.list != Some(tag) {
            self.close_list();
            self.out.push(format!("<{tag}>"));
            self.list = Some(tag);
        }
    }
}

/// The body of the page.
pub fn body(markdown: &str) -> String {
    let mut page = Page { out: Vec::new(), paragraph: Vec::new(), list: None, table: Vec::new() };
    let mut code: Option<Vec<&str>> = None;
    // "\r\n" is one line ending, so files saved on Windows read the same.
    let text = markdown.replace("\r\n", "\n");
    for raw in text.split(['\n', '\r', '\u{b}', '\u{c}', '\u{85}', '\u{2028}', '\u{2029}']) {
        let line = raw.trim();
        if line.starts_with("```") {
            match code.take() {
                Some(lines) => page.out.push(format!("<pre><code>{}</code></pre>", escape(&lines.join("\n")))),
                None => {
                    page.flush_paragraph();
                    page.close_list();
                    page.flush_table();
                    code = Some(Vec::new());
                }
            }
            continue;
        }
        if let Some(lines) = code.as_mut() {
            lines.push(raw);
            continue;
        }
        if line.starts_with('|') {
            page.flush_paragraph();
            page.close_list();
            page.table.push(cells(line));
            continue;
        }
        page.flush_table();
        if line.is_empty() {
            page.flush_paragraph();
            page.close_list();
            continue;
        }
        if let Ok(Some(c)) = re!(r"^(#{1,6})\s+(.*)$").captures(line) {
            page.flush_paragraph();
            page.close_list();
            let level = group(&c, 1).len();
            page.out.push(format!("<h{level}>{}</h{level}>", inline(group(&c, 2))));
            continue;
        }
        if line.chars().all(|c| "-*_".contains(c)) && line.chars().count() >= 3 {
            page.flush_paragraph();
            page.close_list();
            page.out.push("<hr>".into());
            continue;
        }
        if let Some(quote) = line.strip_prefix('>') {
            page.flush_paragraph();
            page.close_list();
            page.out.push(format!("<blockquote>{}</blockquote>", inline(quote.trim())));
            continue;
        }
        if let Ok(Some(c)) = re!(r"^[-*+]\s+(\[[ xX]\]\s+)?(.*)$").captures(line) {
            page.flush_paragraph();
            page.open_list("ul");
            let check = match c.get(1) {
                Some(mark) if mark.as_str().to_lowercase().contains('x') => "\u{2611} ",
                Some(_) => "\u{2610} ",
                None => "",
            };
            page.out.push(format!("<li>{check}{}</li>", inline(group(&c, 2))));
            continue;
        }
        if let Ok(Some(c)) = re!(r"^\d+[.)]\s+(.*)$").captures(line) {
            page.flush_paragraph();
            page.open_list("ol");
            page.out.push(format!("<li>{}</li>", inline(group(&c, 1))));
            continue;
        }
        page.paragraph.push(line.to_string());
    }
    if let Some(lines) = code {
        page.out.push(format!("<pre><code>{}</code></pre>", escape(&lines.join("\n"))));
    }
    page.flush_paragraph();
    page.close_list();
    page.flush_table();
    page.out.join("\n")
}

/// A whole styled page. `style` is "Clean", "Serif" or "GitHub". `base` is the address that
/// relative picture and link paths start from.
pub fn html(markdown: &str, title: &str, style: &str, base: Option<&str>) -> String {
    let font = match style {
        "Serif" => "font-family: Cambria, Georgia, serif; font-size: 12pt;",
        "GitHub" => "font-family: 'Segoe UI', 'Helvetica Neue', sans-serif; font-size: 11pt;",
        _ => "font-family: 'Segoe UI Variable Text', 'Segoe UI', sans-serif; font-size: 11.5pt;",
    };
    let rules = if style == "GitHub" { "h1, h2 { border-bottom: 1px solid #ddd; padding-bottom: .3em; }" } else { "" };
    let base = base.map(|b| format!("<base href=\"{b}\">")).unwrap_or_default();
    // The margins belong to the printed page, so every page has them, not just the first and last.
    format!(
        "<!doctype html><html><head><meta charset=\"utf-8\">{base}<title>{}</title><style>
@page {{ size: letter; margin: 54px 64px; }}
body {{ {font} line-height: 1.55; color: #1d1d1f; margin: 0; }}
body > :first-child {{ margin-top: 0; }}
h1, h2, h3 {{ line-height: 1.25; margin: 1.4em 0 0.5em; break-after: avoid; }} h1 {{ font-size: 1.9em; }} h2 {{ font-size: 1.45em; }}
{rules}
code {{ font-family: 'Cascadia Mono', Consolas, monospace; font-size: 0.9em; background: #f2f2f5; padding: 1px 4px; border-radius: 4px; }}
pre {{ background: #f5f5f7; padding: 12px 14px; border-radius: 8px; overflow-wrap: anywhere; white-space: pre-wrap; }}
pre code {{ background: none; padding: 0; }}
blockquote {{ border-left: 3px solid #c7c7cc; margin: 0; padding: 2px 14px; color: #555; }}
table {{ border-collapse: collapse; margin: 1em 0; }} th, td {{ border: 1px solid #d2d2d7; padding: 6px 10px; }} th {{ background: #f5f5f7; }}
tr, img {{ break-inside: avoid; }}
img {{ max-width: 100%; }} a {{ color: #0066cc; }} hr {{ border: none; border-top: 1px solid #d2d2d7; margin: 2em 0; }}
</style></head><body>
{}
</body></html>
",
        escape(title),
        body(markdown)
    )
}

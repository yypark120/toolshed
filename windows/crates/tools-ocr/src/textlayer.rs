//! The text a PDF page already carries, with where each character sits: for Extract Text, for
//! deciding which pages are scans, and for Redact's search.

use crate::pdf::{self, Matrix, PageBox, Rect};
use lopdf::content::Content;
use lopdf::{Dictionary, Document, Encoding, Object, ObjectId};
use std::collections::HashMap;

#[derive(Debug, Clone)]
pub struct Glyph {
    pub text: String,
    /// On the displayed page (see [`Rect`]).
    pub rect: Rect,
}

/// A page's text in reading order, with the box each character came from (none for the spaces and
/// line breaks worked out from the layout).
#[derive(Debug, Default)]
pub struct PageText {
    pub text: String,
    /// `(byte offset in text, byte length, box)`.
    pub boxes: Vec<(usize, usize, Rect)>,
}

impl PageText {
    /// Characters that aren't whitespace.
    pub fn letters(&self) -> usize {
        self.text.chars().filter(|c| !c.is_whitespace()).count()
    }

    /// The boxes of the characters in a byte range, one rectangle per line they cover.
    pub fn rects(&self, from: usize, to: usize) -> Vec<Rect> {
        let mut out: Vec<Rect> = Vec::new();
        for &(at, len, r) in &self.boxes {
            if at + len <= from || at >= to {
                continue;
            }
            match out.last_mut() {
                // Same line: most of the height shared.
                Some(last) if (r.y + r.h / 2.0 - (last.y + last.h / 2.0)).abs() < last.h.max(r.h) * 0.5 => {
                    let (x0, y0) = (last.x.min(r.x), last.y.min(r.y));
                    let (x1, y1) = ((last.x + last.w).max(r.x + r.w), (last.y + last.h).max(r.y + r.h));
                    *last = Rect { x: x0, y: y0, w: x1 - x0, h: y1 - y0 };
                }
                _ => out.push(r),
            }
        }
        out
    }

    /// The text of the characters whose boxes touch the rectangle.
    pub fn inside(&self, area: &Rect) -> String {
        let mut out = String::new();
        let mut end = usize::MAX;
        for &(at, len, r) in &self.boxes {
            if !area.intersects(&r) {
                continue;
            }
            if at != end && !out.is_empty() {
                // Keep the spaces between neighbours.
                out.push(' ');
            }
            out.push_str(&self.text[at..at + len]);
            end = at + len;
        }
        out
    }
}

struct Font<'a> {
    two_byte: bool,
    encoding: Option<Encoding<'a>>,
    widths: HashMap<u32, f64>,
    default_width: f64,
    /// Glyph units → text units (Type 3 fonts choose their own).
    unit: f64,
}

// Widths of the printable ASCII characters (32…126) in the standard fonts, which PDFs may use
// without listing widths.
pub(crate) const HELVETICA: [u16; 95] = [
    278, 278, 355, 556, 556, 889, 667, 191, 333, 333, 389, 584, 278, 333, 278, 278, 556, 556, 556, 556, 556, 556, 556, 556, 556, 556, 278, 278, 584, 584,
    584, 556, 1015, 667, 667, 722, 722, 667, 611, 778, 722, 278, 500, 667, 556, 833, 722, 778, 667, 778, 722, 667, 611, 722, 667, 944, 667, 667, 611, 278,
    278, 278, 469, 556, 333, 556, 556, 500, 556, 556, 278, 556, 556, 222, 222, 500, 222, 833, 556, 556, 556, 556, 333, 500, 278, 556, 500, 722, 500, 500,
    500, 334, 260, 334, 584,
];
pub(crate) const TIMES: [u16; 95] = [
    250, 333, 408, 500, 500, 833, 778, 180, 333, 333, 500, 564, 250, 333, 250, 278, 500, 500, 500, 500, 500, 500, 500, 500, 500, 500, 278, 278, 564, 564,
    564, 444, 921, 722, 667, 667, 722, 611, 556, 722, 722, 333, 389, 722, 611, 889, 722, 722, 556, 722, 667, 556, 611, 722, 722, 944, 722, 722, 611, 333,
    278, 333, 469, 500, 333, 444, 500, 444, 500, 444, 333, 500, 500, 278, 278, 500, 278, 778, 500, 500, 500, 500, 333, 389, 278, 500, 500, 722, 500, 500,
    444, 480, 200, 480, 541,
];

fn load_font<'a>(doc: &'a Document, font: &'a Dictionary) -> Font<'a> {
    let subtype = font.get(b"Subtype").and_then(Object::as_name).unwrap_or(b"");
    let two_byte = subtype == b"Type0";
    let encoding = font.get_font_encoding(doc).ok();
    let mut widths = HashMap::new();
    let mut default_width = 500.0;
    let mut unit = 0.001;
    if two_byte {
        default_width = 1000.0;
        let descendant = pdf::get(doc, font, b"DescendantFonts")
            .and_then(|o| o.as_array().ok())
            .and_then(|a| a.first())
            .map(|o| pdf::resolve(doc, o))
            .and_then(|o| o.as_dict().ok());
        if let Some(d) = descendant {
            if let Some(w) = pdf::get(doc, d, b"DW").and_then(|o| pdf::number(doc, o)) {
                default_width = w;
            }
            if let Some(list) = pdf::get(doc, d, b"W").and_then(|o| o.as_array().ok()) {
                // Either "first [w w w]" or "first last w".
                let mut i = 0;
                while i + 1 < list.len() {
                    let Some(first) = pdf::number(doc, &list[i]) else { break };
                    match pdf::resolve(doc, &list[i + 1]) {
                        Object::Array(values) => {
                            for (n, v) in values.iter().take(70_000).enumerate() {
                                if let Some(v) = pdf::number(doc, v) {
                                    widths.insert(first as u32 + n as u32, v);
                                }
                            }
                            i += 2;
                        }
                        _ => {
                            let (Some(last), Some(w)) = (pdf::number(doc, &list[i + 1]), list.get(i + 2).and_then(|o| pdf::number(doc, o))) else { break };
                            for code in (first as u32)..=(last as u32).min(first as u32 + 70_000) {
                                widths.insert(code, w);
                            }
                            i += 3;
                        }
                    }
                }
            }
        }
    } else {
        let first = pdf::get(doc, font, b"FirstChar").and_then(|o| pdf::number(doc, o)).unwrap_or(0.0) as u32;
        if let Some(list) = pdf::get(doc, font, b"Widths").and_then(|o| o.as_array().ok()) {
            for (n, v) in list.iter().take(512).enumerate() {
                if let Some(v) = pdf::number(doc, v) {
                    widths.insert(first + n as u32, v);
                }
            }
        } else {
            let base = font.get(b"BaseFont").and_then(Object::as_name).unwrap_or(b"");
            let base = String::from_utf8_lossy(base);
            if base.contains("Courier") {
                default_width = 600.0;
            } else {
                let table = if base.contains("Times") { &TIMES } else { &HELVETICA };
                for (n, w) in table.iter().enumerate() {
                    widths.insert(32 + n as u32, *w as f64);
                }
                default_width = 556.0;
            }
        }
        if let Some(missing) = pdf::dict(doc, font, b"FontDescriptor").and_then(|d| pdf::get(doc, d, b"MissingWidth")).and_then(|o| pdf::number(doc, o)) {
            if missing > 0.0 {
                default_width = missing;
            }
        }
        if subtype == b"Type3" {
            unit = pdf::get(doc, font, b"FontMatrix").map(|o| pdf::numbers(doc, o)).and_then(|m| m.first().copied()).unwrap_or(0.001);
        }
    }
    Font { two_byte, encoding, widths, default_width, unit }
}

#[derive(Clone)]
struct State {
    ctm: Matrix,
    font: Option<(usize, f64)>,
    char_spacing: f64,
    word_spacing: f64,
    scale: f64,
    leading: f64,
    rise: f64,
}

/// A character with its baseline, before it is put into lines.
struct Placed {
    text: String,
    rect: Rect,
    /// Where the next character would start, and the baseline it sits on, on the displayed page.
    origin: (f64, f64),
    end: (f64, f64),
    size: f64,
}

struct Reader<'a> {
    doc: &'a Document,
    fonts: Vec<Font<'a>>,
    glyphs: Vec<Placed>,
    to_display: Matrix,
    budget: usize,
}

impl<'a> Reader<'a> {
    fn font(&mut self, resources: &'a Dictionary, name: &[u8]) -> Option<usize> {
        let fonts = pdf::dict(self.doc, resources, b"Font")?;
        let font = pdf::dict(self.doc, fonts, name)?;
        self.fonts.push(load_font(self.doc, font));
        Some(self.fonts.len() - 1)
    }

    fn show(&mut self, bytes: &[u8], state: &State, tm: &mut Matrix) {
        let Some((index, size)) = state.font else { return };
        let font = &self.fonts[index];
        let step = if font.two_byte { 2 } else { 1 };
        for chunk in bytes.chunks(step) {
            let code = chunk.iter().fold(0u32, |a, &b| a * 256 + b as u32);
            let width = font.widths.get(&code).copied().unwrap_or(font.default_width) * font.unit;
            let text = font.encoding.as_ref().and_then(|e| e.bytes_to_string(chunk).ok()).unwrap_or_default();
            let mut advance = width * size + state.char_spacing;
            if step == 1 && code == 32 {
                advance += state.word_spacing;
            }
            let advance = advance * state.scale;
            let m = tm.then(&state.ctm).then(&self.to_display);
            let glyph_width = width * size * state.scale;
            let origin = m.apply(0.0, state.rise);
            let end = m.apply(glyph_width, state.rise);
            let above = m.apply(0.0, state.rise + size * 0.8);
            let rect = Rect::from_bounds(m.bounds(0.0, state.rise - size * 0.22, glyph_width, state.rise + size * 0.8));
            let height = (above.0 - origin.0).hypot(above.1 - origin.1) / 0.8;
            if !text.is_empty() && text != "\u{0}" && rect.w.is_finite() && rect.h.is_finite() {
                self.glyphs.push(Placed { text, rect, origin, end, size: height });
            }
            *tm = Matrix([1.0, 0.0, 0.0, 1.0, advance, 0.0]).then(tm);
        }
    }

    fn run(&mut self, content: &[u8], resources: &'a Dictionary, mut state: State, depth: usize) {
        let Ok(content) = Content::decode(content) else { return };
        let mut stack: Vec<State> = Vec::new();
        let mut loaded: HashMap<Vec<u8>, usize> = HashMap::new();
        let (mut tm, mut line) = (Matrix::IDENTITY, Matrix::IDENTITY);
        for op in &content.operations {
            if self.budget == 0 {
                return;
            }
            self.budget -= 1;
            let o = &op.operands;
            let n = |i: usize| o.get(i).and_then(|v| pdf::number(self.doc, v)).unwrap_or(0.0);
            let matrix = || Matrix([n(0), n(1), n(2), n(3), n(4), n(5)]);
            match op.operator.as_str() {
                "q" => stack.push(state.clone()),
                "Q" => {
                    if let Some(s) = stack.pop() {
                        state = s;
                    }
                }
                "cm" if o.len() == 6 => state.ctm = matrix().then(&state.ctm),
                "BT" => (tm, line) = (Matrix::IDENTITY, Matrix::IDENTITY),
                "Tf" => {
                    let name = o.first().and_then(|v| v.as_name().ok()).unwrap_or(b"").to_vec();
                    let index = match loaded.get(&name) {
                        Some(i) => Some(*i),
                        None => {
                            let i = self.font(resources, &name);
                            if let Some(i) = i {
                                loaded.insert(name, i);
                            }
                            i
                        }
                    };
                    state.font = index.map(|i| (i, n(1)));
                }
                "Tm" if o.len() == 6 => {
                    line = matrix();
                    tm = line;
                }
                "Td" | "TD" => {
                    if op.operator == "TD" {
                        state.leading = -n(1);
                    }
                    line = Matrix([1.0, 0.0, 0.0, 1.0, n(0), n(1)]).then(&line);
                    tm = line;
                }
                "T*" => {
                    line = Matrix([1.0, 0.0, 0.0, 1.0, 0.0, -state.leading]).then(&line);
                    tm = line;
                }
                "TL" => state.leading = n(0),
                "Tc" => state.char_spacing = n(0),
                "Tw" => state.word_spacing = n(0),
                "Tz" => state.scale = n(0) / 100.0,
                "Ts" => state.rise = n(0),
                "Tj" | "'" | "\"" => {
                    if op.operator != "Tj" {
                        if op.operator == "\"" {
                            state.word_spacing = n(0);
                            state.char_spacing = n(1);
                        }
                        line = Matrix([1.0, 0.0, 0.0, 1.0, 0.0, -state.leading]).then(&line);
                        tm = line;
                    }
                    if let Some(Object::String(s, _)) = o.last() {
                        self.show(s, &state, &mut tm);
                    }
                }
                "TJ" => {
                    let Some(Ok(items)) = o.first().map(Object::as_array) else { continue };
                    for item in items {
                        match item {
                            Object::String(s, _) => self.show(s, &state, &mut tm),
                            other => {
                                if let (Some(v), Some((_, size))) = (pdf::number(self.doc, other), state.font) {
                                    let dx = -v / 1000.0 * size * state.scale;
                                    tm = Matrix([1.0, 0.0, 0.0, 1.0, dx, 0.0]).then(&tm);
                                }
                            }
                        }
                    }
                }
                "Do" if depth < 8 => {
                    let Some(Ok(name)) = o.first().map(Object::as_name) else { continue };
                    let Some(xobjects) = pdf::dict(self.doc, resources, b"XObject") else { continue };
                    let Some(Object::Stream(form)) = pdf::get(self.doc, xobjects, name) else { continue };
                    if form.dict.get(b"Subtype").and_then(Object::as_name).ok() != Some(b"Form".as_slice()) {
                        continue;
                    }
                    let inner = pdf::dict(self.doc, &form.dict, b"Resources").unwrap_or(resources);
                    let mut s = state.clone();
                    let m = pdf::get(self.doc, &form.dict, b"Matrix").map(|o| pdf::numbers(self.doc, o)).unwrap_or_default();
                    if m.len() == 6 {
                        s.ctm = Matrix([m[0], m[1], m[2], m[3], m[4], m[5]]).then(&s.ctm);
                    }
                    let bytes = form.decompressed_content().unwrap_or_else(|_| form.content.clone());
                    self.run(&bytes, inner, s, depth + 1);
                }
                _ => {}
            }
        }
    }
}

/// Reads the text of one page.
pub fn page_text(doc: &Document, page: ObjectId) -> PageText {
    let page_box = PageBox::of(doc, page);
    let empty: &Dictionary = {
        static EMPTY: std::sync::OnceLock<Dictionary> = std::sync::OnceLock::new();
        EMPTY.get_or_init(Dictionary::new)
    };
    let resources = pdf::inherited(doc, page, b"Resources").and_then(|o| o.as_dict().ok()).unwrap_or(empty);
    let content = doc.get_page_content(page);
    let mut reader = Reader { doc, fonts: Vec::new(), glyphs: Vec::new(), to_display: page_box.to_display(), budget: 2_000_000 };
    let state = State { ctm: Matrix::IDENTITY, font: None, char_spacing: 0.0, word_spacing: 0.0, scale: 1.0, leading: 0.0, rise: 0.0 };
    reader.run(&content, resources, state, 0);
    assemble(reader.glyphs)
}

/// Content order, with spaces and line breaks where the positions call for them.
fn assemble(glyphs: Vec<Placed>) -> PageText {
    let mut out = PageText::default();
    // The previous character's start, end, size, and the direction its line runs.
    let mut previous: Option<((f64, f64), (f64, f64), f64)> = None;
    let mut direction = (1.0, 0.0);
    for g in glyphs {
        let size = g.size.max(1.0);
        let (dx, dy) = (g.end.0 - g.origin.0, g.end.1 - g.origin.1);
        let length = dx.hypot(dy);
        if length > 1e-6 {
            direction = (dx / length, dy / length);
        }
        if let Some((start, end, last_size)) = previous {
            let unit = size.min(last_size);
            let (gx, gy) = (g.origin.0 - end.0, g.origin.1 - end.1);
            let along = gx * direction.0 + gy * direction.1;
            let across = (gx * direction.1 - gy * direction.0).abs();
            let back = (g.origin.0 - start.0) * direction.0 + (g.origin.1 - start.1) * direction.1;
            if across > unit * 0.5 || back < -unit * 0.5 {
                while out.text.ends_with(' ') {
                    out.text.pop();
                }
                out.text.push('\n');
            } else if back.abs() < unit * 0.05 && out.text.ends_with(g.text.as_str()) {
                // The same letter drawn twice in place (fake bold).
                continue;
            } else if along > unit * 0.18 && !out.text.ends_with([' ', '\n']) && !g.text.starts_with(' ') {
                out.text.push(' ');
            }
        }
        previous = Some((g.origin, g.end, size));
        let at = out.text.len();
        out.text.push_str(&g.text);
        if !g.text.trim().is_empty() {
            out.boxes.push((at, g.text.len(), g.rect));
        }
    }
    let trimmed = out.text.trim_end().len();
    out.text.truncate(trimmed);
    out
}

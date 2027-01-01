//! AcroForm fields: listing them, setting real field values, drawing their appearances so every
//! viewer shows the values, and flattening them into the page.

use crate::fonts::TextFont;
use crate::pdf::{self, num, Matrix, PageBox, Rect};
use lopdf::{dictionary, Dictionary, Document, Object, ObjectId, Stream, StringFormat};
use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use toolshed_kit::{bail, Result};

const READ_ONLY: i64 = 1;
const MULTILINE: i64 = 1 << 12;
const PASSWORD: i64 = 1 << 13;
const RADIO: i64 = 1 << 15;
const PUSH_BUTTON: i64 = 1 << 16;
const COMBO: i64 = 1 << 17;
const MULTI_SELECT: i64 = 1 << 21;
const COMB: i64 = 1 << 24;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    Text,
    Checkbox,
    Radio,
    Choice,
    Button,
    Signature,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::Text => "text",
            Kind::Checkbox => "checkbox",
            Kind::Radio => "radio",
            Kind::Choice => "choice",
            Kind::Button => "button",
            Kind::Signature => "signature",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Widget {
    pub id: ObjectId,
    pub page: usize,
    /// On the displayed page.
    pub rect: Rect,
    /// A checkbox or radio button's "on" state.
    pub on: Option<String>,
}

#[derive(Debug, Clone)]
pub struct Field {
    /// The full name, which values are set by.
    pub name: String,
    pub id: ObjectId,
    pub kind: Kind,
    pub flags: i64,
    /// Text, the on-state's name, or the chosen export value(s) joined with newlines.
    pub value: String,
    /// `(value to set, label to show)` for radio buttons and choices.
    pub options: Vec<(String, String)>,
    pub max_len: Option<usize>,
    pub widgets: Vec<Widget>,
}

impl Field {
    pub fn read_only(&self) -> bool {
        self.flags & READ_ONLY != 0
    }
    pub fn multiline(&self) -> bool {
        self.kind == Kind::Text && self.flags & MULTILINE != 0
    }
    pub fn multi_select(&self) -> bool {
        self.kind == Kind::Choice && self.flags & MULTI_SELECT != 0
    }
}

fn text_of(doc: &Document, object: &Object) -> String {
    match pdf::resolve(doc, object) {
        s @ Object::String(..) => lopdf::decode_text_string(s).unwrap_or_default(),
        Object::Name(n) => String::from_utf8_lossy(n).into_owned(),
        Object::Array(a) => a.iter().map(|o| text_of(doc, o)).collect::<Vec<_>>().join("\n"),
        _ => String::new(),
    }
}

/// A field attribute, which kids take from their parents.
fn attribute<'a>(doc: &'a Document, id: ObjectId, key: &[u8]) -> Option<&'a Object> {
    let mut node = doc.get_dictionary(id).ok()?;
    for _ in 0..64 {
        if let Some(v) = pdf::get(doc, node, key) {
            return Some(v);
        }
        node = pdf::dict(doc, node, b"Parent")?;
    }
    None
}

fn acroform(doc: &Document) -> Option<&Dictionary> {
    pdf::dict(doc, doc.catalog().ok()?, b"AcroForm")
}

pub fn annotations(doc: &Document, page: ObjectId) -> Vec<ObjectId> {
    let Ok(node) = doc.get_dictionary(page) else { return Vec::new() };
    pdf::get(doc, node, b"Annots")
        .and_then(|o| o.as_array().ok())
        .map(|a| a.iter().filter_map(|o| o.as_reference().ok()).collect())
        .unwrap_or_default()
}

/// Gives annotations written directly into a page's list ids of their own, so they can be edited.
pub fn indirect_annotations(doc: &mut Document) {
    let pages: Vec<ObjectId> = doc.get_pages().into_values().collect();
    for page in pages {
        let Some(list) = doc.get_dictionary(page).ok().and_then(|d| pdf::get(doc, d, b"Annots")).and_then(|o| o.as_array().ok()).cloned() else {
            continue;
        };
        if list.iter().all(|o| matches!(o, Object::Reference(_))) {
            continue;
        }
        let list: Vec<Object> = list
            .into_iter()
            .map(|o| match o {
                Object::Reference(_) => o,
                other => doc.add_object(other).into(),
            })
            .collect();
        if let Ok(d) = doc.get_dictionary_mut(page) {
            d.set("Annots", list);
        }
    }
}

fn subtype(doc: &Document, id: ObjectId) -> Vec<u8> {
    doc.get_dictionary(id).ok().and_then(|d| d.get(b"Subtype").and_then(Object::as_name).ok()).unwrap_or(b"").to_vec()
}

/// The names of a button widget's appearance states other than Off.
fn on_state(doc: &Document, widget: ObjectId) -> Option<String> {
    let node = doc.get_dictionary(widget).ok()?;
    let ap = pdf::dict(doc, node, b"AP")?;
    let normal = pdf::dict(doc, ap, b"N")?;
    normal.iter().map(|(k, _)| String::from_utf8_lossy(k).into_owned()).find(|k| k != "Off")
}

/// Every terminal field with the places it appears.
pub fn fields(doc: &Document) -> Vec<Field> {
    let pages: Vec<ObjectId> = doc.get_pages().into_values().collect();
    let mut on_page: HashMap<ObjectId, usize> = HashMap::new();
    let boxes: Vec<PageBox> = pages.iter().map(|&p| PageBox::of(doc, p)).collect();
    for (i, &p) in pages.iter().enumerate() {
        for a in annotations(doc, p) {
            on_page.entry(a).or_insert(i);
        }
    }
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let roots: Vec<ObjectId> = acroform(doc)
        .and_then(|f| pdf::get(doc, f, b"Fields"))
        .and_then(|o| o.as_array().ok())
        .map(|a| a.iter().filter_map(|o| o.as_reference().ok()).collect())
        .unwrap_or_default();
    for root in roots {
        walk(doc, root, "", &on_page, &boxes, &mut seen, &mut out, 0);
    }
    // Widgets a page shows that the form's list leaves out.
    for &p in &pages {
        for a in annotations(doc, p) {
            if seen.contains(&a) || subtype(doc, a) != b"Widget" {
                continue;
            }
            let mut top = a;
            for _ in 0..32 {
                match doc.get_dictionary(top).ok().and_then(|d| d.get(b"Parent").and_then(Object::as_reference).ok()) {
                    Some(parent) => top = parent,
                    None => break,
                }
            }
            if !seen.contains(&top) {
                walk(doc, top, "", &on_page, &boxes, &mut seen, &mut out, 0);
            }
        }
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn walk(
    doc: &Document,
    id: ObjectId,
    prefix: &str,
    on_page: &HashMap<ObjectId, usize>,
    boxes: &[PageBox],
    seen: &mut HashSet<ObjectId>,
    out: &mut Vec<Field>,
    depth: usize,
) {
    if depth > 16 || !seen.insert(id) {
        return;
    }
    let Ok(node) = doc.get_dictionary(id) else { return };
    let part = node.get(b"T").map(|o| text_of(doc, o)).unwrap_or_default();
    let name = match (prefix.is_empty(), part.is_empty()) {
        (true, _) => part.clone(),
        (false, true) => prefix.to_string(),
        (false, false) => format!("{prefix}.{part}"),
    };
    let kids: Vec<ObjectId> = pdf::get(doc, node, b"Kids")
        .and_then(|o| o.as_array().ok())
        .map(|a| a.iter().filter_map(|o| o.as_reference().ok()).collect())
        .unwrap_or_default();
    let is_field = |k: &ObjectId| doc.get_dictionary(*k).is_ok_and(|d| d.has(b"T") || d.has(b"Kids"));
    if kids.iter().any(is_field) {
        for kid in kids {
            walk(doc, kid, &name, on_page, boxes, seen, out, depth + 1);
        }
        return;
    }
    let mut widget_ids: Vec<ObjectId> = kids;
    if subtype(doc, id) == b"Widget" {
        widget_ids.push(id);
    }
    let flags = attribute(doc, id, b"Ff").and_then(|o| o.as_i64().ok()).unwrap_or(0);
    let kind = match attribute(doc, id, b"FT").and_then(|o| o.as_name().ok()) {
        Some(b"Tx") => Kind::Text,
        Some(b"Ch") => Kind::Choice,
        Some(b"Sig") => Kind::Signature,
        Some(b"Btn") if flags & PUSH_BUTTON != 0 => Kind::Button,
        Some(b"Btn") if flags & RADIO != 0 => Kind::Radio,
        Some(b"Btn") => Kind::Checkbox,
        _ => return,
    };
    let widgets: Vec<Widget> = widget_ids
        .into_iter()
        .filter_map(|w| {
            seen.insert(w);
            let page = *on_page.get(&w)?;
            let node = doc.get_dictionary(w).ok()?;
            let r = pdf::numbers(doc, node.get(b"Rect").ok()?);
            if r.len() != 4 {
                return None;
            }
            let rect = Rect::from_bounds(boxes[page].to_display().bounds(r[0], r[1], r[2], r[3]));
            let on = matches!(kind, Kind::Checkbox | Kind::Radio).then(|| on_state(doc, w).unwrap_or_else(|| "Yes".into()));
            Some(Widget { id: w, page, rect, on })
        })
        .collect();
    if widgets.is_empty() {
        return;
    }
    let value = attribute(doc, id, b"V").map(|o| text_of(doc, o)).unwrap_or_default();
    let export: Vec<(String, String)> = attribute(doc, id, b"Opt")
        .and_then(|o| o.as_array().ok())
        .map(|a| {
            a.iter()
                .map(|o| match pdf::resolve(doc, o) {
                    Object::Array(pair) if pair.len() == 2 => (text_of(doc, &pair[0]), text_of(doc, &pair[1])),
                    other => (text_of(doc, other), text_of(doc, other)),
                })
                .collect()
        })
        .unwrap_or_default();
    let options = match kind {
        Kind::Choice => export,
        Kind::Radio => {
            let mut options: Vec<(String, String)> = Vec::new();
            for (i, w) in widgets.iter().enumerate() {
                let on = w.on.clone().unwrap_or_default();
                if !options.iter().any(|o| o.0 == on) {
                    let label = export.get(i).map_or_else(|| on.clone(), |e| e.1.clone());
                    options.push((on, label));
                }
            }
            options
        }
        _ => Vec::new(),
    };
    let max_len = attribute(doc, id, b"MaxLen").and_then(|o| o.as_i64().ok()).filter(|n| *n > 0).map(|n| n as usize);
    let name = if name.is_empty() { format!("#{}", id.0) } else { name };
    out.push(Field { name, id, kind, flags, value, options, max_len, widgets });
}

/// Writes a field's new value into the document. Appearances are redrawn by [`draw_appearances`].
fn set_value(doc: &mut Document, field: &Field, value: &serde_json::Value) -> Result<()> {
    use serde_json::Value;
    if field.read_only() {
        bail!("“{}” can't be changed: the form marks it read-only.", field.name);
    }
    let string = |v: &Value| match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    };
    match field.kind {
        Kind::Text => {
            let mut text = string(value);
            if let Some(max) = field.max_len {
                text = text.chars().take(max).collect();
            }
            let node = doc.get_dictionary_mut(field.id)?;
            node.set("V", lopdf::text_string(&text));
            node.remove(b"RV");
        }
        Kind::Checkbox | Kind::Radio => {
            let wanted = match value {
                Value::Bool(true) => field.widgets.first().and_then(|w| w.on.clone()).unwrap_or_else(|| "Yes".into()),
                Value::Bool(false) | Value::Null => "Off".into(),
                other => {
                    let s = string(other);
                    // Accept the label shown for a radio button as well as its state name.
                    field.options.iter().find(|o| o.0 == s).or_else(|| field.options.iter().find(|o| o.1 == s)).map_or_else(
                        || {
                            if s.is_empty() || !field.widgets.iter().any(|w| w.on.as_deref() == Some(s.as_str())) {
                                "Off".into()
                            } else {
                                s.clone()
                            }
                        },
                        |o| o.0.clone(),
                    )
                }
            };
            doc.get_dictionary_mut(field.id)?.set("V", Object::Name(wanted.clone().into_bytes()));
            for w in &field.widgets {
                let state = if w.on.as_deref() == Some(wanted.as_str()) { wanted.clone() } else { "Off".into() };
                doc.get_dictionary_mut(w.id)?.set("AS", Object::Name(state.into_bytes()));
            }
        }
        Kind::Choice => {
            let chosen: Vec<String> = match value {
                Value::Array(a) => a.iter().map(string).collect(),
                other => vec![string(other)],
            };
            // Labels are accepted too; the export value is what the form stores.
            let chosen: Vec<String> = chosen
                .into_iter()
                .filter(|s| !s.is_empty())
                .map(|s| field.options.iter().find(|o| o.0 == s).or_else(|| field.options.iter().find(|o| o.1 == s)).map_or(s, |o| o.0.clone()))
                .collect();
            let node = doc.get_dictionary_mut(field.id)?;
            node.remove(b"I");
            match chosen.as_slice() {
                [one] => node.set("V", lopdf::text_string(one)),
                [] => node.set("V", Object::String(Vec::new(), StringFormat::Literal)),
                many => node.set("V", Object::Array(many.iter().map(|s| lopdf::text_string(s)).collect())),
            }
        }
        Kind::Button | Kind::Signature => bail!("“{}” can't be filled in.", field.name),
    }
    Ok(())
}

/// Sets values by field name and redraws what they look like.
pub fn fill(doc: &mut Document, values: &serde_json::Map<String, serde_json::Value>) -> Result<()> {
    indirect_annotations(doc);
    let list = fields(doc);
    let mut changed = HashSet::new();
    for (name, value) in values {
        let matching: Vec<&Field> = list.iter().filter(|f| &f.name == name).collect();
        if matching.is_empty() {
            bail!("This form has no field called “{name}”.");
        }
        for field in matching {
            set_value(doc, field, value)?;
            changed.insert(field.id);
        }
    }
    // A form that asked viewers to redraw everything has appearances that can't be trusted.
    let stale = acroform(doc).and_then(|f| pdf::get(doc, f, b"NeedAppearances")).and_then(|o| o.as_bool().ok()).unwrap_or(false);
    draw_appearances(doc, |field| stale || changed.contains(&field.id))?;
    settle(doc);
    Ok(())
}

/// Marks the appearances as current and drops the XFA copy, which some viewers show instead.
fn settle(doc: &mut Document) {
    let Ok(catalog) = doc.catalog() else { return };
    match catalog.get(b"AcroForm").ok().cloned() {
        Some(Object::Reference(id)) => {
            if let Ok(form) = doc.get_dictionary_mut(id) {
                form.set("NeedAppearances", false);
                form.remove(b"XFA");
            }
        }
        Some(Object::Dictionary(mut form)) => {
            form.set("NeedAppearances", false);
            form.remove(b"XFA");
            if let Ok(catalog) = doc.catalog_mut() {
                catalog.set("AcroForm", form);
            }
        }
        _ => {}
    }
}

// MARK: Appearances

fn color(components: &[f64], stroke: bool) -> String {
    let op = match (components.len(), stroke) {
        (1, false) => "g",
        (1, true) => "G",
        (3, false) => "rg",
        (3, true) => "RG",
        (4, false) => "k",
        (4, true) => "K",
        _ => return String::new(),
    };
    let values: Vec<String> = components.iter().map(|&c| num(c)).collect();
    format!("{} {op}\n", values.join(" "))
}

/// The font name, size and color operators of a `/DA` string.
fn default_appearance(da: &str) -> (String, f64, String) {
    let words: Vec<&str> = da.split_whitespace().collect();
    let mut font = String::from("Helv");
    let mut size = 0.0;
    let mut paint = String::from("0 g\n");
    for (i, w) in words.iter().enumerate() {
        let numbers = |n: usize| -> Vec<f64> { words[i.saturating_sub(n)..i].iter().filter_map(|v| v.parse().ok()).collect() };
        match *w {
            "Tf" if i >= 2 => {
                font = words[i - 2].trim_start_matches('/').to_string();
                size = words[i - 1].parse().unwrap_or(0.0);
            }
            "g" => paint = color(&numbers(1), false),
            "rg" => paint = color(&numbers(3), false),
            "k" => paint = color(&numbers(4), false),
            _ => {}
        }
    }
    (font, size, paint)
}

struct Frame {
    /// The drawing's size before the widget's own rotation.
    w: f64,
    h: f64,
    matrix: [f64; 6],
    background: String,
    border: String,
}

fn frame(doc: &Document, widget: ObjectId) -> Option<Frame> {
    let node = doc.get_dictionary(widget).ok()?;
    let r = pdf::numbers(doc, node.get(b"Rect").ok()?);
    if r.len() != 4 {
        return None;
    }
    let (mut w, mut h) = ((r[2] - r[0]).abs(), (r[3] - r[1]).abs());
    let mk = pdf::dict(doc, node, b"MK");
    let turn = mk.and_then(|m| pdf::get(doc, m, b"R")).and_then(|o| o.as_i64().ok()).unwrap_or(0).rem_euclid(360);
    let matrix = match turn {
        90 => [0.0, 1.0, -1.0, 0.0, 0.0, 0.0],
        180 => [-1.0, 0.0, 0.0, -1.0, 0.0, 0.0],
        270 => [0.0, -1.0, 1.0, 0.0, 0.0, 0.0],
        _ => Matrix::IDENTITY.0,
    };
    if turn == 90 || turn == 270 {
        std::mem::swap(&mut w, &mut h);
    }
    let components = |key: &[u8]| mk.and_then(|m| pdf::get(doc, m, key)).map(|o| pdf::numbers(doc, o)).unwrap_or_default();
    let mut background = color(&components(b"BG"), false);
    if !background.is_empty() {
        let _ = writeln!(background, "0 0 {} {} re f", num(w), num(h));
    }
    let width = pdf::dict(doc, node, b"BS").and_then(|b| pdf::get(doc, b, b"W")).and_then(|o| pdf::number(doc, o)).unwrap_or(1.0);
    let mut border = color(&components(b"BC"), true);
    if !border.is_empty() && width > 0.0 {
        let _ = writeln!(border, "{} w {} {} {} {} re S", num(width), num(width / 2.0), num(width / 2.0), num(w - width), num(h - width));
    } else {
        border.clear();
    }
    Some(Frame { w, h, matrix, background, border })
}

fn appearance(frame: &Frame, content: String, resources: Dictionary) -> Stream {
    let mut stream = Stream::new(
        dictionary! {
            "Type" => "XObject", "Subtype" => "Form",
            "BBox" => vec![0.into(), 0.into(), (frame.w as f32).into(), (frame.h as f32).into()],
            "Matrix" => frame.matrix.iter().map(|&v| Object::Real(f64::from(v))).collect::<Vec<_>>(),
            "Resources" => resources,
        },
        content.into_bytes(),
    );
    let _ = stream.compress();
    stream
}

fn wrap(font: &TextFont, text: &str, size: f64, width: f64) -> Vec<String> {
    let mut lines = Vec::new();
    for paragraph in text.split(['\n', '\r']).filter(|p| !p.is_empty()) {
        let mut line = String::new();
        for word in paragraph.split_inclusive(' ') {
            if !line.is_empty() && font.width(&format!("{line}{}", word.trim_end())) * size > width {
                lines.push(line.trim_end().to_string());
                line.clear();
            }
            line.push_str(word);
            // A word longer than the field is broken where it must be.
            while font.width(line.trim_end()) * size > width && line.chars().count() > 1 {
                let mut cut = line.clone();
                while cut.chars().count() > 1 && font.width(&cut) * size > width {
                    cut.pop();
                }
                line = line[cut.len()..].to_string();
                lines.push(cut);
            }
        }
        lines.push(line.trim_end().to_string());
    }
    lines
}

/// What a text or choice widget looks like with its current value.
fn text_appearance(doc: &mut Document, field: &Field, widget: ObjectId) -> Result<()> {
    let Some(frame) = frame(doc, widget) else { return Ok(()) };
    let da = attribute(doc, widget, b"DA")
        .or_else(|| acroform(doc).and_then(|f| pdf::get(doc, f, b"DA")))
        .map(|o| text_of(doc, o))
        .unwrap_or_default();
    let (font_name, mut size, paint) = default_appearance(&da);
    let align = attribute(doc, widget, b"Q").and_then(|o| o.as_i64().ok()).unwrap_or(0);
    let value = attribute(doc, field.id, b"V").map(|o| text_of(doc, o)).unwrap_or_default();
    let listbox = field.kind == Kind::Choice && field.flags & COMBO == 0;
    let label = |v: &str| field.options.iter().find(|o| o.0 == v).map_or_else(|| v.to_string(), |o| o.1.clone());
    let shown: String = match field.kind {
        Kind::Choice if listbox => field.options.iter().map(|o| o.1.as_str()).collect::<Vec<_>>().join("\n"),
        Kind::Choice => value.lines().map(label).collect::<Vec<_>>().join(", "),
        _ if field.flags & PASSWORD != 0 => "*".repeat(value.chars().count()),
        _ => value.clone(),
    };
    let mut font = TextFont::choose(&shown, &font_name)?;
    let pad = 2.0;
    let (w, h) = (frame.w, frame.h);
    let usable = (w - 2.0 * pad).max(1.0);
    let mut body = String::new();
    let comb = field.kind == Kind::Text && field.flags & COMB != 0 && field.max_len.is_some();
    if listbox {
        if size <= 0.0 {
            size = 10.0;
        }
        let selected: Vec<String> = value.lines().map(label).collect();
        for (i, option) in field.options.iter().enumerate() {
            let y = h - pad - (i as f64 + 1.0) * size * 1.15;
            if y < -size {
                break;
            }
            if selected.contains(&option.1) {
                let _ = writeln!(body, "0.6 0.75 0.85 rg {} {} {} {} re f", num(1.0), num(y), num(w - 2.0), num(size * 1.15));
            }
            let _ = writeln!(body, "BT /F0 {} Tf {paint}{} {} Td {} Tj ET", num(size), num(pad), num(y + size * 0.28), font.encode(&option.1));
        }
    } else if field.multiline() {
        if size <= 0.0 {
            size = 12.0;
            while size > 4.0 && wrap(&font, &shown, size, usable).len() as f64 * size * 1.15 > h - 2.0 * pad {
                size -= 0.5;
            }
        }
        for (i, line) in wrap(&font, &shown, size, usable).iter().enumerate() {
            let y = h - pad - size * 0.85 - i as f64 * size * 1.15;
            let room = usable - font.width(line) * size;
            let x = pad + match align {
                1 => room / 2.0,
                2 => room,
                _ => 0.0,
            };
            let _ = writeln!(body, "BT /F0 {} Tf {paint}{} {} Td {} Tj ET", num(size), num(x), num(y), font.encode(line));
        }
    } else {
        let line = shown.replace(['\n', '\r'], " ");
        if size <= 0.0 {
            size = (h * 0.65).clamp(4.0, 14.0);
            let wide = font.width(&line) * size;
            if !comb && wide > usable {
                size = (size * usable / wide).max(4.0);
            }
        }
        let y = ((h - size * 0.72) / 2.0).max(1.0);
        if comb {
            let cells = field.max_len.unwrap_or(1).max(1);
            let cell = w / cells as f64;
            for (i, c) in line.chars().take(cells).enumerate() {
                let s = c.to_string();
                let x = i as f64 * cell + (cell - font.width(&s) * size) / 2.0;
                let _ = writeln!(body, "BT /F0 {} Tf {paint}{} {} Td {} Tj ET", num(size), num(x), num(y), font.encode(&s));
            }
        } else {
            let room = usable - font.width(&line) * size;
            let x = pad + match align {
                1 => room / 2.0,
                2 => room,
                _ => 0.0,
            };
            let _ = writeln!(body, "BT /F0 {} Tf {paint}{} {} Td {} Tj ET", num(size), num(x), num(y), font.encode(&line));
        }
    }
    let font_id = font.embed(doc)?;
    let content = format!(
        "{}{}/Tx BMC\nq\n1 1 {} {} re W n\n{body}Q\nEMC\n",
        frame.background,
        frame.border,
        num((w - 2.0).max(0.0)),
        num((h - 2.0).max(0.0)),
    );
    let stream = appearance(&frame, content, dictionary! { "Font" => dictionary! { "F0" => font_id } });
    let stream = doc.add_object(stream);
    doc.get_dictionary_mut(widget)?.set("AP", dictionary! { "N" => stream });
    Ok(())
}

/// Appearances for a checkbox or radio button that has none of its own.
fn button_appearance(doc: &mut Document, field: &Field, widget: &Widget) -> Result<()> {
    let Some(frame) = frame(doc, widget.id) else { return Ok(()) };
    let (w, h) = (frame.w, frame.h);
    let s = w.min(h);
    let (cx, cy) = (w / 2.0, h / 2.0);
    let mark = if field.kind == Kind::Radio {
        // A filled circle from four curves.
        let r = s * 0.25;
        let k = r * 0.5523;
        format!(
            "0 g {} {} m {} {} {} {} {} {} c {} {} {} {} {} {} c {} {} {} {} {} {} c {} {} {} {} {} {} c f\n",
            num(cx + r), num(cy),
            num(cx + r), num(cy + k), num(cx + k), num(cy + r), num(cx), num(cy + r),
            num(cx - k), num(cy + r), num(cx - r), num(cy + k), num(cx - r), num(cy),
            num(cx - r), num(cy - k), num(cx - k), num(cy - r), num(cx), num(cy - r),
            num(cx + k), num(cy - r), num(cx + r), num(cy - k), num(cx + r), num(cy),
        )
    } else {
        format!(
            "0 G {} w 1 J 1 j {} {} m {} {} l {} {} l S\n",
            num(s * 0.12),
            num(cx - s * 0.28), num(cy),
            num(cx - s * 0.08), num(cy - s * 0.22),
            num(cx + s * 0.3), num(cy + s * 0.24),
        )
    };
    let on = widget.on.clone().unwrap_or_else(|| "Yes".into());
    let base = format!("{}{}", frame.background, frame.border);
    let on_stream = doc.add_object(appearance(&frame, format!("{base}{mark}"), Dictionary::new()));
    let off_stream = doc.add_object(appearance(&frame, base, Dictionary::new()));
    let mut states = Dictionary::new();
    states.set(on.into_bytes(), on_stream);
    states.set("Off", off_stream);
    doc.get_dictionary_mut(widget.id)?.set("AP", dictionary! { "N" => states });
    Ok(())
}

/// Draws the appearance of text and choice widgets that `redraw` names or that have none, and
/// gives buttons without one a check mark or dot.
pub fn draw_appearances(doc: &mut Document, redraw: impl Fn(&Field) -> bool) -> Result<()> {
    indirect_annotations(doc);
    for field in fields(doc) {
        for widget in &field.widgets {
            let has = doc.get_dictionary(widget.id).is_ok_and(|d| d.has(b"AP"));
            match field.kind {
                Kind::Text | Kind::Choice => {
                    let empty = field.value.is_empty() && field.kind == Kind::Text;
                    if redraw(&field) || (!has && !empty) {
                        text_appearance(doc, &field, widget.id)?;
                    }
                }
                Kind::Checkbox | Kind::Radio if !has => {
                    button_appearance(doc, &field, widget)?;
                    let on = widget.on.as_deref().unwrap_or("Yes");
                    let state = if field.value == on { on } else { "Off" }.as_bytes().to_vec();
                    doc.get_dictionary_mut(widget.id)?.set("AS", Object::Name(state));
                }
                _ => {}
            }
        }
    }
    Ok(())
}

// MARK: Flattening

/// The form XObject an annotation currently shows.
fn shown_appearance(doc: &mut Document, annotation: ObjectId) -> Option<ObjectId> {
    let node = doc.get_dictionary(annotation).ok()?;
    let ap = pdf::dict(doc, node, b"AP")?;
    let normal = ap.get(b"N").ok()?;
    let (id, object) = doc.dereference(normal).ok()?;
    match object {
        Object::Stream(s) => match id {
            Some(id) => Some(id),
            None => {
                let s = s.clone();
                Some(doc.add_object(s))
            }
        },
        Object::Dictionary(states) => {
            let state = node.get(b"AS").and_then(Object::as_name).unwrap_or(b"Off");
            states.get(state).ok()?.as_reference().ok()
        }
        _ => None,
    }
}

/// Paints every visible annotation except links into its page and removes the form, so the answers
/// can no longer be edited.
pub fn flatten(doc: &mut Document) -> Result<()> {
    indirect_annotations(doc);
    let stale = acroform(doc).and_then(|f| pdf::get(doc, f, b"NeedAppearances")).and_then(|o| o.as_bool().ok()).unwrap_or(false);
    draw_appearances(doc, |_| stale)?;
    let pages: Vec<ObjectId> = doc.get_pages().into_values().collect();
    for page in pages {
        let list = annotations(doc, page);
        if list.is_empty() {
            continue;
        }
        let mut keep: Vec<Object> = Vec::new();
        let mut drawn = String::new();
        let mut resources = pdf::own_resources(doc, page);
        for id in list {
            let kind = subtype(doc, id);
            if kind == b"Link" {
                keep.push(id.into());
                continue;
            }
            if kind == b"Popup" {
                continue;
            }
            let Ok(node) = doc.get_dictionary(id) else { continue };
            let flags = pdf::get(doc, node, b"F").and_then(|o| o.as_i64().ok()).unwrap_or(0);
            // Hidden, or only meant for printing.
            if flags & (2 | 32) != 0 {
                continue;
            }
            let rect = node.get(b"Rect").map(|o| pdf::numbers(doc, o)).unwrap_or_default();
            let Some(form) = shown_appearance(doc, id) else {
                // A note or shape the viewer draws itself stays; an empty field just goes.
                if kind != b"Widget" {
                    keep.push(id.into());
                }
                continue;
            };
            let Ok(Object::Stream(stream)) = doc.get_object(form) else { continue };
            let bbox = stream.dict.get(b"BBox").map(|o| pdf::numbers(doc, o)).unwrap_or_default();
            let m = stream.dict.get(b"Matrix").map(|o| pdf::numbers(doc, o)).unwrap_or_default();
            if rect.len() != 4 || bbox.len() != 4 {
                continue;
            }
            let matrix = if m.len() == 6 { Matrix([m[0], m[1], m[2], m[3], m[4], m[5]]) } else { Matrix::IDENTITY };
            let turned = matrix.bounds(bbox[0], bbox[1], bbox[2], bbox[3]);
            let (tw, th) = (turned[2] - turned[0], turned[3] - turned[1]);
            if tw <= 0.0 || th <= 0.0 {
                continue;
            }
            let (x0, y0) = (rect[0].min(rect[2]), rect[1].min(rect[3]));
            let (sx, sy) = ((rect[2] - rect[0]).abs() / tw, (rect[3] - rect[1]).abs() / th);
            if let Ok(Object::Stream(s)) = doc.get_object_mut(form) {
                s.dict.set("Type", "XObject");
                s.dict.set("Subtype", "Form");
            }
            let name = pdf::add_resource(doc, &mut resources, "XObject", "TsFlat", form);
            let _ = writeln!(drawn, "q {} 0 0 {} {} {} cm /{name} Do Q", num(sx), num(sy), num(x0 - turned[0] * sx), num(y0 - turned[1] * sy));
        }
        if !drawn.is_empty() {
            pdf::overlay(doc, page, resources, drawn.into_bytes())?;
        }
        if let Ok(node) = doc.get_dictionary_mut(page) {
            if keep.is_empty() {
                node.remove(b"Annots");
            } else {
                node.set("Annots", keep);
            }
        }
    }
    if let Ok(catalog) = doc.catalog_mut() {
        catalog.remove(b"AcroForm");
        catalog.remove(b"Perms");
        catalog.remove(b"NeedsRendering");
    }
    doc.prune_objects();
    Ok(())
}

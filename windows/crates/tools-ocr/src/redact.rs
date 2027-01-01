//! Redaction that removes, not covers. A page with boxes is replaced by a picture of itself with
//! the boxes painted in, and everything that could still hold the old words is cut loose: the old
//! page content and resources, form values, bookmarks, document information, attachments, the
//! structure tree, and links under a box or naming what was covered. The file is then written
//! afresh from only what is still referenced.

use crate::engine::Choice;
use crate::pdf::{self, num, PageBox, Rect};
use crate::render::Renderer;
use crate::textlayer::{self, PageText};
use crate::{forms, searchable};
use lopdf::content::Content;
use lopdf::{dictionary, Dictionary, Document, Object, ObjectId, Stream};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use toolshed_kit::{bail, paths, Ctx, Result};

const DPI: f64 = 200.0;

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize, PartialEq)]
pub struct Mark {
    pub page: usize,
    pub rect: Rect,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Preset {
    Emails,
    Phones,
    Ssn,
    Cards,
}

impl Preset {
    pub fn from_id(id: &str) -> Option<Preset> {
        match id {
            "emails" => Some(Preset::Emails),
            "phones" => Some(Preset::Phones),
            "ssn" => Some(Preset::Ssn),
            "cards" => Some(Preset::Cards),
            _ => None,
        }
    }

    fn pattern(self) -> &'static str {
        match self {
            Preset::Emails => r"[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}",
            Preset::Phones => r"(?<!\d)(?:\+?1[ .-]?)?\(?\d{3}\)?[ .-]?\d{3}[ .-]?\d{4}(?!\d)",
            Preset::Ssn => r"(?<!\d)\d{3}-\d{2}-\d{4}(?!\d)",
            Preset::Cards => r"(?<!\d)(?:\d[ -]?){13,16}(?!\d)",
        }
    }
}

// MARK: Finding

pub struct Found {
    pub marks: Vec<Mark>,
    /// Pages with no text of their own that were read with text recognition.
    pub recognized: Vec<usize>,
    /// Pages with no text of their own that weren't.
    pub unsearched: Vec<usize>,
}

/// Recognized words as page text, each character given its share of its word's box.
fn page_text_from_words(found: &crate::ocr::Recognized, scale: f64) -> PageText {
    let mut out = PageText::default();
    for (l, line) in found.lines.iter().enumerate() {
        if l > 0 {
            out.text.push('\n');
        }
        for (w, word) in line.words.iter().enumerate() {
            if w > 0 {
                out.text.push(' ');
            }
            let n = word.text.chars().count().max(1) as f64;
            for (i, c) in word.text.chars().enumerate() {
                let rect = Rect { x: (word.x + word.w * i as f64 / n) / scale, y: word.y / scale, w: word.w / n / scale, h: word.h / scale };
                out.boxes.push((out.text.len(), c.len_utf8(), rect));
                out.text.push(c);
            }
        }
    }
    out
}

/// Pages with next to no text of their own, which have to be read from their picture to be searched.
pub fn scanned_pages(doc: &lopdf::Document) -> Vec<usize> {
    let pages = doc.get_pages().into_values().enumerate();
    pages.filter(|&(_, page)| textlayer::page_text(doc, page).letters() <= 20).map(|(i, _)| i).collect()
}

/// Boxes around every match of the terms (ignoring case) and patterns, line by line.
pub fn find(ctx: &Ctx, input: &Path, terms: &[String], presets: &[Preset], recognition: Option<&Choice>) -> Result<Found> {
    let mut patterns: Vec<String> = terms.iter().map(|t| t.trim()).filter(|t| !t.is_empty()).map(fancy_regex::escape).map(Into::into).collect();
    patterns.extend(presets.iter().map(|p| p.pattern().to_string()));
    if patterns.is_empty() {
        bail!("Type some words to find, or pick a kind of number or address.");
    }
    let regexes: Vec<fancy_regex::Regex> = patterns.iter().filter_map(|p| fancy_regex::Regex::new(&format!("(?i){p}")).ok()).collect();
    let doc = pdf::open(input)?;
    let pages: Vec<ObjectId> = doc.get_pages().into_values().collect();
    let mut found = Found { marks: Vec::new(), recognized: Vec::new(), unsearched: Vec::new() };
    let mut renderer = None;
    for (i, &page) in pages.iter().enumerate() {
        ctx.check()?;
        let mut text = textlayer::page_text(&doc, page);
        if text.letters() <= 20 {
            match recognition {
                Some(choice) => {
                    choice.prepare(ctx)?;
                    let renderer = match &mut renderer {
                        Some(r) => r,
                        None => renderer.insert(Renderer::open(input)?),
                    };
                    let image = renderer.render(i, 220.0)?;
                    let (width, _) = renderer.page_size(i)?;
                    let read = page_text_from_words(&choice.read(ctx, &image)?, image.width as f64 / width.max(1.0));
                    if !read.text.trim().is_empty() {
                        found.recognized.push(i);
                        // Keep what little real text there was searchable too.
                        search(&regexes, &text, i, &mut found.marks);
                        text = read;
                    }
                }
                None => found.unsearched.push(i),
            }
        }
        search(&regexes, &text, i, &mut found.marks);
        ctx.progress((i + 1) as f64 / pages.len() as f64);
    }
    let mut seen: Vec<Mark> = Vec::new();
    found.marks.retain(|m| {
        let new = !seen.contains(m);
        if new {
            seen.push(*m);
        }
        new
    });
    Ok(found)
}

fn search(regexes: &[fancy_regex::Regex], text: &PageText, page: usize, marks: &mut Vec<Mark>) {
    for regex in regexes {
        for m in regex.find_iter(&text.text).map_while(std::result::Result::ok) {
            for r in text.rects(m.start(), m.end()) {
                if r.w > 0.0 && r.h > 0.0 {
                    marks.push(Mark { page, rect: Rect { x: r.x - 1.5, y: r.y - 1.5, w: r.w + 3.0, h: r.h + 3.0 } });
                }
            }
        }
    }
}

// MARK: Removing

/// What a link address mustn't repeat: each covered word, its longer parts, and long numbers
/// without their spacing.
fn secrets(covered: &[String]) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for text in covered.iter().map(|t| t.to_lowercase()) {
        out.extend(text.split_whitespace().filter(|w| w.chars().count() >= 3).map(str::to_string));
        out.extend(
            text.split(|c: char| !c.is_alphanumeric())
                .filter(|w| w.chars().count() >= 4 && !["http", "https", "mail", "mailto"].contains(w))
                .map(str::to_string),
        );
        let digits: String = text.chars().filter(char::is_ascii_digit).collect();
        if digits.len() >= 7 {
            out.insert(digits);
        }
    }
    out
}

fn repeats(address: &str, secrets: &BTreeSet<String>) -> bool {
    let mut plain = Vec::new();
    let bytes = address.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let hex = (bytes[i] == b'%').then(|| address.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok())).flatten();
        match hex {
            Some(b) => {
                plain.push(b);
                i += 3;
            }
            None => {
                plain.push(bytes[i]);
                i += 1;
            }
        }
    }
    let text = String::from_utf8_lossy(&plain).to_lowercase();
    let digits: String = text.chars().filter(char::is_ascii_digit).collect();
    secrets.iter().any(|s| text.contains(s.as_str()) || (s.len() >= 7 && s.bytes().all(|b| b.is_ascii_digit()) && digits.contains(s.as_str())))
}

/// A named destination's explicit form, from either of the places PDFs keep names.
fn named_destination(doc: &Document, name: &[u8]) -> Option<Object> {
    let catalog = doc.catalog().ok()?;
    let explicit = |o: &Object| -> Option<Object> {
        match pdf::resolve(doc, o) {
            Object::Array(a) => Some(Object::Array(a.clone())),
            Object::Dictionary(d) => pdf::get(doc, d, b"D").cloned(),
            _ => None,
        }
    };
    if let Some(found) = pdf::dict(doc, catalog, b"Dests").and_then(|d| d.get(name).ok()) {
        return explicit(found);
    }
    // The name tree.
    let mut nodes = vec![pdf::dict(doc, pdf::dict(doc, catalog, b"Names")?, b"Dests")?];
    let mut visited = 0;
    while let Some(node) = nodes.pop() {
        visited += 1;
        if visited > 10_000 {
            break;
        }
        if let Some(Object::Array(pairs)) = pdf::get(doc, node, b"Names") {
            for pair in pairs.chunks(2) {
                if pair.len() == 2 && pdf::resolve(doc, &pair[0]).as_str().ok() == Some(name) {
                    return explicit(&pair[1]);
                }
            }
        }
        if let Some(Object::Array(kids)) = pdf::get(doc, node, b"Kids") {
            nodes.extend(kids.iter().filter_map(|k| pdf::resolve(doc, k).as_dict().ok()));
        }
    }
    None
}

enum Target {
    Page(Vec<Object>),
    Address(Vec<u8>),
}

/// Where a link goes: a page or a web address. Other kinds (scripts, opening files) have none.
fn target(doc: &Document, link: &Dictionary) -> Option<Target> {
    let dest = |o: &Object| -> Option<Target> {
        match pdf::resolve(doc, o) {
            Object::Array(a) => Some(Target::Page(a.clone())),
            Object::Name(n) => named_destination(doc, n)?.as_array().ok().cloned().map(Target::Page),
            Object::String(s, _) => named_destination(doc, s)?.as_array().ok().cloned().map(Target::Page),
            _ => None,
        }
    };
    if let Some(d) = pdf::get(doc, link, b"Dest") {
        return dest(d);
    }
    let action = pdf::dict(doc, link, b"A")?;
    match action.get(b"S").and_then(Object::as_name).ok()? {
        b"URI" => pdf::get(doc, action, b"URI").and_then(|o| o.as_str().ok()).map(|s| Target::Address(s.to_vec())),
        b"GoTo" => dest(pdf::get(doc, action, b"D")?),
        _ => None,
    }
}

/// A clean link annotation with only a place to click and where it goes.
fn link(rect: Vec<Object>, target: Target, redacted: &HashSet<ObjectId>) -> Dictionary {
    let mut out = dictionary! { "Type" => "Annot", "Subtype" => "Link", "Rect" => rect, "Border" => vec![0.into(), 0.into(), 0.into()] };
    match target {
        Target::Page(mut array) => {
            // A redacted page is rebuilt at a new size, so old positions on it mean nothing.
            if array.first().and_then(|o| o.as_reference().ok()).is_some_and(|id| redacted.contains(&id)) {
                array.truncate(1);
                array.push("Fit".into());
            }
            out.set("Dest", array);
        }
        Target::Address(uri) => out.set("A", dictionary! { "S" => "URI", "URI" => Object::string_literal(uri) }),
    }
    out
}

/// Drops the field entries that would keep a redacted page's answers: fields with a widget on such
/// a page (or shown nowhere), and the inherited values of groups that lost one.
fn prune_fields(doc: &mut Document, list: &[Object], gone: &HashSet<ObjectId>, shown: &HashSet<ObjectId>, removed: &mut HashSet<ObjectId>, depth: usize) -> Vec<Object> {
    let mut keep = Vec::new();
    for object in list {
        let Ok(id) = object.as_reference() else { continue };
        let Ok(node) = doc.get_dictionary(id).cloned() else { continue };
        let kids: Vec<Object> = pdf::get(doc, &node, b"Kids").and_then(|o| o.as_array().ok()).cloned().unwrap_or_default();
        let has_child_fields =
            depth < 16 && kids.iter().any(|k| k.as_reference().ok().and_then(|k| doc.get_dictionary(k).ok()).is_some_and(|d| d.has(b"T") || d.has(b"Kids")));
        if has_child_fields {
            let left = prune_fields(doc, &kids, gone, shown, removed, depth + 1);
            if left.is_empty() {
                removed.insert(id);
                continue;
            }
            if left.len() != kids.len() {
                if let Ok(d) = doc.get_dictionary_mut(id) {
                    d.remove(b"V");
                    d.remove(b"DV");
                    d.set("Kids", left);
                }
            }
            keep.push(object.clone());
            continue;
        }
        let mut widgets: Vec<ObjectId> = kids.iter().filter_map(|k| k.as_reference().ok()).collect();
        widgets.push(id);
        let on_redacted = widgets.iter().any(|w| gone.contains(w));
        let elsewhere = widgets.iter().any(|w| shown.contains(w));
        if on_redacted || !elsewhere {
            removed.extend(widgets);
        } else {
            keep.push(object.clone());
        }
    }
    keep
}

/// The XObject names a content stream draws.
fn drawn_names(content: &[u8]) -> Option<HashSet<Vec<u8>>> {
    let content = Content::decode(content).ok()?;
    Some(content.operations.iter().filter(|o| o.operator == "Do").filter_map(|o| o.operands.first()?.as_name().ok().map(<[u8]>::to_vec)).collect())
}

/// Takes out of a resource dictionary every picture and form the content doesn't draw: pages often
/// share one dictionary listing them all, which would carry a redacted page's scan into the copy.
fn trim_resources(doc: &mut Document, mut resources: Dictionary, content: &[u8], done: &mut HashSet<ObjectId>, depth: usize) -> Dictionary {
    let Some(used) = drawn_names(content) else { return resources };
    let Some(all) = pdf::dict(doc, &resources, b"XObject").cloned() else { return resources };
    let mut kept = Dictionary::new();
    for (name, object) in all.iter() {
        if !used.contains(name.as_slice()) {
            continue;
        }
        kept.set(name.clone(), object.clone());
        let Ok(id) = object.as_reference() else { continue };
        if depth >= 8 || !done.insert(id) {
            continue;
        }
        let Ok(Object::Stream(form)) = doc.get_object(id) else { continue };
        let Some(inner) = pdf::dict(doc, &form.dict, b"Resources").cloned() else { continue };
        let bytes = form.decompressed_content().unwrap_or_else(|_| form.content.clone());
        let trimmed = trim_resources(doc, inner, &bytes, done, depth + 1);
        if let Ok(Object::Stream(form)) = doc.get_object_mut(id) {
            form.dict.set("Resources", trimmed);
        }
    }
    resources.set("XObject", kept);
    resources
}

struct Picture {
    stream: ObjectId,
    width: f64,
    height: f64,
    words: Option<crate::ocr::Recognized>,
}

/// Writes a copy of `input` with everything under the marks gone for good.
pub fn redact(ctx: &Ctx, input: &Path, marks: &[Mark], keep_searchable: Option<&Choice>) -> Result<PathBuf> {
    let mut doc = pdf::open(input)?;
    forms::indirect_annotations(&mut doc);
    let pages: Vec<ObjectId> = doc.get_pages().into_values().collect();
    let mut by_page: BTreeMap<usize, Vec<Rect>> = BTreeMap::new();
    for m in marks {
        let r = m.rect;
        if m.page >= pages.len() || ![r.x, r.y, r.w, r.h].iter().all(|v| v.is_finite()) {
            bail!("One of the boxes isn't on a page of this PDF.");
        }
        if r.w > 0.0 && r.h > 0.0 {
            by_page.entry(m.page).or_default().push(r);
        }
    }
    if by_page.is_empty() {
        bail!("Draw a box or mark some matches first.");
    }
    if let Some(choice) = keep_searchable {
        choice.prepare(&ctx.slice(0.0, 0.05))?;
    }

    let mut covered = Vec::new();
    for (&i, rects) in &by_page {
        let text = textlayer::page_text(&doc, pages[i]);
        covered.extend(rects.iter().map(|r| text.inside(r)));
    }

    // Render from a copy whose filled fields all have something to show.
    let renderer = {
        let mut copy = doc.clone();
        forms::draw_appearances(&mut copy, |_| false)?;
        let mut bytes = Vec::new();
        copy.save_to(&mut bytes)?;
        Renderer::open_bytes(&bytes)?
    };

    let mut pictures: BTreeMap<usize, Picture> = BTreeMap::new();
    for (n, (&i, rects)) in by_page.iter().enumerate() {
        ctx.check()?;
        let mut image = renderer.render(i, DPI)?;
        let (width, height) = renderer.page_size(i)?;
        let (sx, sy) = (image.width as f64 / width.max(1.0), image.height as f64 / height.max(1.0));
        for r in rects {
            image.fill_rect(r.x * sx, r.y * sy, (r.x + r.w) * sx, (r.y + r.h) * sy, [0, 0, 0]);
        }
        // Read after painting, so nothing under a box can come back as text.
        let words = match keep_searchable {
            Some(choice) => Some(choice.read(ctx, &image)?),
            None => None,
        };
        let mut stream = Stream::new(
            dictionary! {
                "Type" => "XObject", "Subtype" => "Image", "Width" => image.width as i64, "Height" => image.height as i64,
                "ColorSpace" => "DeviceRGB", "BitsPerComponent" => 8,
            },
            image.rgb(),
        );
        stream.compress()?;
        pictures.insert(i, Picture { stream: doc.add_object(stream), width, height, words });
        ctx.progress(0.05 + 0.85 * (n + 1) as f64 / by_page.len() as f64);
    }

    let secrets = secrets(&covered);
    let redacted: HashSet<ObjectId> = by_page.keys().map(|&i| pages[i]).collect();

    // Links, read before anything they point through is removed.
    let mut links: HashMap<usize, Vec<Dictionary>> = HashMap::new();
    let mut others: HashMap<usize, Vec<Object>> = HashMap::new();
    let mut gone_widgets = HashSet::new();
    // Annotations of redacted pages, and those still shown elsewhere.
    let mut dead = HashSet::new();
    let mut alive = HashSet::new();
    let mut shown_widgets = HashSet::new();
    for (i, &page) in pages.iter().enumerate() {
        let geometry = PageBox::of(&doc, page);
        for id in forms::annotations(&doc, page) {
            let Ok(node) = doc.get_dictionary(id) else { continue };
            let kind = node.get(b"Subtype").and_then(Object::as_name).unwrap_or(b"").to_vec();
            if redacted.contains(&page) {
                dead.insert(id);
            } else {
                alive.insert(id);
            }
            if redacted.contains(&page) && kind == b"Widget" {
                gone_widgets.insert(id);
            } else if kind == b"Widget" {
                shown_widgets.insert(id);
            }
            if kind != b"Link" {
                if !redacted.contains(&page) {
                    others.entry(i).or_default().push(id.into());
                }
                continue;
            }
            let numbers = node.get(b"Rect").map(|o| pdf::numbers(&doc, o)).unwrap_or_default();
            if numbers.len() != 4 {
                continue;
            }
            let shown = Rect::from_bounds(geometry.to_display().bounds(numbers[0], numbers[1], numbers[2], numbers[3]));
            if by_page.get(&i).is_some_and(|rects| rects.iter().any(|r| r.intersects(&shown))) {
                continue;
            }
            let Some(goes) = target(&doc, node) else { continue };
            if matches!(&goes, Target::Address(a) if repeats(&String::from_utf8_lossy(a), &secrets)) {
                continue;
            }
            let rect: Vec<Object> = match pictures.get(&i) {
                // Onto the rebuilt page: upright, at the displayed size, origin bottom left.
                Some(p) => [shown.x, p.height - shown.y - shown.h, shown.x + shown.w, p.height - shown.y].iter().map(|&v| Object::Real(f64::from(v))).collect(),
                None => numbers.iter().map(|&v| Object::Real(f64::from(v))).collect(),
            };
            links.entry(i).or_default().push(link(rect, goes, &redacted));
        }
    }

    // Each page gets resources of its own, holding only what it draws.
    let mut trimmed_forms = HashSet::new();
    for (i, &page) in pages.iter().enumerate() {
        ctx.check()?;
        let annotations: Vec<Object> = {
            let mut list = others.remove(&i).unwrap_or_default();
            list.extend(links.remove(&i).unwrap_or_default().into_iter().map(|l| doc.add_object(l).into()));
            list
        };
        match pictures.get(&i) {
            Some(picture) => {
                let parent = doc.get_dictionary(page)?.get(b"Parent").cloned().unwrap_or(Object::Null);
                let (w, h) = (picture.width, picture.height);
                let content = format!("q {} 0 0 {} 0 0 cm /Im0 Do Q", num(w), num(h));
                let content = doc.add_object(Stream::new(Dictionary::new(), content.into_bytes()));
                let media: Vec<Object> = vec![0.into(), 0.into(), Object::Real(f64::from(w)), Object::Real(f64::from(h))];
                let mut fresh = dictionary! {
                    "Type" => "Page", "Parent" => parent, "MediaBox" => media.clone(), "CropBox" => media, "Rotate" => 0,
                    "Resources" => dictionary! { "XObject" => dictionary! { "Im0" => picture.stream } }, "Contents" => content,
                };
                if !annotations.is_empty() {
                    fresh.set("Annots", annotations);
                }
                doc.objects.insert(page, Object::Dictionary(fresh));
            }
            None => {
                let resources = pdf::own_resources(&doc, page);
                let content = doc.get_page_content(page);
                let resources = trim_resources(&mut doc, resources, &content, &mut trimmed_forms, 0);
                let inherited: Vec<(&str, Object)> = ["MediaBox", "CropBox", "Rotate"]
                    .iter()
                    .filter_map(|k| pdf::inherited(&doc, page, k.as_bytes()).map(|v| (*k, v.clone())))
                    .collect();
                let node = doc.get_dictionary_mut(page)?;
                node.set("Resources", resources);
                for (key, value) in inherited {
                    node.set(key, value);
                }
                for key in [b"PieceInfo".as_slice(), b"Metadata", b"Thumb", b"B", b"AA", b"StructParents"] {
                    node.remove(key);
                }
                if annotations.is_empty() {
                    node.remove(b"Annots");
                } else {
                    node.set("Annots", annotations);
                }
            }
        }
    }
    // The page tree's shared resources would keep everything alive.
    for object in doc.objects.values_mut() {
        match object {
            Object::Dictionary(d) if d.get(b"Type").and_then(Object::as_name).ok() == Some(b"Pages".as_slice()) => {
                d.remove(b"Resources");
                d.remove(b"Annots");
            }
            Object::Stream(s) => {
                s.dict.remove(b"PieceInfo");
                s.dict.remove(b"Metadata");
            }
            _ => {}
        }
    }

    // A new catalog with only what showing the pages needs. A removed annotation must not stay
    // reachable through a reply, a popup or a field that points at it.
    let old = doc.catalog()?.clone();
    let mut catalog = dictionary! { "Type" => "Catalog" };
    for key in [b"Pages".as_slice(), b"OCProperties", b"Lang", b"PageLayout", b"ViewerPreferences", b"OutputIntents", b"Version"] {
        if let Ok(value) = old.get(key) {
            catalog.set(key.to_vec(), value.clone());
        }
    }
    let mut removed = HashSet::new();
    if let Some(mut form) = pdf::dict(&doc, &old, b"AcroForm").cloned() {
        let list = pdf::get(&doc, &form, b"Fields").and_then(|o| o.as_array().ok()).cloned().unwrap_or_default();
        let list = prune_fields(&mut doc, &list, &gone_widgets, &shown_widgets, &mut removed, 0);
        // Widgets of dropped fields that sit on untouched pages go too.
        for &page in &pages {
            let shown = forms::annotations(&doc, page);
            if shown.iter().any(|a| removed.contains(a)) {
                let left: Vec<Object> = shown.into_iter().filter(|a| !removed.contains(a)).map(Object::Reference).collect();
                doc.get_dictionary_mut(page)?.set("Annots", left);
            }
        }
        if !list.is_empty() {
            form.set("Fields", list);
            form.remove(b"XFA");
            form.remove(b"CO");
            catalog.set("AcroForm", form);
        }
    }
    for id in dead.difference(&alive).chain(&removed) {
        doc.objects.remove(id);
    }
    let catalog = doc.add_object(catalog);
    doc.trailer = dictionary! { "Root" => catalog };
    doc.prune_objects();

    if keep_searchable.is_some() {
        // Made only now, after the pruning, which would drop it while nothing uses it yet.
        let font = searchable::font(&mut doc);
        for (&i, picture) in &pictures {
            if let Some(words) = &picture.words {
                let scale = DPI / 72.0;
                searchable::add(&mut doc, pages[i], font, words, scale)?;
            }
        }
        // An unused font (every rebuilt page was blank) is dropped again.
        doc.prune_objects();
    }
    ctx.check()?;
    let out = paths::beside(input, " redacted", None);
    pdf::save(&mut doc, &out)?;
    Ok(out)
}

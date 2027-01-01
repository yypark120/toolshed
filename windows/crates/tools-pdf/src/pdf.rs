//! Opening, rebuilding and saving PDFs with `lopdf`.
//!
//! The Mac app does this with PDFKit. Two things carry over from its `PDFFile`:
//! [`open`] (with the same error wording) and [`assemble`], which writes chosen pages in a chosen
//! order as a new document and keeps what still makes sense: bookmarks and links that lead to a
//! page that was kept, form fields on kept pages, and the document's title and other details when
//! the pages come from a single file. Pages are copied as objects, never redrawn, so text, fonts
//! and images come through untouched.

use lopdf::{Dictionary, Document, LoadOptions, Object, ObjectId, StringFormat};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use toolshed_kit::{bail, err, Result};

/// `[x0, y0, x1, y1]` with `x0 <= x1` and `y0 <= y1`, in points.
pub type Rect = [f64; 4];

const LETTER: Rect = [0.0, 0.0, 612.0, 792.0];
static NULL: Object = Object::Null;

/// An open PDF: the parsed file plus its pages in reading order. Attributes a page inherits from
/// the page tree (size, crop, rotation, resources) are copied onto the page itself on opening, so
/// every page dictionary is complete on its own.
pub struct Pdf {
    pub doc: Document,
    pub pages: Vec<ObjectId>,
    /// The inner nodes of the page tree (never copied into a new document).
    tree_nodes: Vec<ObjectId>,
    /// The file used cross-reference streams, so saving it with a classic table would make it bigger.
    pub modern: bool,
    names: Option<HashMap<Vec<u8>, Object>>,
}

/// Opens a PDF. A locked file needs its password; the messages match the Mac app's.
pub fn open(path: &Path, password: Option<&str>) -> Result<Pdf> {
    let bytes = std::fs::read(path).map_err(|_| err!("Can't open this PDF."))?;
    open_bytes(&bytes, password)
}

pub fn open_bytes(bytes: &[u8], password: Option<&str>) -> Result<Pdf> {
    let locked = || err!("{}", if password.is_none() { "This PDF is password-protected." } else { "Wrong password." });
    let options = LoadOptions { password: password.map(str::to_string), ..Default::default() };
    let mut doc = match Document::load_mem_with_options(bytes, options) {
        Ok(doc) => doc,
        Err(lopdf::Error::InvalidPassword) => return Err(locked()),
        Err(_) => bail!("Can't open this PDF."),
    };
    // Without the right password lopdf returns the file unread, still marked as encrypted.
    if doc.trailer.has(b"Encrypt") {
        return Err(locked());
    }
    if doc.catalog().is_err() {
        bail!("Can't open this PDF.");
    }
    let modern = matches!(doc.reference_table.cross_reference_type, lopdf::xref::XrefType::CrossReferenceStream);
    // The file's own object and cross-reference streams have already been unpacked. lopdf would
    // otherwise write them out again: dead weight, and a stale pointer to the encryption.
    doc.objects.retain(|_, o| !matches!(o.type_name(), Ok(name) if name == b"ObjStm" || name == b"XRef"));
    let (pages, tree_nodes) = load_pages(&mut doc);
    Ok(Pdf { doc, pages, tree_nodes, modern, names: None })
}

/// Walks the page tree in order and makes each page self-contained.
fn load_pages(doc: &mut Document) -> (Vec<ObjectId>, Vec<ObjectId>) {
    const KEYS: [&[u8]; 4] = [b"Resources", b"MediaBox", b"CropBox", b"Rotate"];
    let mut pages = Vec::new();
    let mut nodes = Vec::new();
    let Some(root) = doc.catalog().ok().and_then(|c| c.get(b"Pages").ok()).and_then(|o| o.as_reference().ok()) else {
        return (pages, nodes);
    };
    let mut seen = HashSet::new();
    let mut stack: Vec<(ObjectId, [Option<Object>; 4])> = vec![(root, [None, None, None, None])];
    while let Some((id, inherited)) = stack.pop() {
        if !seen.insert(id) {
            continue;
        }
        let Ok(dict) = doc.get_dictionary(id) else { continue };
        let kids: Option<Vec<ObjectId>> = match deref(doc, dict.get(b"Kids").unwrap_or(&NULL)) {
            Object::Array(kids) if !dict.has_type(b"Page") => Some(kids.iter().filter_map(|k| k.as_reference().ok()).collect()),
            _ => None,
        };
        match kids {
            Some(kids) => {
                // A big resource dictionary written directly on a tree node would otherwise be
                // copied onto every page under it: share it as one object instead.
                let direct = matches!(dict.get(b"Resources"), Ok(Object::Dictionary(_)));
                if direct {
                    let resources = doc.get_dictionary_mut(id).ok().and_then(|d| d.remove(b"Resources"));
                    if let Some(resources) = resources {
                        let shared = doc.add_object(resources);
                        if let Ok(d) = doc.get_dictionary_mut(id) {
                            d.set("Resources", Object::Reference(shared));
                        }
                    }
                }
                let Ok(dict) = doc.get_dictionary(id) else { continue };
                let mut here = inherited;
                for (i, key) in KEYS.iter().enumerate() {
                    if let Ok(value) = dict.get(key) {
                        here[i] = Some(value.clone());
                    }
                }
                nodes.push(id);
                for kid in kids.into_iter().rev() {
                    stack.push((kid, here.clone()));
                }
            }
            None => {
                let missing: Vec<(usize, Object)> = inherited
                    .into_iter()
                    .enumerate()
                    .filter(|(i, _)| !dict.has(KEYS[*i]))
                    .filter_map(|(i, value)| value.map(|v| (i, v)))
                    .collect();
                if let Ok(page) = doc.get_dictionary_mut(id) {
                    for (i, value) in missing {
                        page.set(KEYS[i], value);
                    }
                }
                pages.push(id);
            }
        }
    }
    (pages, nodes)
}

/// Follows references (a few levels at most) to the object itself; a dangling one is null.
pub fn deref<'a>(doc: &'a Document, mut object: &'a Object) -> &'a Object {
    for _ in 0..16 {
        match object {
            Object::Reference(id) => match doc.objects.get(id) {
                Some(next) => object = next,
                None => return &NULL,
            },
            other => return other,
        }
    }
    &NULL
}

pub fn number(doc: &Document, object: &Object) -> Option<f64> {
    let value = match deref(doc, object) {
        Object::Integer(i) => *i as f64,
        Object::Real(r) => *r,
        _ => return None,
    };
    value.is_finite().then_some(value)
}

fn rect(doc: &Document, object: &Object) -> Option<Rect> {
    let Object::Array(items) = deref(doc, object) else { return None };
    if items.len() < 4 {
        return None;
    }
    let v: Vec<f64> = items.iter().take(4).filter_map(|o| number(doc, o)).collect();
    if v.len() < 4 {
        return None;
    }
    Some([v[0].min(v[2]), v[1].min(v[3]), v[0].max(v[2]), v[1].max(v[3])])
}

pub fn rect_object(r: Rect) -> Object {
    Object::Array(r.iter().map(|v| real(*v)).collect())
}

/// A number written without float noise: whole values as integers, others to four decimals.
pub fn real(v: f64) -> Object {
    let rounded = (v * 10_000.0).round() / 10_000.0;
    if rounded.fract() == 0.0 && rounded.abs() < 1e15 {
        Object::Integer(rounded as i64)
    } else {
        Object::Real(rounded)
    }
}

impl Pdf {
    pub fn page_count(&self) -> usize {
        self.pages.len()
    }

    fn page_dict(&self, index: usize) -> Option<&Dictionary> {
        self.pages.get(index).and_then(|id| self.doc.get_dictionary(*id).ok())
    }

    /// The page's full size in its own (unrotated) space.
    pub fn media_box(&self, index: usize) -> Rect {
        self.page_dict(index)
            .and_then(|d| d.get(b"MediaBox").ok())
            .and_then(|o| rect(&self.doc, o))
            .filter(|r| r[2] - r[0] > 0.0 && r[3] - r[1] > 0.0)
            .unwrap_or(LETTER)
    }

    /// The visible part of the page: the crop box held inside the media box, as PDFKit reports it.
    pub fn crop_box(&self, index: usize) -> Rect {
        let media = self.media_box(index);
        let Some(crop) = self.page_dict(index).and_then(|d| d.get(b"CropBox").ok()).and_then(|o| rect(&self.doc, o)) else {
            return media;
        };
        let r = [crop[0].max(media[0]), crop[1].max(media[1]), crop[2].min(media[2]), crop[3].min(media[3])];
        if r[2] - r[0] > 0.0 && r[3] - r[1] > 0.0 {
            r
        } else {
            media
        }
    }

    /// 0, 90, 180 or 270: how far the page is turned clockwise when shown.
    pub fn rotation(&self, index: usize) -> i64 {
        let raw = self.page_dict(index).and_then(|d| d.get(b"Rotate").ok()).and_then(|o| number(&self.doc, o)).unwrap_or(0.0);
        normalize_rotation(raw.round() as i64)
    }

    fn named_destinations(&mut self) -> &HashMap<Vec<u8>, Object> {
        if self.names.is_none() {
            self.names = Some(read_named_destinations(&self.doc));
        }
        self.names.as_ref().unwrap()
    }
}

pub fn normalize_rotation(degrees: i64) -> i64 {
    let turned = degrees.rem_euclid(360);
    (turned + 45) / 90 % 4 * 90
}

fn read_named_destinations(doc: &Document) -> HashMap<Vec<u8>, Object> {
    let mut found = HashMap::new();
    let Ok(catalog) = doc.catalog() else { return found };
    if let Object::Dictionary(dests) = deref(doc, catalog.get(b"Dests").unwrap_or(&NULL)) {
        for (name, value) in dests.iter() {
            found.insert(name.clone(), value.clone());
        }
    }
    if let Object::Dictionary(names) = deref(doc, catalog.get(b"Names").unwrap_or(&NULL)) {
        let mut seen = HashSet::new();
        let mut stack: Vec<&Object> = vec![names.get(b"Dests").unwrap_or(&NULL)];
        while let Some(node) = stack.pop() {
            if let Object::Reference(id) = node {
                if !seen.insert(*id) {
                    continue;
                }
            }
            let Object::Dictionary(node) = deref(doc, node) else { continue };
            if let Object::Array(pairs) = deref(doc, node.get(b"Names").unwrap_or(&NULL)) {
                for pair in pairs.chunks(2) {
                    if let [key, value] = pair {
                        if let Object::String(name, _) | Object::Name(name) = deref(doc, key) {
                            found.entry(name.clone()).or_insert_with(|| value.clone());
                        }
                    }
                }
            }
            if let Object::Array(kids) = deref(doc, node.get(b"Kids").unwrap_or(&NULL)) {
                stack.extend(kids.iter());
            }
        }
    }
    found
}

/// A destination as an explicit `[page /Fit…]` array, whether it was written that way, wrapped in
/// a dictionary, or given by name.
fn resolve_destination(doc: &Document, names: &HashMap<Vec<u8>, Object>, object: &Object) -> Option<Vec<Object>> {
    fn explicit(doc: &Document, object: &Object) -> Option<Vec<Object>> {
        match deref(doc, object) {
            Object::Array(items) => Some(items.clone()),
            Object::Dictionary(dict) => match deref(doc, dict.get(b"D").ok()?) {
                Object::Array(items) => Some(items.clone()),
                _ => None,
            },
            _ => None,
        }
    }
    match deref(doc, object) {
        Object::Name(name) | Object::String(name, _) => explicit(doc, names.get(name)?),
        _ => explicit(doc, object),
    }
}

/// Where a link or bookmark leads inside the document, if it does.
enum Target {
    /// Not a jump to a page of this document (a web link, a script, nothing at all).
    None,
    /// A jump whose page can't be worked out.
    Broken,
    Page(ObjectId, Vec<Object>),
}

fn target_of(pdf: &Pdf, names: &HashMap<Vec<u8>, Object>, dict: &Dictionary) -> Target {
    let doc = &pdf.doc;
    let destination = if let Ok(dest) = dict.get(b"Dest") {
        dest
    } else {
        match deref(doc, dict.get(b"A").unwrap_or(&NULL)) {
            Object::Dictionary(action) if matches!(deref(doc, action.get(b"S").unwrap_or(&NULL)), Object::Name(n) if n == b"GoTo") => {
                match action.get(b"D") {
                    Ok(d) => d,
                    Err(_) => return Target::Broken,
                }
            }
            _ => return Target::None,
        }
    };
    let Some(array) = resolve_destination(doc, names, destination) else { return Target::Broken };
    let page = match array.first() {
        Some(Object::Reference(id)) => Some(*id),
        // Not valid for a jump inside the file, but some writers give a page number.
        Some(Object::Integer(n)) => usize::try_from(*n).ok().and_then(|n| pdf.pages.get(n).copied()),
        _ => None,
    };
    match page {
        Some(page) => Target::Page(page, array),
        None => Target::Broken,
    }
}

fn name_is(doc: &Document, dict: &Dictionary, key: &[u8], value: &[u8]) -> bool {
    matches!(deref(doc, dict.get(key).unwrap_or(&NULL)), Object::Name(n) if n == value)
}

/// One page of the new document: page `page` (0-based) of source `src`, turned a further `turn` degrees.
#[derive(Clone, Copy, Debug)]
pub struct Pick {
    pub src: usize,
    pub page: usize,
    pub turn: i64,
}

/// A bookmark that still leads somewhere in the new document (the Mac app's `Mark`).
struct Mark {
    title: Object,
    /// Index of the page in the new document.
    page: Option<usize>,
    /// The original destination, when it points at `page` itself.
    destination: Option<Vec<Object>>,
    /// A web-link action, already in the new document's numbering.
    action: Option<Object>,
    children: Vec<Mark>,
    open: bool,
    color: Option<Object>,
    flags: Option<Object>,
}

type Key = (usize, ObjectId);

struct Builder<'a> {
    sources: &'a mut [Pdf],
    consume: bool,
    /// Edited copies of source objects, still in their source's numbering.
    overrides: HashMap<Key, Object>,
    /// Objects that must not come along: dropped pages and the old page trees.
    blocked: HashSet<Key>,
    map: HashMap<Key, ObjectId>,
    queue: Vec<Key>,
    page_keys: HashSet<Key>,
    pages_id: ObjectId,
    out: BTreeMap<ObjectId, Object>,
    next: u32,
    /// Stand-in object numbers for extra copies of a page that is written more than once.
    spare: Vec<u32>,
}

impl Builder<'_> {
    fn alloc(&mut self) -> ObjectId {
        let id = (self.next, 0);
        self.next += 1;
        id
    }

    fn spare_id(&mut self, src: usize) -> ObjectId {
        self.spare[src] += 1;
        (self.spare[src], 0)
    }

    /// The new number of a source object, queueing it to be copied; `None` if it doesn't come along.
    fn target(&mut self, src: usize, id: ObjectId) -> Option<ObjectId> {
        let key = (src, id);
        if let Some(new) = self.map.get(&key) {
            return Some(*new);
        }
        if self.blocked.contains(&key) {
            return None;
        }
        if !self.overrides.contains_key(&key) && !self.sources[src].doc.objects.contains_key(&id) {
            return None;
        }
        let new = self.alloc();
        self.map.insert(key, new);
        self.queue.push(key);
        Some(new)
    }

    /// Renumbers every reference inside an object of source `src`.
    fn rewrite(&mut self, src: usize, object: &mut Object) {
        match object {
            Object::Reference(id) => match self.target(src, *id) {
                Some(new) => *id = new,
                None => *object = Object::Null,
            },
            Object::Array(items) => items.iter_mut().for_each(|o| self.rewrite(src, o)),
            Object::Dictionary(dict) => dict.iter_mut().for_each(|(_, o)| self.rewrite(src, o)),
            Object::Stream(stream) => stream.dict.iter_mut().for_each(|(_, o)| self.rewrite(src, o)),
            _ => {}
        }
    }

    /// The current form of a source dictionary: its edited copy if there is one.
    fn dict(&self, src: usize, id: ObjectId) -> Option<&Dictionary> {
        match self.overrides.get(&(src, id)).or_else(|| self.sources[src].doc.objects.get(&id)) {
            Some(Object::Dictionary(d)) => Some(d),
            Some(Object::Stream(s)) => Some(&s.dict),
            _ => None,
        }
    }

    fn drain(&mut self) {
        while let Some((src, id)) = self.queue.pop() {
            let original = if self.consume { self.sources[src].doc.objects.remove(&id) } else { None };
            let object = match self.overrides.remove(&(src, id)) {
                Some(edited) => Some(edited),
                None if self.consume => original,
                None => self.sources[src].doc.objects.get(&id).cloned(),
            };
            let Some(mut object) = object else { continue };
            self.rewrite(src, &mut object);
            match &mut object {
                Object::Dictionary(dict) if self.page_keys.contains(&(src, id)) => {
                    dict.set("Parent", Object::Reference(self.pages_id));
                }
                Object::Stream(stream) => {
                    let length = stream.content.len() as i64;
                    stream.dict.set("Length", length);
                }
                _ => {}
            }
            let new = self.map[&(src, id)];
            self.out.insert(new, object);
        }
    }
}

/// Builds a new document from `picks`, in that order. With `consume`, objects are moved out of the
/// sources (which are then no longer usable) instead of being copied.
pub fn assemble(sources: &mut [Pdf], picks: &[Pick], consume: bool) -> Result<Document> {
    if picks.is_empty() {
        bail!("That would leave no pages.");
    }
    for pick in picks {
        if sources.get(pick.src).and_then(|s| s.pages.get(pick.page)).is_none() {
            bail!("Couldn't rebuild the PDF.");
        }
    }
    for source in sources.iter_mut() {
        source.named_destinations();
    }
    let single = sources.len() == 1;
    let unchanged = single && picks.len() == sources[0].pages.len() && picks.iter().enumerate().all(|(i, p)| p.page == i);
    let version = sources.iter().map(|s| s.doc.version.clone()).max().unwrap_or_else(|| "1.7".into());
    let spare = sources.iter().map(|s| s.doc.max_id.max(s.doc.objects.keys().next_back().map_or(0, |k| k.0))).collect();

    let mut b = Builder {
        sources,
        consume,
        overrides: HashMap::new(),
        blocked: HashSet::new(),
        map: HashMap::new(),
        queue: Vec::new(),
        page_keys: HashSet::new(),
        pages_id: (2, 0),
        out: BTreeMap::new(),
        next: 3,
        spare,
    };
    let catalog_id: ObjectId = (1, 0);

    // The first output position of every page that is kept.
    let mut kept: HashMap<Key, usize> = HashMap::new();
    for (position, pick) in picks.iter().enumerate() {
        kept.entry((pick.src, b.sources[pick.src].pages[pick.page])).or_insert(position);
    }
    for (src, source) in b.sources.iter().enumerate() {
        b.blocked.extend(source.tree_nodes.iter().map(|id| (src, *id)));
        b.blocked.extend(source.pages.iter().filter(|id| !kept.contains_key(&(src, **id))).map(|id| (src, *id)));
    }

    // Pages, with their links filtered to what is still there.
    let mut kept_annotations: HashSet<Key> = HashSet::new();
    let mut page_ids: Vec<ObjectId> = Vec::with_capacity(picks.len());
    let mut written: HashSet<Key> = HashSet::new();
    for pick in picks {
        let src = pick.src;
        let id = b.sources[src].pages[pick.page];
        let first = written.insert((src, id));
        let mut page = b.sources[src].doc.get_dictionary(id).map_err(|_| err!("Couldn't rebuild the PDF."))?.clone();
        page.remove(b"Parent");
        page.remove(b"B");
        if !unchanged {
            page.remove(b"StructParents");
        }
        if pick.turn != 0 {
            let rotation = normalize_rotation(b.sources[src].rotation(pick.page) + pick.turn);
            page.set("Rotate", Object::Integer(rotation));
        }
        let annotations = match deref(&b.sources[src].doc, page.get(b"Annots").unwrap_or(&NULL)) {
            Object::Array(items) => items.clone(),
            _ => Vec::new(),
        };
        let mut remaining = Vec::with_capacity(annotations.len());
        for item in annotations {
            let source = &b.sources[src];
            let names = source.names.as_ref().unwrap();
            let (annotation_id, dict) = match &item {
                Object::Reference(aid) => match source.doc.get_dictionary(*aid) {
                    Ok(d) => (Some(*aid), d),
                    Err(_) => continue,
                },
                Object::Dictionary(d) => (None, d),
                _ => continue,
            };
            let link = name_is(&source.doc, dict, b"Subtype", b"Link");
            let widget = name_is(&source.doc, dict, b"Subtype", b"Widget");
            let popup = name_is(&source.doc, dict, b"Subtype", b"Popup");
            let mut edited: Option<Dictionary> = None;
            if link {
                match target_of(source, names, dict) {
                    Target::None => {}
                    Target::Broken => continue,
                    Target::Page(page_id, array) => {
                        if !kept.contains_key(&(src, page_id)) {
                            continue;
                        }
                        let mut copy = dict.clone();
                        let mut array = array;
                        array[0] = Object::Reference(page_id);
                        copy.set("Dest", Object::Array(array));
                        copy.remove(b"A");
                        edited = Some(copy);
                    }
                }
            }
            if first {
                match (annotation_id, edited) {
                    (Some(aid), Some(copy)) => {
                        b.overrides.insert((src, aid), Object::Dictionary(copy));
                        remaining.push(Object::Reference(aid));
                    }
                    (Some(aid), None) => remaining.push(Object::Reference(aid)),
                    (None, Some(copy)) => remaining.push(Object::Dictionary(copy)),
                    (None, None) => remaining.push(item),
                }
                if let Some(aid) = annotation_id {
                    kept_annotations.insert((src, aid));
                }
            } else if !widget && !popup {
                // A second copy of the page gets its own copies of the notes and links; a form
                // field can only live on one page, so it stays with the first.
                let mut copy = edited.unwrap_or_else(|| dict.clone());
                copy.remove(b"P");
                copy.remove(b"Popup");
                let spare = b.spare_id(src);
                b.overrides.insert((src, spare), Object::Dictionary(copy));
                remaining.push(Object::Reference(spare));
            }
        }
        if remaining.is_empty() {
            page.remove(b"Annots");
        } else {
            page.set("Annots", Object::Array(remaining));
        }
        let key = if first { (src, id) } else { (src, b.spare_id(src)) };
        b.overrides.insert(key, Object::Dictionary(page));
        b.page_keys.insert(key);
        let new = b.target(key.0, key.1).ok_or_else(|| err!("Couldn't rebuild the PDF."))?;
        page_ids.push(new);
    }

    // Bookmarks of every source, in order.
    let mut marks = Vec::new();
    for src in 0..b.sources.len() {
        let first = {
            let doc = &b.sources[src].doc;
            match doc.catalog().ok().map(|c| deref(doc, c.get(b"Outlines").unwrap_or(&NULL))) {
                Some(Object::Dictionary(root)) => root.get(b"First").ok().and_then(|o| o.as_reference().ok()),
                _ => None,
            }
        };
        let mut seen = HashSet::new();
        marks.extend(read_marks(&mut b, src, first, &kept, &mut seen, 0));
    }
    let outlines_id = if marks.is_empty() {
        None
    } else {
        let root = b.alloc();
        let boxes: Vec<Rect> = picks.iter().map(|p| b.sources[p.src].media_box(p.page)).collect();
        let (first, last, count) = write_marks(&mut b, &marks, root, &page_ids, &boxes);
        let mut dict = Dictionary::new();
        dict.set("Type", "Outlines");
        if let (Some(first), Some(last)) = (first, last) {
            dict.set("First", Object::Reference(first));
            dict.set("Last", Object::Reference(last));
        }
        dict.set("Count", count);
        b.out.insert(root, Object::Dictionary(dict));
        Some(root)
    };

    // Form fields that still have a place on a page.
    let mut form: Option<Dictionary> = None;
    let mut fields: Vec<Object> = Vec::new();
    for src in 0..b.sources.len() {
        let acro = {
            let doc = &b.sources[src].doc;
            match doc.catalog().ok().map(|c| deref(doc, c.get(b"AcroForm").unwrap_or(&NULL))) {
                Some(Object::Dictionary(acro)) => acro.clone(),
                _ => continue,
            }
        };
        let list = match deref(&b.sources[src].doc, acro.get(b"Fields").unwrap_or(&NULL)) {
            Object::Array(list) => list.clone(),
            _ => Vec::new(),
        };
        let mut seen = HashSet::new();
        let (mut list, changed) = filter_fields(&mut b, src, list, &kept_annotations, &mut seen, 0);
        list.iter_mut().for_each(|o| b.rewrite(src, o));
        fields.extend(list);
        if form.is_none() {
            let mut acro = acro;
            acro.remove(b"Fields");
            if changed || !single {
                // The calculation order names fields that may be gone.
                acro.remove(b"CO");
            }
            let mut acro = Object::Dictionary(acro);
            b.rewrite(src, &mut acro);
            if let Object::Dictionary(acro) = acro {
                form = Some(acro);
            }
        }
    }
    let form = form.filter(|_| !fields.is_empty()).map(|mut acro| {
        acro.set("Fields", Object::Array(fields));
        acro
    });

    // The catalog: the source's own when there is one source, a plain one for a merge.
    let mut catalog = Dictionary::new();
    let mut info = None;
    let mut file_id = None;
    if single {
        let doc = &b.sources[0].doc;
        let mut own = doc.catalog().map_err(|_| err!("Couldn't rebuild the PDF."))?.clone();
        for key in [&b"Pages"[..], b"Outlines", b"AcroForm"] {
            own.remove(key);
        }
        if !unchanged {
            // These describe the old page order, or lead to pages that may be gone.
            for key in [&b"StructTreeRoot"[..], b"MarkInfo", b"PageLabels", b"Threads", b"Dests"] {
                own.remove(key);
            }
            if let Object::Dictionary(names) = deref(doc, own.get(b"Names").unwrap_or(&NULL)) {
                let mut names = names.clone();
                names.remove(b"Dests");
                if names.is_empty() {
                    own.remove(b"Names");
                } else {
                    own.set("Names", Object::Dictionary(names));
                }
            }
            if let Ok(open) = own.get(b"OpenAction") {
                let source = &b.sources[0];
                let names = source.names.as_ref().unwrap();
                let as_link = match deref(doc, open) {
                    Object::Dictionary(action) => target_of(source, names, action),
                    Object::Array(_) => {
                        let mut wrapper = Dictionary::new();
                        wrapper.set("Dest", open.clone());
                        target_of(source, names, &wrapper)
                    }
                    _ => Target::None,
                };
                match as_link {
                    Target::None => {}
                    Target::Page(page, mut array) if kept.contains_key(&(0, page)) => {
                        array[0] = Object::Reference(page);
                        own.set("OpenAction", Object::Array(array));
                    }
                    _ => {
                        own.remove(b"OpenAction");
                    }
                }
            }
        }
        info = doc.trailer.get(b"Info").ok().and_then(|o| o.as_reference().ok());
        file_id = doc.trailer.get(b"ID").ok().filter(|o| matches!(o, Object::Array(_))).cloned();
        let mut own = Object::Dictionary(own);
        b.rewrite(0, &mut own);
        if let Object::Dictionary(own) = own {
            catalog = own;
        }
    } else if let Some(layers) = merged_layers(&mut b) {
        catalog.set("OCProperties", Object::Dictionary(layers));
    }
    catalog.set("Type", "Catalog");
    catalog.set("Pages", Object::Reference(b.pages_id));
    if let Some(id) = outlines_id {
        catalog.set("Outlines", Object::Reference(id));
    }
    if let Some(form) = form {
        catalog.set("AcroForm", Object::Dictionary(form));
    }
    b.out.insert(catalog_id, Object::Dictionary(catalog));

    let mut tree = Dictionary::new();
    tree.set("Type", "Pages");
    tree.set("Count", page_ids.len() as i64);
    tree.set("Kids", Object::Array(page_ids.iter().map(|id| Object::Reference(*id)).collect()));
    b.out.insert(b.pages_id, Object::Dictionary(tree));

    let info = info.and_then(|id| b.target(0, id));
    b.drain();

    let mut out = Document::with_version(version);
    out.max_id = b.next - 1;
    out.objects = b.out;
    out.trailer.set("Root", Object::Reference(catalog_id));
    if let Some(info) = info {
        out.trailer.set("Info", Object::Reference(info));
    }
    if let Some(id) = file_id {
        out.trailer.set("ID", id);
    }
    Ok(out)
}

/// Reads one level of bookmarks (and below), keeping what still leads somewhere. Follows the Mac
/// app: a bookmark whose own page is gone is kept, pointing at its first child's page, if it has
/// children; otherwise it is dropped.
fn read_marks(b: &mut Builder, src: usize, first: Option<ObjectId>, kept: &HashMap<Key, usize>, seen: &mut HashSet<ObjectId>, depth: usize) -> Vec<Mark> {
    let mut marks = Vec::new();
    let mut next = first;
    while let Some(id) = next {
        if depth > 64 || !seen.insert(id) {
            break;
        }
        let (dict, target) = {
            let source = &b.sources[src];
            let Ok(dict) = source.doc.get_dictionary(id) else { break };
            (dict.clone(), target_of(source, source.names.as_ref().unwrap(), dict))
        };
        next = dict.get(b"Next").ok().and_then(|o| o.as_reference().ok());
        let children = read_marks(b, src, dict.get(b"First").ok().and_then(|o| o.as_reference().ok()), kept, seen, depth + 1);
        let doc = &b.sources[src].doc;
        let web = match deref(doc, dict.get(b"A").unwrap_or(&NULL)) {
            Object::Dictionary(action) if name_is(doc, action, b"S", b"URI") => Some(Object::Dictionary(action.clone())),
            _ => None,
        };
        let title = match deref(doc, dict.get(b"Title").unwrap_or(&NULL)) {
            Object::String(text, format) => Object::String(text.clone(), *format),
            _ => Object::String(Vec::new(), StringFormat::Literal),
        };
        let open = number(doc, dict.get(b"Count").unwrap_or(&NULL)).is_some_and(|n| n > 0.0);
        let color = dict.get(b"C").ok().map(|o| deref(doc, o).clone());
        let flags = dict.get(b"F").ok().map(|o| deref(doc, o).clone());
        let (mut page, destination, had_destination) = match target {
            Target::Page(page_id, array) => match kept.get(&(src, page_id)) {
                Some(position) => (Some(*position), Some(array), true),
                None => (None, None, true),
            },
            Target::Broken => (None, None, true),
            Target::None => (None, None, false),
        };
        if page.is_none() && web.is_none() && had_destination {
            if children.is_empty() {
                continue;
            }
            page = children.first().and_then(|c| c.page);
        }
        let action = web.map(|mut action| {
            b.rewrite(src, &mut action);
            action
        });
        marks.push(Mark { title, page, destination, action, children, open, color, flags });
    }
    marks
}

/// Writes bookmarks as outline items under `parent`; returns the first and last item and how many show.
fn write_marks(b: &mut Builder, marks: &[Mark], parent: ObjectId, pages: &[ObjectId], boxes: &[Rect]) -> (Option<ObjectId>, Option<ObjectId>, i64) {
    let ids: Vec<ObjectId> = marks.iter().map(|_| b.alloc()).collect();
    let mut visible = 0;
    for (i, mark) in marks.iter().enumerate() {
        let mut dict = Dictionary::new();
        dict.set("Title", mark.title.clone());
        dict.set("Parent", Object::Reference(parent));
        if i > 0 {
            dict.set("Prev", Object::Reference(ids[i - 1]));
        }
        if i + 1 < ids.len() {
            dict.set("Next", Object::Reference(ids[i + 1]));
        }
        visible += 1;
        if !mark.children.is_empty() {
            let (first, last, count) = write_marks(b, &mark.children, ids[i], pages, boxes);
            if let (Some(first), Some(last)) = (first, last) {
                dict.set("First", Object::Reference(first));
                dict.set("Last", Object::Reference(last));
            }
            dict.set("Count", if mark.open { count } else { -count });
            if mark.open {
                visible += count;
            }
        }
        if let Some(position) = mark.page.filter(|p| *p < pages.len()) {
            let page = Object::Reference(pages[position]);
            let array = match &mark.destination {
                Some(array) => {
                    // Only numbers and names follow the page, so nothing else needs renumbering.
                    let mut array: Vec<Object> = array.iter().map(|o| if matches!(o, Object::Reference(_)) { Object::Null } else { o.clone() }).collect();
                    array[0] = page;
                    array
                }
                None => vec![page, "XYZ".into(), real(boxes[position][0]), real(boxes[position][3]), Object::Null],
            };
            dict.set("Dest", Object::Array(array));
        } else if let Some(action) = &mark.action {
            dict.set("A", action.clone());
        }
        if let Some(color) = &mark.color {
            dict.set("C", color.clone());
        }
        if let Some(flags) = &mark.flags {
            dict.set("F", flags.clone());
        }
        b.out.insert(ids[i], Object::Dictionary(dict));
    }
    (ids.first().copied(), ids.last().copied(), visible)
}

/// Drops form fields whose every widget sat on a page that isn't kept. Returns the remaining
/// fields (in the source's numbering) and whether anything was dropped.
fn filter_fields(b: &mut Builder, src: usize, fields: Vec<Object>, kept: &HashSet<Key>, seen: &mut HashSet<ObjectId>, depth: usize) -> (Vec<Object>, bool) {
    let mut remaining = Vec::with_capacity(fields.len());
    let mut changed = false;
    for field in fields {
        let Object::Reference(id) = field else {
            remaining.push(field);
            continue;
        };
        if depth > 32 || !seen.insert(id) {
            changed = true;
            continue;
        }
        let Some(dict) = b.dict(src, id) else {
            changed = true;
            continue;
        };
        let doc = &b.sources[src].doc;
        let kids = match deref(doc, dict.get(b"Kids").unwrap_or(&NULL)) {
            Object::Array(kids) => Some(kids.clone()),
            _ => None,
        };
        let widget = name_is(doc, dict, b"Subtype", b"Widget");
        match kids {
            Some(kids) => {
                let (kids, kids_changed) = filter_fields(b, src, kids, kept, seen, depth + 1);
                if kids.is_empty() {
                    changed = true;
                    continue;
                }
                if kids_changed {
                    changed = true;
                    if let Some(mut dict) = b.dict(src, id).cloned() {
                        dict.set("Kids", Object::Array(kids));
                        b.overrides.insert((src, id), Object::Dictionary(dict));
                    }
                }
                remaining.push(field);
            }
            None if widget && !kept.contains(&(src, id)) => changed = true,
            None => remaining.push(field),
        }
    }
    (remaining, changed)
}

/// The layer (optional content) settings of several files as one, so layers that were switched
/// off stay off after a merge.
fn merged_layers(b: &mut Builder) -> Option<Dictionary> {
    let mut groups: Vec<Object> = Vec::new();
    let mut config: Option<Dictionary> = None;
    let mut off: Vec<Object> = Vec::new();
    for src in 0..b.sources.len() {
        let properties = {
            let doc = &b.sources[src].doc;
            match doc.catalog().ok().map(|c| deref(doc, c.get(b"OCProperties").unwrap_or(&NULL))) {
                Some(Object::Dictionary(p)) => p.clone(),
                _ => continue,
            }
        };
        let doc = &b.sources[src].doc;
        let mut list = match deref(doc, properties.get(b"OCGs").unwrap_or(&NULL)) {
            Object::Array(list) => list.clone(),
            _ => Vec::new(),
        };
        let mut default = match deref(doc, properties.get(b"D").unwrap_or(&NULL)) {
            Object::Dictionary(d) => d.clone(),
            _ => Dictionary::new(),
        };
        let mut hidden = match deref(doc, default.get(b"OFF").unwrap_or(&NULL)) {
            Object::Array(list) => list.clone(),
            _ => Vec::new(),
        };
        list.iter_mut().for_each(|o| b.rewrite(src, o));
        hidden.iter_mut().for_each(|o| b.rewrite(src, o));
        groups.extend(list);
        off.extend(hidden);
        if config.is_none() {
            default.remove(b"OFF");
            let mut default = Object::Dictionary(default);
            b.rewrite(src, &mut default);
            if let Object::Dictionary(default) = default {
                config = Some(default);
            }
        }
    }
    if groups.is_empty() {
        return None;
    }
    let mut config = config.unwrap_or_default();
    if !off.is_empty() {
        config.set("OFF", Object::Array(off));
    }
    let mut properties = Dictionary::new();
    properties.set("OCGs", Object::Array(groups));
    properties.set("D", Object::Dictionary(config));
    Some(properties)
}

/// Writes the document to `out`. Nothing is left behind if writing fails.
pub fn save(doc: &mut Document, out: &Path, modern: bool) -> Result<()> {
    let result = (|| -> std::result::Result<(), String> {
        let file = std::fs::File::create(out).map_err(|e| e.to_string())?;
        let mut writer = std::io::BufWriter::with_capacity(1 << 20, file);
        if modern && !doc.trailer.has(b"Encrypt") {
            let options = lopdf::SaveOptions::builder().use_object_streams(true).use_xref_streams(true).build();
            doc.save_with_options(&mut writer, options).map_err(|e| e.to_string())?;
        } else {
            doc.save_to(&mut writer).map_err(|e| e.to_string())?;
        }
        use std::io::Write;
        writer.flush().map_err(|e| e.to_string())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(out);
        bail!("Couldn't save the PDF.");
    }
    Ok(())
}

/// "1-3, 5, 8-" → zero-based page indices (people count pages from 1). A port of the Mac app's
/// `PDFFile.parseRanges`, with its messages.
pub fn parse_ranges(text: &str, page_count: usize) -> Result<Vec<usize>> {
    let blank = |c: char| c == ' ' || c == '\t' || (c.is_whitespace() && c != '\n' && c != '\r');
    let count = page_count as i64;
    let mut result = Vec::new();
    for part in text.split(',').map(|p| p.trim_matches(blank)).filter(|p| !p.is_empty()) {
        let bounds: Vec<&str> = part.split('-').map(|b| b.trim_matches(blank)).collect();
        if bounds.len() > 2 {
            bail!("Can't read “{part}”.");
        }
        let lo: Option<i64> = if bounds[0].is_empty() { Some(1) } else { parse_int(bounds[0]) };
        let hi: Option<i64> = if bounds.len() == 1 {
            lo
        } else if bounds[1].is_empty() {
            Some(count)
        } else {
            parse_int(bounds[1])
        };
        match (lo, hi) {
            (Some(lo), Some(hi)) if lo >= 1 && hi <= count && lo <= hi => result.extend((lo..=hi).map(|n| (n - 1) as usize)),
            _ => bail!("“{part}” is outside pages 1–{page_count}."),
        }
    }
    if result.is_empty() {
        bail!("Enter pages, e.g. 1-3, 5");
    }
    Ok(result)
}

/// Swift's `Int(String)`: ASCII digits with an optional sign, nothing else, no overflow.
fn parse_int(text: &str) -> Option<i64> {
    let digits = text.strip_prefix(['+', '-']).unwrap_or(text);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

//! What the PDF tools share on top of `lopdf`: opening with plain errors, page geometry, adding
//! content to a page without touching what's there, and saving.

use crate::render::Renderer;
use lopdf::{dictionary, Dictionary, Document, Object, ObjectId, Stream};
use std::path::Path;
use toolshed_kit::{bail, err, Result};

pub fn open(path: &Path) -> Result<Document> {
    let loaded = Document::load(path);
    match loaded {
        Ok(mut doc) if !doc.is_encrypted() && !doc.get_pages().is_empty() => {
            // A file that only restricts printing or copying was decrypted on load; write it plain.
            doc.trailer.remove(b"Encrypt");
            doc.encryption_state = None;
            Ok(doc)
        }
        _ => {
            // Windows' reader knows why: a password, or not a PDF at all.
            match Renderer::open(path) {
                Err(e) => Err(e),
                Ok(_) => Err(err!("Can't open this PDF.")),
            }
        }
    }
}

/// Saves to `out` without ever leaving half a file there.
pub fn save(doc: &mut Document, out: &Path) -> Result<()> {
    doc.max_id = doc.objects.keys().map(|id| id.0).max().unwrap_or(0).max(doc.max_id);
    let partial = out.with_file_name(format!("{}.part", toolshed_kit::paths::name(out)));
    let saved = doc.save(&partial).map_err(|e| err!("Couldn't save the PDF: {e}")).map(drop);
    let moved = saved.and_then(|_| std::fs::rename(&partial, out).map_err(|e| err!("Couldn't save the PDF: {e}")));
    if moved.is_err() {
        let _ = std::fs::remove_file(&partial);
    }
    moved
}

/// Follows references; a broken one reads as null.
pub fn resolve<'a>(doc: &'a Document, object: &'a Object) -> &'a Object {
    doc.dereference(object).map(|(_, o)| o).unwrap_or(&Object::Null)
}

pub fn get<'a>(doc: &'a Document, dict: &'a Dictionary, key: &[u8]) -> Option<&'a Object> {
    dict.get(key).ok().map(|o| resolve(doc, o)).filter(|o| !matches!(o, Object::Null))
}

pub fn dict<'a>(doc: &'a Document, dict: &'a Dictionary, key: &[u8]) -> Option<&'a Dictionary> {
    match get(doc, dict, key)? {
        Object::Dictionary(d) => Some(d),
        Object::Stream(s) => Some(&s.dict),
        _ => None,
    }
}

pub fn number(doc: &Document, object: &Object) -> Option<f64> {
    match resolve(doc, object) {
        Object::Integer(i) => Some(*i as f64),
        Object::Real(r) => Some(*r),
        _ => None,
    }
}

pub fn numbers(doc: &Document, object: &Object) -> Vec<f64> {
    resolve(doc, object).as_array().map(|a| a.iter().filter_map(|o| number(doc, o)).collect()).unwrap_or_default()
}

/// A page attribute, looking up the page tree as readers do.
pub fn inherited<'a>(doc: &'a Document, page: ObjectId, key: &[u8]) -> Option<&'a Object> {
    let mut node = doc.get_dictionary(page).ok()?;
    // A damaged tree can loop; real ones are shallow.
    for _ in 0..64 {
        if let Some(value) = get(doc, node, key) {
            return Some(value);
        }
        node = dict(doc, node, b"Parent")?;
    }
    None
}

// MARK: Geometry

/// An affine transform, in PDF's `[a b c d e f]` order.
#[derive(Debug, Clone, Copy)]
pub struct Matrix(pub [f64; 6]);

impl Matrix {
    pub const IDENTITY: Matrix = Matrix([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);

    pub fn apply(&self, x: f64, y: f64) -> (f64, f64) {
        let m = self.0;
        (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5])
    }

    /// `self` first, then `next`.
    pub fn then(&self, next: &Matrix) -> Matrix {
        let (a, b) = (self.0, next.0);
        Matrix([
            a[0] * b[0] + a[1] * b[2],
            a[0] * b[1] + a[1] * b[3],
            a[2] * b[0] + a[3] * b[2],
            a[2] * b[1] + a[3] * b[3],
            a[4] * b[0] + a[5] * b[2] + b[4],
            a[4] * b[1] + a[5] * b[3] + b[5],
        ])
    }

    pub fn invert(&self) -> Matrix {
        let [a, b, c, d, e, f] = self.0;
        let det = a * d - b * c;
        if det.abs() < 1e-12 {
            return Matrix::IDENTITY;
        }
        Matrix([d / det, -b / det, -c / det, a / det, (c * f - d * e) / det, (b * e - a * f) / det])
    }

    /// The upright box around a transformed rectangle: `[left, top, right, bottom]` in the
    /// target's sense (smallest x, smallest y, largest x, largest y).
    pub fn bounds(&self, x0: f64, y0: f64, x1: f64, y1: f64) -> [f64; 4] {
        let p = [self.apply(x0, y0), self.apply(x1, y0), self.apply(x0, y1), self.apply(x1, y1)];
        [
            p.iter().map(|p| p.0).fold(f64::MAX, f64::min),
            p.iter().map(|p| p.1).fold(f64::MAX, f64::min),
            p.iter().map(|p| p.0).fold(f64::MIN, f64::max),
            p.iter().map(|p| p.1).fold(f64::MIN, f64::max),
        ]
    }
}

/// A rectangle on a page as it is displayed: points from its top left corner. This is what the
/// tools' custom pages send and receive.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Rect {
    pub fn from_bounds(b: [f64; 4]) -> Rect {
        Rect { x: b[0], y: b[1], w: b[2] - b[0], h: b[3] - b[1] }
    }

    pub fn intersects(&self, o: &Rect) -> bool {
        self.x < o.x + o.w && o.x < self.x + self.w && self.y < o.y + o.h && o.y < self.y + self.h
    }
}

#[derive(Debug, Clone, Copy)]
pub struct PageBox {
    /// `[x0, y0, x1, y1]` in the page's own coordinates.
    pub media: [f64; 4],
    pub crop: [f64; 4],
    /// 0, 90, 180 or 270, clockwise.
    pub rotate: i64,
}

fn rectangle(doc: &Document, object: Option<&Object>) -> Option<[f64; 4]> {
    let n = numbers(doc, object?);
    if n.len() != 4 || n.iter().any(|v| !v.is_finite()) {
        return None;
    }
    let r = [n[0].min(n[2]), n[1].min(n[3]), n[0].max(n[2]), n[1].max(n[3])];
    (r[2] - r[0] > 0.0 && r[3] - r[1] > 0.0).then_some(r)
}

impl PageBox {
    pub fn of(doc: &Document, page: ObjectId) -> PageBox {
        let media = rectangle(doc, inherited(doc, page, b"MediaBox")).unwrap_or([0.0, 0.0, 612.0, 792.0]);
        let crop = rectangle(doc, inherited(doc, page, b"CropBox"))
            .map(|c| [c[0].max(media[0]), c[1].max(media[1]), c[2].min(media[2]), c[3].min(media[3])])
            .filter(|c| c[2] > c[0] && c[3] > c[1])
            .unwrap_or(media);
        let rotate = inherited(doc, page, b"Rotate").and_then(|o| number(doc, o)).unwrap_or(0.0) as i64;
        PageBox { media, crop, rotate: rotate.rem_euclid(360) / 90 * 90 }
    }

    /// Width and height as displayed, in points.
    pub fn size(&self) -> (f64, f64) {
        let (w, h) = (self.crop[2] - self.crop[0], self.crop[3] - self.crop[1]);
        if self.rotate % 180 == 0 {
            (w, h)
        } else {
            (h, w)
        }
    }

    /// Page coordinates → displayed points from the top left.
    pub fn to_display(&self) -> Matrix {
        let [x0, y0, x1, y1] = self.crop;
        match self.rotate {
            90 => Matrix([0.0, 1.0, 1.0, 0.0, -y0, -x0]),
            180 => Matrix([-1.0, 0.0, 0.0, 1.0, x1, -y0]),
            270 => Matrix([0.0, -1.0, -1.0, 0.0, y1, x1]),
            _ => Matrix([1.0, 0.0, 0.0, -1.0, -x0, y1]),
        }
    }

    pub fn to_page(&self) -> Matrix {
        self.to_display().invert()
    }
}

// MARK: Adding to pages

/// The page's resources as a dictionary of its own, safe to add to (they are often shared).
pub fn own_resources(doc: &Document, page: ObjectId) -> Dictionary {
    inherited(doc, page, b"Resources").and_then(|o| o.as_dict().ok()).cloned().unwrap_or_default()
}

/// Adds an entry under `category` ("Font", "XObject") and returns the name it got.
pub fn add_resource(doc: &Document, resources: &mut Dictionary, category: &str, stem: &str, object: ObjectId) -> String {
    let mut entries = dict(doc, resources, category.as_bytes()).cloned().unwrap_or_default();
    let mut n = 0;
    let name = loop {
        let name = format!("{stem}{n}");
        if !entries.has(name.as_bytes()) {
            break name;
        }
        n += 1;
    };
    entries.set(name.as_bytes().to_vec(), object);
    resources.set(category, entries);
    name
}

/// Draws `operators` over the page. The existing content streams are kept byte for byte, wrapped in
/// `q`/`Q` so whatever state they leave behind doesn't reach the new drawing.
pub fn overlay(doc: &mut Document, page: ObjectId, resources: Dictionary, operators: Vec<u8>) -> Result<()> {
    let mut before = doc.get_dictionary(page)?.get(b"Contents").cloned().unwrap_or(Object::Null);
    // /Contents may itself be a reference to an array.
    if let Object::Reference(id) = before {
        if let Ok(Object::Array(a)) = doc.get_object(id) {
            before = Object::Array(a.clone());
        }
    }
    let mut parts: Vec<Object> = vec![doc.add_object(Stream::new(dictionary! {}, b"q\n".to_vec())).into()];
    match before {
        Object::Array(a) => parts.extend(a),
        Object::Reference(id) => parts.push(id.into()),
        _ => {}
    }
    let mut after = b"\nQ\nq\n".to_vec();
    after.extend(operators);
    after.extend_from_slice(b"\nQ\n");
    let mut stream = Stream::new(dictionary! {}, after);
    let _ = stream.compress();
    parts.push(doc.add_object(stream).into());
    let node = doc.get_dictionary_mut(page)?;
    node.set("Contents", parts);
    node.set("Resources", resources);
    Ok(())
}

/// A number for a content stream: short, and never in exponent form.
pub fn num(v: f64) -> String {
    let v = if v.is_finite() { v } else { 0.0 };
    let s = format!("{v:.4}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" {
        "0".into()
    } else {
        s.to_string()
    }
}

/// The page ids in order, and an error for a page number that isn't there.
pub fn page_id(doc: &Document, index: usize) -> Result<ObjectId> {
    let pages = doc.get_pages();
    match pages.values().nth(index) {
        Some(id) => Ok(*id),
        None => bail!("There is no page {}.", index + 1),
    }
}

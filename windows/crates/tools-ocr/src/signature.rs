//! Signatures: writing a name in a handwriting font, tidying a drawn one, remembering the last one,
//! and stamping it onto pages as a picture with transparency.

use crate::bitmap::Bitmap;
use crate::fonts::system_font;
use crate::pdf::{self, num, PageBox, Rect};
use ab_glyph::{Font, FontVec, ScaleFont};
use lopdf::{dictionary, Document, Object, ObjectId, Stream};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use toolshed_kit::{bail, err, paths, Result};

/// The ink, the same dark blue the Mac uses for drawn and typed signatures.
pub const INK: [u8; 3] = [13, 26, 89];

/// Handwriting fonts that ship with Windows: `(id, name, file, size)`.
pub const STYLES: [(&str, &str, &str, f32); 4] = [
    ("script", "Segoe Script", "segoesc.ttf", 50.0),
    ("gabriola", "Gabriola", "Gabriola.ttf", 80.0),
    ("inkfree", "Ink Free", "Inkfree.ttf", 58.0),
    ("print", "Segoe Print", "segoepr.ttf", 48.0),
];

/// The remembered signature.
pub fn saved_path() -> PathBuf {
    paths::app_data().join("signature.png")
}

fn load_font(file: &str) -> Option<FontVec> {
    FontVec::try_from_vec_and_index(std::fs::read(system_font(file)).ok()?, 0).ok()
}

/// A name written out in one of the [`STYLES`], on a transparent background.
pub fn typed(name: &str, style: &str) -> Result<Bitmap> {
    let name = name.trim();
    if name.is_empty() {
        bail!("Type your name first.");
    }
    if name.chars().count() > 120 {
        bail!("That name is too long for a signature.");
    }
    let &(_, title, file, size) = STYLES.iter().find(|s| s.0 == style).unwrap_or(&STYLES[0]);
    let font = load_font(file).ok_or_else(|| err!("The {title} font isn't installed."))?;
    // Names in other scripts use a font that has them.
    let others: Vec<FontVec> = ["segoeui.ttf", "msyh.ttc", "malgun.ttf", "YuGothR.ttc", "Nirmala.ttc"]
        .iter()
        .filter(|_| name.chars().any(|c| !c.is_whitespace() && font.glyph_id(c).0 == 0))
        .filter_map(|f| load_font(f))
        .collect();
    let pick = |c: char| -> &FontVec {
        if font.glyph_id(c).0 != 0 || c.is_whitespace() {
            &font
        } else {
            others.iter().find(|f| f.glyph_id(c).0 != 0).unwrap_or(&font)
        }
    };
    // Three pixels per point, so it stays sharp when placed.
    let em = size * 3.0;
    let mut glyphs = Vec::new();
    let mut pen = 0.0f32;
    let mut previous = None;
    for c in name.chars() {
        let face = pick(c);
        let scale = face.pt_to_px_scale(em * 0.75).unwrap_or(ab_glyph::PxScale::from(em));
        let scaled = face.as_scaled(scale);
        let mut glyph = scaled.scaled_glyph(c);
        if let Some(p) = previous {
            pen += scaled.kern(p, glyph.id);
        }
        glyph.position = ab_glyph::point(pen, 0.0);
        pen += scaled.h_advance(glyph.id);
        previous = Some(glyph.id);
        if let Some(outline) = face.outline_glyph(glyph) {
            glyphs.push(outline);
        }
    }
    let Some(bounds) = glyphs.iter().map(|g| g.px_bounds()).reduce(|a, b| ab_glyph::Rect {
        min: ab_glyph::point(a.min.x.min(b.min.x), a.min.y.min(b.min.y)),
        max: ab_glyph::point(a.max.x.max(b.max.x), a.max.y.max(b.max.y)),
    }) else {
        bail!("That name has no letters the font can draw.");
    };
    let (w, h) = (bounds.width().ceil() as u32 + 2, bounds.height().ceil() as u32 + 2);
    let mut image = Bitmap::new(w.min(8000), h.min(2000));
    for g in &glyphs {
        let b = g.px_bounds();
        g.draw(|x, y, coverage| {
            let px = (b.min.x - bounds.min.x) as i64 + x as i64 + 1;
            let py = (b.min.y - bounds.min.y) as i64 + y as i64 + 1;
            if px < 0 || py < 0 || px >= image.width as i64 || py >= image.height as i64 {
                return;
            }
            let o = (py as usize * image.width as usize + px as usize) * 4;
            let alpha = (coverage.clamp(0.0, 1.0) * 255.0).round() as u8;
            if alpha > image.data[o + 3] {
                image.data[o..o + 4].copy_from_slice(&[INK[2], INK[1], INK[0], alpha]);
            }
        });
    }
    trim(&image)
}

/// Crops the transparent space around the ink, leaving a small margin.
pub fn trim(image: &Bitmap) -> Result<Bitmap> {
    let (w, h) = (image.width as usize, image.height as usize);
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0usize, 0usize);
    let mut any = false;
    for y in 0..h {
        for x in 0..w {
            if image.data[(y * w + x) * 4 + 3] > 10 {
                any = true;
                x0 = x0.min(x);
                y0 = y0.min(y);
                x1 = x1.max(x);
                y1 = y1.max(y);
            }
        }
    }
    if !any {
        bail!("The signature is empty.");
    }
    let (x0, y0) = (x0.saturating_sub(6), y0.saturating_sub(6));
    let (x1, y1) = ((x1 + 7).min(w), (y1 + 7).min(h));
    let mut out = Bitmap::new((x1 - x0) as u32, (y1 - y0) as u32);
    for (row, y) in (y0..y1).enumerate() {
        let n = (x1 - x0) * 4;
        out.data[row * n..(row + 1) * n].copy_from_slice(&image.data[(y * w + x0) * 4..(y * w + x1) * 4]);
    }
    Ok(out)
}

/// Reads a signature picture: a PNG with transparency (the view's drawing canvas). A picture with
/// no transparency at all has its white turned see-through.
pub fn load(bytes: &[u8]) -> Result<Bitmap> {
    let mut image = Bitmap::from_png(bytes)?;
    if image.width as u64 * image.height as u64 > 16_000_000 {
        bail!("That signature picture is too large.");
    }
    if image.data.chunks_exact(4).all(|p| p[3] == 255) {
        for p in image.data.chunks_exact_mut(4) {
            let darkness = 255 - ((p[0] as u32 + p[1] as u32 + p[2] as u32) / 3) as u8;
            p[3] = if darkness < 24 { 0 } else { darkness.saturating_add(darkness / 2) };
        }
    }
    trim(&image)
}

pub fn load_file(path: &Path) -> Result<Bitmap> {
    load(&std::fs::read(path).map_err(|_| err!("Couldn't read the signature picture."))?)
}

#[derive(Debug, Clone, Copy, serde::Deserialize)]
pub struct Placement {
    pub page: usize,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    /// Left out: follows the picture's shape.
    pub height: Option<f64>,
}

impl Placement {
    pub fn rect(&self, image: &Bitmap) -> Rect {
        let height = self.height.unwrap_or(self.width * image.height as f64 / image.width.max(1) as f64);
        Rect { x: self.x, y: self.y, w: self.width, h: height }
    }
}

fn embed(doc: &mut Document, image: &Bitmap) -> Result<ObjectId> {
    let alpha: Vec<u8> = image.data.chunks_exact(4).map(|p| p[3]).collect();
    let dict = |space: &str| {
        dictionary! {
            "Type" => "XObject", "Subtype" => "Image", "Width" => image.width as i64, "Height" => image.height as i64,
            "ColorSpace" => space, "BitsPerComponent" => 8,
        }
    };
    let mut mask = Stream::new(dict("DeviceGray"), alpha);
    mask.compress()?;
    let mask = doc.add_object(mask);
    let mut color = dict("DeviceRGB");
    color.set("SMask", Object::Reference(mask));
    let mut stream = Stream::new(color, image.rgb());
    stream.compress()?;
    Ok(doc.add_object(stream))
}

/// Paints the signature into each chosen page as real content (not an annotation, so it can't be
/// picked up and moved).
pub fn stamp(doc: &mut Document, image: &Bitmap, placements: &[Placement]) -> Result<()> {
    if placements.is_empty() {
        bail!("Place your signature on a page first.");
    }
    let pages: Vec<ObjectId> = doc.get_pages().into_values().collect();
    let picture = embed(doc, image)?;
    let mut by_page: std::collections::BTreeMap<usize, Vec<Rect>> = Default::default();
    for p in placements {
        let r = p.rect(image);
        if p.page >= pages.len() || ![r.x, r.y, r.w, r.h].iter().all(|v| v.is_finite()) || r.w <= 0.0 || r.h <= 0.0 {
            bail!("A signature is placed outside this PDF.");
        }
        by_page.entry(p.page).or_default().push(r);
    }
    for (index, rects) in by_page {
        let page = pages[index];
        let to_page = PageBox::of(doc, page).to_page();
        let mut resources = pdf::own_resources(doc, page);
        let name = pdf::add_resource(doc, &mut resources, "XObject", "TsSig", picture);
        let mut ops = String::new();
        for r in rects {
            // The picture's unit square: its bottom left, bottom right and top left, as seen.
            let origin = to_page.apply(r.x, r.y + r.h);
            let right = to_page.apply(r.x + r.w, r.y + r.h);
            let top = to_page.apply(r.x, r.y);
            let _ = writeln!(
                ops,
                "q {} {} {} {} {} {} cm /{name} Do Q",
                num(right.0 - origin.0),
                num(right.1 - origin.1),
                num(top.0 - origin.0),
                num(top.1 - origin.1),
                num(origin.0),
                num(origin.1),
            );
        }
        pdf::overlay(doc, page, resources, ops.into_bytes())?;
    }
    Ok(())
}

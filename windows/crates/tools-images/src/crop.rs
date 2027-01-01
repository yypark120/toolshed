//! Crop Images: to a shape (keeping the subject in frame) or trimming plain borders.

use crate::codec::{self, Save};
use crate::faces;
use crate::ml::{Model, Source};
use crate::segment;
use image::{DynamicImage, GenericImageView};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use toolshed_kit::{bail, opt_f64, opt_str, Ctx, Opts, Result};

/// The small saliency network that is part of the app (u2netp, Apache-2.0, 4.6 MB).
const U2NETP: &[u8] = include_bytes!("../models/u2netp.onnx");

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Anchor {
    Smart,
    Center,
    Start,
    End,
}

impl Anchor {
    pub fn parse(s: &str) -> Anchor {
        match s {
            "center" => Anchor::Center,
            "start" => Anchor::Start,
            "end" => Anchor::End,
            _ => Anchor::Smart,
        }
    }
}

/// "4:5" → 0.8.
pub fn ratio_value(s: &str) -> Option<f64> {
    let (a, b) = s.split_once(':')?;
    let (a, b): (f64, f64) = (a.trim().parse().ok()?, b.trim().parse().ok()?);
    (a > 0.0 && b > 0.0 && (a / b).is_finite()).then(|| a / b)
}

/// The largest rect of the given shape inside `width` × `height` (top-left origin, pixels), placed
/// by `anchor`. `focus` (0…1, top-left origin) centres the crop on a point when the anchor is smart.
pub fn crop_rect(width: u32, height: u32, ratio: f64, anchor: Anchor, focus: Option<(f64, f64)>) -> Rect {
    let (full_w, full_h) = (width as f64, height as f64);
    let (mut w, mut h) = (full_w, full_h);
    if w / h > ratio {
        w = (h * ratio).round();
    } else {
        h = (w / ratio).round();
    }
    let (w, h) = (w.clamp(1.0, full_w), h.clamp(1.0, full_h));
    // `ideal` is where the crop would start if centred on the focus point.
    let place = |free: f64, ideal: Option<f64>| -> f64 {
        match anchor {
            Anchor::Start => 0.0,
            Anchor::End => free,
            Anchor::Center => (free / 2.0).round().min(free),
            Anchor::Smart => ideal.map(|v| v.round().clamp(0.0, free)).unwrap_or_else(|| (free / 2.0).round().min(free)),
        }
    };
    let x = place(full_w - w, focus.map(|f| f.0 * full_w - w / 2.0));
    let y = place(full_h - h, focus.map(|f| f.1 * full_h - h / 2.0));
    Rect { x: x as u32, y: y as u32, width: w as u32, height: h as u32 }
}

/// Bounds of everything that differs from the top-left corner's colour (premultiplied, so the
/// colour under a transparent pixel doesn't count). `None` when there is nothing to trim.
pub fn trim_rect(image: &DynamicImage, tolerance: i32) -> Option<Rect> {
    let rgba = image.to_rgba8();
    let (w, h) = rgba.dimensions();
    if w == 0 || h == 0 {
        return None;
    }
    let premultiplied = |p: &[u8]| -> [i32; 4] {
        let a = p[3] as i32;
        [(p[0] as i32 * a + 127) / 255, (p[1] as i32 * a + 127) / 255, (p[2] as i32 * a + 127) / 255, a]
    };
    let bg = premultiplied(&rgba.get_pixel(0, 0).0);
    let (mut min_x, mut min_y, mut max_x, mut max_y) = (w, h, 0u32, 0u32);
    let mut found = false;
    for (y, row) in rgba.as_raw().chunks_exact(w as usize * 4).enumerate() {
        for (x, p) in row.chunks_exact(4).enumerate() {
            let q = premultiplied(p);
            if (0..4).any(|c| (q[c] - bg[c]).abs() > tolerance) {
                let (x, y) = (x as u32, y as u32);
                found = true;
                min_x = min_x.min(x);
                max_x = max_x.max(x);
                min_y = min_y.min(y);
                max_y = max_y.max(y);
            }
        }
    }
    if !found {
        return None;
    }
    let rect = Rect { x: min_x, y: min_y, width: max_x - min_x + 1, height: max_y - min_y + 1 };
    (rect.width != w || rect.height != h).then_some(rect)
}

static SALIENCY: Mutex<Option<Model>> = Mutex::new(None);

/// The centre of what draws the eye, top-left origin, 0…1. Faces win; otherwise the saliency
/// network's subject. `None` (crop the middle) when neither finds anything.
pub fn subject_center(image: &DynamicImage) -> Option<(f64, f64)> {
    // Framing only cares about faces big enough to be the subject, so a coarse search is enough.
    let small = codec::fit(image.clone(), 1280).ok()?;
    if let Ok(found) = faces::detect_down_to(&small, 1280) {
        // Small faces in the background shouldn't drag the frame away from the people in front.
        let largest = found.first().map(|f| f.width * f.height).unwrap_or(0.0);
        let main: Vec<_> = found.iter().filter(|f| f.width * f.height >= largest * 0.25).collect();
        if !main.is_empty() && largest > 0.0015 {
            let x0 = main.iter().map(|f| f.x).fold(1.0, f64::min);
            let y0 = main.iter().map(|f| f.y).fold(1.0, f64::min);
            let x1 = main.iter().map(|f| f.x + f.width).fold(0.0, f64::max);
            let y1 = main.iter().map(|f| f.y + f.height).fold(0.0, f64::max);
            return Some(((x0 + x1) / 2.0, (y0 + y1) / 2.0));
        }
    }
    let mut slot = SALIENCY.lock().unwrap_or_else(|p| p.into_inner());
    if slot.is_none() {
        *slot = Model::load(Source::Bytes(U2NETP), false).ok();
    }
    let mask = segment::mask(slot.as_mut()?, segment::U2NET, &small).ok()?;
    if mask.peak < 0.5 {
        return None;
    }
    let (x0, y0, x1, y1) = mask.bounds()?;
    Some(((x0 + x1) / 2.0, (y0 + y1) / 2.0))
}

pub fn crop(ctx: &Ctx, input: &Path, opts: &Opts) -> Result<PathBuf> {
    let trim = opt_str(opts, "mode") == "trim";
    let ratio = ratio_value(opt_str(opts, "ratio")).unwrap_or(1.0);
    let anchor = Anchor::parse(opt_str(opts, "anchor"));
    let exact_width = opt_f64(opts, "width", 0.0).round();
    if !trim && exact_width > 30_000.0 {
        bail!("Enter a size between 1 and 30,000 pixels.");
    }
    let loaded = codec::load(input)?;
    ctx.check()?;
    let (w, h) = loaded.image.dimensions();
    let rect = if trim {
        match trim_rect(&loaded.image, opt_f64(opts, "tolerance", 12.0).clamp(0.0, 255.0) as i32) {
            Some(r) => r,
            None => bail!("No plain border to trim."),
        }
    } else {
        // Only look for the subject when the shape leaves something to choose.
        let probe = crop_rect(w, h, ratio, Anchor::Center, None);
        let focus = if anchor == Anchor::Smart && (probe.width, probe.height) != (w, h) { subject_center(&loaded.image) } else { None };
        crop_rect(w, h, ratio, anchor, focus)
    };
    ctx.check()?;
    let mut out = loaded.image.crop_imm(rect.x, rect.y, rect.width, rect.height);
    if !trim && exact_width > 0.0 && exact_width as u32 != out.width() {
        out = codec::resize(&out, exact_width as u32, (exact_width / ratio).round() as u32)?;
    }
    ctx.check()?;
    let format = loaded.output_format();
    let mut save = Save::new(format, 0.92);
    save.lossless = loaded.lossless;
    codec::save_beside(input, " cropped", &loaded.output_ext(input, format), &out, save, &loaded.metadata())
}

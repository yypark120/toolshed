//! Finding faces (YuNet, bundled) and covering them with soft-edged ovals.
//!
//! The Mac uses Vision's face rectangles. Windows' own `FaceDetector` only reliably finds large,
//! front-facing faces, so this runs YuNet (MIT licensed, 230 KB, part of the app) instead.

use crate::codec::{self, Loaded, Save};
use crate::ml::{Model, Source};
use image::{imageops, DynamicImage, RgbImage, RgbaImage};
use rayon::prelude::*;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::SystemTime;
use toolshed_kit::{bail, err, json, opt_f64, opt_str, paths, Ctx, Opts, Result, Value};

const YUNET: &[u8] = include_bytes!("../models/face_detection_yunet_2023mar.onnx");
const SIDE: u32 = 640;
const MIN_SCORE: f32 = 0.65;
/// A box only a few window pixels wide has to be surer: that is where buttons and patterns pass
/// for faces.
const TINY: f32 = 32.0;
const TINY_MIN_SCORE: f32 = 0.8;

/// A face, as fractions of the picture's width and height, origin at the top left.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize)]
pub struct Face {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Clone, Copy)]
struct Hit {
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    score: f32,
}

fn detector() -> Result<std::sync::MutexGuard<'static, Model>> {
    static MODEL: OnceLock<std::result::Result<Mutex<Model>, String>> = OnceLock::new();
    // A network this small runs faster on the processor than the data takes to reach a GPU.
    let model = MODEL.get_or_init(|| Model::load(Source::Bytes(YUNET), false).map(Mutex::new).map_err(|e| e.message));
    match model {
        Ok(m) => Ok(m.lock().unwrap_or_else(|p| p.into_inner())),
        Err(message) => Err(err!("{message}")),
    }
}

/// Runs the network on one 640 × 640 window; `hits` are added in the coordinates of the whole
/// picture (`scale` picture pixels per window pixel, window at `origin`).
fn scan(model: &mut Model, window: &RgbImage, origin: (f32, f32), scale: f32, hits: &mut Vec<Hit>) -> Result<()> {
    let n = (SIDE * SIDE) as usize;
    // Planar BGR, 0…255, as OpenCV feeds it. Anything outside the window image stays black.
    let mut input = vec![0f32; 3 * n];
    for (x, y, p) in window.enumerate_pixels() {
        let i = (y * SIDE + x) as usize;
        input[i] = p[2] as f32;
        input[n + i] = p[1] as f32;
        input[2 * n + i] = p[0] as f32;
    }
    const NAMES: [&str; 9] = ["cls_8", "cls_16", "cls_32", "obj_8", "obj_16", "obj_32", "bbox_8", "bbox_16", "bbox_32"];
    let out = model.run(&[1, 3, SIDE as i64, SIDE as i64], &input, &NAMES)?;
    for (level, stride) in [8u32, 16, 32].into_iter().enumerate() {
        let cols = (SIDE / stride) as usize;
        let (cls, obj, boxes) = (&out[level], &out[3 + level], &out[6 + level]);
        for i in 0..(cols * cols).min(cls.len()) {
            let score = (cls[i].clamp(0.0, 1.0) * obj[i].clamp(0.0, 1.0)).sqrt();
            if score < MIN_SCORE || boxes.len() < i * 4 + 4 {
                continue;
            }
            let s = stride as f32;
            let cx = ((i % cols) as f32 + boxes[i * 4]) * s;
            let cy = ((i / cols) as f32 + boxes[i * 4 + 1]) * s;
            let w = boxes[i * 4 + 2].exp() * s;
            let h = boxes[i * 4 + 3].exp() * s;
            if w < TINY && score < TINY_MIN_SCORE {
                continue;
            }
            hits.push(Hit {
                x0: origin.0 + (cx - w / 2.0) * scale,
                y0: origin.1 + (cy - h / 2.0) * scale,
                x1: origin.0 + (cx + w / 2.0) * scale,
                y1: origin.1 + (cy + h / 2.0) * scale,
                score,
            });
        }
    }
    Ok(())
}

/// Where 640-pixel windows start along a side of `len` pixels, overlapping by at least 160.
fn starts(len: u32) -> Vec<u32> {
    if len <= SIDE {
        return vec![0];
    }
    let count = (len - 160).div_ceil(SIDE - 160);
    (0..count).map(|i| (i as u64 * (len - SIDE) as u64 / (count - 1).max(1) as u64) as u32).collect()
}

/// Same face seen twice (neighbouring windows, two sizes): keep the surest one.
fn suppress(mut hits: Vec<Hit>) -> Vec<Hit> {
    hits.sort_by(|a, b| b.score.total_cmp(&a.score));
    let area = |h: &Hit| (h.x1 - h.x0).max(0.0) * (h.y1 - h.y0).max(0.0);
    let mut kept: Vec<Hit> = Vec::new();
    for h in hits {
        let dup = kept.iter().any(|k| {
            let w = (h.x1.min(k.x1) - h.x0.max(k.x0)).max(0.0);
            let h_ = (h.y1.min(k.y1) - h.y0.max(k.y0)).max(0.0);
            let overlap = w * h_;
            // Either a normal overlap, or one box mostly inside the other (a partial face cut by
            // a window edge).
            overlap / (area(&h) + area(k) - overlap).max(1.0) > 0.3 || overlap / area(&h).min(area(k)).max(1.0) > 0.7
        });
        if !dup {
            kept.push(h);
        }
    }
    kept
}

/// Every face in an upright picture, largest first. The whole picture is looked at once, then, for
/// large photos, again in overlapping windows so small faces in a crowd aren't missed.
pub fn detect(image: &DynamicImage) -> Result<Vec<Face>> {
    detect_down_to(image, 2560)
}

/// [`detect`], looking no finer than a copy `finest` pixels long.
pub fn detect_down_to(image: &DynamicImage, finest: u32) -> Result<Vec<Face>> {
    let (w, h) = (image.width(), image.height());
    if w < 16 || h < 16 {
        return Ok(Vec::new());
    }
    let longest = w.max(h);
    // Work from a copy no larger than the finest level needs.
    let base = codec::fit(image.clone(), finest)?.to_rgb8();
    let base = DynamicImage::ImageRgb8(base);
    let mut levels = vec![SIDE.min(longest)];
    for level in [1280u32, 2560].into_iter().filter(|l| *l <= finest) {
        if longest as f64 >= level as f64 * 0.75 {
            levels.push(level.min(longest));
        }
    }
    let mut model = detector()?;
    let mut hits = Vec::new();
    for level in levels {
        let scaled = codec::fit(base.clone(), level)?;
        let scaled = scaled.to_rgb8();
        let scale = w as f32 / scaled.width() as f32;
        for &y in &starts(scaled.height()) {
            for &x in &starts(scaled.width()) {
                let window = imageops::crop_imm(&scaled, x, y, SIDE.min(scaled.width()), SIDE.min(scaled.height())).to_image();
                scan(&mut model, &window, (x as f32 * scale, y as f32 * scale), scale, &mut hits)?;
            }
        }
    }
    drop(model);
    let mut faces: Vec<Face> = suppress(hits)
        .into_iter()
        .filter_map(|hit| {
            let x0 = (hit.x0 as f64 / w as f64).clamp(0.0, 1.0);
            let y0 = (hit.y0 as f64 / h as f64).clamp(0.0, 1.0);
            let x1 = (hit.x1 as f64 / w as f64).clamp(0.0, 1.0);
            let y1 = (hit.y1 as f64 / h as f64).clamp(0.0, 1.0);
            (x1 > x0 && y1 > y0).then_some(Face { x: x0, y: y0, width: x1 - x0, height: y1 - y0 })
        })
        .collect();
    faces.sort_by(|a, b| (b.width * b.height).total_cmp(&(a.width * a.height)));
    Ok(faces)
}

// MARK: Covering them

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Style {
    Pixelate,
    Blur,
    Block,
}

impl Style {
    pub fn parse(s: &str) -> Style {
        match s {
            "pixelate" => Style::Pixelate,
            "block" => Style::Block,
            _ => Style::Blur,
        }
    }
}

/// The oval over one face, in pixels: centre, radii, and the inner radius where it starts to fade.
struct Oval {
    cx: f64,
    cy: f64,
    inner: f64,
    outer: f64,
    /// Vertical stretch of the circle (ry / rx).
    stretch: f64,
    x0: u32,
    y0: u32,
    x1: u32,
    y1: u32,
}

impl Oval {
    fn new(face: &Face, width: u32, height: u32, feather: f64) -> Option<Oval> {
        let (w, h) = (face.width * width as f64, face.height * height as f64);
        if !(w > 0.0 && h > 0.0) {
            return None;
        }
        // Detector boxes hug the face; grow them to cover hair and chin.
        let cx = (face.x + face.width / 2.0) * width as f64;
        let cy = (face.y + face.height / 2.0) * height as f64 - h * 0.08;
        let (rx, ry) = (w * 0.72, h * 0.85);
        let feather = feather.clamp(0.0, 1.0);
        let inner = (rx * (1.0 - 0.55 * feather)).max(1.0);
        let outer = (rx * (1.0 + 0.35 * feather)).max(inner + 1.0);
        let stretch = ry / rx;
        let clamp = |v: f64, max: u32| v.clamp(0.0, max as f64) as u32;
        let (x0, x1) = (clamp((cx - outer).floor(), width), clamp((cx + outer).ceil() + 1.0, width));
        let (y0, y1) = (clamp((cy - outer * stretch).floor(), height), clamp((cy + outer * stretch).ceil() + 1.0, height));
        (x1 > x0 && y1 > y0).then_some(Oval { cx, cy, inner, outer, stretch, x0, y0, x1, y1 })
    }

    fn coverage(&self, x: u32, y: u32) -> f64 {
        let dx = x as f64 + 0.5 - self.cx;
        let dy = (y as f64 + 0.5 - self.cy) / self.stretch;
        let d = (dx * dx + dy * dy).sqrt();
        ((self.outer - d) / (self.outer - self.inner)).clamp(0.0, 1.0)
    }
}

/// The covering effect for one rectangle of the picture.
fn effect(base: &RgbaImage, rect: (u32, u32, u32, u32), style: Style, strength: f64) -> Result<RgbaImage> {
    let (x0, y0, x1, y1) = rect;
    let (w, h) = base.dimensions();
    let longest = w.max(h) as f64;
    let (rw, rh) = (x1 - x0, y1 - y0);
    let strength = strength.clamp(0.0, 1.0);
    Ok(match style {
        Style::Block => RgbaImage::from_pixel(rw, rh, image::Rgba([20, 20, 20, 255])),
        Style::Pixelate => {
            let size = (longest / (110.0 - 90.0 * strength)).max(1.0);
            // Blocks sit on a grid over the whole picture, so neighbouring ovals line up.
            let mut cache: HashMap<(u32, u32), [u8; 4]> = HashMap::new();
            let mut out = RgbaImage::new(rw, rh);
            for (x, y, p) in out.enumerate_pixels_mut() {
                let key = (((x + x0) as f64 / size) as u32, ((y + y0) as f64 / size) as u32);
                p.0 = *cache.entry(key).or_insert_with(|| {
                    let bx0 = (key.0 as f64 * size) as u32;
                    let by0 = (key.1 as f64 * size) as u32;
                    let bx1 = (((key.0 + 1) as f64 * size).ceil() as u32).min(w).max(bx0 + 1);
                    let by1 = (((key.1 + 1) as f64 * size).ceil() as u32).min(h).max(by0 + 1);
                    let mut sum = [0u64; 4];
                    for yy in by0..by1 {
                        for xx in bx0..bx1 {
                            let q = base.get_pixel(xx.min(w - 1), yy.min(h - 1));
                            for c in 0..4 {
                                sum[c] += q[c] as u64;
                            }
                        }
                    }
                    let n = ((bx1 - bx0) as u64 * (by1 - by0) as u64).max(1);
                    [(sum[0] / n) as u8, (sum[1] / n) as u8, (sum[2] / n) as u8, (sum[3] / n) as u8]
                });
            }
            out
        }
        Style::Blur => {
            let sigma = (longest * (0.006 + 0.03 * strength)).max(0.5);
            // A wide blur has no fine detail: shrink first, blur a little, grow back.
            let shrink = (sigma / 4.0).max(1.0);
            let margin = (sigma * 3.0).ceil() as u32;
            let (mx0, my0) = (x0.saturating_sub(margin), y0.saturating_sub(margin));
            let (mx1, my1) = ((x1 + margin).min(w), (y1 + margin).min(h));
            let region = DynamicImage::ImageRgba8(imageops::crop_imm(base, mx0, my0, mx1 - mx0, my1 - my0).to_image());
            let small = codec::resize(
                &region,
                ((region.width() as f64 / shrink).round() as u32).max(1),
                ((region.height() as f64 / shrink).round() as u32).max(1),
            )?
            .to_rgba8();
            let blurred = DynamicImage::ImageRgba8(imageops::fast_blur(&small, (sigma / shrink) as f32));
            let grown = codec::resize(&blurred, region.width(), region.height())?.to_rgba8();
            imageops::crop_imm(&grown, x0 - mx0, y0 - my0, rw, rh).to_image()
        }
    })
}

/// Covers each face with an oval whose edge fades out over `feather` (0 = hard edge). Everything
/// outside the ovals comes out unchanged.
pub fn render(image: &DynamicImage, faces: &[Face], style: Style, strength: f64, feather: f64) -> Result<DynamicImage> {
    let base: RgbaImage = image.to_rgba8();
    let (w, h) = base.dimensions();
    let ovals: Vec<Oval> = faces.iter().filter_map(|f| Oval::new(f, w, h, feather)).collect();
    // The strongest coverage wins where ovals overlap; the effect itself is taken from the
    // untouched picture, so overlapping faces aren't blurred twice.
    let mut mask = vec![0f32; w as usize * h as usize];
    for o in &ovals {
        for y in o.y0..o.y1 {
            for x in o.x0..o.x1 {
                let m = &mut mask[(y * w + x) as usize];
                *m = m.max(o.coverage(x, y) as f32);
            }
        }
    }
    let patches: Vec<RgbaImage> = ovals.par_iter().map(|o| effect(&base, (o.x0, o.y0, o.x1, o.y1), style, strength)).collect::<Result<_>>()?;
    let mut out = base.clone();
    for (o, patch) in ovals.iter().zip(&patches) {
        for y in o.y0..o.y1 {
            for x in o.x0..o.x1 {
                let m = mask[(y * w + x) as usize];
                if m <= 0.0 {
                    continue;
                }
                let (src, fx) = (base.get_pixel(x, y), patch.get_pixel(x - o.x0, y - o.y0));
                let dst = out.get_pixel_mut(x, y);
                for c in 0..3 {
                    dst[c] = (src[c] as f32 + (fx[c] as f32 - src[c] as f32) * m).round() as u8;
                }
            }
        }
    }
    Ok(if image.color().has_alpha() { DynamicImage::ImageRgba8(out) } else { DynamicImage::ImageRgb8(DynamicImage::ImageRgba8(out).into_rgb8()) })
}

fn settings(opts: &Opts) -> (Style, f64, f64) {
    (Style::parse(opt_str(opts, "style")), opt_f64(opts, "strength", 60.0) / 100.0, opt_f64(opts, "feather", 60.0) / 100.0)
}

pub fn hide(ctx: &Ctx, input: &Path, opts: &Opts) -> Result<PathBuf> {
    let (style, strength, feather) = settings(opts);
    let loaded = codec::load(input)?;
    ctx.check()?;
    let faces = detect(&loaded.image)?;
    if faces.is_empty() {
        bail!("No faces found.");
    }
    ctx.check()?;
    let out = render(&loaded.image, &faces, style, strength, feather)?;
    ctx.check()?;
    let format = loaded.output_format();
    codec::save_beside(input, " faces hidden", &loaded.output_ext(input, format), &out, Save::new(format, 0.92), &loaded.color())
}

// MARK: Live preview

struct Preview {
    path: PathBuf,
    modified: Option<SystemTime>,
    image: DynamicImage,
    original: PathBuf,
    width: u32,
    height: u32,
    faces: Vec<Face>,
    folder: PathBuf,
    renders: u64,
}

static PREVIEW: Mutex<Option<Preview>> = Mutex::new(None);

/// The preview-sized copy of `path` and the faces in it, decoded and searched once per file.
fn with_preview<T>(path: &Path, f: impl FnOnce(&mut Preview) -> Result<T>) -> Result<T> {
    let modified = std::fs::metadata(path).and_then(|m| m.modified()).ok();
    let mut cache = PREVIEW.lock().unwrap_or_else(|p| p.into_inner());
    if cache.as_ref().is_none_or(|p| p.path != path || p.modified != modified) {
        if let Some(old) = cache.take() {
            let _ = std::fs::remove_dir_all(old.folder);
        }
        let loaded: Loaded = codec::load(path)?;
        let (width, height) = (loaded.image.width(), loaded.image.height());
        let faces = detect(&loaded.image)?;
        let image = codec::fit(loaded.image, 1400)?;
        let folder = paths::temp_dir()?;
        let original = folder.join("original.jpg");
        std::fs::write(&original, codec::encode(&image, Save::new(codec::Format::Jpeg, 0.9), &Default::default())?)?;
        *cache = Some(Preview { path: path.to_path_buf(), modified, image, original, width, height, faces, folder, renders: 0 });
    }
    f(cache.as_mut().ok_or_else(|| err!("Can't read this image."))?)
}

/// `detect` {path} → {original, width, height, faces}; `preview` {path, style, strength, feather}
/// → {original, image, width, height, faces} (`image` is null when there are no faces).
pub fn call(ctx: &Ctx, action: &str, args: &Value) -> Result<Value> {
    let path = PathBuf::from(opt_str(args, "path"));
    match action {
        "detect" => with_preview(&path, |p| Ok(json!({ "original": p.original, "width": p.width, "height": p.height, "faces": p.faces }))),
        "preview" => with_preview(&path, |p| {
            ctx.check()?;
            let (style, strength, feather) = settings(args);
            let image = if p.faces.is_empty() {
                None
            } else {
                let out = render(&p.image, &p.faces, style, strength, feather)?;
                p.renders += 1;
                let file = p.folder.join(format!("preview {}.jpg", p.renders));
                std::fs::write(&file, codec::encode(&out, Save::new(codec::Format::Jpeg, 0.9), &Default::default())?)?;
                if p.renders > 2 {
                    let _ = std::fs::remove_file(p.folder.join(format!("preview {}.jpg", p.renders - 2)));
                }
                Some(file)
            };
            Ok(json!({ "original": p.original, "image": image, "width": p.width, "height": p.height, "faces": p.faces }))
        }),
        _ => bail!("Unknown action: {action}"),
    }
}

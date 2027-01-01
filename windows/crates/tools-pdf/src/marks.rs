//! Page numbers on PDFs, and watermarks on PDFs and images. Sizes and positions follow the Mac
//! app's `PageNumbersTool` and `WatermarkSpec` point for point.

use crate::images::{self, Kind};
use crate::pdf::{self, Pdf};
use crate::stamp::{self, Stamps};
use crate::text::{self, Line, ASCENT, DESCENT};
use image::DynamicImage;
use std::collections::HashMap;
use std::f64::consts::PI;
use std::path::{Path, PathBuf};
use tiny_skia::{FillRule, Paint, Pixmap, PixmapPaint, Transform};
use toolshed_kit::{bail, err, opt_bool, opt_f64, opt_i64, opt_path, opt_str, paths, Ctx, Opts, Result};

/// The shown width and height of a page: after crop and rotation.
fn visible_size(pdf: &Pdf, index: usize) -> (f64, f64) {
    let c = pdf.crop_box(index);
    let (w, h) = (c[2] - c[0], c[3] - c[1]);
    if pdf.rotation(index) % 180 != 0 {
        (h, w)
    } else {
        (w, h)
    }
}

pub fn page_label(style: &str, n: i64, total: i64) -> String {
    match style {
        "page" => format!("Page {n}"),
        "page-of" => format!("Page {n} of {total}"),
        "slash" => format!("{n} / {total}"),
        "dashes" => format!("– {n} –"),
        _ => n.to_string(),
    }
}

pub fn page_numbers(ctx: &Ctx, file: &Path, opts: &Opts) -> Result<PathBuf> {
    let position = opt_str(opts, "position");
    let style = opt_str(opts, "style");
    let start = opt_i64(opts, "start", 1).clamp(-1_000_000, 1_000_000);
    let size = opt_f64(opts, "font_size", 10.0).clamp(6.0, 24.0);
    let mut source = pdf::open(file, None)?;
    let count = source.page_count();
    let first = usize::from(opt_bool(opts, "skip_first"));
    if count <= first {
        bail!("There are no pages to number.");
    }
    // When the cover is skipped, the page after it is still "page `start`".
    let total = (count - first) as i64 + start - 1;
    let mut stamps = Stamps::new(&source);
    let mut balance = HashMap::new();
    for index in first..count {
        ctx.check()?;
        let line = text::layout(&page_label(style, (index - first) as i64 + start, total))?;
        let width = line.width * size;
        let (w, h) = visible_size(&source, index);
        let margin = f64::max(24.0, w.min(h) * 0.05);
        let x = match position {
            "bottom-right" | "top-right" => w - margin - width,
            "bottom-left" | "top-left" => margin,
            _ => (w - width) / 2.0,
        };
        let y = if position.starts_with("top") { h - margin * 0.75 - ASCENT * size } else { margin * 0.75 + DESCENT * size };
        let mut ops = String::new();
        stamps.draw_text(&mut source.doc, &mut ops, &line, size, x, y, 0)?;
        stamps.apply(&mut source, index, &ops, &mut balance)?;
        ctx.progress((index + 1) as f64 / count as f64);
    }
    stamps.finish(&mut source.doc)?;
    let out = paths::beside(file, " numbered", None);
    pdf::save(&mut source.doc, &out, source.modern)?;
    Ok(out)
}

enum Content {
    Text(Line),
    Logo(PathBuf),
}

struct Watermark {
    content: Content,
    position: String,
    /// Width of the mark as a fraction of the page or image width.
    size: f64,
    opacity: f64,
    light: bool,
}

impl Watermark {
    fn from(opts: &Opts) -> Result<Watermark> {
        let content = if opt_str(opts, "kind") == "logo" {
            let Some(logo) = opt_path(opts, "logo") else { bail!("Choose a logo image first.") };
            Content::Logo(logo)
        } else {
            let text = opt_str(opts, "text");
            if text.trim().is_empty() {
                bail!("Type the watermark text first.");
            }
            Content::Text(text::layout(text)?)
        };
        Ok(Watermark {
            content,
            position: match opt_str(opts, "position") {
                "" => "diagonal".into(),
                p => p.into(),
            },
            size: opt_f64(opts, "size", 50.0).clamp(5.0, 90.0) / 100.0,
            opacity: opt_f64(opts, "opacity", 25.0).clamp(5.0, 100.0) / 100.0,
            light: opt_str(opts, "color") == "light",
        })
    }

    /// The size of the mark on a canvas this wide, and the font size for text. `logo` is the
    /// logo's own width and height.
    fn measure(&self, canvas_width: f64, logo: (f64, f64)) -> (f64, f64, f64) {
        let mark_width = canvas_width * self.size;
        match &self.content {
            Content::Logo(_) => (mark_width, mark_width * logo.1 / logo.0.max(1.0), 0.0),
            Content::Text(line) => {
                let font = f64::max(4.0, mark_width / line.width.max(0.01));
                (line.width * font, (ASCENT + DESCENT) * font, font)
            }
        }
    }

    /// Where to stamp, as `(centre x, centre y, angle)` on a canvas with y pointing up.
    fn placements(&self, w: f64, h: f64, mw: f64, mh: f64) -> Vec<(f64, f64, f64)> {
        let margin = w.min(h) * 0.04;
        let (half_w, half_h) = (mw / 2.0 + margin, mh / 2.0 + margin);
        match self.position.as_str() {
            "center" => vec![(w / 2.0, h / 2.0, 0.0)],
            "bottom-right" => vec![(w - half_w, half_h, 0.0)],
            "bottom-left" => vec![(half_w, half_h, 0.0)],
            "top-right" => vec![(w - half_w, h - half_h, 0.0)],
            "top-left" => vec![(half_w, h - half_h, 0.0)],
            "tiled" => {
                let (step_x, step_y) = (mw * 1.6 + margin, f64::max(mh * 4.0, mw * 0.6));
                let mut all = Vec::new();
                if !(step_x > 0.5 && step_y > 0.5) {
                    return all;
                }
                let mut row = 0;
                let mut y = -step_y;
                while y < h + step_y && all.len() < 20_000 {
                    let mut x = (if row % 2 == 0 { 0.0 } else { step_x / 2.0 }) - step_x;
                    while x < w + step_x && all.len() < 20_000 {
                        all.push((x, y, PI / 6.0));
                        x += step_x;
                    }
                    y += step_y;
                    row += 1;
                }
                all
            }
            _ => vec![(w / 2.0, h / 2.0, h.atan2(w))],
        }
    }
}

fn watermark_pdf(ctx: &Ctx, file: &Path, mark: &Watermark) -> Result<PathBuf> {
    let mut source = pdf::open(file, None)?;
    let mut stamps = Stamps::new(&source);
    stamps.set_opacity(&mut source.doc, mark.opacity);
    let logo = match &mark.content {
        Content::Logo(path) => {
            let image = images::prepare(path)?;
            let shown = image.shown_size();
            // The matrix is worked out per page; keep what it needs before the image moves in.
            let turn = image.matrix(1.0, 1.0);
            stamps.set_image(image.add_to(&mut source.doc));
            Some((shown, turn))
        }
        Content::Text(_) => None,
    };
    let gray = u8::from(mark.light);
    let count = source.page_count();
    let mut balance = HashMap::new();
    for index in 0..count {
        ctx.check()?;
        let (w, h) = visible_size(&source, index);
        let (mw, mh, font) = mark.measure(w, logo.map_or((1.0, 1.0), |l| l.0));
        let mut ops = String::new();
        stamps.use_opacity(&mut ops);
        for (cx, cy, angle) in mark.placements(w, h, mw, mh) {
            ops.push_str("q\n");
            let (sin, cos) = angle.sin_cos();
            stamp::cm(&mut ops, [cos, sin, -sin, cos, cx, cy]);
            match (&mark.content, logo) {
                (Content::Text(line), _) => {
                    stamps.draw_text(&mut source.doc, &mut ops, line, font, -mw / 2.0, -mh / 2.0 + DESCENT * font, gray)?;
                }
                (Content::Logo(_), Some((_, t))) => {
                    stamp::cm(&mut ops, [t[0] * mw, t[1] * mh, t[2] * mw, t[3] * mh, t[4] * mw - mw / 2.0, t[5] * mh - mh / 2.0]);
                    stamps.draw_image(&mut ops);
                }
                _ => {}
            }
            ops.push_str("Q\n");
        }
        stamps.apply(&mut source, index, &ops, &mut balance)?;
        ctx.progress((index + 1) as f64 / count as f64);
    }
    stamps.finish(&mut source.doc)?;
    let out = paths::beside(file, " watermarked", None);
    pdf::save(&mut source.doc, &out, source.modern)?;
    Ok(out)
}

fn premultiply(rgba: &mut [u8]) {
    for p in rgba.chunks_exact_mut(4) {
        let a = p[3] as u32;
        if a != 255 {
            for c in &mut p[..3] {
                *c = ((*c as u32 * a + 127) / 255) as u8;
            }
        }
    }
}

fn demultiply(rgba: &mut [u8]) {
    for p in rgba.chunks_exact_mut(4) {
        let a = p[3] as u32;
        if a != 255 && a != 0 {
            for c in &mut p[..3] {
                *c = ((*c as u32 * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }
}

fn pixmap(image: image::RgbaImage) -> Result<Pixmap> {
    let (w, h) = (image.width(), image.height());
    let mut data = image.into_raw();
    premultiply(&mut data);
    let size = tiny_skia::IntSize::from_wh(w, h).ok_or_else(|| err!("That image is too large."))?;
    Pixmap::from_vec(data, size).ok_or_else(|| err!("That image is too large."))
}

fn draw_on_image(mark: &Watermark, image: DynamicImage) -> Result<DynamicImage> {
    let alpha = image.color().has_alpha();
    let (w, h) = (image.width(), image.height());
    let mut canvas = pixmap(image.into_rgba8())?;
    let logo = match &mark.content {
        Content::Logo(path) => Some(images::load(path)?.image),
        Content::Text(_) => None,
    };
    let logo_size = logo.as_ref().map_or((1.0, 1.0), |l| (l.width() as f64, l.height() as f64));
    let (mw, mh, font) = mark.measure(w as f64, logo_size);
    // Both are drawn once at their final size and then stamped.
    let logo = match logo {
        Some(logo) => {
            let (lw, lh) = ((mw.round() as u32).max(1), (mh.round() as u32).max(1));
            let resized = image::imageops::resize(&logo.into_rgba8(), lw, lh, image::imageops::FilterType::Lanczos3);
            Some(pixmap(resized)?)
        }
        None => None,
    };
    let path = match &mark.content {
        Content::Text(line) => text::outline(line, font as f32),
        Content::Logo(_) => None,
    };
    let shade = if mark.light { 255 } else { 0 };
    let mut paint = Paint::default();
    paint.set_color_rgba8(shade, shade, shade, (mark.opacity * 255.0).round() as u8);
    paint.anti_alias = true;

    for (cx, cy, angle) in mark.placements(w as f64, h as f64, mw, mh) {
        // The placements have y pointing up; the bitmap's points down.
        let place = Transform::from_rotate((-angle.to_degrees()) as f32).post_translate(cx as f32, (h as f64 - cy) as f32);
        if let Some(path) = &path {
            let local = Transform::from_translate((-mw / 2.0) as f32, (mh / 2.0 - DESCENT * font) as f32);
            canvas.fill_path(path, &paint, FillRule::Winding, local.post_concat(place), None);
        }
        if let Some(logo) = &logo {
            let (mut x, mut y) = (-(logo.width() as f32) / 2.0, -(logo.height() as f32) / 2.0);
            if angle == 0.0 {
                // Keep an upright logo on whole pixels, so it isn't softened.
                x = (cx as f32 + x).round() - cx as f32;
                y = ((h as f64 - cy) as f32 + y).round() - (h as f64 - cy) as f32;
            }
            let how = PixmapPaint { opacity: mark.opacity as f32, quality: tiny_skia::FilterQuality::Bilinear, ..Default::default() };
            canvas.draw_pixmap(0, 0, logo.as_ref(), &how, Transform::from_translate(x, y).post_concat(place), None);
        }
    }

    let mut data = canvas.take();
    demultiply(&mut data);
    let out = image::RgbaImage::from_raw(w, h, data).ok_or_else(|| err!("Couldn't draw the watermark."))?;
    let out = DynamicImage::ImageRgba8(out);
    Ok(if alpha { out } else { DynamicImage::ImageRgb8(out.to_rgb8()) })
}

fn watermark_image(ctx: &Ctx, file: &Path, mark: &Watermark) -> Result<PathBuf> {
    let source = images::load(file)?;
    ctx.check()?;
    ctx.progress(0.3);
    let marked = draw_on_image(mark, source.image)?;
    ctx.check()?;
    ctx.progress(0.7);

    let extension = paths::extension(file);
    let (kind, ext): (Kind, &[&str]) = match source.kind {
        Kind::Jpeg => (Kind::Jpeg, &["jpg", "jpeg", "jpe", "jfif"]),
        Kind::Tiff => (Kind::Tiff, &["tif", "tiff"]),
        Kind::Heic => (Kind::Heic, &["heic", "heif"]),
        _ => (Kind::Png, &["png"]),
    };
    let ext = if ext.contains(&extension.as_str()) { file.extension().and_then(|e| e.to_str()).unwrap_or(ext[0]) } else { ext[0] };
    let out = paths::beside(file, " watermarked", Some(ext));
    match images::save(&marked, kind, source.icc.as_deref(), source.exif.as_deref(), &out) {
        Ok(()) => Ok(out),
        // Writing HEIC needs Windows' HEVC extension; without it, save a JPEG instead.
        Err(_) if kind == Kind::Heic => {
            let out = paths::beside(file, " watermarked", Some("jpg"));
            images::save(&marked, Kind::Jpeg, None, source.exif.as_deref(), &out)?;
            Ok(out)
        }
        Err(e) => Err(e),
    }
}

pub fn watermark(ctx: &Ctx, file: &Path, opts: &Opts) -> Result<PathBuf> {
    let mark = Watermark::from(opts)?;
    let mut head = [0u8; 1024];
    let read = std::fs::File::open(file).and_then(|mut f| std::io::Read::read(&mut f, &mut head)).unwrap_or(0);
    if paths::extension(file) == "pdf" || head[..read].windows(5).any(|w| w == b"%PDF-") {
        watermark_pdf(ctx, file, &mark)
    } else {
        watermark_image(ctx, file, &mark)
    }
}

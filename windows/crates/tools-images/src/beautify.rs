//! Beautify Screenshot: a gradient background, padding, rounded corners and a soft shadow.

use crate::codec::{self, Format, Meta, Save};
use image::{DynamicImage, RgbaImage};
use rayon::prelude::*;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;
use toolshed_kit::{bail, err, json, opt_bool, opt_f64, opt_str, paths, Ctx, Opts, Result, Value};

/// (id, name, top-left colour, bottom-right colour): the Mac's system colours.
pub const BACKGROUNDS: [(&str, &str, [u8; 3], [u8; 3]); 6] = [
    ("sky", "Sky", [0, 122, 255], [48, 176, 199]),
    ("sunset", "Sunset", [255, 149, 0], [255, 45, 85]),
    ("grape", "Grape", [175, 82, 222], [88, 86, 214]),
    ("mint", "Mint", [0, 199, 190], [52, 199, 89]),
    ("graphite", "Graphite", [64, 64, 64], [20, 20, 20]),
    ("paper", "Paper", [247, 247, 247], [224, 224, 224]),
];

#[derive(Debug, Clone, Copy)]
pub struct Look {
    pub background: usize,
    /// Padding as a fraction of the screenshot's longest side.
    pub padding: f64,
    /// Corner radius for a 900-pixel picture; scales with the real size.
    pub radius: f64,
    pub shadow: bool,
}

impl Look {
    pub fn from(opts: &Opts) -> Look {
        let id = opt_str(opts, "background");
        Look {
            background: BACKGROUNDS.iter().position(|b| b.0 == id).unwrap_or(0),
            padding: (opt_f64(opts, "padding", 8.0) / 100.0).clamp(0.0, 1.0),
            radius: opt_f64(opts, "radius", 14.0).clamp(0.0, 1000.0),
            shadow: opts.get("shadow").is_none() || opt_bool(opts, "shadow"),
        }
    }
}

/// How much of the pixel at (x, y) lies inside a `w` × `h` rectangle with corner radius `r`.
fn inside(x: f32, y: f32, w: f32, h: f32, r: f32) -> f32 {
    // Distance from the rounded rectangle's edge, negative inside.
    let dx = (x - w / 2.0).abs() - (w / 2.0 - r);
    let dy = (y - h / 2.0).abs() - (h / 2.0 - r);
    let outside = (dx.max(0.0).powi(2) + dy.max(0.0).powi(2)).sqrt();
    (0.5 - (outside + dx.max(dy).min(0.0) - r)).clamp(0.0, 1.0)
}

/// A Gaussian-looking blur of a single channel: three box blurs each way.
fn blur(data: &mut [f32], w: usize, h: usize, sigma: f32) {
    let radius = ((sigma * sigma * 4.0 + 1.0).sqrt() / 2.0).round() as usize;
    if radius == 0 || w == 0 || h == 0 {
        return;
    }
    fn lines(data: &mut [f32], len: usize, r: usize) {
        data.par_chunks_mut(len).for_each(|line| {
            let source = line.to_vec();
            let window = (2 * r + 1) as f32;
            // Beyond the edges there is no shadow, so missing samples count as zero.
            let mut sum: f32 = source[..=r.min(len - 1)].iter().sum();
            for i in 0..len {
                line[i] = sum / window;
                if i + r + 1 < len {
                    sum += source[i + r + 1];
                }
                if i >= r {
                    sum -= source[i - r];
                }
            }
        });
    }
    let transpose = |from: &[f32], to: &mut [f32], w: usize, h: usize| {
        to.par_chunks_mut(h).enumerate().for_each(|(x, column)| {
            for (y, v) in column.iter_mut().enumerate().take(h) {
                *v = from[y * w + x];
            }
        });
    };
    let mut turned = vec![0f32; data.len()];
    for _ in 0..3 {
        lines(data, w, radius);
        transpose(data, &mut turned, w, h);
        lines(&mut turned, h, radius);
        transpose(&turned, data, h, w);
    }
}

/// The shadow's strength over the canvas, at a reduced size: it has no sharp detail.
struct Shadow {
    data: Vec<f32>,
    w: usize,
    h: usize,
    shrink: f32,
}

impl Shadow {
    fn new(canvas: (u32, u32), card: (f32, f32, f32, f32), radius: f32, sigma: f32) -> Shadow {
        let shrink = (sigma / 4.0).max(1.0);
        let w = (canvas.0 as f32 / shrink).ceil() as usize + 1;
        let h = (canvas.1 as f32 / shrink).ceil() as usize + 1;
        let (x, y, cw, ch) = card;
        let mut data = vec![0f32; w * h];
        data.par_chunks_mut(w).enumerate().for_each(|(row, line)| {
            let cy = (row as f32 + 0.5) * shrink - y;
            for (col, v) in line.iter_mut().enumerate() {
                let cx = (col as f32 + 0.5) * shrink - x;
                // Coverage of the reduced pixel: measure in its own units.
                *v = inside(cx / shrink, cy / shrink, cw / shrink, ch / shrink, radius / shrink);
            }
        });
        blur(&mut data, w, h, sigma / shrink);
        Shadow { data, w, h, shrink }
    }

    fn at(&self, x: f32, y: f32) -> f32 {
        let gx = (x / self.shrink - 0.5).clamp(0.0, (self.w - 1) as f32);
        let gy = (y / self.shrink - 0.5).clamp(0.0, (self.h - 1) as f32);
        let (x0, y0) = (gx as usize, gy as usize);
        let (x1, y1) = ((x0 + 1).min(self.w - 1), (y0 + 1).min(self.h - 1));
        let (tx, ty) = (gx - x0 as f32, gy - y0 as f32);
        let top = self.data[y0 * self.w + x0] * (1.0 - tx) + self.data[y0 * self.w + x1] * tx;
        let bottom = self.data[y1 * self.w + x0] * (1.0 - tx) + self.data[y1 * self.w + x1] * tx;
        top * (1.0 - ty) + bottom * ty
    }
}

/// The finished picture.
pub fn render(image: &DynamicImage, look: Look) -> Result<DynamicImage> {
    let (w, h) = (image.width() as f64, image.height() as f64);
    let pad = w.max(h) * look.padding;
    let (cw, ch) = ((w + 2.0 * pad) as u32, (h + 2.0 * pad) as u32);
    if cw == 0 || ch == 0 || cw as u64 * ch as u64 > 200_000_000 {
        bail!("Image too large.");
    }
    let (_, _, from, to) = BACKGROUNDS[look.background.min(BACKGROUNDS.len() - 1)];
    let radius = (look.radius * w.max(h) / 900.0).min(w.min(h) / 2.0) as f32;
    // Whole pixels, so the screenshot is copied exactly rather than resampled.
    let (left, top) = (pad.round() as u32, pad.round() as u32);
    let (iw, ih) = (image.width(), image.height());
    let rgba: RgbaImage = image.to_rgba8();

    // CoreGraphics' shadow: offset downward by pad × 0.12, blur pad × 0.45, black at 40 %.
    let shadow = (look.shadow && pad >= 1.0).then(|| {
        let card = (left as f32, top as f32 + (pad * 0.12) as f32, iw as f32, ih as f32);
        Shadow::new((cw, ch), card, radius, (pad * 0.45 / 2.0) as f32)
    });

    // The gradient runs from the top-left corner to the bottom-right one.
    let (gx, gy) = (cw as f32, ch as f32);
    let length = gx * gx + gy * gy;
    let mut out = vec![0u8; cw as usize * ch as usize * 3];
    out.par_chunks_mut(cw as usize * 3).enumerate().for_each(|(y, line)| {
        let fy = y as f32 + 0.5;
        let row = (y as u32).checked_sub(top).filter(|v| *v < ih);
        for (x, pixel) in line.chunks_exact_mut(3).enumerate() {
            let fx = x as f32 + 0.5;
            let column = (x as u32).checked_sub(left).filter(|v| *v < iw);
            let cover = match (column, row) {
                (Some(cx), Some(cy)) => {
                    // Only the corners need measuring.
                    let (cx, cy) = (cx as f32 + 0.5, cy as f32 + 0.5);
                    let near_x = cx < radius || cx > iw as f32 - radius;
                    let near_y = cy < radius || cy > ih as f32 - radius;
                    if near_x && near_y { inside(cx, cy, iw as f32, ih as f32, radius) } else { 1.0 }
                }
                _ => 0.0,
            };
            let source = match (column, row) {
                (Some(cx), Some(cy)) => rgba.get_pixel(cx, cy).0,
                _ => [0; 4],
            };
            if cover >= 1.0 && source[3] == 255 {
                pixel.copy_from_slice(&source[..3]);
                continue;
            }
            let t = ((fx * gx + fy * gy) / length).clamp(0.0, 1.0);
            let dim = shadow.as_ref().map_or(1.0, |s| 1.0 - 0.4 * s.at(fx, fy));
            let mut base = [0f32; 3];
            for c in 0..3 {
                base[c] = (from[c] as f32 + (to[c] as f32 - from[c] as f32) * t) * dim;
            }
            if cover > 0.0 {
                let alpha = source[3] as f32 / 255.0;
                for c in 0..3 {
                    // With a shadow the card has a white backing, so a see-through screenshot
                    // still reads as a window.
                    let card = if shadow.is_some() { 255.0 } else { base[c] };
                    let shot = source[c] as f32 * alpha + card * (1.0 - alpha);
                    base[c] += (shot - base[c]) * cover;
                }
            }
            for c in 0..3 {
                pixel[c] = base[c].round().clamp(0.0, 255.0) as u8;
            }
        }
    });
    image::RgbImage::from_raw(cw, ch, out).map(DynamicImage::ImageRgb8).ok_or_else(|| err!("Couldn't render."))
}

pub fn beautify(ctx: &Ctx, input: &Path, opts: &Opts) -> Result<PathBuf> {
    let loaded = codec::load(input)?;
    ctx.check()?;
    let out = render(&loaded.image, Look::from(opts))?;
    ctx.check()?;
    // The screenshot's own color profile still describes its pixels.
    codec::save_beside(input, " pretty", "png", &out, Save::new(Format::Png, 1.0), &loaded.color())
}

struct Preview {
    path: PathBuf,
    modified: Option<SystemTime>,
    image: DynamicImage,
    color: Meta,
    folder: PathBuf,
    renders: u64,
}

static PREVIEW: Mutex<Option<Preview>> = Mutex::new(None);

/// `preview` {path, background, padding, radius, shadow} → {image, width, height};
/// `backgrounds` → [{id, name, from, to}] for the swatches.
pub fn call(ctx: &Ctx, action: &str, args: &Value) -> Result<Value> {
    match action {
        "backgrounds" => {
            let hex = |c: [u8; 3]| format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2]);
            Ok(Value::Array(BACKGROUNDS.iter().map(|(id, name, from, to)| json!({ "id": id, "name": name, "from": hex(*from), "to": hex(*to) })).collect()))
        }
        "preview" => {
            let path = PathBuf::from(opt_str(args, "path"));
            let modified = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
            let mut cache = PREVIEW.lock().unwrap_or_else(|p| p.into_inner());
            if cache.as_ref().is_none_or(|p| p.path != path || p.modified != modified) {
                if let Some(old) = cache.take() {
                    let _ = std::fs::remove_dir_all(old.folder);
                }
                let loaded = codec::load(&path)?;
                let color = loaded.color();
                let image = codec::fit(loaded.image, 1600)?;
                *cache = Some(Preview { path, modified, image, color, folder: paths::temp_dir()?, renders: 0 });
            }
            let p = cache.as_mut().ok_or_else(|| err!("Can't read this image."))?;
            ctx.check()?;
            let out = render(&p.image, Look::from(args))?;
            p.renders += 1;
            let file = p.folder.join(format!("preview {}.jpg", p.renders));
            std::fs::write(&file, codec::encode(&out, Save::new(Format::Jpeg, 0.92), &p.color)?)?;
            if p.renders > 2 {
                let _ = std::fs::remove_file(p.folder.join(format!("preview {}.jpg", p.renders - 2)));
            }
            Ok(json!({ "image": file, "width": out.width(), "height": out.height() }))
        }
        _ => bail!("Unknown action: {action}"),
    }
}

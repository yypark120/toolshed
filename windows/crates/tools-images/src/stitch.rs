//! Stitch Images: join pictures into one long screenshot, side-by-side comparison or grid.
//! The port of StitchImagesTool.swift; the page's live preview asks `arrange` too, so what it
//! shows is what gets saved.

use crate::codec::{self, Format, Meta, Save};
use crate::wic;
use image::{DynamicImage, RgbImage, RgbaImage};
use rayon::prelude::*;
use serde::Serialize;
use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;
use toolshed_kit::{bail, err, json, opt_f64, opt_str, paths, Ctx, Opts, Result, Value};

const LIMIT: f64 = 150_000_000.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Layout {
    Column,
    Row,
    Grid,
}

impl Layout {
    pub fn parse(s: &str) -> Layout {
        match s {
            "row" => Layout::Row,
            "grid" => Layout::Grid,
            _ => Layout::Column,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Frame {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// Where each picture goes, from the top left, and the size of the whole. A column takes the
/// narrowest picture's width and a row the shortest's height, so nothing is enlarged. A grid gives
/// every picture a cell of the first one's size and fits it inside.
pub fn arrange(sizes: &[(f64, f64)], layout: Layout, gap: f64) -> (Vec<Frame>, (f64, f64)) {
    let mut frames = Vec::with_capacity(sizes.len());
    if sizes.is_empty() {
        return (frames, (0.0, 0.0));
    }
    match layout {
        Layout::Column => {
            let width = sizes.iter().map(|s| s.0).fold(f64::INFINITY, f64::min);
            let mut y = 0.0;
            for s in sizes {
                let height = (s.1 * width / s.0).round().max(1.0);
                frames.push(Frame { x: 0.0, y, width, height });
                y += height + gap;
            }
            (frames, (width, y - gap))
        }
        Layout::Row => {
            let height = sizes.iter().map(|s| s.1).fold(f64::INFINITY, f64::min);
            let mut x = 0.0;
            for s in sizes {
                let width = (s.0 * height / s.1).round().max(1.0);
                frames.push(Frame { x, y: 0.0, width, height });
                x += width + gap;
            }
            (frames, (x - gap, height))
        }
        Layout::Grid => {
            let cell = sizes[0];
            let columns = (sizes.len() as f64).sqrt().ceil() as usize;
            for (i, s) in sizes.iter().enumerate() {
                let scale = (cell.0 / s.0).min(cell.1 / s.1);
                let (width, height) = ((s.0 * scale).round().max(1.0), (s.1 * scale).round().max(1.0));
                frames.push(Frame {
                    x: (i % columns) as f64 * (cell.0 + gap) + ((cell.0 - width) / 2.0).round(),
                    y: (i / columns) as f64 * (cell.1 + gap) + ((cell.1 - height) / 2.0).round(),
                    width,
                    height,
                });
            }
            let rows = sizes.len().div_ceil(columns);
            (frames, (columns as f64 * (cell.0 + gap) - gap, rows as f64 * (cell.1 + gap) - gap))
        }
    }
}

/// A picture as sRGB, 8 bits a channel.
fn srgb(path: &Path) -> Result<RgbaImage> {
    let loaded = codec::load(path)?;
    let icc = loaded.color().icc;
    // A gray profile says nothing about the RGB pixels made from a gray picture.
    let icc = icc.filter(|_| loaded.image.color().has_color());
    let mut rgba = loaded.image.into_rgba8();
    if let Some(icc) = icc {
        let (w, h) = rgba.dimensions();
        wic::convert_colors(&mut rgba, w, h, Some(&icc), None);
    }
    Ok(rgba)
}

/// Draws `top` (straight alpha) over `canvas` (RGB on white, or RGBA) with its corner at (x, y).
fn draw(canvas: &mut [u8], channels: usize, width: usize, height: usize, top: &RgbaImage, x: usize, y: usize) {
    let (w, h) = (top.width() as usize, top.height() as usize);
    let w = w.min(width.saturating_sub(x));
    if w == 0 {
        return;
    }
    let stride = width * channels;
    canvas.par_chunks_mut(stride).skip(y).take(h.min(height.saturating_sub(y))).enumerate().for_each(|(row, line)| {
        let source = &top.as_raw()[row * top.width() as usize * 4..][..w * 4];
        let target = &mut line[x * channels..][..w * channels];
        for (d, s) in target.chunks_exact_mut(channels).zip(source.chunks_exact(4)) {
            let a = s[3] as u32;
            if channels == 3 {
                for c in 0..3 {
                    d[c] = ((s[c] as u32 * a + d[c] as u32 * (255 - a) + 127) / 255) as u8;
                }
            } else {
                // Pictures never overlap and the canvas starts clear, so there is nothing to mix with.
                d.copy_from_slice(s);
            }
        }
    });
}

fn write_new(folder: &Path, ext: &str, bytes: &[u8]) -> Result<PathBuf> {
    for _ in 0..100 {
        let out = paths::named("Stitched", folder, ext);
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&out) {
            Ok(mut file) => {
                if let Err(e) = file.write_all(bytes).and_then(|_| file.flush()) {
                    drop(file);
                    let _ = std::fs::remove_file(&out);
                    bail!("Couldn't save the image: {e}");
                }
                return Ok(out);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => bail!("Couldn't save the image: {e}"),
        }
    }
    bail!("Couldn't save the image.")
}

pub fn stitch(ctx: &Ctx, inputs: &[PathBuf], opts: &Opts) -> Result<PathBuf> {
    if inputs.len() < 2 {
        bail!("Add at least two pictures.");
    }
    let layout = Layout::parse(opt_str(opts, "layout"));
    let gap = opt_f64(opts, "gap", 0.0).round().clamp(0.0, 1000.0);

    let done = std::sync::atomic::AtomicUsize::new(0);
    let images: Vec<RgbaImage> = inputs
        .par_iter()
        .map(|path| {
            ctx.check()?;
            let image = srgb(path)?;
            let n = done.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
            ctx.progress(0.5 * n as f64 / inputs.len() as f64);
            Ok(image)
        })
        .collect::<Result<_>>()?;

    let sizes: Vec<(f64, f64)> = images.iter().map(|i| (i.width() as f64, i.height() as f64)).collect();
    let (frames, (width, height)) = arrange(&sizes, layout, gap);
    if width * height > LIMIT {
        bail!("That would be {} × {} pixels, which is too big. Use fewer or smaller pictures.", width as u64, height as u64);
    }
    let (width, height) = (width as usize, height as usize);
    // JPEGs stay JPEG, with white showing in the gaps. Anything else becomes a PNG, which can keep
    // them clear.
    let jpeg = inputs.iter().all(|p| matches!(paths::extension(p).as_str(), "jpg" | "jpeg"));
    let channels = if jpeg { 3 } else { 4 };
    let mut canvas = vec![if jpeg { 255u8 } else { 0 }; width * height * channels];
    for (i, (image, frame)) in images.into_iter().zip(&frames).enumerate() {
        ctx.check()?;
        let (w, h) = (frame.width as u32, frame.height as u32);
        let sized = if (w, h) == image.dimensions() { image } else { codec::resize(&DynamicImage::ImageRgba8(image), w, h)?.into_rgba8() };
        draw(&mut canvas, channels, width, height, &sized, frame.x as usize, frame.y as usize);
        ctx.progress(0.5 + 0.4 * (i + 1) as f64 / frames.len() as f64);
    }
    ctx.check()?;
    let picture = if jpeg {
        RgbImage::from_raw(width as u32, height as u32, canvas).map(DynamicImage::ImageRgb8)
    } else {
        RgbaImage::from_raw(width as u32, height as u32, canvas).map(DynamicImage::ImageRgba8)
    }
    .ok_or_else(|| err!("Couldn't stitch the pictures."))?;
    let format = if jpeg { Format::Jpeg } else { Format::Png };
    let bytes = codec::encode(&picture, Save::new(format, 0.92), &Meta::default())?;
    ctx.check()?;
    let folder = inputs[0].parent().unwrap_or_else(|| Path::new("."));
    write_new(folder, format.ext(), &bytes)
}

// MARK: The page's preview

#[derive(Clone)]
struct Thumb {
    modified: Option<SystemTime>,
    image: PathBuf,
    width: u32,
    height: u32,
}

static THUMBS: Mutex<Option<HashMap<PathBuf, Thumb>>> = Mutex::new(None);

/// A small copy of one picture, with its real upright size so the layout matches the saved file.
fn thumb(path: &Path) -> Result<Thumb> {
    let modified = std::fs::metadata(path).and_then(|m| m.modified()).ok();
    if let Some(t) = THUMBS.lock().unwrap_or_else(|p| p.into_inner()).get_or_insert_default().get(path) {
        if t.modified == modified && t.image.exists() {
            return Ok(t.clone());
        }
    }
    let loaded = codec::load(path)?;
    let (width, height) = (loaded.image.width(), loaded.image.height());
    let color = loaded.color();
    let image = DynamicImage::ImageRgba8(codec::fit(loaded.image, 800)?.into_rgba8());
    let clear = image.as_rgba8().is_some_and(|i| i.pixels().any(|p| p[3] < 255));
    let format = if clear { Format::Png } else { Format::Jpeg };
    let file = paths::temp_dir()?.join(format!("thumb.{}", format.ext()));
    std::fs::write(&file, codec::encode(&image, Save::new(format, 0.85), &color)?)?;
    let t = Thumb { modified, image: file, width, height };
    let old = THUMBS.lock().unwrap_or_else(|p| p.into_inner()).get_or_insert_default().insert(path.to_path_buf(), t.clone());
    if let Some(folder) = old.as_ref().and_then(|o| o.image.parent()) {
        let _ = std::fs::remove_dir_all(folder);
    }
    Ok(t)
}

/// `pictures` {files} → [{path, image, width, height}]; `clear` removes those copies;
/// `arrange` {sizes: [[w, h]], layout, gap} → {frames, width, height}.
pub fn call(ctx: &Ctx, action: &str, args: &Value) -> Result<Value> {
    match action {
        "pictures" => {
            let files: Vec<PathBuf> = args["files"].as_array().into_iter().flatten().filter_map(|v| v.as_str()).map(PathBuf::from).collect();
            let list: Vec<Value> = files
                .par_iter()
                .map(|path| {
                    ctx.check()?;
                    let t = thumb(path)?;
                    Ok(json!({ "path": path, "image": t.image, "width": t.width, "height": t.height }))
                })
                .collect::<Result<_>>()?;
            Ok(Value::Array(list))
        }
        "clear" => {
            let old = THUMBS.lock().unwrap_or_else(|p| p.into_inner()).take();
            for folder in old.iter().flat_map(|m| m.values()).filter_map(|t| t.image.parent()) {
                let _ = std::fs::remove_dir_all(folder);
            }
            Ok(Value::Null)
        }
        "arrange" => {
            let sizes: Vec<(f64, f64)> = args["sizes"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|s| (s[0].as_f64().unwrap_or(1.0).max(1.0), s[1].as_f64().unwrap_or(1.0).max(1.0)))
                .collect();
            let (frames, (width, height)) = arrange(&sizes, Layout::parse(opt_str(args, "layout")), opt_f64(args, "gap", 0.0));
            Ok(json!({ "frames": frames, "width": width, "height": height, "tooBig": width * height > LIMIT }))
        }
        _ => bail!("Unknown action: {action}"),
    }
}

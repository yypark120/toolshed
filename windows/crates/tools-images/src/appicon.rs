//! App Icon Generator: one picture into a Windows .ico, the Apple icon set and .icns the Mac app
//! makes, and website icons. The port of AppIconTool in MoreTools.swift.

use crate::codec::{self, Format, Meta, Save};
use image::{DynamicImage, RgbaImage};
use rayon::prelude::*;
use std::path::{Path, PathBuf};
use toolshed_kit::{err, json, opt_bool, opt_str, paths, Ctx, Opts, Result, Value};

/// The sizes Windows asks an app icon for.
pub const WINDOWS_SIZES: [u32; 10] = [16, 20, 24, 32, 40, 48, 64, 96, 128, 256];
const FAVICON_SIZES: [u32; 3] = [16, 32, 48];

/// "#rrggbb" → its channels; white for anything else.
pub fn parse_color(text: &str) -> [u8; 3] {
    let hex = text.trim().trim_start_matches('#');
    match (hex.len(), u32::from_str_radix(hex, 16)) {
        (6, Ok(v)) => [(v >> 16) as u8, (v >> 8) as u8, v as u8],
        _ => [255; 3],
    }
}

/// How much of the pixel centred at (x, y) lies inside a square from `from` to `to` with rounded
/// corners.
fn coverage(x: f64, y: f64, from: f64, to: f64, radius: f64) -> f64 {
    let half = (to - from) / 2.0;
    let dx = (x - from - half).abs() - (half - radius);
    let dy = (y - from - half).abs() - (half - radius);
    let outside = dx.max(0.0).hypot(dy.max(0.0));
    (0.5 - (outside + dx.max(dy).min(0.0) - radius)).clamp(0.0, 1.0)
}

/// The picture fitted into a square of `side` pixels. `rounded` leaves the margin and corners a
/// Mac icon has; `background` fills behind transparent parts (`None` keeps them).
pub fn draw(source: &DynamicImage, side: u32, rounded: bool, background: Option<[u8; 3]>) -> Result<RgbaImage> {
    let s = side as f64;
    let inset = if rounded { s * 100.0 / 1024.0 } else { 0.0 };
    let tile = s - 2.0 * inset;
    let radius = if rounded { tile * 0.225 } else { 0.0 };
    let scale = (tile / source.width() as f64).min(tile / source.height() as f64);
    let w = ((source.width() as f64 * scale).round() as u32).max(1);
    let h = ((source.height() as f64 * scale).round() as u32).max(1);
    let small = codec::resize(source, w, h)?.into_rgba8();
    let (left, top) = (((s - w as f64) / 2.0).round() as i64, ((s - h as f64) / 2.0).round() as i64);
    let mut out = RgbaImage::new(side, side);
    out.par_chunks_mut(side as usize * 4).enumerate().for_each(|(y, line)| {
        for (x, pixel) in line.chunks_exact_mut(4).enumerate() {
            let cover = coverage(x as f64 + 0.5, y as f64 + 0.5, inset, s - inset, radius);
            if cover <= 0.0 {
                continue;
            }
            let (sx, sy) = (x as i64 - left, y as i64 - top);
            let shot = if sx >= 0 && sy >= 0 && sx < w as i64 && sy < h as i64 { small.get_pixel(sx as u32, sy as u32).0 } else { [0; 4] };
            let a = shot[3] as f64 / 255.0;
            let (rgb, alpha) = match background {
                Some(b) => ([0, 1, 2].map(|c| shot[c] as f64 * a + b[c] as f64 * (1.0 - a)), 1.0),
                None => ([0, 1, 2].map(|c| shot[c] as f64), a),
            };
            for c in 0..3 {
                pixel[c] = rgb[c].round().clamp(0.0, 255.0) as u8;
            }
            pixel[3] = (alpha * cover * 255.0).round() as u8;
        }
    });
    Ok(out)
}

fn png(image: &RgbaImage) -> Result<Vec<u8>> {
    // An opaque icon needs no alpha channel (the App Store refuses one that has it).
    let opaque = image.pixels().all(|p| p[3] == 255);
    let picture = DynamicImage::ImageRgba8(image.clone());
    let picture = if opaque { DynamicImage::ImageRgb8(picture.to_rgb8()) } else { picture };
    codec::encode(&picture, Save::new(Format::Png, 1.0), &Meta::default())
}

/// An .ico holding each picture: 256 pixels and up as PNG, smaller ones as the 32-bit bitmaps
/// that every Windows program can read.
pub fn ico(images: &[RgbaImage]) -> Result<Vec<u8>> {
    let mut frames = Vec::with_capacity(images.len());
    for image in images {
        let (w, h) = image.dimensions();
        if w >= 256 {
            frames.push(codec::encode(&DynamicImage::ImageRgba8(image.clone()), Save::new(Format::Png, 1.0), &Meta::default())?);
            continue;
        }
        let mask_stride = (w as usize).div_ceil(32) * 4;
        let mut data = Vec::with_capacity(40 + (w * h * 4) as usize + mask_stride * h as usize);
        // BITMAPINFOHEADER; the height counts the color rows and the mask rows.
        for v in [40u32, w, h * 2] {
            data.extend_from_slice(&v.to_le_bytes());
        }
        data.extend_from_slice(&1u16.to_le_bytes());
        data.extend_from_slice(&32u16.to_le_bytes());
        data.extend_from_slice(&[0; 24]);
        for y in (0..h).rev() {
            for x in 0..w {
                let p = image.get_pixel(x, y).0;
                data.extend_from_slice(&[p[2], p[1], p[0], p[3]]);
            }
        }
        for y in (0..h).rev() {
            let mut row = vec![0u8; mask_stride];
            for x in 0..w {
                if image.get_pixel(x, y)[3] == 0 {
                    row[x as usize / 8] |= 0x80 >> (x % 8);
                }
            }
            data.extend_from_slice(&row);
        }
        frames.push(data);
    }
    let mut out = vec![0, 0, 1, 0];
    out.extend_from_slice(&(images.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * images.len();
    for (image, data) in images.iter().zip(&frames) {
        let side = |v: u32| if v >= 256 { 0 } else { v as u8 };
        out.extend_from_slice(&[side(image.width()), side(image.height()), 0, 0, 1, 0, 32, 0]);
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&(offset as u32).to_le_bytes());
        offset += data.len();
    }
    for data in frames {
        out.extend_from_slice(&data);
    }
    Ok(out)
}

/// An .icns file from PNG entries of `(type, data)`.
fn icns(entries: &[(&[u8; 4], &[u8])]) -> Vec<u8> {
    let total = 8 + entries.iter().map(|(_, d)| d.len() + 8).sum::<usize>();
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(b"icns");
    out.extend_from_slice(&(total as u32).to_be_bytes());
    for (kind, data) in entries {
        out.extend_from_slice(*kind);
        out.extend_from_slice(&(data.len() as u32 + 8).to_be_bytes());
        out.extend_from_slice(data);
    }
    out
}

fn build(ctx: &Ctx, source: &DynamicImage, folder: &Path, rounded: bool, background: [u8; 3], clear: bool) -> Result<()> {
    let set = folder.join("AppIcon.appiconset");
    std::fs::create_dir_all(&set)?;
    let fill = Some(background);

    // The Mac sizes, each drawn once and shared by the icon set and the .icns.
    let sides: [u32; 7] = [16, 32, 64, 128, 256, 512, 1024];
    let drawn: Vec<(u32, Vec<u8>)> = sides
        .par_iter()
        .map(|&side| {
            ctx.check()?;
            Ok((side, png(&draw(source, side, rounded, fill)?)?))
        })
        .collect::<Result<_>>()?;
    let mac = |side: u32| drawn.iter().find(|d| d.0 == side).map(|d| d.1.as_slice()).unwrap_or_default();
    ctx.progress(0.5);

    let mut images: Vec<Value> = Vec::new();
    for points in [16u32, 32, 128, 256, 512] {
        for scale in [1u32, 2] {
            let name = format!("icon_{points}x{points}{}.png", if scale == 2 { "@2x" } else { "" });
            std::fs::write(set.join(&name), mac(points * scale))?;
            images.push(json!({ "filename": name, "idiom": "mac", "scale": format!("{scale}x"), "size": format!("{points}x{points}") }));
        }
    }
    // iPhone and iPad round the corners themselves and want the full square.
    std::fs::write(set.join("ios_1024.png"), png(&draw(source, 1024, false, fill)?)?)?;
    images.push(json!({ "filename": "ios_1024.png", "idiom": "universal", "platform": "ios", "size": "1024x1024" }));
    let contents = json!({ "images": images, "info": { "author": "toolshed", "version": 1 } });
    std::fs::write(set.join("Contents.json"), serde_json::to_string_pretty(&contents).map_err(|_| err!("Couldn't draw the icon."))?)?;

    let entries: [(&[u8; 4], &[u8]); 10] = [
        (b"icp4", mac(16)),
        (b"ic11", mac(32)),
        (b"icp5", mac(32)),
        (b"ic12", mac(64)),
        (b"ic07", mac(128)),
        (b"ic13", mac(256)),
        (b"ic08", mac(256)),
        (b"ic14", mac(512)),
        (b"ic09", mac(512)),
        (b"ic10", mac(1024)),
    ];
    std::fs::write(folder.join("AppIcon.icns"), icns(&entries))?;
    ctx.check()?;
    ctx.progress(0.7);

    // Windows: every size the shell asks for, in one file. Never the Mac's rounded shape.
    let windows: Vec<RgbaImage> =
        WINDOWS_SIZES.par_iter().map(|&side| draw(source, side, false, (!clear).then_some(background))).collect::<Result<_>>()?;
    std::fs::write(folder.join("AppIcon.ico"), ico(&windows)?)?;
    ctx.check()?;
    ctx.progress(0.9);

    for (name, side) in [("apple-touch-icon.png", 180), ("icon-192.png", 192), ("icon-512.png", 512)] {
        std::fs::write(folder.join(name), png(&draw(source, side, false, fill)?)?)?;
    }
    let favicon: Vec<RgbaImage> = FAVICON_SIZES.iter().map(|&side| draw(source, side, false, fill)).collect::<Result<_>>()?;
    std::fs::write(folder.join("favicon.ico"), ico(&favicon)?)?;
    Ok(())
}

pub fn make(ctx: &Ctx, input: &Path, opts: &Opts) -> Result<PathBuf> {
    let rounded = opts.get("rounded").is_none() || opt_bool(opts, "rounded");
    let clear = opts.get("clear_ico").is_none() || opt_bool(opts, "clear_ico");
    let background = parse_color(opt_str(opts, "background"));
    let loaded = codec::load(input)?;
    ctx.check()?;
    let icc = loaded.color().icc.filter(|_| loaded.image.color().has_color());
    let mut source = codec::fit(loaded.image, 2048)?.into_rgba8();
    if let Some(icc) = icc {
        let (w, h) = source.dimensions();
        crate::wic::convert_colors(&mut source, w, h, Some(&icc), None);
    }
    let source = DynamicImage::ImageRgba8(source);
    ctx.progress(0.1);
    let folder = paths::folder_beside(input, " icons")?;
    if let Err(e) = build(ctx, &source, &folder, rounded, background, clear) {
        let _ = std::fs::remove_dir_all(&folder); // ours, made above
        return Err(e);
    }
    Ok(folder)
}

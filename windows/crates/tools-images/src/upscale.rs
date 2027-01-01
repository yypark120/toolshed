//! Upscale Image: 2× or 4× with Lanczos resampling and a light luminance sharpen, which is what
//! the Mac does with Core Image (CILanczosScaleTransform, then CISharpenLuminance at 0.4).

use crate::codec::{self, Format, Save};
use image::DynamicImage;
use rayon::prelude::*;
use std::path::{Path, PathBuf};
use toolshed_kit::{bail, opt_f64, Ctx, Opts, Result};

const SHARPNESS: f32 = 0.4;

/// A Gaussian with a standard deviation of about one pixel, in 256ths.
const K: [u32; 5] = [14, 62, 104, 62, 14];

/// One row blurred across, in 256ths of a level. The ends repeat the edge pixel.
fn blur_across(source: &[u8], out: &mut [u16]) {
    let width = source.len();
    let edge = |x: usize| (0..5).map(|k| K[k] * source[(x + k).saturating_sub(2).min(width - 1)] as u32).sum::<u32>() as u16;
    for x in (0..2.min(width)).chain(width.saturating_sub(2)..width) {
        out[x] = edge(x);
    }
    if width > 4 {
        // Without bounds checks in the middle, the compiler can do many pixels at once.
        for (v, w) in out[2..width - 2].iter_mut().zip(source.windows(5)) {
            *v = (K[0] * (w[0] as u32 + w[4] as u32) + K[1] * (w[1] as u32 + w[3] as u32) + K[2] * w[2] as u32) as u16;
        }
    }
}

/// An unsharp mask on brightness only, in place: the same amount is added to red, green and blue,
/// so colors don't shift.
fn sharpen(pixels: &mut [u8], width: usize, height: usize, channels: usize) {
    let colored = channels >= 3;
    let mut luma = vec![0u8; width * height];
    luma.par_chunks_mut(width).zip(pixels.par_chunks(width * channels)).for_each(|(out, row)| {
        for (v, p) in out.iter_mut().zip(row.chunks_exact(channels)) {
            *v = if colored { ((p[0] as u32 * 54 + p[1] as u32 * 183 + p[2] as u32 * 19 + 128) >> 8) as u8 } else { p[0] };
        }
    });
    const BAND: usize = 64;
    let color = if colored { 3 } else { 1 };
    // How much of the difference is added back, in 256ths.
    let strength = (SHARPNESS * 256.0) as i32;
    pixels.par_chunks_mut(width * channels * BAND).enumerate().for_each(|(band, rows)| {
        let top = band * BAND;
        let lines = rows.len() / (width * channels);
        // The band's rows blurred across, with two more above and below for the pass down.
        let mut across = vec![0u16; width * (lines + 4)];
        for (i, line) in across.chunks_exact_mut(width).enumerate() {
            let y = (top + i).saturating_sub(2).min(height - 1);
            blur_across(&luma[y * width..][..width], line);
        }
        for (row, line) in rows.chunks_exact_mut(width * channels).enumerate() {
            let source = &luma[(top + row) * width..][..width];
            let [a, b, c, d, e] = [0, 1, 2, 3, 4].map(|k| &across[(row + k) * width..][..width]);
            for (x, pixel) in line.chunks_exact_mut(channels).enumerate() {
                let blurred = K[0] * (a[x] as u32 + e[x] as u32) + K[1] * (b[x] as u32 + d[x] as u32) + K[2] * c[x] as u32;
                // `blurred` is in 65536ths of a level.
                let detail = ((source[x] as i32) << 8) - ((blurred + 128) >> 8) as i32;
                let add = (strength * detail + (1 << 15)) >> 16;
                for v in &mut pixel[..color] {
                    *v = (*v as i32 + add).clamp(0, 255) as u8;
                }
            }
        }
    });
}

/// The picture, `factor` times larger.
pub fn enlarge(ctx: &Ctx, image: &DynamicImage, factor: u32) -> Result<DynamicImage> {
    let (width, height) = (image.width() as u64 * factor as u64, image.height() as u64 * factor as u64);
    if width.max(height) > 20_000 {
        bail!("That would be {width} × {height} pixels, which is too large.");
    }
    let eight = match image {
        DynamicImage::ImageLuma16(_) => DynamicImage::ImageLuma8(image.to_luma8()),
        DynamicImage::ImageLumaA16(_) => DynamicImage::ImageLumaA8(image.to_luma_alpha8()),
        DynamicImage::ImageRgb16(_) => DynamicImage::ImageRgb8(image.to_rgb8()),
        DynamicImage::ImageRgba16(_) => DynamicImage::ImageRgba8(image.to_rgba8()),
        other => other.clone(),
    };
    ctx.progress(0.2);
    let mut out = codec::resize(&eight, width as u32, height as u32)?;
    ctx.check()?;
    ctx.progress(0.5);
    let (w, h) = (width as usize, height as usize);
    match &mut out {
        DynamicImage::ImageLuma8(b) => sharpen(b, w, h, 1),
        DynamicImage::ImageLumaA8(b) => sharpen(b, w, h, 2),
        DynamicImage::ImageRgb8(b) => sharpen(b, w, h, 3),
        DynamicImage::ImageRgba8(b) => sharpen(b, w, h, 4),
        _ => {}
    }
    ctx.progress(0.7);
    Ok(out)
}

pub fn upscale(ctx: &Ctx, input: &Path, opts: &Opts) -> Result<PathBuf> {
    let factor = if opt_f64(opts, "factor", 2.0) >= 3.0 { 4 } else { 2 };
    let loaded = codec::load(input)?;
    ctx.check()?;
    ctx.progress(0.1);
    let image = enlarge(ctx, &loaded.image, factor)?;
    ctx.check()?;
    // JPEG, PNG, TIFF and HEIC stay what they are; everything else becomes PNG.
    let format = match loaded.output_format() {
        Format::WebP => Format::Png,
        other => other,
    };
    codec::save_beside(input, &format!(" {factor}x"), &loaded.output_ext(input, format), &image, Save::new(format, 0.92), &loaded.metadata())
}

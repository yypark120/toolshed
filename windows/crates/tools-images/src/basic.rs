//! Convert, Compress, Resize, Rotate and Remove Metadata.

use crate::codec::{self, Format, Meta, Save};
use crate::jpegmeta;
use std::path::{Path, PathBuf};
use toolshed_kit::{bail, err, opt_bool, opt_f64, opt_str, Ctx, Opts, Result};

// MARK: Convert

pub fn convert(ctx: &Ctx, input: &Path, opts: &Opts) -> Result<PathBuf> {
    let format = Format::parse(opt_str(opts, "format")).unwrap_or(Format::Jpeg);
    let quality = (opt_f64(opts, "quality", 85.0) / 100.0).clamp(0.01, 1.0);
    let keep = opts.get("keep_metadata").is_none() || opt_bool(opts, "keep_metadata");
    let loaded = codec::load(input)?;
    ctx.check()?;
    let meta = if keep { loaded.metadata() } else { loaded.color() };
    let mut save = Save::new(format, if format.lossy() { quality } else { 1.0 });
    // A lossless WebP stays lossless when converted to WebP again.
    save.lossless = format == Format::WebP && loaded.lossless;
    codec::save_beside(input, "", format.ext(), &loaded.image, save, &meta)
}

// MARK: Compress

pub fn compress(ctx: &Ctx, input: &Path, opts: &Opts) -> Result<PathBuf> {
    let format = Format::parse(opt_str(opts, "format")).unwrap_or(Format::Jpeg);
    let quality = (opt_f64(opts, "quality", 70.0) / 100.0).clamp(0.01, 1.0);
    let loaded = codec::load(input)?;
    ctx.check()?;
    let color: Meta = loaded.color();
    let image = if opt_bool(opts, "limit_size") {
        codec::fit(loaded.image, opt_f64(opts, "max_side", 2560.0).clamp(1.0, 100_000.0) as u32)?
    } else {
        loaded.image
    };
    ctx.check()?;
    let mut save = Save::new(format, quality);
    save.smallest = true;
    codec::save_beside(input, " compressed", format.ext(), &image, save, &color)
}

// MARK: Resize

/// The new size for `w` × `h`: aspect ratio always kept, never smaller than 1 pixel.
pub fn resized(w: u32, h: u32, mode: &str, pixels: f64, percent: f64) -> Result<(u32, u32)> {
    if mode != "percent" && !(1.0..=30_000.0).contains(&pixels) {
        bail!("Enter a size between 1 and 30,000 pixels.");
    }
    let (w, h) = (w as f64, h as f64);
    let scale = match mode {
        "percent" => percent / 100.0,
        "width" => pixels / w,
        _ => pixels / w.max(h),
    };
    if !(scale.is_finite() && scale > 0.0) {
        bail!("Enter a size between 1 and 30,000 pixels.");
    }
    let side = |v: f64| (v * scale).round().clamp(1.0, u32::MAX as f64) as u32;
    Ok((side(w), side(h)))
}

pub fn resize(ctx: &Ctx, input: &Path, opts: &Opts) -> Result<PathBuf> {
    let mode = opt_str(opts, "mode");
    let loaded = codec::load(input)?;
    let (w, h) = resized(
        loaded.image.width(),
        loaded.image.height(),
        mode,
        opt_f64(opts, "pixels", 1920.0).round(),
        opt_f64(opts, "percent", 50.0),
    )?;
    ctx.check()?;
    let image = codec::resize(&loaded.image, w, h)?;
    ctx.check()?;
    let format = loaded.output_format();
    let mut save = Save::new(format, 0.9);
    save.lossless = loaded.lossless;
    codec::save_beside(input, &format!(" {w}x{h}"), &loaded.output_ext(input, format), &image, save, &loaded.metadata())
}

// MARK: Rotate

pub fn rotate(ctx: &Ctx, input: &Path, opts: &Opts) -> Result<PathBuf> {
    let loaded = codec::load(input)?;
    ctx.check()?;
    let image = match opt_str(opts, "turn") {
        "left" => codec::quarter_turn(&loaded.image, false),
        "half" => loaded.image.rotate180(),
        "flip_h" => loaded.image.fliph(),
        "flip_v" => loaded.image.flipv(),
        _ => codec::quarter_turn(&loaded.image, true),
    };
    ctx.check()?;
    let format = loaded.output_format();
    let mut save = Save::new(format, 0.92);
    save.lossless = loaded.lossless;
    codec::save_beside(input, " rotated", &loaded.output_ext(input, format), &image, save, &loaded.metadata())
}

// MARK: Remove metadata

pub fn remove_metadata(ctx: &Ctx, input: &Path, _opts: &Opts) -> Result<PathBuf> {
    let data = std::fs::read(input).map_err(|_| err!("Can't read this image."))?;
    // JPEGs lose their metadata without being re-encoded, when that can be done and verified.
    if data.starts_with(&[0xFF, 0xD8]) {
        if let Some(clean) = jpegmeta::clean(&data) {
            ctx.check()?;
            let ext = input
                .extension()
                .map(|e| e.to_string_lossy().into_owned())
                .filter(|e| Format::parse(e) == Some(Format::Jpeg))
                .unwrap_or_else(|| "jpg".into());
            return codec::write_beside(input, " clean", &ext, &clean);
        }
    }
    drop(data);
    let loaded = codec::load(input)?;
    ctx.check()?;
    let format = loaded.output_format();
    let mut save = Save::new(format, 0.95);
    save.lossless = loaded.lossless;
    codec::save_beside(input, " clean", &loaded.output_ext(input, format), &loaded.image, save, &loaded.color())
}

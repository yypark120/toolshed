//! A copy of any picture the tools read that the app's window can show (it can't draw HEIC or
//! TIFF). The Mac gets this from Quick Look.

use crate::codec::{self, Format, Save};
use image::DynamicImage;
use std::path::{Path, PathBuf};
use toolshed_kit::{err, paths, Result};

/// Writes an upright JPEG, or a PNG when the picture has transparent parts, at most `max_side`
/// pixels on its longest side (never enlarged), keeping the color profile. Each call makes a new
/// folder under the temp folder for its one file; the caller removes it.
pub fn preview_image(path: &Path, max_side: u32) -> Result<PathBuf> {
    let loaded = codec::load(path)?;
    let color = loaded.color();
    let mut image = codec::fit(loaded.image, max_side)?;
    // A preview needs no more than 8 bits a channel.
    image = match image {
        DynamicImage::ImageLuma16(_) => DynamicImage::ImageLuma8(image.to_luma8()),
        DynamicImage::ImageLumaA16(_) => DynamicImage::ImageLumaA8(image.to_luma_alpha8()),
        DynamicImage::ImageRgb16(_) => DynamicImage::ImageRgb8(image.to_rgb8()),
        DynamicImage::ImageRgba16(_) => DynamicImage::ImageRgba8(image.to_rgba8()),
        other => other,
    };
    let transparent = image.color().has_alpha() && image.to_rgba8().pixels().any(|p| p[3] < 255);
    let format = if transparent { Format::Png } else { Format::Jpeg };
    let bytes = codec::encode(&image, Save::new(format, 0.9), &color)?;
    let folder = paths::temp_dir()?;
    let out = folder.join(format!("preview.{}", format.ext()));
    std::fs::write(&out, bytes).map_err(|e| {
        let _ = std::fs::remove_dir_all(&folder);
        err!("Couldn't write the preview: {e}")
    })?;
    Ok(out)
}

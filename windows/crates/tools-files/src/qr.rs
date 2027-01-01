//! QR Code: a link or text as a QR code picture.
//!
//! Custom page. Actions (all take `text` and `correction`, one of "L", "M", "Q", "H"):
//! * `render` → `{ empty, path, data_url, width, height, modules }`: a PNG in a temp folder and the
//!   same picture as a data URL, for the live preview. `empty` is true when there is no text.
//! * `save` (also takes `path`, from the app's save dialog) → `{ path }`.
//! * `copy` → `{ copied: true }`: the picture goes on the clipboard.

use crate::util::{arg_str, base64, path_text};
use qrcodegen::{QrCode, QrCodeEcc, QrSegment, Version};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use toolshed_kit::{bail, json, paths, Ctx, CustomUi, Result, Ui, Value};

/// Pixels per module, as on the Mac.
pub const SCALE: u32 = 20;
/// The white border every QR code needs around it, in modules.
pub const QUIET_ZONE: u32 = 4;

pub fn ui() -> Ui {
    CustomUi::new("qr-code").ui()
}

/// A rendered code: `pixels` holds one byte per pixel, 0 for black and 255 for white.
pub struct Picture {
    pub side: u32,
    pub modules: u32,
    pub pixels: Vec<u8>,
}

fn level(correction: &str) -> QrCodeEcc {
    match correction.trim().to_ascii_uppercase().as_str() {
        "L" => QrCodeEcc::Low,
        "Q" => QrCodeEcc::Quartile,
        "H" => QrCodeEcc::High,
        _ => QrCodeEcc::Medium,
    }
}

/// Draws the code for `text`. `None` for empty text, as the Mac shows nothing then.
pub fn make(text: &str, correction: &str) -> Result<Option<Picture>> {
    if text.is_empty() {
        return Ok(None);
    }
    let segments = QrSegment::make_segments(text);
    // No boosting: the error correction level is the one that was asked for.
    let Ok(code) = QrCode::encode_segments_advanced(&segments, level(correction), Version::MIN, Version::MAX, None, false) else {
        bail!("That's too much text for one QR code. Shorten it, or pick a lower error correction.");
    };
    let modules = code.size() as u32;
    let side = (modules + QUIET_ZONE * 2) * SCALE;
    let mut pixels = vec![255u8; (side * side) as usize];
    for y in 0..modules {
        for x in 0..modules {
            if !code.get_module(x as i32, y as i32) {
                continue;
            }
            let (left, top) = ((x + QUIET_ZONE) * SCALE, (y + QUIET_ZONE) * SCALE);
            for row in top..top + SCALE {
                let start = (row * side + left) as usize;
                pixels[start..start + SCALE as usize].fill(0);
            }
        }
    }
    Ok(Some(Picture { side, modules, pixels }))
}

impl Picture {
    /// A 1-bit PNG: a few kilobytes however large the code is.
    pub fn png(&self) -> Result<Vec<u8>> {
        let side = self.side as usize;
        let stride = side.div_ceil(8);
        let mut packed = vec![0u8; stride * side];
        for y in 0..side {
            for x in 0..side {
                if self.pixels[y * side + x] != 0 {
                    packed[y * stride + x / 8] |= 0x80 >> (x % 8);
                }
            }
        }
        let mut out = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut out, self.side, self.side);
            encoder.set_color(png::ColorType::Grayscale);
            encoder.set_depth(png::BitDepth::One);
            let mut writer = encoder.write_header()?;
            writer.write_image_data(&packed)?;
            writer.finish()?;
        }
        Ok(out)
    }

    fn bgra(&self) -> Vec<u8> {
        self.pixels.iter().flat_map(|&v| [v, v, v, 255]).collect()
    }
}

/// Writes the code for `text` to `path`, replacing nothing unless the caller chose that path.
pub fn save(text: &str, correction: &str, path: &Path) -> Result<PathBuf> {
    let Some(picture) = make(text, correction)? else { bail!("Type a link or some text first.") };
    std::fs::write(path, picture.png()?)?;
    Ok(path.to_path_buf())
}

/// The preview file of the last `render`, replaced by the next one.
fn preview_slot() -> &'static Mutex<Option<PathBuf>> {
    static SLOT: OnceLock<Mutex<Option<PathBuf>>> = OnceLock::new();
    SLOT.get_or_init(|| Mutex::new(None))
}

pub fn call(_ctx: &Ctx, action: &str, args: &Value) -> Result<Value> {
    let text = arg_str(args, "text");
    let correction = arg_str(args, "correction");
    match action {
        "render" => {
            let Some(picture) = make(text, correction)? else { return Ok(json!({ "empty": true })) };
            let png = picture.png()?;
            let mut slot = preview_slot().lock().unwrap_or_else(|e| e.into_inner());
            if let Some(old) = slot.take() {
                if let Some(dir) = old.parent() {
                    let _ = std::fs::remove_dir_all(dir);
                }
            }
            let file = paths::temp_dir()?.join("QR Code.png");
            std::fs::write(&file, &png)?;
            *slot = Some(file.clone());
            Ok(json!({
                "empty": false,
                "path": path_text(&file),
                "data_url": format!("data:image/png;base64,{}", base64(&png)),
                "width": picture.side,
                "height": picture.side,
                "modules": picture.modules,
            }))
        }
        "save" => {
            let target = arg_str(args, "path").trim();
            if target.is_empty() {
                bail!("Choose where to save the QR code.");
            }
            let saved = save(text, correction, Path::new(target))?;
            Ok(json!({ "path": path_text(&saved) }))
        }
        "copy" => {
            let Some(picture) = make(text, correction)? else { bail!("Type a link or some text first.") };
            crate::win::copy_image(picture.side, picture.side, &picture.bgra(), &picture.png()?)
                .map_err(|e| toolshed_kit::err!("Couldn't copy the picture: {e}"))?;
            Ok(json!({ "copied": true }))
        }
        other => bail!("QR Code has no action called {other}."),
    }
}

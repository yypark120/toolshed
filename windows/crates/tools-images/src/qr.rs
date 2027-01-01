//! Read QR Code: the text of the QR codes and barcodes in a picture, from a file or the
//! clipboard. The Mac uses Vision; this uses rxing, the Rust port of ZXing. The port of
//! ReadQRTool in MoreTools.swift.

use crate::codec::{self, Format, Meta, Save};
use image::DynamicImage;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use toolshed_kit::{bail, err, json, opt_str, paths, Ctx, Result, Value};
use windows::core::w;
use windows::Win32::Foundation::HGLOBAL;
use windows::Win32::System::DataExchange::{CloseClipboard, GetClipboardData, OpenClipboard, RegisterClipboardFormatW};
use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};

fn scan(gray: &image::GrayImage) -> Vec<String> {
    let (w, h) = gray.dimensions();
    rxing::helpers::detect_multiple_in_luma(gray.as_raw().clone(), w, h)
        .map(|found| found.iter().map(|r| r.getText().to_string()).collect())
        .unwrap_or_default()
}

/// The text of each code in the picture, without repeats.
pub fn codes(ctx: &Ctx, image: &DynamicImage) -> Result<Vec<String>> {
    // Transparent areas count as paper, as on screen.
    let flat = if image.color().has_alpha() {
        let mut rgba = image.to_rgba8();
        for p in rgba.pixels_mut() {
            let a = p[3] as u32;
            for c in 0..3 {
                p[c] = ((p[c] as u32 * a + 255 * (255 - a)) / 255) as u8;
            }
        }
        DynamicImage::ImageRgba8(rgba)
    } else {
        image.clone()
    };
    let gray = flat.to_luma8();
    let mut found = scan(&gray);
    // A second and third look for what the first misses: a large, soft photo reads better
    // smaller, and some codes are printed light on dark.
    for max in [1600u32, 900] {
        ctx.check()?;
        if !found.is_empty() {
            break;
        }
        if gray.width().max(gray.height()) > max {
            found = scan(&codec::fit(DynamicImage::ImageLuma8(gray.clone()), max)?.into_luma8());
        }
    }
    if found.is_empty() {
        ctx.check()?;
        let mut light = codec::fit(DynamicImage::ImageLuma8(gray), 1600)?.into_luma8();
        image::imageops::invert(&mut light);
        found = scan(&light);
    }
    let mut seen = HashSet::new();
    found.retain(|t| !t.is_empty() && seen.insert(t.clone()));
    Ok(found)
}

/// The text as a web link. Only those can be opened: other schemes can start apps or actions.
pub fn web_link(text: &str) -> Option<&str> {
    if text.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return None;
    }
    let (scheme, rest) = text.split_once("://")?;
    let host = rest.split(['/', '?', '#']).next().unwrap_or("").rsplit('@').next().unwrap_or("");
    (matches!(scheme.to_ascii_lowercase().as_str(), "http" | "https") && !host.is_empty() && !host.starts_with(':')).then_some(text)
}

// MARK: The clipboard

const CF_DIB: u32 = 8;
const CF_HDROP: u32 = 15;
const CF_DIBV5: u32 = 17;

pub enum Pasted {
    /// A file copied in File Explorer.
    File(PathBuf),
    /// The bytes of a picture file (PNG, or a bitmap with its file header).
    Picture(Vec<u8>),
}

unsafe fn global(format: u32) -> Option<Vec<u8>> {
    let memory = HGLOBAL(GetClipboardData(format).ok()?.0);
    let size = GlobalSize(memory);
    let start = GlobalLock(memory) as *const u8;
    if start.is_null() || size == 0 || size > 1 << 30 {
        return None;
    }
    let bytes = std::slice::from_raw_parts(start, size).to_vec();
    let _ = GlobalUnlock(memory);
    Some(bytes)
}

/// A clipboard bitmap is a .bmp file without its first 14 bytes.
fn bmp_file(dib: &[u8]) -> Option<Vec<u8>> {
    let word = |at: usize| dib.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let header = word(0)?;
    let bits = u16::from_le_bytes([*dib.get(14)?, *dib.get(15)?]);
    let compression = word(16)?;
    let mut colors = word(32)?;
    if colors == 0 && bits <= 8 {
        colors = 1 << bits;
    }
    // BI_BITFIELDS keeps three masks after a plain 40-byte header.
    let masks = if compression == 3 && header == 40 { 12 } else { 0 };
    let offset = 14u32.checked_add(header)?.checked_add(masks)?.checked_add(colors.checked_mul(4)?)?;
    let mut out = b"BM".to_vec();
    out.extend_from_slice(&((dib.len() + 14) as u32).to_le_bytes());
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&offset.to_le_bytes());
    out.extend_from_slice(dib);
    Some(out)
}

fn clipboard() -> Option<Pasted> {
    unsafe {
        let mut opened = OpenClipboard(None);
        for _ in 0..10 {
            if opened.is_ok() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
            opened = OpenClipboard(None);
        }
        opened.ok()?;
        let result = (|| {
            if let Ok(handle) = GetClipboardData(CF_HDROP) {
                let drop = HDROP(handle.0);
                let mut name = vec![0u16; 32_768];
                let n = DragQueryFileW(drop, 0, Some(&mut name)) as usize;
                if n > 0 {
                    return Some(Pasted::File(PathBuf::from(String::from_utf16_lossy(&name[..n]))));
                }
            }
            let png = RegisterClipboardFormatW(w!("PNG"));
            if let Some(bytes) = global(png) {
                return Some(Pasted::Picture(bytes));
            }
            let dib = global(CF_DIB).or_else(|| global(CF_DIBV5))?;
            bmp_file(&dib).map(Pasted::Picture)
        })();
        let _ = CloseClipboard();
        result
    }
}

// MARK: The page

static SHOWN: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Reads `image` and keeps a small copy for the page to show.
fn report(ctx: &Ctx, image: DynamicImage) -> Result<Value> {
    // As large as the Mac reads.
    let image = codec::fit(image, 4000)?;
    let found = codes(ctx, &image)?;
    let small = codec::fit(image, 900)?;
    let small = DynamicImage::ImageRgba8(small.into_rgba8());
    let folder = paths::temp_dir()?;
    let shown = folder.join("code.png");
    std::fs::write(&shown, codec::encode(&small, Save::new(Format::Png, 1.0), &Meta::default())?)?;
    let old = SHOWN.lock().unwrap_or_else(|p| p.into_inner()).replace(shown.clone());
    if let Some(folder) = old.as_deref().and_then(Path::parent) {
        let _ = std::fs::remove_dir_all(folder);
    }
    let codes: Vec<Value> = found.iter().map(|t| json!({ "text": t, "link": web_link(t) })).collect();
    Ok(json!({ "image": shown, "codes": codes }))
}

/// `read` {path} → {image, codes: [{text, link}]}; `paste` → the same, plus `path` when a copied
/// file was read.
pub fn call(ctx: &Ctx, action: &str, args: &Value) -> Result<Value> {
    match action {
        "read" => report(ctx, codec::load(Path::new(opt_str(args, "path")))?.image),
        "paste" => {
            let nothing = || err!("There's no picture on the clipboard.");
            match clipboard().ok_or_else(nothing)? {
                Pasted::File(path) => {
                    let mut out = report(ctx, codec::load(&path).map_err(|_| nothing())?.image)?;
                    out["path"] = json!(path);
                    Ok(out)
                }
                Pasted::Picture(bytes) => report(ctx, image::load_from_memory(&bytes).map_err(|_| nothing())?),
            }
        }
        _ => bail!("Unknown action: {action}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 2 × 2 clipboard bitmap, red then blue, as Windows hands it over (bottom row first).
    #[test]
    fn a_clipboard_bitmap_gets_its_file_header_back() {
        let mut dib = Vec::new();
        for v in [40u32, 2, 2] {
            dib.extend_from_slice(&v.to_le_bytes());
        }
        dib.extend_from_slice(&1u16.to_le_bytes());
        dib.extend_from_slice(&32u16.to_le_bytes());
        dib.extend_from_slice(&[0; 24]);
        for pixel in [[255u8, 0, 0, 0], [255, 0, 0, 0], [0, 0, 255, 0], [0, 0, 255, 0]] {
            dib.extend_from_slice(&pixel);
        }
        let image = image::load_from_memory(&bmp_file(&dib).unwrap()).unwrap().to_rgb8();
        assert_eq!(image.get_pixel(0, 0).0, [255, 0, 0]);
        assert_eq!(image.get_pixel(1, 1).0, [0, 0, 255]);
        assert!(bmp_file(&[1, 2, 3]).is_none());
    }
}

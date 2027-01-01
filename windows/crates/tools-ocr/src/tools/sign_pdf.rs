//! Sign PDF: draw or type a signature, place it on pages, save.

use super::viewer;
use crate::bitmap::Bitmap;
use crate::render::Renderer;
use crate::signature::{self, Placement};
use crate::pdf;
use std::path::{Path, PathBuf};
use toolshed_kit::{bail, json, opt_path, opt_str, paths, CustomUi, Ctx, Result, ToolDef, Ui, Value};

pub fn def() -> ToolDef {
    ToolDef::new("sign-pdf", ui).call(call)
}

fn ui() -> Ui {
    CustomUi::new("sign-pdf").accepts(&["pdf"]).ui()
}

/// `copy` is a picture of this signature that stays as it is when another replaces it, for the
/// view to place.
fn describe(image: &Bitmap, file: &Path) -> Result<Value> {
    let copy = write_preview(image)?;
    Ok(json!({ "path": file.to_string_lossy(), "copy": copy.to_string_lossy(), "width": image.width, "height": image.height }))
}

fn base64_decode(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    let (mut bits, mut have) = (0u32, 0);
    for c in text.bytes() {
        let value = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' | b'\r' | b'\n' => continue,
            _ => return None,
        };
        bits = (bits << 6) | value as u32;
        have += 6;
        if have >= 8 {
            have -= 8;
            out.push((bits >> have) as u8);
        }
    }
    Some(out)
}

/// The signature the view describes: typed (`name`, `style`), drawn (`png`, a data URL or base64
/// from the canvas) or a picture file (`image`).
fn made(args: &Value) -> Result<Bitmap> {
    let png = opt_str(args, "png");
    if !png.is_empty() {
        let data = png.split_once("base64,").map_or(png, |p| p.1);
        let Some(bytes) = base64_decode(data) else { bail!("Couldn't read the drawing.") };
        return signature::load(&bytes);
    }
    if let Some(file) = opt_path(args, "image") {
        return signature::load_file(&file);
    }
    signature::typed(opt_str(args, "name"), opt_str(args, "style"))
}

/// The account's display name, as the Mac fills in; local accounts without one give the login name.
fn full_name() -> String {
    use windows::Win32::Security::Authentication::Identity::{GetUserNameExW, NameDisplay};
    let mut buffer = [0u16; 512];
    let mut length = buffer.len() as u32;
    // SAFETY: the buffer and its length in characters describe the same array.
    let ok = unsafe { GetUserNameExW(NameDisplay, Some(windows::core::PWSTR(buffer.as_mut_ptr())), &mut length) };
    let name = String::from_utf16_lossy(&buffer[..(length as usize).min(buffer.len())]);
    if ok && !name.trim().is_empty() {
        name.trim().to_string()
    } else {
        std::env::var("USERNAME").unwrap_or_default()
    }
}

fn write_preview(image: &Bitmap) -> Result<PathBuf> {
    let file = viewer::preview_file("signature")?;
    image.write_png_alpha(&file)?;
    Ok(file)
}

/// Writes `input` with each signature picture stamped at its placements.
pub fn save(input: &Path, signatures: &[(Bitmap, Vec<Placement>)]) -> Result<PathBuf> {
    let mut doc = pdf::open(input)?;
    for (image, placements) in signatures {
        signature::stamp(&mut doc, image, placements)?;
    }
    let out = paths::beside(input, " signed", None);
    pdf::save(&mut doc, &out)?;
    Ok(out)
}

fn call(_: &Ctx, action: &str, args: &Value) -> Result<Value> {
    match action {
        // The typed styles, and the remembered signature if there is one.
        "start" => {
            let saved = signature::saved_path();
            let saved = signature::load_file(&saved).ok().and_then(|image| describe(&image, &saved).ok());
            Ok(json!({
                "styles": signature::STYLES.iter().map(|s| json!({ "id": s.0, "title": s.1 })).collect::<Vec<_>>(),
                "saved": saved,
                "name": full_name(),
            }))
        }
        // A picture of the signature, without remembering it (live style previews).
        "preview" => {
            let image = made(args)?;
            describe(&image, &write_preview(&image)?)
        }
        // "Use This Signature": remembered for next time.
        "use" => {
            let image = made(args)?;
            let saved = signature::saved_path();
            image.write_png_alpha(&saved)?;
            describe(&image, &saved)
        }
        "open" => {
            let path = viewer::input(args)?;
            pdf::open(&path)?;
            Ok(json!({ "pages": viewer::pages(&path)? }))
        }
        "render_page" => viewer::render(&Renderer::open(&viewer::input(args)?)?, args),
        "save" => {
            let path = viewer::input(args)?;
            // Each placement may name its own picture; the rest use `signature`, or the saved one.
            let fallback = opt_path(args, "signature").unwrap_or_else(signature::saved_path);
            let list = args.get("placements").and_then(Value::as_array).filter(|list| !list.is_empty());
            let Some(list) = list else { bail!("Place your signature on a page first.") };
            let mut by_file: Vec<(PathBuf, Vec<Placement>)> = Vec::new();
            for entry in list {
                let Ok(placement) = serde_json::from_value::<Placement>(entry.clone()) else { bail!("Place your signature on a page first.") };
                let file = opt_path(entry, "signature").unwrap_or_else(|| fallback.clone());
                match by_file.iter_mut().find(|(f, _)| *f == file) {
                    Some((_, placements)) => placements.push(placement),
                    None => by_file.push((file, vec![placement])),
                }
            }
            let mut signatures = Vec::new();
            for (file, placements) in by_file {
                if !file.is_file() {
                    bail!("Make your signature first.");
                }
                signatures.push((signature::load_file(&file)?, placements));
            }
            let out = save(&path, &signatures)?;
            Ok(json!({ "path": out.to_string_lossy() }))
        }
        other => bail!("Unknown action “{other}”."),
    }
}

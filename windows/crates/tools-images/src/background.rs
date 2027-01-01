//! Remove Background. The Mac asks Vision to lift the subject; Windows has nothing of the kind, so
//! a segmentation network runs on this PC. It is downloaded once, into `%APPDATA%\Toolshed\models`.

use crate::codec::{self, Format, Save};
use crate::download::{self, Download};
use crate::ml::{Model, Source};
use crate::segment::{self, Shape};
use image::{DynamicImage, RgbaImage};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use toolshed_kit::{bail, err, format_bytes, json, paths, Ctx, Opts, Result, Value};

pub const MODEL: Download = Download {
    file: "isnet-general-use.onnx",
    name: "IS-Net general use",
    url: "https://github.com/danielgatis/rembg/releases/download/v0.0.0/isnet-general-use.onnx",
    bytes: 178_648_008,
    sha256: "60920e99c45464f2ba57bee2ad08c919a52bbf852739e96947fbb4358c0d964a",
    license: "Apache-2.0",
};
const SHAPE: Shape = segment::ISNET;

pub fn folder() -> PathBuf {
    std::env::var_os("TOOLSHED_MODELS").map(PathBuf::from).unwrap_or_else(|| paths::app_data().join("models"))
}

pub fn is_downloaded() -> bool {
    std::fs::metadata(folder().join(MODEL.file)).is_ok_and(|m| m.len() == MODEL.bytes)
}

static SESSION: Mutex<Option<(PathBuf, Model)>> = Mutex::new(None);
static DOWNLOADING: Mutex<()> = Mutex::new(());

pub fn ensure_model(ctx: &Ctx) -> Result<()> {
    if is_downloaded() {
        return Ok(());
    }
    let _one = DOWNLOADING.lock().unwrap_or_else(|p| p.into_inner());
    if is_downloaded() {
        return Ok(());
    }
    download::fetch(ctx, &MODEL, &folder())
}

fn with_model<T>(f: impl FnOnce(&mut Model) -> Result<T>) -> Result<T> {
    let path = folder().join(MODEL.file);
    let mut session = SESSION.lock().unwrap_or_else(|p| p.into_inner());
    if session.as_ref().is_none_or(|(loaded, _)| *loaded != path) {
        *session = Some((path.clone(), Model::load(Source::File(&path), true)?));
    }
    f(&mut session.as_mut().ok_or_else(|| err!("Couldn't load the model."))?.1)
}

/// The picture with everything but its subject made transparent.
pub fn lift(image: &DynamicImage, mask: &segment::Mask) -> Result<RgbaImage> {
    if mask.peak < 0.5 || mask.coverage() < 0.002 {
        bail!("Couldn't find a clear subject in this photo.");
    }
    let alpha = mask.refined(image)?;
    let mut out = image.to_rgba8();
    for (p, a) in out.pixels_mut().zip(alpha.pixels()) {
        // Keep whatever was already transparent.
        p[3] = ((p[3] as u16 * a[0] as u16 + 127) / 255) as u8;
    }
    Ok(out)
}

pub fn remove(ctx: &Ctx, input: &Path, _opts: &Opts) -> Result<PathBuf> {
    let loaded = codec::load(input)?;
    ctx.check()?;
    // The first run fetches the model; that takes most of the bar.
    let share = if is_downloaded() { 0.0 } else { 0.9 };
    ensure_model(&ctx.slice(0.0, share))?;
    ctx.check()?;
    let mask = with_model(|model| segment::mask(model, SHAPE, &loaded.image))?;
    ctx.check()?;
    let out = DynamicImage::ImageRgba8(lift(&loaded.image, &mask)?);
    ctx.check()?;
    codec::save_beside(input, " cutout", "png", &out, Save::new(Format::Png, 1.0), &loaded.color())
}

fn status() -> Value {
    let path = folder().join(MODEL.file);
    json!({
        "downloaded": is_downloaded(),
        "name": MODEL.name,
        "bytes": MODEL.bytes,
        "size": format_bytes(MODEL.bytes),
        "license": MODEL.license,
        "source": MODEL.url,
        "path": path,
    })
}

/// `model_status` → {downloaded, name, bytes, size, license, source, path}; `download_model`
/// (progress) and `delete_model` → the same.
pub fn call(ctx: &Ctx, action: &str, _args: &Value) -> Result<Value> {
    match action {
        "model_status" => Ok(status()),
        "download_model" => {
            ensure_model(ctx)?;
            Ok(status())
        }
        "delete_model" => {
            *SESSION.lock().unwrap_or_else(|p| p.into_inner()) = None;
            download::discard_partials(&MODEL, &folder());
            let path = folder().join(MODEL.file);
            if path.exists() {
                std::fs::remove_file(&path).map_err(|e| err!("Couldn't delete the model: {e}"))?;
            }
            Ok(status())
        }
        _ => bail!("Unknown action: {action}"),
    }
}

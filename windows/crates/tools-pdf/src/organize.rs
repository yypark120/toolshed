//! Organize PDF: the Rust side of the page grid. The view shows thumbnails, lets the user
//! reorder, turn and delete them, and sends back the list of pages to keep.

use crate::pdf::{self, Pick};
use crate::render::Renderer;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use toolshed_kit::{bail, err, json, opt_i64, opt_str, paths, Ctx, Result, Value};

/// Folders of thumbnails handed to the view and not yet removed.
static THUMBNAILS: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

fn clear_thumbnails() {
    let mut folders = THUMBNAILS.lock().unwrap_or_else(|e| e.into_inner());
    for folder in folders.drain(..) {
        let _ = std::fs::remove_dir_all(folder);
    }
}

fn input(args: &Value) -> Result<(PathBuf, Option<String>)> {
    let path = opt_str(args, "path");
    if path.is_empty() {
        bail!("Choose a PDF first.");
    }
    let password = opt_str(args, "password");
    Ok((PathBuf::from(path), (!password.is_empty()).then(|| password.to_string())))
}

fn open(args: &Value) -> Result<Value> {
    let (path, password) = input(args)?;
    let source = pdf::open(&path, password.as_deref())?;
    let pages: Vec<Value> = (0..source.page_count())
        .map(|i| {
            let c = source.crop_box(i);
            let rotation = source.rotation(i);
            let (w, h) = (c[2] - c[0], c[3] - c[1]);
            let (w, h) = if rotation % 180 != 0 { (h, w) } else { (w, h) };
            json!({ "page": i, "width": w, "height": h, "rotation": rotation })
        })
        .collect();
    Ok(json!({ "path": path.to_string_lossy(), "count": pages.len(), "pages": pages }))
}

fn thumbnails(ctx: &Ctx, args: &Value) -> Result<Value> {
    let (path, password) = input(args)?;
    let mut bytes = std::fs::read(&path).map_err(|_| err!("Can't open this PDF."))?;
    // Windows' renderer can't open AES-256 (revision 6) files, our own Add Password's among them,
    // so an encrypted file is decrypted first and drawn from memory.
    if bytes.windows(8).any(|w| w == b"/Encrypt") {
        let mut source = pdf::open_bytes(&bytes, password.as_deref())?;
        source.doc.encryption_state = None;
        bytes.clear();
        source.doc.save_to(&mut bytes).map_err(|e| err!("Couldn't read the pages: {e}"))?;
    }
    let renderer = Renderer::load(&bytes, None)?;
    let count = renderer.page_count()?;
    let longest = opt_i64(args, "size", 240).clamp(32, 2048) as f64;
    let wanted: Vec<u32> = match args.get("pages").and_then(Value::as_array) {
        Some(pages) => pages.iter().filter_map(Value::as_u64).filter_map(|p| u32::try_from(p).ok()).filter(|&p| p < count).collect(),
        None => (0..count).collect(),
    };
    clear_thumbnails();
    let folder = paths::temp_dir()?;
    THUMBNAILS.lock().unwrap_or_else(|e| e.into_inner()).push(folder.clone());
    let mut made = Vec::with_capacity(wanted.len());
    for (n, &page) in wanted.iter().enumerate() {
        ctx.check()?;
        let (w, h) = renderer.page_size(page)?;
        let scale = longest / w.max(h).max(1.0);
        let png = renderer.render(page, (w * scale).round() as u32, (h * scale).round() as u32, false)?;
        let file = folder.join(format!("page {}.png", page + 1));
        std::fs::write(&file, png)?;
        let item = json!({ "page": page, "path": file.to_string_lossy() });
        ctx.emit("thumbnail", item.clone());
        made.push(item);
        ctx.progress((n + 1) as f64 / wanted.len().max(1) as f64);
    }
    Ok(json!({ "thumbnails": made }))
}

fn save(ctx: &Ctx, args: &Value) -> Result<Value> {
    let (path, password) = input(args)?;
    let mut sources = [pdf::open(&path, password.as_deref())?];
    let count = sources[0].page_count();
    let Some(pages) = args.get("pages").and_then(Value::as_array) else { bail!("That would leave no pages.") };
    let picks = pages
        .iter()
        .map(|item| {
            let page = item.get("page").and_then(Value::as_u64).and_then(|p| usize::try_from(p).ok()).filter(|&p| p < count);
            let Some(page) = page else { bail!("That PDF no longer has those pages. Open it again.") };
            Ok(Pick { src: 0, page, turn: opt_i64(item, "rotation", 0).rem_euclid(360) })
        })
        .collect::<Result<Vec<_>>>()?;
    ctx.check()?;
    let modern = sources[0].modern;
    let mut result = pdf::assemble(&mut sources, &picks, false)?;
    let out = paths::beside(Path::new(&path), " organized", None);
    pdf::save(&mut result, &out, modern)?;
    Ok(json!({ "path": out.to_string_lossy() }))
}

pub fn call(ctx: &Ctx, action: &str, args: &Value) -> Result<Value> {
    match action {
        "open" => open(args),
        "thumbnails" => thumbnails(ctx, args),
        "save" => save(ctx, args),
        "close" => {
            clear_thumbnails();
            Ok(json!({}))
        }
        other => bail!("Unknown action: {other}"),
    }
}

//! What the three page-editing tools' views share: listing a PDF's pages and rendering one to a
//! picture the view can show.

use crate::render::Renderer;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;
use toolshed_kit::{bail, json, opt_f64, opt_path, paths, Result, Value};

pub fn input(args: &Value) -> Result<PathBuf> {
    match opt_path(args, "path") {
        Some(p) => Ok(p),
        None => bail!("Choose a PDF first."),
    }
}

/// Page sizes in displayed points. Rectangles sent to and from the view use the same units,
/// measured from each page's top left corner.
pub fn pages(path: &Path) -> Result<Value> {
    let doc = Renderer::open(path)?;
    let pages = (0..doc.page_count())
        .map(|i| doc.page_size(i).map(|(w, h)| json!({ "width": w, "height": h })))
        .collect::<Result<Vec<_>>>()?;
    Ok(json!(pages))
}

/// One folder of previews per run of the app.
fn preview_folder() -> Result<PathBuf> {
    static FOLDER: OnceLock<PathBuf> = OnceLock::new();
    if let Some(folder) = FOLDER.get() {
        if folder.is_dir() {
            return Ok(folder.clone());
        }
    }
    let folder = paths::temp_dir()?;
    Ok(FOLDER.get_or_init(|| folder).clone())
}

pub fn preview_file(stem: &str) -> Result<PathBuf> {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let folder = preview_folder()?;
    std::fs::create_dir_all(&folder)?;
    Ok(folder.join(format!("{stem}-{}.png", COUNTER.fetch_add(1, Ordering::Relaxed))))
}

/// Renders the page named by `args.page`, `args.width` pixels wide (default 1200).
pub fn render(doc: &Renderer, args: &Value) -> Result<Value> {
    let page = opt_f64(args, "page", 0.0).max(0.0) as usize;
    if page >= doc.page_count() {
        bail!("There is no page {}.", page + 1);
    }
    let (w, h) = doc.page_size(page)?;
    let width = opt_f64(args, "width", 1200.0).clamp(64.0, 4000.0);
    let height = (width * h / w.max(1.0)).round().clamp(1.0, 12000.0);
    let image = doc.render_to(page, width.round() as u32, height as u32)?;
    let file = preview_file("page")?;
    image.write_png(&file)?;
    Ok(json!({ "image": file.to_string_lossy(), "width": image.width, "height": image.height, "scale": image.width as f64 / w.max(1.0) }))
}

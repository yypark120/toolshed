//! Compare PDFs: both files page by page as pictures, with what differs tinted red on the newer.

use super::viewer;
use crate::bitmap::Bitmap;
use crate::render::Renderer;
use rayon::prelude::*;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use toolshed_kit::{bail, json, opt_path, CustomUi, Ctx, Result, ToolDef, Ui, Value};

const DPI: f64 = 80.0;
const MAX_PAGES: usize = 300;
/// Differences are found and tinted in squares this many pixels wide.
const BLOCK: usize = 8;
/// How far apart a colour channel must be to count.
const THRESHOLD: u8 = 40;

pub fn def() -> ToolDef {
    ToolDef::new("compare-pdfs", ui).call(call)
}

fn ui() -> Ui {
    CustomUi::new("compare-pdfs").accepts(&["pdf"]).ui()
}

/// The picture at the top left of a white canvas of this size.
fn on_canvas(image: &Bitmap, width: usize, height: usize) -> Bitmap {
    let mut out = Bitmap { width: width as u32, height: height as u32, data: vec![255; width * height * 4] };
    let row = image.width as usize * 4;
    for y in 0..image.height as usize {
        out.data[y * width * 4..y * width * 4 + row].copy_from_slice(&image.data[y * row..(y + 1) * row]);
    }
    out
}

/// `new`, with the blocks that differ from `old` tinted red, and whether there were any.
pub fn difference(old: &Bitmap, new: &Bitmap) -> (Bitmap, bool) {
    let width = old.width.max(new.width) as usize;
    let height = old.height.max(new.height) as usize;
    let a = on_canvas(old, width, height);
    let mut b = on_canvas(new, width, height);
    let mut changed = false;
    for top in (0..height).step_by(BLOCK) {
        for left in (0..width).step_by(BLOCK) {
            let (right, bottom) = ((left + BLOCK).min(width), (top + BLOCK).min(height));
            let differs = (top..bottom).any(|y| {
                let span = (y * width + left) * 4..(y * width + right) * 4;
                a.data[span.clone()].iter().zip(&b.data[span]).any(|(p, q)| p.abs_diff(*q) > THRESHOLD)
            });
            if !differs {
                continue;
            }
            changed = true;
            for y in top..bottom {
                for pixel in b.data[(y * width + left) * 4..(y * width + right) * 4].chunks_exact_mut(4) {
                    // 30% of red (1, 0.1, 0.1) over what's there; the pixels are blue, green, red.
                    for (channel, tint) in pixel.iter_mut().zip([26u32, 26, 255]) {
                        *channel = ((*channel as u32 * 7 + tint * 3 + 5) / 10) as u8;
                    }
                }
            }
        }
    }
    (b, changed)
}

fn picture(image: &Bitmap) -> Result<String> {
    let file = viewer::preview_file("compare")?;
    image.write_png(&file)?;
    Ok(file.to_string_lossy().into_owned())
}

/// `{ old, new, changed }` for every page of either file.
pub fn compare(ctx: &Ctx, older: &Path, newer: &Path) -> Result<Vec<Value>> {
    let (a, b) = (Renderer::open(older)?, Renderer::open(newer)?);
    let (old_count, new_count) = (a.page_count(), b.page_count());
    let count = old_count.max(new_count);
    if count > MAX_PAGES {
        bail!("These are too long to compare (over {MAX_PAGES} pages).");
    }
    let done = AtomicUsize::new(0);
    (0..count)
        .into_par_iter()
        .map(|i| {
            ctx.check()?;
            let left = if i < old_count { Some(a.render(i, DPI)?) } else { None };
            let right = if i < new_count { Some(b.render(i, DPI)?) } else { None };
            let page = match (left, right) {
                (Some(left), Some(right)) => {
                    let (tinted, changed) = difference(&left, &right);
                    json!({ "old": picture(&left)?, "new": picture(&tinted)?, "changed": changed })
                }
                (left, right) => json!({
                    "old": left.map(|p| picture(&p)).transpose()?,
                    "new": right.map(|p| picture(&p)).transpose()?,
                    "changed": true,
                }),
            };
            ctx.progress((done.fetch_add(1, Ordering::Relaxed) + 1) as f64 / count as f64);
            Ok(page)
        })
        .collect()
}

fn call(ctx: &Ctx, action: &str, args: &Value) -> Result<Value> {
    if action != "compare" {
        bail!("Unknown action “{action}”.");
    }
    let (Some(old), Some(new)) = (opt_path(args, "old"), opt_path(args, "new")) else { bail!("Choose two PDFs first.") };
    Ok(json!({ "pages": compare(ctx, &old, &new)? }))
}

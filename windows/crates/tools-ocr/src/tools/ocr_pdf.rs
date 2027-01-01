//! Make PDF Searchable: an invisible text layer over scanned pages. The page's own content is left
//! exactly as it is, so links, bookmarks, form fields, rotation and crop are all kept.

use crate::engine::{self, Choice};
use crate::render::Renderer;
use crate::{pdf, searchable, textlayer};
use std::path::{Path, PathBuf};
use toolshed_kit::{ext, paths, Ctx, FilesUi, Opts, Result, ToolDef, Ui};

const DPI: f64 = 220.0;

pub fn def() -> ToolDef {
    ToolDef::new("ocr-pdf", ui).each(run)
}

fn ui() -> Ui {
    FilesUi::new(ext::PDF, "Make Searchable")
        .options(engine::fields())
        .note("Adds an invisible text layer to scanned pages so you can search, select and copy. Pages that already have text are left as they are.")
        .ui()
}

fn run(ctx: &Ctx, input: &Path, opts: &Opts) -> Result<PathBuf> {
    let choice = Choice::from_opts(opts);
    let mut doc = pdf::open(input)?;
    let pages: Vec<_> = doc.get_pages().into_values().collect();
    let needs: Vec<bool> = pages.iter().map(|&p| textlayer::page_text(&doc, p).text.trim().chars().count() <= 20).collect();
    let out = paths::beside(input, " searchable", None);
    if !needs.contains(&true) {
        // Nothing to add, so keep the file exactly as it is.
        std::fs::write(&out, std::fs::read(input)?)?;
        return Ok(out);
    }
    let total = needs.iter().filter(|n| **n).count();
    // The first use downloads the models; show that as the start of the bar.
    choice.prepare(&ctx.slice(0.0, 0.05))?;
    let renderer = Renderer::open(input)?;
    let font = searchable::font(&mut doc);
    let mut done = 0;
    for (index, &page) in pages.iter().enumerate() {
        ctx.check()?;
        if !needs[index] {
            continue;
        }
        let image = renderer.render(index, DPI)?;
        let found = choice.read(ctx, &image)?;
        let (width, _) = renderer.page_size(index)?;
        searchable::add(&mut doc, page, font, &found, image.width as f64 / width.max(1.0))?;
        done += 1;
        ctx.progress(0.05 + 0.9 * done as f64 / total as f64);
    }
    ctx.check()?;
    pdf::save(&mut doc, &out)?;
    Ok(out)
}

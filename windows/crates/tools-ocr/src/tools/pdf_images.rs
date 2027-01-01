//! PDF to Images: every page as a PNG or JPEG, rendered and encoded in parallel.

use crate::render::Renderer;
use rayon::prelude::*;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use toolshed_kit::{ext, opt_f64, opt_str, paths, Ctx, Field, FilesUi, Opts, Result, ToolDef, Ui};

pub fn def() -> ToolDef {
    ToolDef::new("pdf-to-images", ui).each(run)
}

fn ui() -> Ui {
    FilesUi::new(ext::PDF, "Export Pages")
        .options(vec![
            Field::segmented("format", "Format", &[("png", "PNG"), ("jpeg", "JPEG")], "png"),
            Field::slider("dpi", "Resolution", 72.0, 300.0, 1.0, 150.0, "DPI"),
        ])
        .ui()
}

fn run(ctx: &Ctx, input: &Path, opts: &Opts) -> Result<PathBuf> {
    let dpi = opt_f64(opts, "dpi", 150.0).clamp(72.0, 300.0);
    let jpeg = opt_str(opts, "format") == "jpeg";
    let doc = Renderer::open(input)?;
    let pages = doc.page_count();
    if pages == 0 {
        toolshed_kit::bail!("This PDF has no pages.");
    }
    let folder = paths::folder_beside(input, " pages")?;
    let base = input.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let done = AtomicUsize::new(0);
    // A page's working memory grows with the square of the DPI; a few at a time is as fast as
    // the renderer goes and keeps a big document from filling memory.
    let workers = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).min(8);
    let result = rayon::ThreadPoolBuilder::new().num_threads(workers).build().map_err(Into::into).and_then(|pool| {
        pool.install(|| {
            (0..pages).into_par_iter().try_for_each(|i| -> Result<()> {
                ctx.check()?;
                let image = doc.render(i, dpi)?;
                let out = folder.join(format!("{base} {}.{}", i + 1, if jpeg { "jpeg" } else { "png" }));
                if jpeg {
                    image.write_jpeg(&out, 90)?;
                } else {
                    image.write_png(&out)?;
                }
                ctx.progress((done.fetch_add(1, Ordering::Relaxed) + 1) as f64 / pages as f64);
                Ok(())
            })
        })
    });
    match result {
        Ok(()) => Ok(folder),
        Err(e) => {
            // The folder is new and holds only what was just written.
            let _ = std::fs::remove_dir_all(&folder);
            Err(e)
        }
    }
}

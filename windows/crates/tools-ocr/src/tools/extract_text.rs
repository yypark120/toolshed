//! Extract Text: the words in pictures and PDFs. A PDF page's own text is used when it has any;
//! scanned pages are recognized.

use crate::engine::{self, Choice};
use crate::render::Renderer;
use crate::{pdf, textlayer};
use std::path::Path;
use toolshed_kit::{ext, paths, Ctx, FilesUi, Opts, Report, Result, ToolDef, Ui};

const DPI: f64 = 200.0;

pub fn def() -> ToolDef {
    ToolDef::new("extract-text", ui).inspect(run)
}

fn ui() -> Ui {
    FilesUi::new(&ext::join(&[ext::IMAGE, ext::PDF]), "Extract Text").inspect().options(engine::fields()).ui()
}

/// The text of a file, as the tool shows it.
pub fn text_of(ctx: &Ctx, input: &Path, choice: &Choice) -> Result<String> {
    if paths::extension(input) != "pdf" {
        choice.prepare(ctx)?;
        return Ok(choice.read_file(ctx, input)?.text());
    }
    let renderer = Renderer::open(input)?;
    // A file too damaged to take apart can often still be rendered and recognized.
    let doc = pdf::open(input).ok();
    let ids: Vec<_> = doc.as_ref().map(|d| d.get_pages().into_values().collect()).unwrap_or_default();
    let count = renderer.page_count();
    let mut pages = Vec::with_capacity(count);
    for i in 0..count {
        ctx.check()?;
        let own = match (&doc, ids.get(i)) {
            (Some(d), Some(&id)) => textlayer::page_text(d, id).text,
            _ => String::new(),
        };
        if own.trim().chars().count() > 20 {
            pages.push(own);
        } else {
            choice.prepare(ctx)?;
            let recognized = choice.read(ctx, &renderer.render(i, DPI)?)?.text();
            // A page with a few characters of real text and nothing to recognize keeps them.
            pages.push(if recognized.is_empty() { own } else { recognized });
        }
        ctx.progress((i + 1) as f64 / count as f64);
    }
    Ok(pages.join("\n\n"))
}

fn run(ctx: &Ctx, input: &Path, opts: &Opts) -> Result<Report> {
    let text = text_of(ctx, input, &Choice::from_opts(opts))?;
    if text.trim().is_empty() {
        return Ok(Report::rows(vec![("Result", "No text found.".to_string())]));
    }
    Ok(Report::text(text))
}

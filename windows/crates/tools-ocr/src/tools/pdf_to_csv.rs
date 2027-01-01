//! PDF to CSV: the tables on every page in one spreadsheet file. A page's own text is used when
//! it has any; scanned pages are recognized. Finding the tables is in [`crate::tables`].

use crate::engine::{Choice, Engine};
use crate::render::Renderer;
use crate::tables::{self, Word};
use crate::textlayer::{self, PageText};
use crate::pdf;
use rayon::prelude::*;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use toolshed_kit::{bail, ext, paths, Ctx, FilesUi, Opts, Preview, Result, ToolDef, Ui};

/// For the ruling lines.
const LINE_DPI: f64 = 144.0;
/// For recognizing a scan.
const OCR_DPI: f64 = 200.0;

pub fn def() -> ToolDef {
    ToolDef::new("pdf-to-csv", ui).each(run)
}

fn ui() -> Ui {
    FilesUi::new(ext::PDF, "Export Tables")
        .preview(Preview::None)
        .note("Finds the tables on each page, scanned pages included. Check the numbers before you rely on them.")
        .ui()
}

/// The words of a page's own text: characters joined up to the next space or gap.
fn words_of(page: &PageText) -> Vec<Word> {
    struct Glyph<'a> {
        text: &'a str,
        spaced: bool,
        x0: f64,
        y0: f64,
        x1: f64,
        y1: f64,
    }
    let mut glyphs = Vec::with_capacity(page.boxes.len());
    let (mut end, mut spaced) = (0usize, false);
    for &(at, len, r) in &page.boxes {
        spaced |= page.text.get(end..at).is_some_and(|between| between.chars().any(char::is_whitespace));
        end = at + len;
        let text = &page.text[at..at + len];
        if text.trim().is_empty() {
            spaced = true;
            continue;
        }
        glyphs.push(Glyph { text, spaced, x0: r.x, y0: r.y, x1: r.x + r.w, y1: r.y + r.h });
        spaced = false;
    }
    // Lines top to bottom, then left to right, whatever order the file draws them in.
    glyphs.sort_by(|a, b| (a.y0 + a.y1).total_cmp(&(b.y0 + b.y1)));
    let mut lines: Vec<Vec<Glyph>> = Vec::new();
    for g in glyphs {
        match lines.last_mut() {
            Some(line) if ((g.y0 + g.y1) - (line[0].y0 + line[0].y1)).abs() < (g.y1 - g.y0).min(line[0].y1 - line[0].y0) => line.push(g),
            _ => lines.push(vec![g]),
        }
    }
    let mut words: Vec<Word> = Vec::new();
    for mut line in lines {
        line.sort_by(|a, b| a.x0.total_cmp(&b.x0));
        let mut current: Option<Word> = None;
        let mut last: Option<(&str, f64)> = None;
        for g in line {
            // Fake bold draws a character twice in the same place.
            if last.is_some_and(|(text, x)| text == g.text && (g.x0 - x).abs() < 0.6) {
                continue;
            }
            last = Some((g.text, g.x0));
            match current.as_mut() {
                Some(word) if !g.spaced && g.x0 - word.x1 <= (g.y1 - g.y0) * 0.17 => {
                    word.text.push_str(g.text);
                    word.x1 = word.x1.max(g.x1);
                    word.y0 = word.y0.min(g.y0);
                    word.y1 = word.y1.max(g.y1);
                }
                _ => {
                    words.extend(current.take());
                    current = Some(Word { text: g.text.to_string(), x0: g.x0, y0: g.y0, x1: g.x1, y1: g.y1 });
                }
            }
        }
        words.extend(current);
    }
    words
}

/// How much to shrink a page's measurements. The table finder works in points of an ordinary
/// page; a page made from a photo or a scan can be thousands of points wide.
fn shrink(renderer: &Renderer, index: usize) -> Result<f64> {
    let (w, h) = renderer.page_size(index)?;
    Ok((1000.0 / w.max(h).max(1.0)).min(1.0))
}

fn recognized_words(ctx: &Ctx, renderer: &Renderer, index: usize, choice: &Choice) -> Result<Vec<Word>> {
    let shrink = shrink(renderer, index)?;
    let image = renderer.render(index, OCR_DPI * shrink)?;
    // Pixels per shrunk point.
    let scale = image.width as f64 / (renderer.page_size(index)?.0 * shrink).max(1.0);
    let found = choice.read(ctx, &image)?;
    let mut words = Vec::new();
    for line in found.lines {
        let mut line: Vec<Word> = line.words.into_iter().map(|w| Word { text: w.text, x0: w.x, y0: w.y, x1: w.x + w.w, y1: w.y + w.h }).collect();
        tables::snap_to_ink(&image, &mut line);
        words.extend(line.into_iter().map(|w| Word { text: w.text, x0: w.x0 / scale, y0: w.y0 / scale, x1: w.x1 / scale, y1: w.y1 / scale }));
    }
    Ok(words)
}

fn run(ctx: &Ctx, input: &Path, _opts: &Opts) -> Result<PathBuf> {
    let renderer = Renderer::open(input)?;
    // A file too damaged to take apart can often still be rendered and recognized.
    let doc = pdf::open(input).ok();
    let ids: Vec<_> = doc.as_ref().map(|d| d.get_pages().into_values().collect()).unwrap_or_default();
    let count = renderer.page_count();

    let own: Vec<PageText> = (0..count)
        .into_par_iter()
        .map(|i| match (&doc, ids.get(i)) {
            (Some(d), Some(&id)) => textlayer::page_text(d, id),
            _ => PageText::default(),
        })
        .collect();
    let scanned: Vec<bool> = own.iter().map(|p| p.letters() <= 20).collect();

    // The models are only needed (and downloaded) for a document with scanned pages.
    let mut choice = Choice::default();
    if scanned.contains(&true) {
        if let Err(e) = choice.prepare(&ctx.slice(0.0, 0.1)) {
            if e.cancelled {
                return Err(e);
            }
            choice.engine = Engine::Windows;
        }
    }

    let done = AtomicUsize::new(0);
    let found: Vec<Vec<Vec<Vec<String>>>> = (0..count)
        .into_par_iter()
        .map(|i| {
            ctx.check()?;
            let shrink = shrink(&renderer, i)?;
            let own_words = || {
                let mut words = words_of(&own[i]);
                for w in &mut words {
                    (w.x0, w.y0, w.x1, w.y1) = (w.x0 * shrink, w.y0 * shrink, w.x1 * shrink, w.y1 * shrink);
                }
                words
            };
            let words = if scanned[i] {
                let mut words = recognized_words(ctx, &renderer, i, &choice)?;
                // Nothing to recognize: keep what little text the page has.
                if words.is_empty() {
                    words = own_words();
                }
                words
            } else {
                own_words()
            };
            let tables = if words.is_empty() {
                Vec::new()
            } else {
                let image = renderer.render(i, LINE_DPI * shrink)?;
                let scale = image.width as f64 / (renderer.page_size(i)?.0 * shrink).max(1.0);
                tables::find(words, &tables::edges(&image, scale))
            };
            ctx.progress(0.1 + 0.9 * (done.fetch_add(1, Ordering::Relaxed) + 1) as f64 / count.max(1) as f64);
            Ok(tables)
        })
        .collect::<Result<_>>()?;

    let all: Vec<String> = found.iter().flatten().map(|t| tables::csv(t)).collect();
    if all.is_empty() {
        bail!("No tables were found.");
    }
    ctx.check()?;
    let out = paths::beside(input, "", Some("csv"));
    // One file, with a blank line between tables. The marker at the start is how Excel knows it's UTF-8.
    std::fs::write(&out, format!("\u{FEFF}{}", all.join("\r\n")))?;
    Ok(out)
}

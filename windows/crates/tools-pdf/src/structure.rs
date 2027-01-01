//! Merge, split, delete/extract pages, images to PDF, crop and passwords.

use crate::images;
use crate::pdf::{self, Pdf, Pick, Rect};
use crate::render::Renderer;
use lopdf::encryption::crypt_filters::{Aes256CryptFilter, CryptFilter};
use lopdf::{Dictionary, Document, EncryptionState, EncryptionVersion, Object, Permissions, Stream, StringFormat};
use rayon::prelude::*;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use toolshed_kit::{bail, err, json, opt_f64, opt_i64, opt_str, paths, Ctx, Opts, Result, Value};

fn folder_of(path: &Path) -> PathBuf {
    path.parent().map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from("."))
}

fn stem(path: &Path) -> String {
    path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Names the file in errors from a run over several files.
fn open_named(path: &Path, several: bool) -> Result<Pdf> {
    pdf::open(path, None).map_err(|e| if several { err!("{}: {}", paths::name(path), e.message) } else { e })
}

pub fn merge(ctx: &Ctx, files: &[PathBuf], _opts: &Opts) -> Result<PathBuf> {
    if files.is_empty() {
        bail!("Add some PDFs first.");
    }
    let mut sources = Vec::with_capacity(files.len());
    for (i, file) in files.iter().enumerate() {
        ctx.check()?;
        sources.push(open_named(file, files.len() > 1)?);
        ctx.progress((i + 1) as f64 / (files.len() + 1) as f64);
    }
    let picks: Vec<Pick> = sources
        .iter()
        .enumerate()
        .flat_map(|(src, doc)| (0..doc.page_count()).map(move |page| Pick { src, page, turn: 0 }))
        .collect();
    let modern = sources.iter().any(|s| s.modern);
    let mut merged = pdf::assemble(&mut sources, &picks, true)?;
    ctx.check()?;
    let out = paths::named("Merged", &folder_of(&files[0]), "pdf");
    pdf::save(&mut merged, &out, modern)?;
    Ok(out)
}

pub fn split(ctx: &Ctx, file: &Path, opts: &Opts) -> Result<PathBuf> {
    let every = opt_i64(opts, "every", 1).clamp(1, 500) as usize;
    let mut sources = [pdf::open(file, None)?];
    let count = sources[0].page_count();
    let modern = sources[0].modern;
    let folder = paths::folder_beside(file, " split")?;
    let base = stem(file);
    let result = (|| -> Result<()> {
        for (n, start) in (0..count).step_by(every).enumerate() {
            ctx.check()?;
            let picks: Vec<Pick> = (start..(start + every).min(count)).map(|page| Pick { src: 0, page, turn: 0 }).collect();
            let mut part = pdf::assemble(&mut sources, &picks, false)?;
            pdf::save(&mut part, &folder.join(format!("{base} part {}.pdf", n + 1)), modern)?;
            ctx.progress((start + picks.len()) as f64 / count.max(1) as f64);
        }
        Ok(())
    })();
    if let Err(e) = result {
        let _ = std::fs::remove_dir_all(&folder);
        return Err(e);
    }
    Ok(folder)
}

fn page_range(ctx: &Ctx, file: &Path, opts: &Opts, delete: bool) -> Result<PathBuf> {
    let mut sources = [pdf::open(file, None)?];
    let count = sources[0].page_count();
    let picked = pdf::parse_ranges(opt_str(opts, "pages"), count)?;
    let keep: Vec<usize> = if delete {
        let gone: std::collections::HashSet<usize> = picked.into_iter().collect();
        (0..count).filter(|i| !gone.contains(i)).collect()
    } else {
        picked
    };
    if keep.is_empty() {
        bail!("That would leave no pages.");
    }
    let modern = sources[0].modern;
    let picks: Vec<Pick> = keep.into_iter().map(|page| Pick { src: 0, page, turn: 0 }).collect();
    ctx.check()?;
    let mut result = pdf::assemble(&mut sources, &picks, false)?;
    let out = paths::beside(file, if delete { " edited" } else { " extract" }, None);
    pdf::save(&mut result, &out, modern)?;
    Ok(out)
}

/// What the Delete and Extract pages ask before a run: how many pages the PDF has.
pub fn page_count(_ctx: &Ctx, action: &str, args: &Value) -> Result<Value> {
    if action != "count" {
        bail!("Unknown action: {action}");
    }
    let path = opt_str(args, "path");
    if path.is_empty() {
        bail!("Choose a PDF first.");
    }
    Ok(json!({ "count": pdf::open(Path::new(path), None)?.page_count() }))
}

pub fn delete_pages(ctx: &Ctx, file: &Path, opts: &Opts) -> Result<PathBuf> {
    page_range(ctx, file, opts, true)
}

pub fn extract_pages(ctx: &Ctx, file: &Path, opts: &Opts) -> Result<PathBuf> {
    page_range(ctx, file, opts, false)
}

/// The largest page side the PDF format allows.
const MAX_SIDE: f64 = 14_400.0;

pub fn images_to_pdf(ctx: &Ctx, files: &[PathBuf], _opts: &Opts) -> Result<PathBuf> {
    if files.is_empty() {
        bail!("Add some images first.");
    }
    let done = Arc::new(AtomicUsize::new(0));
    let prepared: Vec<images::XImage> = files
        .par_iter()
        .map(|file| {
            ctx.check()?;
            let image = images::prepare(file)?;
            let n = done.fetch_add(1, Ordering::Relaxed) + 1;
            ctx.progress(n as f64 / (files.len() + 1) as f64);
            Ok(image)
        })
        .collect::<Result<Vec<_>>>()?;
    ctx.check()?;

    let mut doc = Document::with_version("1.7");
    let tree = doc.new_object_id();
    let mut kids = Vec::with_capacity(prepared.len());
    for image in prepared {
        // One page per image, a point per pixel, as the Mac app makes them.
        let (w, h) = image.shown_size();
        let scale = (MAX_SIDE / w.max(h)).min(1.0);
        let (w, h) = (w * scale, h * scale);
        let mut ops = String::from("q\n");
        crate::stamp::cm(&mut ops, image.matrix(w, h));
        ops.push_str("/Im Do\nQ\n");
        let image = image.add_to(&mut doc);
        let content = doc.add_object(Stream::new(Dictionary::new(), ops.into_bytes()));
        let mut objects = Dictionary::new();
        objects.set("Im", Object::Reference(image));
        let mut resources = Dictionary::new();
        resources.set("XObject", Object::Dictionary(objects));
        let mut page = Dictionary::new();
        page.set("Type", "Page");
        page.set("Parent", Object::Reference(tree));
        page.set("MediaBox", pdf::rect_object([0.0, 0.0, w, h]));
        page.set("Resources", Object::Dictionary(resources));
        page.set("Contents", Object::Reference(content));
        kids.push(Object::Reference(doc.add_object(page)));
    }
    let mut pages = Dictionary::new();
    pages.set("Type", "Pages");
    pages.set("Count", kids.len() as i64);
    pages.set("Kids", Object::Array(kids));
    doc.set_object(tree, pages);
    let mut catalog = Dictionary::new();
    catalog.set("Type", "Catalog");
    catalog.set("Pages", Object::Reference(tree));
    let catalog = doc.add_object(catalog);
    doc.trailer.set("Root", Object::Reference(catalog));

    let name = if files.len() == 1 { stem(&files[0]) } else { "Images".into() };
    let out = paths::named(&name, &folder_of(&files[0]), "pdf");
    pdf::save(&mut doc, &out, false)?;
    Ok(out)
}

/// The box around everything on a page that isn't (nearly) white, in the page's own coordinates.
fn content_bounds(renderer: &Renderer, index: usize, media: Rect) -> Result<Option<Rect>> {
    let (mw, mh) = (media[2] - media[0], media[3] - media[1]);
    // One pixel per point, as on the Mac; very large pages are drawn a little coarser.
    let scale = (6000.0 / mw.max(mh)).min(1.0);
    let w = ((mw * scale) as u32).max(1);
    let h = ((mh * scale) as u32).max(1);
    let bmp = renderer.render(index as u32, w, h, true)?;
    let gray = image::load_from_memory_with_format(&bmp, image::ImageFormat::Bmp)?.into_luma8();
    let (w, h) = (gray.width() as usize, gray.height() as usize);
    let (mut min_x, mut min_y, mut max_x, mut max_y) = (w, h, 0, 0);
    let mut found = false;
    for (row, line) in gray.as_raw().chunks_exact(w).enumerate() {
        let Some(first) = line.iter().position(|&v| v < 235) else { continue };
        let last = line.iter().rposition(|&v| v < 235).unwrap_or(first);
        found = true;
        min_x = min_x.min(first);
        max_x = max_x.max(last);
        min_y = min_y.min(row);
        max_y = row;
    }
    if !found {
        return Ok(None);
    }
    let (sx, sy) = (mw / w as f64, mh / h as f64);
    // Bitmap rows run top-down; flip to PDF's bottom-up space.
    Ok(Some([
        media[0] + min_x as f64 * sx,
        media[1] + (h - 1 - max_y) as f64 * sy,
        media[0] + (max_x + 1) as f64 * sx,
        media[1] + (h - min_y) as f64 * sy,
    ]))
}

/// Windows' renderer set to show each page whole: no crop, no rotation, no annotations.
fn bare_renderer(source: &Pdf) -> Result<Renderer> {
    let mut copy = source.doc.clone();
    for (i, id) in source.pages.iter().enumerate() {
        let media = source.media_box(i);
        if let Ok(page) = copy.get_dictionary_mut(*id) {
            page.set("Rotate", 0);
            page.set("CropBox", pdf::rect_object(media));
            page.remove(b"Annots");
        }
    }
    let mut bytes = Vec::new();
    copy.save_to(&mut bytes).map_err(|e| err!("Couldn't read the pages: {e}"))?;
    Renderer::load(&bytes, None)
}

pub fn crop(ctx: &Ctx, file: &Path, opts: &Opts) -> Result<PathBuf> {
    let auto = opt_str(opts, "mode") != "fixed";
    let padding = opt_f64(opts, "padding", 12.0).clamp(0.0, 72.0);
    let margin = opt_f64(opts, "margin", 36.0).clamp(0.0, 144.0);
    let mut source = pdf::open(file, None)?;
    let renderer = if auto { Some(bare_renderer(&source)?) } else { None };
    // Looking at the pages is the slow part, and they can be looked at independently.
    let count = source.page_count();
    let found: Vec<Option<Rect>> = match &renderer {
        Some(renderer) => {
            let media: Vec<Rect> = (0..count).map(|i| source.media_box(i)).collect();
            let done = AtomicUsize::new(0);
            media
                .par_iter()
                .enumerate()
                .map(|(i, media)| {
                    ctx.check()?;
                    let bounds = content_bounds(renderer, i, *media)?;
                    ctx.progress((done.fetch_add(1, Ordering::Relaxed) + 1) as f64 / count as f64);
                    Ok(bounds)
                })
                .collect::<Result<_>>()?
        }
        None => Vec::new(),
    };
    let mut cropped = 0;
    for i in 0..count {
        ctx.check()?;
        let media = source.media_box(i);
        let rect = match &renderer {
            Some(_) => {
                // A blank page has nothing to trim to, so it keeps its size.
                let Some(c) = found[i] else { continue };
                [
                    (c[0] - padding).max(media[0]),
                    (c[1] - padding).max(media[1]),
                    (c[2] + padding).min(media[2]),
                    (c[3] + padding).min(media[3]),
                ]
            }
            None => [media[0] + margin, media[1] + margin, media[2] - margin, media[3] - margin],
        };
        let current = source.crop_box(i);
        if rect[2] - rect[0] > 20.0 && rect[3] - rect[1] > 20.0 && rect.iter().zip(current).any(|(a, b)| (a - b).abs() > 0.01) {
            let id = source.pages[i];
            if let Ok(page) = source.doc.get_dictionary_mut(id) {
                page.set("CropBox", pdf::rect_object(rect));
                cropped += 1;
            }
        }
    }
    if cropped == 0 {
        bail!(
            "{}",
            if auto { "There are no white margins to trim." } else { "Those margins are too big for this page, or it's already cropped that way." }
        );
    }
    let out = paths::beside(file, " cropped", None);
    pdf::save(&mut source.doc, &out, source.modern)?;
    Ok(out)
}

fn random<const N: usize>() -> Result<[u8; N]> {
    let mut bytes = [0; N];
    getrandom::fill(&mut bytes).map_err(|e| err!("Couldn't get random numbers: {e}"))?;
    Ok(bytes)
}

/// AES-256, the strongest of the PDF standard's ciphers (what the Mac app's output uses too).
fn encrypt(doc: &mut Document, password: &str) -> Result<()> {
    if doc.version.as_str() < "1.7" {
        doc.version = "1.7".into();
    }
    if !matches!(doc.trailer.get(b"ID"), Ok(Object::Array(_))) {
        let id = Object::String(random::<16>()?.to_vec(), StringFormat::Hexadecimal);
        doc.trailer.set("ID", Object::Array(vec![id.clone(), id]));
    }
    let filter: Arc<dyn CryptFilter> = Arc::new(Aes256CryptFilter);
    let key = random::<32>()?;
    let state = EncryptionState::try_from(EncryptionVersion::V5 {
        encrypt_metadata: true,
        crypt_filters: BTreeMap::from([(b"StdCF".to_vec(), filter)]),
        file_encryption_key: &key,
        stream_filter: b"StdCF".to_vec(),
        string_filter: b"StdCF".to_vec(),
        owner_password: password,
        user_password: password,
        permissions: Permissions::all(),
    })
    .map_err(|e| err!("Couldn't use that password: {e}"))?;
    doc.encrypt(&state).map_err(|e| err!("Couldn't protect the PDF: {e}"))
}

pub fn add_password(ctx: &Ctx, file: &Path, opts: &Opts) -> Result<PathBuf> {
    let password = opt_str(opts, "password");
    if password.is_empty() || password != opt_str(opts, "confirm") {
        bail!("Enter matching passwords.");
    }
    let mut source = pdf::open(file, None)?;
    ctx.check()?;
    encrypt(&mut source.doc, password)?;
    let out = paths::beside(file, " protected", None);
    pdf::save(&mut source.doc, &out, false)?;
    Ok(out)
}

pub fn remove_password(ctx: &Ctx, file: &Path, opts: &Opts) -> Result<PathBuf> {
    // Opening with the password decrypts the whole file; saving it writes it without encryption.
    let mut source = pdf::open(file, Some(opt_str(opts, "password")))?;
    ctx.check()?;
    source.doc.encryption_state = None;
    let out = paths::beside(file, " unlocked", None);
    pdf::save(&mut source.doc, &out, source.modern)?;
    Ok(out)
}

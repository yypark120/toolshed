//! Compress PDF without any other program: pictures are scaled down to the resolution the level
//! asks for and stored again, duplicates are merged, and leftovers are dropped. Text, fonts,
//! drawings, links and the page structure are not touched. Ghostscript, when installed, is an
//! option for files whose weight is somewhere else (whole embedded fonts above all).

use crate::pdf::{self, deref, Pdf};
use flate2::write::ZlibEncoder;
use flate2::Compression;
use image::{DynamicImage, GrayImage, ImageFormat, RgbImage};
use lopdf::content::Content;
use lopdf::{Dictionary, Document, Object, ObjectId, Stream};
use rayon::prelude::*;
use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use toolshed_kit::{bail, err, opt_bool, opt_str, paths, pkg, shell, Ctx, Opts, Result};

#[derive(Clone, Copy)]
struct Level {
    /// Ghostscript's name for it, and the Mac app's.
    setting: &'static str,
    dpi: f64,
    quality: u8,
    /// Store JPEG pictures again at `quality` even when they are not scaled down.
    rewrite_jpeg: bool,
}

fn level(opts: &Opts) -> Level {
    match opt_str(opts, "level") {
        "strong" => Level { setting: "/screen", dpi: 72.0, quality: 60, rewrite_jpeg: true },
        "light" => Level { setting: "/printer", dpi: 300.0, quality: 85, rewrite_jpeg: false },
        _ => Level { setting: "/ebook", dpi: 150.0, quality: 70, rewrite_jpeg: true },
    }
}

/// A picture is scaled down only when it has this much more resolution than asked (as Ghostscript).
const THRESHOLD: f64 = 1.5;
/// Never decode a picture bigger than this many bytes.
const MAX_SAMPLES: usize = 512 << 20;

pub fn compress(ctx: &Ctx, file: &Path, opts: &Opts) -> Result<PathBuf> {
    let level = level(opts);
    let bytes = std::fs::read(file).map_err(|_| err!("Can't open this PDF."))?;
    let size = |p: &Path| std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);
    let out = paths::beside(file, " compressed", None);
    if opt_bool(opts, "ghostscript") {
        ghostscript(ctx, file, &bytes, level, &out)?;
    } else {
        let mut source = pdf::open_bytes(&bytes, None)?;
        shrink(ctx, &mut source, level)?;
        ctx.check()?;
        source.doc.encryption_state = None;
        pdf::save(&mut source.doc, &out, true)?;
    }
    if size(&out) >= bytes.len() as u64 {
        let _ = std::fs::remove_file(&out);
        bail!("Already as small as it gets: compressing made it bigger, so nothing was saved.");
    }
    Ok(out)
}

/// The Mac app's Ghostscript run, argument for argument.
fn ghostscript(ctx: &Ctx, file: &Path, bytes: &[u8], level: Level, out: &Path) -> Result<()> {
    let Some(gs) = pkg::find("ghostscript") else {
        bail!("Ghostscript isn't installed. Turn off “Use Ghostscript” to compress without it.");
    };
    // Ghostscript can't tell us about a locked file: it may "succeed" with blank pages.
    if bytes.windows(8).any(|w| w == b"/Encrypt") {
        pdf::open_bytes(bytes, None)?;
    }
    // Ghostscript reads "%" in the output name as a page number.
    let output = format!("-sOutputFile={}", out.to_string_lossy().replace('%', "%%"));
    let mut input = file.to_string_lossy().into_owned();
    if input.starts_with('-') || input.starts_with('@') {
        input = format!(".\\{input}");
    }
    let settings = format!("-dPDFSETTINGS={}", level.setting);
    let args = ["-sDEVICE=pdfwrite", "-dCompatibilityLevel=1.6", &settings, "-dNOPAUSE", "-dBATCH", "-dQUIET", "-dDetectDuplicateImages=true", &output, &input];
    let run = shell::capture(ctx, &gs, &args, shell::Options { allow_failure: true, ..Default::default() });
    let failed = |e| {
        let _ = std::fs::remove_file(out);
        e
    };
    let run = run.map_err(failed)?;
    if run.status != 0 || std::fs::metadata(out).map(|m| m.len()).unwrap_or(0) == 0 {
        let _ = std::fs::remove_file(out);
        let said = format!("{}\n{}", run.text(), run.stderr);
        let lines: Vec<&str> = said.lines().filter(|l| !l.trim().is_empty()).collect();
        let tail = lines[lines.len().saturating_sub(4)..].join("\n");
        bail!("Ghostscript couldn't compress this PDF.\n{tail}");
    }
    Ok(())
}

// MARK: The built-in compressor

fn shrink(ctx: &Ctx, source: &mut Pdf, level: Level) -> Result<()> {
    strip(&mut source.doc);
    let placed = placements(ctx, source)?;
    let jobs = pictures(&source.doc, &placed);
    let done = AtomicUsize::new(0);
    let total = jobs.len().max(1);
    let doc = &source.doc;
    let smaller: Vec<(ObjectId, Stream)> = jobs
        .par_iter()
        .map(|job| {
            ctx.check()?;
            let new = recompress(doc, job, level);
            ctx.progress((done.fetch_add(1, Ordering::Relaxed) + 1) as f64 / total as f64 * 0.85);
            Ok(new.map(|stream| (job.id, stream)))
        })
        .collect::<Result<Vec<_>>>()?
        .into_iter()
        .flatten()
        .collect();
    for (id, stream) in smaller {
        source.doc.objects.insert(id, Object::Stream(stream));
    }
    ctx.check()?;
    deflate(&mut source.doc);
    // Twice: pictures that differ only in which copy of a mask they use match the second time.
    merge_duplicates(&mut source.doc);
    merge_duplicates(&mut source.doc);
    source.doc.prune_objects();
    ctx.progress(0.95);
    Ok(())
}

/// Page thumbnails and editing programs' private copies of the artwork.
fn strip(doc: &mut Document) {
    for object in doc.objects.values_mut() {
        if let Object::Dictionary(dict) = object {
            if dict.has_type(b"Page") || dict.has_type(b"Catalog") {
                dict.remove(b"Thumb");
                dict.remove(b"PieceInfo");
            }
        }
    }
}

type Matrix = [f64; 6];

fn then(m: Matrix, n: Matrix) -> Matrix {
    [
        m[0] * n[0] + m[1] * n[2],
        m[0] * n[1] + m[1] * n[3],
        m[2] * n[0] + m[3] * n[2],
        m[2] * n[1] + m[3] * n[3],
        m[4] * n[0] + m[5] * n[2] + n[4],
        m[4] * n[1] + m[5] * n[3] + n[5],
    ]
}

fn matrix(doc: &Document, values: &[Object]) -> Option<Matrix> {
    let v: Vec<f64> = values.iter().filter_map(|o| pdf::number(doc, o)).collect();
    v.try_into().ok()
}

fn dictionary<'a>(doc: &'a Document, dict: &'a Dictionary, key: &[u8]) -> Option<&'a Dictionary> {
    match deref(doc, dict.get(key).ok()?) {
        Object::Dictionary(found) => Some(found),
        _ => None,
    }
}

/// The largest size, in points, at which each picture is drawn on any page.
fn placements(ctx: &Ctx, source: &Pdf) -> Result<HashMap<ObjectId, (f64, f64)>> {
    let doc = &source.doc;
    let mut placed = HashMap::new();
    for &page in &source.pages {
        ctx.check()?;
        let Ok(dict) = doc.get_dictionary(page) else { continue };
        let unit = dict.get(b"UserUnit").ok().and_then(|o| pdf::number(doc, o)).filter(|u| *u > 0.0).unwrap_or(1.0);
        let Some(resources) = dictionary(doc, dict, b"Resources") else { continue };
        // The page's content may be split anywhere between streams, so read it as one.
        let contents = dict.get(b"Contents").ok().map(|o| deref(doc, o));
        let parts: Vec<&Object> = match contents {
            Some(Object::Array(items)) => items.iter().map(|o| deref(doc, o)).collect(),
            Some(other) => vec![other],
            None => continue,
        };
        let mut data = Vec::new();
        for part in parts {
            let Object::Stream(stream) = part else { continue };
            let Ok(bytes) = stream.decompressed_content_with_limit(MAX_SAMPLES) else { continue };
            data.extend(bytes);
            data.push(b'\n');
        }
        walk(doc, &data, resources, [unit, 0.0, 0.0, unit, 0.0, 0.0], &mut Vec::new(), &mut placed);
    }
    Ok(placed)
}

/// Follows a content stream (and the forms it draws), noting how big each picture comes out.
fn walk(doc: &Document, data: &[u8], resources: &Dictionary, start: Matrix, inside: &mut Vec<ObjectId>, placed: &mut HashMap<ObjectId, (f64, f64)>) {
    let Ok(content) = Content::decode(data) else { return };
    let objects = dictionary(doc, resources, b"XObject");
    let mut current = start;
    let mut saved = Vec::new();
    for operation in content.operations {
        match operation.operator.as_str() {
            "q" => saved.push(current),
            "Q" => current = saved.pop().unwrap_or(start),
            "cm" => {
                if let Some(m) = matrix(doc, &operation.operands) {
                    current = then(m, current);
                }
            }
            "Do" => {
                let Some(Object::Name(name)) = operation.operands.first() else { continue };
                let Some(id) = objects.and_then(|o| o.get(name).ok()).and_then(|o| o.as_reference().ok()) else { continue };
                let Some(Object::Stream(stream)) = doc.objects.get(&id) else { continue };
                match stream.dict.get(b"Subtype").and_then(Object::as_name) {
                    Ok(b"Image") => {
                        // A picture fills the unit square, so the matrix's columns are its sides.
                        let (w, h) = (current[0].hypot(current[1]), current[2].hypot(current[3]));
                        let entry = placed.entry(id).or_insert((0.0f64, 0.0f64));
                        *entry = (entry.0.max(w), entry.1.max(h));
                    }
                    Ok(b"Form") if inside.len() < 12 && !inside.contains(&id) => {
                        let own = match stream.dict.get(b"Matrix").map(|o| deref(doc, o)) {
                            Ok(Object::Array(values)) => matrix(doc, values),
                            _ => None,
                        };
                        let inner = own.map_or(current, |m| then(m, current));
                        let its = dictionary(doc, &stream.dict, b"Resources").unwrap_or(resources);
                        if let Ok(bytes) = stream.decompressed_content_with_limit(MAX_SAMPLES) {
                            inside.push(id);
                            walk(doc, &bytes, its, inner, inside, placed);
                            inside.pop();
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
}

struct Job {
    id: ObjectId,
    /// Where it is drawn, if that is known; without it the picture keeps its pixels.
    points: Option<(f64, f64)>,
    /// A soft mask: always stored losslessly.
    mask: bool,
}

fn pictures(doc: &Document, placed: &HashMap<ObjectId, (f64, f64)>) -> Vec<Job> {
    let is_image = |o: &Object| matches!(o, Object::Stream(s) if s.dict.get(b"Subtype").and_then(Object::as_name).ok() == Some(b"Image"));
    // Masks take the size of the pictures they belong to; ones with a matte are tied to them
    // pixel for pixel, so both are left alone.
    let mut masks: HashMap<ObjectId, Option<(f64, f64)>> = HashMap::new();
    let mut fixed = HashSet::new();
    for (id, object) in &doc.objects {
        let Object::Stream(stream) = object else { continue };
        let Ok(mask) = stream.dict.get(b"SMask").and_then(Object::as_reference) else { continue };
        if matches!(doc.objects.get(&mask), Some(Object::Stream(m)) if m.dict.has(b"Matte")) {
            fixed.insert(*id);
            fixed.insert(mask);
        }
        let size = placed.get(id).copied();
        masks
            .entry(mask)
            .and_modify(|known| *known = known.zip(size).map(|(a, b)| (a.0.max(b.0), a.1.max(b.1))))
            .or_insert(size);
    }
    doc.objects
        .iter()
        .filter(|(id, o)| is_image(o) && !fixed.contains(id))
        .map(|(id, _)| match masks.get(id) {
            Some(size) => Job { id: *id, points: *size, mask: true },
            None => Job { id: *id, points: placed.get(id).copied(), mask: false },
        })
        .collect()
}

/// How a picture's samples are laid out, for the kinds that can be safely scaled and restored.
enum Space {
    Gray,
    Rgb,
    /// Indices into a table of gray or RGB colors: looked up before scaling.
    Indexed { base: Object, components: usize, table: Vec<u8> },
}

fn components(doc: &Document, space: &Object) -> Option<usize> {
    match deref(doc, space) {
        Object::Name(n) => match n.as_slice() {
            b"DeviceGray" | b"G" => Some(1),
            b"DeviceRGB" | b"RGB" => Some(3),
            _ => None,
        },
        Object::Array(items) => match deref(doc, items.first()?) {
            Object::Name(n) if n == b"CalGray" => Some(1),
            Object::Name(n) if n == b"CalRGB" => Some(3),
            Object::Name(n) if n == b"ICCBased" => match deref(doc, items.get(1)?) {
                Object::Stream(profile) => match pdf::number(doc, profile.dict.get(b"N").ok()?)? as usize {
                    n @ (1 | 3) => Some(n),
                    _ => None,
                },
                _ => None,
            },
            _ => None,
        },
        _ => None,
    }
}

fn space(doc: &Document, object: &Object) -> Option<Space> {
    if let Some(n) = components(doc, object) {
        return Some(if n == 1 { Space::Gray } else { Space::Rgb });
    }
    let Object::Array(items) = deref(doc, object) else { return None };
    if !matches!(deref(doc, items.first()?), Object::Name(n) if n == b"Indexed" || n == b"I") || items.len() < 4 {
        return None;
    }
    let base = items[1].clone();
    let components = components(doc, &base)?;
    let table = match deref(doc, &items[3]) {
        Object::String(bytes, _) => bytes.clone(),
        Object::Stream(s) => s.decompressed_content_with_limit(1 << 16).ok()?,
        _ => return None,
    };
    Some(Space::Indexed { base, components, table })
}

fn filters(doc: &Document, dict: &Dictionary) -> Vec<Vec<u8>> {
    match dict.get(b"Filter").map(|o| deref(doc, o)) {
        Ok(Object::Name(n)) => vec![n.clone()],
        Ok(Object::Array(items)) => items.iter().filter_map(|o| deref(doc, o).as_name().ok().map(<[u8]>::to_vec)).collect(),
        _ => Vec::new(),
    }
}

struct Picture {
    image: DynamicImage,
    /// Already stored with a lossy method (JPEG).
    lossy: bool,
    /// What the color space becomes, when the stored one can't be kept.
    new_space: Option<Object>,
}

fn decode(doc: &Document, stream: &Stream) -> Option<Picture> {
    let dict = &stream.dict;
    let value = |key: &[u8]| dict.get(key).ok().and_then(|o| pdf::number(doc, o));
    let width = value(b"Width")? as u32;
    let height = value(b"Height")? as u32;
    // Stencils, color-keyed pictures and depths other than 8 bits are left as they are.
    let stencil = matches!(dict.get(b"ImageMask").map(|o| deref(doc, o)), Ok(Object::Boolean(true)));
    let keyed = matches!(dict.get(b"Mask").map(|o| deref(doc, o)), Ok(Object::Array(_)));
    if stencil || keyed || value(b"BitsPerComponent") != Some(8.0) || width < 2 || height < 2 {
        return None;
    }
    let space = space(doc, dict.get(b"ColorSpace").ok()?)?;
    let stored = match space {
        Space::Rgb => 3,
        _ => 1,
    };
    let pixels = (width as usize).checked_mul(height as usize)?;
    if pixels.checked_mul(3)? > MAX_SAMPLES {
        return None;
    }

    let mut names = filters(doc, dict);
    let jpeg = matches!(names.last().map(Vec::as_slice), Some(b"DCTDecode" | b"DCT"));
    let image = if jpeg {
        if matches!(space, Space::Indexed { .. }) {
            return None;
        }
        // A JPEG told not to convert from YCbCr would be decoded with the wrong colors.
        let params = match dict.get(b"DecodeParms").map(|o| deref(doc, o)) {
            Ok(Object::Dictionary(p)) => Some(p),
            Ok(Object::Array(all)) => all.last().and_then(|p| deref(doc, p).as_dict().ok()),
            _ => None,
        };
        if params.and_then(|p| p.get(b"ColorTransform").ok()).and_then(|o| pdf::number(doc, o)) == Some(0.0) {
            return None;
        }
        names.pop();
        let data = if names.is_empty() {
            stream.content.clone()
        } else {
            let mut wrapped = stream.clone();
            wrapped.dict.set("Filter", Object::Array(names.into_iter().map(Object::Name).collect()));
            wrapped.decompressed_content_with_limit(MAX_SAMPLES).ok()?
        };
        let image = image::load_from_memory_with_format(&data, ImageFormat::Jpeg).ok()?;
        match (&image, stored) {
            (DynamicImage::ImageLuma8(_), 1) | (DynamicImage::ImageRgb8(_), 3) => {}
            _ => return None,
        }
        if (image.width(), image.height()) != (width, height) {
            return None;
        }
        image
    } else {
        let mut data = stream.decompressed_content_with_limit(MAX_SAMPLES).ok()?;
        let wanted = pixels * stored;
        if data.len() < wanted {
            return None;
        }
        data.truncate(wanted);
        match &space {
            Space::Gray => DynamicImage::ImageLuma8(GrayImage::from_raw(width, height, data)?),
            Space::Rgb => DynamicImage::ImageRgb8(RgbImage::from_raw(width, height, data)?),
            Space::Indexed { components, table, .. } => {
                // A Decode array would apply to the indices, which are about to disappear.
                if dict.has(b"Decode") || table.len() < *components {
                    return None;
                }
                let last = table.len() / components - 1;
                let colors: Vec<u8> = data.iter().flat_map(|&i| table[(i as usize).min(last) * components..][..*components].iter().copied()).collect();
                if *components == 1 {
                    DynamicImage::ImageLuma8(GrayImage::from_raw(width, height, colors)?)
                } else {
                    DynamicImage::ImageRgb8(RgbImage::from_raw(width, height, colors)?)
                }
            }
        }
    };
    let new_space = match space {
        Space::Indexed { base, .. } => Some(base),
        _ => None,
    };
    Some(Picture { image, lossy: jpeg, new_space })
}

struct Encoded {
    data: Vec<u8>,
    filter: &'static str,
    params: Option<Dictionary>,
}

fn jpeg(image: &DynamicImage, quality: u8) -> Option<Encoded> {
    let (w, h) = (u16::try_from(image.width()).ok()?, u16::try_from(image.height()).ok()?);
    let color = match image {
        DynamicImage::ImageLuma8(_) => jpeg_encoder::ColorType::Luma,
        _ => jpeg_encoder::ColorType::Rgb,
    };
    let mut data = Vec::new();
    let mut encoder = jpeg_encoder::Encoder::new(&mut data, quality);
    // Full-resolution color at print quality, halved below it, as Ghostscript does.
    encoder.set_sampling_factor(if quality >= 80 { jpeg_encoder::SamplingFactor::F_1_1 } else { jpeg_encoder::SamplingFactor::F_2_2 });
    encoder.set_optimized_huffman_tables(true);
    encoder.encode(image.as_bytes(), w, h, color).ok()?;
    Some(Encoded { data, filter: "DCTDecode", params: None })
}

/// Lossless: each row filtered the way PNG does it (whichever of "none", "left" and "up" leaves
/// the smallest differences), then deflated.
fn flate(image: &DynamicImage) -> Option<Encoded> {
    let colors = image.color().channel_count() as usize;
    let row = image.width() as usize * colors;
    let raw = image.as_bytes();
    let mut filtered = Vec::with_capacity(raw.len() + image.height() as usize);
    let mut left = vec![0u8; row];
    let mut up = vec![0u8; row];
    let none = vec![0u8; row];
    let cost = |bytes: &[u8]| bytes.iter().map(|&b| (b as i8).unsigned_abs() as u64).sum::<u64>();
    let mut previous = none.as_slice();
    for line in raw.chunks_exact(row) {
        for i in 0..row {
            left[i] = line[i].wrapping_sub(if i >= colors { line[i - colors] } else { 0 });
            up[i] = line[i].wrapping_sub(previous[i]);
        }
        let (kind, best) = [(0u8, line), (1, left.as_slice()), (2, up.as_slice())].into_iter().min_by_key(|(_, b)| cost(b))?;
        filtered.push(kind);
        filtered.extend_from_slice(best);
        previous = line;
    }
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(&filtered).ok()?;
    let data = encoder.finish().ok()?;
    let mut params = Dictionary::new();
    params.set("Predictor", 15);
    params.set("Colors", colors as i64);
    params.set("BitsPerComponent", 8);
    params.set("Columns", image.width() as i64);
    Some(Encoded { data, filter: "FlateDecode", params: Some(params) })
}

/// A smaller copy of the picture, or `None` to leave it as it is.
fn recompress(doc: &Document, job: &Job, level: Level) -> Option<Stream> {
    let Some(Object::Stream(stream)) = doc.objects.get(&job.id) else { return None };
    let original = stream.content.len();
    // Small pictures aren't worth a generation of loss.
    if original < 2048 {
        return None;
    }
    let number = |key: &[u8]| stream.dict.get(key).ok().and_then(|o| pdf::number(doc, o));
    let (width, height) = (number(b"Width")?, number(b"Height")?);
    let scale = job.points.and_then(|(w, h)| {
        if w <= 0.0 || h <= 0.0 {
            return None;
        }
        let dpi = (width * 72.0 / w).min(height * 72.0 / h);
        (dpi > level.dpi * THRESHOLD).then(|| level.dpi / dpi)
    });
    let lossy = matches!(filters(doc, &stream.dict).last().map(Vec::as_slice), Some(b"DCTDecode" | b"DCT"));
    if lossy && scale.is_none() && !level.rewrite_jpeg {
        return None;
    }

    let Picture { mut image, lossy, new_space } = decode(doc, stream)?;
    if let Some(scale) = scale {
        let w = ((image.width() as f64 * scale).round() as u32).max(1);
        let h = ((image.height() as f64 * scale).round() as u32).max(1);
        image = image.resize_exact(w, h, image::imageops::FilterType::Triangle);
    }

    // How much smaller the result has to be to be worth the change.
    let (encoded, limit) = if job.mask {
        (flate(&image)?, if scale.is_some() { 1.0 } else { 0.9 })
    } else if lossy {
        (jpeg(&image, level.quality)?, if scale.is_some() { 1.0 } else { 0.7 })
    } else {
        // Photographs stored losslessly shrink enormously as JPEG; line art and screenshots
        // don't, and stay lossless so their edges stay sharp.
        let lossless = flate(&image)?;
        let photo = jpeg(&image, level.quality)?;
        let best = if photo.data.len() < lossless.data.len() / 2 { photo } else { lossless };
        (best, if scale.is_some() { 1.0 } else { 0.85 })
    };
    if encoded.data.len() as f64 >= original as f64 * limit {
        return None;
    }

    let mut dict = stream.dict.clone();
    dict.set("Width", image.width() as i64);
    dict.set("Height", image.height() as i64);
    dict.set("Filter", encoded.filter);
    match encoded.params {
        Some(params) => dict.set("DecodeParms", Object::Dictionary(params)),
        None => {
            dict.remove(b"DecodeParms");
        }
    }
    if let Some(space) = new_space {
        dict.set("ColorSpace", space);
    }
    dict.remove(b"DL");
    dict.set("Length", encoded.data.len() as i64);
    let mut new = Stream::new(dict, encoded.data);
    new.allows_compression = false;
    Some(new)
}

/// Deflates streams stored plain, and tries again on ones deflated carelessly.
fn deflate(doc: &mut Document) {
    doc.objects.par_iter_mut().for_each(|(_, object)| {
        let Object::Stream(stream) = object else { return };
        // Document information is meant to stay readable, and pictures were handled above.
        if stream.dict.has_type(b"Metadata") || stream.dict.get(b"Subtype").and_then(Object::as_name).ok() == Some(b"Image") {
            return;
        }
        let plain = match stream.dict.get(b"Filter") {
            Err(_) => stream.content.clone(),
            Ok(Object::Name(n)) if n == b"FlateDecode" && !stream.dict.has(b"DecodeParms") => {
                match stream.decompressed_content_with_limit(MAX_SAMPLES) {
                    Ok(data) => data,
                    Err(_) => return,
                }
            }
            _ => return,
        };
        let mut encoder = ZlibEncoder::new(Vec::new(), Compression::best());
        if encoder.write_all(&plain).is_err() {
            return;
        }
        let Ok(data) = encoder.finish() else { return };
        if data.len() + 20 < stream.content.len() {
            stream.dict.set("Filter", "FlateDecode");
            stream.dict.set("Length", data.len() as i64);
            stream.content = data;
        }
    });
}

/// Files put together from others often carry the same logo or font many times over.
fn merge_duplicates(doc: &mut Document) {
    let mut first: HashMap<(String, &[u8]), ObjectId> = HashMap::new();
    let mut same: HashMap<ObjectId, ObjectId> = HashMap::new();
    for (id, object) in &doc.objects {
        let Object::Stream(stream) = object else { continue };
        match first.entry((format!("{:?}", stream.dict), stream.content.as_slice())) {
            std::collections::hash_map::Entry::Occupied(kept) => {
                same.insert(*id, *kept.get());
            }
            std::collections::hash_map::Entry::Vacant(slot) => {
                slot.insert(*id);
            }
        }
    }
    if same.is_empty() {
        return;
    }
    fn point(object: &mut Object, same: &HashMap<ObjectId, ObjectId>) {
        match object {
            Object::Reference(id) => {
                if let Some(kept) = same.get(id) {
                    *id = *kept;
                }
            }
            Object::Array(items) => items.iter_mut().for_each(|o| point(o, same)),
            Object::Dictionary(dict) => dict.iter_mut().for_each(|(_, o)| point(o, same)),
            Object::Stream(stream) => stream.dict.iter_mut().for_each(|(_, o)| point(o, same)),
            _ => {}
        }
    }
    doc.objects.values_mut().for_each(|o| point(o, &same));
    for id in same.keys() {
        doc.objects.remove(id);
    }
}

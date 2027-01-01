//! The accurate OCR engine: PaddleOCR's PP-OCRv5 text detector and line recognizers, run on the
//! pure-Rust `rten` runtime. A page is scanned for text lines; each line is cut out, straightened
//! and read on its own, in parallel.

use crate::bitmap::Bitmap;
use crate::models::{self, ModelFile};
use crate::ocr::{Line, Recognized, Word};
use rayon::prelude::*;
use rten::Model;
use rten_tensor::prelude::*;
use rten_tensor::{NdTensor, Tensor};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use toolshed_kit::{err, Ctx, Result};

/// Which script's recognizer reads the lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Script {
    /// Latin script, falling back to Chinese/Japanese or Korean for lines Latin can't read.
    Auto,
    Latin,
    Cjk,
    Korean,
    Cyrillic,
}

impl Script {
    /// From a language option: "auto", or a language tag such as "ko" or "zh-Hans".
    pub fn from_language(tag: &str) -> Script {
        let tag = tag.trim().to_ascii_lowercase();
        let primary = tag.split('-').next().unwrap_or("");
        match primary {
            "" | "auto" => Script::Auto,
            "zh" | "ja" => Script::Cjk,
            "ko" => Script::Korean,
            "ru" | "uk" | "be" => Script::Cyrillic,
            _ => Script::Latin,
        }
    }

    fn files(self) -> Vec<&'static ModelFile> {
        let mut files = vec![&models::DETECTOR];
        match self {
            Script::Auto => files.extend(models::LATIN.iter().chain(&models::CJK).chain(&models::KOREAN)),
            Script::Latin => files.extend(models::LATIN.iter()),
            Script::Cjk => files.extend(models::CJK.iter()),
            Script::Korean => files.extend(models::KOREAN.iter()),
            Script::Cyrillic => files.extend(models::CYRILLIC.iter()),
        }
        files
    }
}

/// Whether the models for this script are already on the PC.
pub fn ready(script: Script) -> bool {
    models::installed(&script.files())
}

/// The size of what [`prepare`] would download.
pub fn download_bytes(script: Script) -> u64 {
    models::missing_bytes(&script.files())
}

/// Downloads the models for this script if they aren't there yet.
pub fn prepare(ctx: &Ctx, script: Script) -> Result<()> {
    models::ensure(ctx, &script.files())
}

struct Recognizer {
    model: Model,
    /// Class n (n ≥ 1) of the network's output is `characters[n - 1]`; class 0 is "nothing".
    characters: Vec<String>,
}

fn load_model(file: &ModelFile) -> Result<Model> {
    Model::load_file(models::dir().join(file.name)).map_err(|e| err!("Couldn't load the recognition model {}: {e}", file.name))
}

fn detector() -> Result<Arc<Model>> {
    static CACHE: OnceLock<Mutex<HashMap<std::path::PathBuf, Arc<Model>>>> = OnceLock::new();
    let mut cache = CACHE.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner());
    let key = models::dir();
    if let Some(model) = cache.get(&key) {
        return Ok(model.clone());
    }
    let model = Arc::new(load_model(&models::DETECTOR)?);
    cache.insert(key, model.clone());
    Ok(model)
}

fn recognizer(files: &'static [ModelFile; 2]) -> Result<Arc<Recognizer>> {
    static CACHE: OnceLock<Mutex<HashMap<(std::path::PathBuf, &'static str), Arc<Recognizer>>>> = OnceLock::new();
    let mut cache = CACHE.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner());
    let key = (models::dir(), files[0].name);
    if let Some(r) = cache.get(&key) {
        return Ok(r.clone());
    }
    let model = load_model(&files[0])?;
    let yaml = std::fs::read_to_string(models::dir().join(files[1].name))?;
    let mut characters = dictionary(&yaml);
    // The network was trained with a space as the last class.
    characters.push(" ".into());
    let r = Arc::new(Recognizer { model, characters });
    cache.insert(key, r.clone());
    Ok(r)
}

/// The `character_dict:` list of PaddleOCR's inference.yml.
fn dictionary(yaml: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut inside = false;
    for line in yaml.split('\n') {
        let line = line.trim_end_matches('\r');
        if line.trim_end().ends_with("character_dict:") {
            inside = true;
            continue;
        }
        if !inside {
            continue;
        }
        // Don't trim the value: an ideographic space is one of the characters.
        let Some(value) = line.trim_start_matches(' ').strip_prefix("- ") else { break };
        out.push(unquote(value));
    }
    out
}

fn unquote(value: &str) -> String {
    if value.len() >= 2 && value.starts_with('\'') && value.ends_with('\'') {
        return value[1..value.len() - 1].replace("''", "'");
    }
    if value.len() >= 2 && value.starts_with('"') && value.ends_with('"') {
        let mut out = String::new();
        let mut chars = value[1..value.len() - 1].chars();
        while let Some(c) = chars.next() {
            if c != '\\' {
                out.push(c);
                continue;
            }
            match chars.next() {
                Some('u') => out.extend(u32::from_str_radix(&chars.by_ref().take(4).collect::<String>(), 16).ok().and_then(char::from_u32)),
                Some('x') => out.extend(u32::from_str_radix(&chars.by_ref().take(2).collect::<String>(), 16).ok().and_then(char::from_u32)),
                Some('U') => out.extend(u32::from_str_radix(&chars.by_ref().take(8).collect::<String>(), 16).ok().and_then(char::from_u32)),
                Some('t') => out.push('\t'),
                Some('n') => out.push('\n'),
                Some(other) => out.push(other),
                None => {}
            }
        }
        return out;
    }
    value.to_string()
}

// MARK: Detection

/// The longest side the detector looks at. Larger pages are scaled down for finding lines only;
/// lines are still read from the full-size picture.
const DETECT_SIDE: f64 = 2560.0;
const THRESHOLD: f32 = 0.3;
const BOX_SCORE: f32 = 0.6;
const UNCLIP: f64 = 1.5;

/// A rotated rectangle around one line of text, in source pixels.
#[derive(Debug, Clone, Copy)]
struct Region {
    cx: f64,
    cy: f64,
    /// Along the text.
    width: f64,
    height: f64,
    /// Radians, clockwise on screen.
    angle: f64,
}

impl Region {
    /// The upright box around it: left, top, right, bottom.
    fn bounds(&self) -> (f64, f64, f64, f64) {
        let (s, c) = self.angle.sin_cos();
        let hw = (self.width * c).abs() / 2.0 + (self.height * s).abs() / 2.0;
        let hh = (self.width * s).abs() / 2.0 + (self.height * c).abs() / 2.0;
        (self.cx - hw, self.cy - hh, self.cx + hw, self.cy + hh)
    }

    /// The source point `u` of the way along and `v` of the way down the line.
    fn point(&self, u: f64, v: f64) -> (f64, f64) {
        let (s, c) = self.angle.sin_cos();
        let (dx, dy) = ((u - 0.5) * self.width, (v - 0.5) * self.height);
        (self.cx + dx * c - dy * s, self.cy + dx * s + dy * c)
    }
}

fn sample(image: &Bitmap, x: f64, y: f64) -> [f64; 3] {
    let (w, h) = (image.width as usize, image.height as usize);
    let x = (x - 0.5).clamp(0.0, (w - 1) as f64);
    let y = (y - 0.5).clamp(0.0, (h - 1) as f64);
    let (x0, y0) = (x as usize, y as usize);
    let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1));
    let (tx, ty) = (x - x0 as f64, y - y0 as f64);
    let mut out = [0.0; 3];
    for (c, value) in out.iter_mut().enumerate() {
        let p = |xx: usize, yy: usize| image.data[(yy * w + xx) * 4 + c] as f64;
        let top = p(x0, y0) * (1.0 - tx) + p(x1, y0) * tx;
        let bottom = p(x0, y1) * (1.0 - tx) + p(x1, y1) * tx;
        *value = top * (1.0 - ty) + bottom * ty;
    }
    out
}

/// Shrinks by whole factors first (so fine strokes don't alias), then resamples to `w × h`.
fn resize(image: &Bitmap, w: usize, h: usize) -> Bitmap {
    let mut halved: Option<Bitmap> = None;
    loop {
        let current = halved.as_ref().unwrap_or(image);
        if (current.width as usize) < w * 2 || (current.height as usize) < h * 2 {
            return resample(current, w, h);
        }
        let next = crate::ocr::halve(current);
        halved = Some(next);
    }
}

fn resample(source: &Bitmap, w: usize, h: usize) -> Bitmap {
    let mut out = Bitmap::new(w as u32, h as u32);
    let (sx, sy) = (source.width as f64 / w as f64, source.height as f64 / h as f64);
    out.data.par_chunks_mut(w * 4).enumerate().for_each(|(y, row)| {
        for (x, pixel) in row.chunks_exact_mut(4).enumerate() {
            let v = sample(source, (x as f64 + 0.5) * sx, (y as f64 + 0.5) * sy);
            for c in 0..3 {
                pixel[c] = v[c].round() as u8;
            }
            pixel[3] = 255;
        }
    });
    out
}

fn detect(image: &Bitmap) -> Result<Vec<Region>> {
    let model = detector()?;
    let longest = image.width.max(image.height) as f64;
    // Small pictures (screen snips) are enlarged so tiny print has enough pixels to be found.
    let scale = if longest > DETECT_SIDE {
        DETECT_SIDE / longest
    } else if longest < 1280.0 {
        (1280.0 / longest).min(2.0)
    } else {
        1.0
    };
    let round = |v: f64| (((v / 32.0).round() as usize) * 32).max(32);
    let (w, h) = (round(image.width as f64 * scale), round(image.height as f64 * scale));
    let small = resize(image, w, h);
    const MEAN: [f32; 3] = [0.485, 0.456, 0.406];
    const STD: [f32; 3] = [0.229, 0.224, 0.225];
    let mut input = vec![0f32; 3 * w * h];
    for (i, p) in small.data.chunks_exact(4).enumerate() {
        for c in 0..3 {
            input[c * w * h + i] = (p[c] as f32 / 255.0 - MEAN[c]) / STD[c];
        }
    }
    let input = NdTensor::from_data([1, 3, h, w], input);
    let output = model.run_one(input.view().into(), None).map_err(|e| err!("Text detection failed: {e}"))?;
    let output: Tensor<f32> = output.try_into().map_err(|_| err!("Text detection failed."))?;
    let map = output.to_vec();
    if map.len() != w * h {
        return Err(err!("Text detection failed."));
    }
    let (back_x, back_y) = (image.width as f64 / w as f64, image.height as f64 / h as f64);
    Ok(regions(&map, w, h)
        .into_iter()
        .map(|mut r| {
            let (s, c) = r.angle.sin_cos();
            r.cx *= back_x;
            r.cy *= back_y;
            r.width *= (back_x * c).hypot(back_y * s);
            r.height *= (back_x * s).hypot(back_y * c);
            r
        })
        .collect())
}

/// Connected areas of the probability map, each turned into a rectangle grown back to the size of
/// the text (the network marks a shrunken core).
fn regions(map: &[f32], w: usize, h: usize) -> Vec<Region> {
    let mut seen = vec![false; w * h];
    let mut out = Vec::new();
    let mut stack = Vec::new();
    for start in 0..w * h {
        if seen[start] || map[start] <= THRESHOLD {
            continue;
        }
        seen[start] = true;
        stack.push(start);
        // Only the leftmost and rightmost pixel of each row matter for the outline.
        let mut rows: HashMap<usize, (usize, usize)> = HashMap::new();
        let (mut total, mut count) = (0f32, 0usize);
        while let Some(i) = stack.pop() {
            let (x, y) = (i % w, i / w);
            let entry = rows.entry(y).or_insert((x, x));
            entry.0 = entry.0.min(x);
            entry.1 = entry.1.max(x);
            total += map[i];
            count += 1;
            for ny in y.saturating_sub(1)..=(y + 1).min(h - 1) {
                for nx in x.saturating_sub(1)..=(x + 1).min(w - 1) {
                    let n = ny * w + nx;
                    if !seen[n] && map[n] > THRESHOLD {
                        seen[n] = true;
                        stack.push(n);
                    }
                }
            }
        }
        if count < 10 || total / (count as f32) < BOX_SCORE {
            continue;
        }
        let mut points = Vec::with_capacity(rows.len() * 4);
        for (&y, &(left, right)) in &rows {
            let (l, r, t, b) = (left as f64, right as f64 + 1.0, y as f64, y as f64 + 1.0);
            points.extend_from_slice(&[(l, t), (r, t), (l, b), (r, b)]);
        }
        let Some(mut region) = smallest_rectangle(&points) else { continue };
        if region.width.min(region.height) < 3.0 {
            continue;
        }
        let grow = region.width * region.height * UNCLIP / (2.0 * (region.width + region.height));
        region.width += 2.0 * grow;
        region.height += 2.0 * grow;
        if region.height >= 5.0 {
            out.push(region);
        }
    }
    out
}

fn hull(points: &[(f64, f64)]) -> Vec<(f64, f64)> {
    let mut p = points.to_vec();
    p.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    p.dedup();
    if p.len() < 3 {
        return p;
    }
    let cross = |o: (f64, f64), a: (f64, f64), b: (f64, f64)| (a.0 - o.0) * (b.1 - o.1) - (a.1 - o.1) * (b.0 - o.0);
    let mut lower: Vec<(f64, f64)> = Vec::new();
    for &q in &p {
        while lower.len() >= 2 && cross(lower[lower.len() - 2], lower[lower.len() - 1], q) <= 0.0 {
            lower.pop();
        }
        lower.push(q);
    }
    let mut upper: Vec<(f64, f64)> = Vec::new();
    for &q in p.iter().rev() {
        while upper.len() >= 2 && cross(upper[upper.len() - 2], upper[upper.len() - 1], q) <= 0.0 {
            upper.pop();
        }
        upper.push(q);
    }
    lower.pop();
    upper.pop();
    lower.extend(upper);
    lower
}

/// The smallest-area rectangle around the points: one of its sides lies on the convex hull.
fn smallest_rectangle(points: &[(f64, f64)]) -> Option<Region> {
    let hull = hull(points);
    if hull.len() < 3 {
        return None;
    }
    let mut best: Option<(f64, Region)> = None;
    for i in 0..hull.len() {
        let (a, b) = (hull[i], hull[(i + 1) % hull.len()]);
        let angle = (b.1 - a.1).atan2(b.0 - a.0);
        let (s, c) = angle.sin_cos();
        let (mut u0, mut u1, mut v0, mut v1) = (f64::MAX, f64::MIN, f64::MAX, f64::MIN);
        for &(x, y) in &hull {
            let (u, v) = (x * c + y * s, -x * s + y * c);
            u0 = u0.min(u);
            u1 = u1.max(u);
            v0 = v0.min(v);
            v1 = v1.max(v);
        }
        let area = (u1 - u0) * (v1 - v0);
        if best.as_ref().is_none_or(|(a, _)| area < *a - 1e-9) {
            let (um, vm) = ((u0 + u1) / 2.0, (v0 + v1) / 2.0);
            best = Some((area, Region { cx: um * c - vm * s, cy: um * s + vm * c, width: u1 - u0, height: v1 - v0, angle }));
        }
    }
    let mut r = best?.1;
    // Bring the angle into (-45°, 45°], swapping sides for each quarter turn, so "width" runs
    // along horizontal text. Tall narrow boxes stay tall (they are turned when read).
    let quarter = std::f64::consts::FRAC_PI_2;
    while r.angle > quarter / 2.0 {
        r.angle -= quarter;
        std::mem::swap(&mut r.width, &mut r.height);
    }
    while r.angle <= -quarter / 2.0 {
        r.angle += quarter;
        std::mem::swap(&mut r.width, &mut r.height);
    }
    Some(r)
}

// MARK: Recognition

const LINE_HEIGHT: usize = 48;

/// One read line: characters with where each sits (0…1 along the line).
struct Read {
    characters: Vec<(String, f64)>,
    confidence: f32,
}

impl Read {
    fn text(&self) -> String {
        self.characters.iter().map(|(c, _)| c.as_str()).collect()
    }
}

/// The line cut out of the page at the recognizer's height, as its input tensor.
fn cut(image: &Bitmap, region: &Region) -> (usize, Vec<f32>) {
    // Lines of vertical text are turned to lie flat.
    let tall = region.height > region.width * 1.5;
    let (long, short) = if tall { (region.height, region.width) } else { (region.width, region.height) };
    let width = ((long / short.max(1.0)) * LINE_HEIGHT as f64).round().clamp(16.0, 4000.0) as usize;
    let mut data = vec![0f32; 3 * LINE_HEIGHT * width];
    // Averaging a few samples per output pixel when shrinking keeps thin strokes.
    let taps = (short / LINE_HEIGHT as f64).ceil().clamp(1.0, 4.0) as usize;
    for y in 0..LINE_HEIGHT {
        for x in 0..width {
            let mut sum = [0.0; 3];
            for ty in 0..taps {
                for tx in 0..taps {
                    let u = (x as f64 + (tx as f64 + 0.5) / taps as f64) / width as f64;
                    let v = (y as f64 + (ty as f64 + 0.5) / taps as f64) / LINE_HEIGHT as f64;
                    let (px, py) = if tall { region.point(1.0 - v, u) } else { region.point(u, v) };
                    let value = sample(image, px, py);
                    for c in 0..3 {
                        sum[c] += value[c];
                    }
                }
            }
            for c in 0..3 {
                data[c * LINE_HEIGHT * width + y * width + x] = (sum[c] / (taps * taps) as f64 / 255.0) as f32 * 2.0 - 1.0;
            }
        }
    }
    (width, data)
}

fn read(recognizer: &Recognizer, width: usize, data: &[f32]) -> Result<Read> {
    let input = NdTensor::from_data([1, 3, LINE_HEIGHT, width], data.to_vec());
    let output = recognizer.model.run_one(input.view().into(), None).map_err(|e| err!("Text recognition failed: {e}"))?;
    let output: Tensor<f32> = output.try_into().map_err(|_| err!("Text recognition failed."))?;
    let shape = output.shape().to_vec();
    if shape.len() != 3 || shape[2] != recognizer.characters.len() + 1 {
        return Err(err!("The recognition model and its dictionary don't match. Delete the models folder and try again."));
    }
    let (steps, classes) = (shape[1], shape[2]);
    let scores = output.to_vec();
    let mut characters = Vec::new();
    let (mut total, mut previous) = (0f32, 0usize);
    for t in 0..steps {
        let row = &scores[t * classes..(t + 1) * classes];
        let (best, score) = row.iter().enumerate().fold((0, f32::MIN), |acc, (i, &v)| if v > acc.1 { (i, v) } else { acc });
        if best != 0 && best != previous {
            characters.push((recognizer.characters[best - 1].clone(), (t as f64 + 0.5) / steps as f64));
            total += score;
        }
        previous = best;
    }
    let confidence = if characters.is_empty() { 0.0 } else { total / characters.len() as f32 };
    Ok(Read { characters, confidence })
}

/// Whether a stretch of the line about two characters wide or more produced nothing.
fn has_gap(read: &Read, width: usize) -> bool {
    let limit = 1.4 * LINE_HEIGHT as f64 / width as f64;
    let mut previous = 0.0;
    for (c, at) in &read.characters {
        if !c.trim().is_empty() {
            if at - previous > limit {
                return true;
            }
            previous = *at;
        }
    }
    1.0 - previous > limit
}

fn is_cjk_char(s: &str) -> bool {
    s.chars().any(|c| matches!(c as u32, 0x2E80..=0x9FFF | 0xAC00..=0xD7AF | 0xF900..=0xFAFF | 0xFF00..=0xFFEF))
}

/// Words with their boxes, placed from where along the line each character was seen.
fn words(read: &Read, region: &Region) -> Vec<Word> {
    let mut groups: Vec<Vec<(String, f64)>> = vec![Vec::new()];
    for (c, at) in &read.characters {
        if c.trim().is_empty() {
            groups.push(Vec::new());
        } else {
            groups.last_mut().expect("never empty").push((c.clone(), *at));
        }
    }
    groups.retain(|g| !g.is_empty());
    let n = groups.len();
    // Half a character's width, as a share of the line.
    let characters: usize = read.characters.len().max(1);
    let half = 0.5 / (characters as f64 + 1.0);
    let tall = region.height > region.width * 1.5;
    groups
        .iter()
        .enumerate()
        .map(|(i, g)| {
            let from = if i == 0 { 0.01 } else { (g[0].1 - half).max(0.0) };
            let to = if i + 1 == n { 0.99 } else { (g[g.len() - 1].1 + half).min(1.0) };
            let corners = if tall {
                [region.point(0.0, from), region.point(1.0, from), region.point(0.0, to), region.point(1.0, to)]
            } else {
                [region.point(from, 0.0), region.point(to, 0.0), region.point(from, 1.0), region.point(to, 1.0)]
            };
            let x0 = corners.iter().map(|p| p.0).fold(f64::MAX, f64::min);
            let x1 = corners.iter().map(|p| p.0).fold(f64::MIN, f64::max);
            let y0 = corners.iter().map(|p| p.1).fold(f64::MAX, f64::min);
            let y1 = corners.iter().map(|p| p.1).fold(f64::MIN, f64::max);
            // The detector's box has a margin around the letters; take most of it off.
            let trim = (y1 - y0) * 0.1;
            Word { text: g.iter().map(|(c, _)| c.as_str()).collect(), x: x0, y: y0 + trim, w: x1 - x0, h: (y1 - y0 - 2.0 * trim).max(1.0) }
        })
        .collect()
}

// MARK: Reading order

type Box4 = (f64, f64, f64, f64);

/// Top to bottom, a column at a time: a wide empty channel with several lines of prose on both
/// sides is a column break; otherwise boxes level with each other make one line (a receipt's item
/// and its price). Each entry of `out` is one line: the boxes in it, left to right.
fn order(boxes: &[Box4], ids: Vec<usize>, line: f64, out: &mut Vec<Vec<usize>>, depth: usize) {
    if ids.len() > 1 && depth < 12 {
        // Gaps in the x projection.
        let mut spans: Vec<(f64, f64)> = ids.iter().map(|&i| (boxes[i].0, boxes[i].2)).collect();
        spans.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut end = spans[0].1;
        for &(from, to) in &spans[1..] {
            if from - end > line * 0.6 {
                let cut = (from + end) / 2.0;
                let (left, right): (Vec<usize>, Vec<usize>) = ids.iter().partition(|&&i| (boxes[i].0 + boxes[i].2) / 2.0 < cut);
                let column = |side: &[usize]| {
                    let mut widths: Vec<f64> = side.iter().map(|&i| boxes[i].2 - boxes[i].0).collect();
                    widths.sort_by(f64::total_cmp);
                    side.len() >= 3 && widths[widths.len() / 2] > line * 7.0
                };
                if column(&left) && column(&right) {
                    order(boxes, left, line, out, depth + 1);
                    order(boxes, right, line, out, depth + 1);
                    return;
                }
            }
            end = end.max(to);
        }
        // Otherwise split at the widest horizontal gap (a title above two columns).
        let mut rows: Vec<(f64, f64)> = ids.iter().map(|&i| (boxes[i].1, boxes[i].3)).collect();
        rows.sort_by(|a, b| a.0.total_cmp(&b.0));
        let (mut end, mut widest, mut at) = (rows[0].1, line * 0.9, None);
        for &(from, to) in &rows[1..] {
            if from - end > widest {
                widest = from - end;
                at = Some((from + end) / 2.0);
            }
            end = end.max(to);
        }
        if let Some(cut) = at {
            let (above, below): (Vec<usize>, Vec<usize>) = ids.iter().partition(|&&i| (boxes[i].1 + boxes[i].3) / 2.0 < cut);
            if !above.is_empty() && !below.is_empty() {
                order(boxes, above, line, out, depth + 1);
                order(boxes, below, line, out, depth + 1);
                return;
            }
        }
    }
    // Rows: boxes whose middles are level, left to right.
    let mut ids = ids;
    ids.sort_by(|&a, &b| (boxes[a].1 + boxes[a].3).total_cmp(&(boxes[b].1 + boxes[b].3)));
    let mut row: Vec<usize> = Vec::new();
    let flush = |row: &mut Vec<usize>, out: &mut Vec<Vec<usize>>| {
        if !row.is_empty() {
            row.sort_by(|&a, &b| boxes[a].0.total_cmp(&boxes[b].0));
            out.push(std::mem::take(row));
        }
    };
    for i in ids {
        if let Some(&first) = row.first() {
            let level = (boxes[i].1 + boxes[i].3) / 2.0 - (boxes[first].1 + boxes[first].3) / 2.0;
            if level > line * 0.5 {
                flush(&mut row, out);
            }
        }
        row.push(i);
    }
    flush(&mut row, out);
}

/// Reads every line of text in the picture. The models must be installed ([`prepare`]).
pub fn recognize(ctx: &Ctx, image: &Bitmap, script: Script) -> Result<Recognized> {
    if image.width < 4 || image.height < 4 {
        return Ok(Recognized::default());
    }
    let regions = detect(image)?;
    ctx.check()?;
    if regions.is_empty() {
        return Ok(Recognized::default());
    }
    let main = match script {
        Script::Auto | Script::Latin => recognizer(&models::LATIN)?,
        Script::Cjk => recognizer(&models::CJK)?,
        Script::Korean => recognizer(&models::KOREAN)?,
        Script::Cyrillic => recognizer(&models::CYRILLIC)?,
    };
    let others: Vec<Arc<Recognizer>> =
        if script == Script::Auto { vec![recognizer(&models::CJK)?, recognizer(&models::KOREAN)?] } else { Vec::new() };
    let lines: Vec<Option<(Line, Box4, f64)>> = regions
        .par_iter()
        .map(|region| {
            ctx.check()?;
            let (width, data) = cut(image, region);
            let mut best = read(&main, width, &data)?;
            // A line the Latin model is unsure of, or that has a stretch it read nothing in, may be in
            // another script (it skips characters it doesn't know, and stays confident about the rest).
            if best.confidence < 0.9 || has_gap(&best, width) {
                for other in &others {
                    let candidate = read(other, width, &data)?;
                    let reads_more = candidate.characters.len() > best.characters.len() && candidate.confidence > 0.8;
                    if is_cjk_char(&candidate.text()) && (candidate.confidence > best.confidence || reads_more) {
                        best = candidate;
                    }
                }
            }
            let text = best.text().trim().to_string();
            if text.is_empty() || best.confidence < 0.4 {
                return Ok(None);
            }
            let words = words(&best, region);
            Ok(Some((Line { text, words }, region.bounds(), region.angle)))
        })
        .collect::<Result<_>>()?;
    let lines: Vec<(Line, Box4, f64)> = lines.into_iter().flatten().collect();
    if lines.is_empty() {
        return Ok(Recognized::default());
    }
    let boxes: Vec<Box4> = lines.iter().map(|l| l.1).collect();
    let mut heights: Vec<f64> = boxes.iter().map(|b| b.3 - b.1).collect();
    heights.sort_by(f64::total_cmp);
    let line_height = heights[heights.len() / 2];
    let mut rows = Vec::with_capacity(lines.len());
    order(&boxes, (0..lines.len()).collect(), line_height, &mut rows, 0);
    let angle = lines.iter().map(|l| l.2).sum::<f64>() / lines.len() as f64;
    let mut slots: Vec<Option<Line>> = lines.into_iter().map(|l| Some(l.0)).collect();
    let lines = rows
        .into_iter()
        .filter_map(|row| {
            row.into_iter().filter_map(|i| slots[i].take()).reduce(|mut line, next| {
                line.text.push(' ');
                line.text.push_str(&next.text);
                line.words.extend(next.words);
                line
            })
        })
        .collect();
    Ok(Recognized { lines, angle: Some(angle.to_degrees()) })
}

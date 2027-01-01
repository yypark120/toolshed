//! Page pictures: reading them with Windows' own codecs, finding a page in a photo, straightening
//! a crooked scan and cleaning up the paper.

use std::path::Path;
use toolshed_kit::{bail, err, paths, Result};
use windows::core::HSTRING;
use windows::Graphics::Imaging::{BitmapAlphaMode, BitmapDecoder, BitmapInterpolationMode, BitmapPixelFormat, BitmapTransform, ColorManagementMode, ExifOrientationMode};
use windows::Storage::FileAccessMode;
use windows::Storage::Streams::FileRandomAccessStream;
use windows::Win32::System::WinRT::{RoInitialize, RO_INIT_MULTITHREADED};

/// 8-bit RGB, rows top to bottom.
#[derive(Clone)]
pub struct Picture {
    pub width: usize,
    pub height: usize,
    pub rgb: Vec<u8>,
}

/// Four corners in pixels: top left, top right, bottom right, bottom left.
pub type Quad = [(f64, f64); 4];

pub fn start_winrt() {
    // "Already initialized" in another mode is fine.
    unsafe {
        let _ = RoInitialize(RO_INIT_MULTITHREADED);
    }
}

impl Picture {
    pub fn new(width: usize, height: usize) -> Picture {
        Picture { width, height, rgb: vec![255; width * height * 3] }
    }

    /// Reads a picture (JPEG, PNG, TIFF, BMP, WebP, and HEIC where Windows has the codec), turned
    /// the way its camera data says, no larger than `longest` pixels on a side.
    pub fn load(path: &Path, longest: u32) -> Result<Picture> {
        start_winrt();
        let full = std::path::absolute(path)?;
        let read = || -> windows::core::Result<Picture> {
            let stream = FileRandomAccessStream::OpenAsync(&HSTRING::from(full.as_os_str()), FileAccessMode::Read)?.get()?;
            let decoder = BitmapDecoder::CreateAsync(&stream)?.get()?;
            let (raw_w, raw_h) = (decoder.PixelWidth()?, decoder.PixelHeight()?);
            let scale = (longest as f64 / raw_w.max(raw_h).max(1) as f64).min(1.0);
            let transform = BitmapTransform::new()?;
            let scaled = |v: u32| ((v as f64 * scale).round() as u32).max(1);
            transform.SetScaledWidth(scaled(raw_w))?;
            transform.SetScaledHeight(scaled(raw_h))?;
            transform.SetInterpolationMode(BitmapInterpolationMode::Fant)?;
            let pixels = decoder
                .GetPixelDataTransformedAsync(BitmapPixelFormat::Bgra8, BitmapAlphaMode::Straight, &transform, ExifOrientationMode::RespectExifOrientation, ColorManagementMode::ColorManageToSRgb)?
                .get()?
                .DetachPixelData()?;
            // A quarter turn swaps the sides.
            let (mut w, mut h) = (scaled(raw_w), scaled(raw_h));
            if (decoder.OrientedPixelWidth()?, decoder.OrientedPixelHeight()?) == (raw_h, raw_w) && raw_w != raw_h {
                std::mem::swap(&mut w, &mut h);
            }
            let mut picture = Picture::new(w as usize, h as usize);
            for (out, p) in picture.rgb.chunks_exact_mut(3).zip(pixels.chunks_exact(4)) {
                // See-through areas become paper.
                let a = p[3] as u32;
                let over = |c: u8| ((c as u32 * a + 255 * (255 - a)) / 255) as u8;
                out.copy_from_slice(&[over(p[2]), over(p[1]), over(p[0])]);
            }
            Ok(picture)
        };
        read().map_err(|_| err!("Couldn't read the picture {}.", paths::name(path)))
    }

    pub fn luma(&self) -> Vec<u8> {
        self.rgb.chunks_exact(3).map(|p| ((p[0] as u32 * 77 + p[1] as u32 * 150 + p[2] as u32 * 29) >> 8) as u8).collect()
    }

    pub fn jpeg(&self, gray: bool, quality: u8) -> Result<Vec<u8>> {
        if self.width > u16::MAX as usize || self.height > u16::MAX as usize {
            bail!("That picture is too large.");
        }
        let mut out = Vec::new();
        let encoder = jpeg_encoder::Encoder::new(&mut out, quality);
        let (w, h) = (self.width as u16, self.height as u16);
        if gray {
            encoder.encode(&self.luma(), w, h, jpeg_encoder::ColorType::Luma)?;
        } else {
            encoder.encode(&self.rgb, w, h, jpeg_encoder::ColorType::Rgb)?;
        }
        Ok(out)
    }

    /// A quarter turn clockwise, `turns` times.
    pub fn rotated(&self, turns: i64) -> Picture {
        let turns = turns.rem_euclid(4);
        if turns == 0 {
            return self.clone();
        }
        let (w, h) = (self.width, self.height);
        let (nw, nh) = if turns % 2 == 1 { (h, w) } else { (w, h) };
        let mut out = Picture::new(nw, nh);
        for y in 0..nh {
            for x in 0..nw {
                let (sx, sy) = match turns {
                    1 => (y, h - 1 - x),
                    2 => (w - 1 - x, h - 1 - y),
                    _ => (w - 1 - y, x),
                };
                let (to, from) = ((y * nw + x) * 3, (sy * w + sx) * 3);
                out.rgb[to..to + 3].copy_from_slice(&self.rgb[from..from + 3]);
            }
        }
        out
    }

    /// The colour at a point between pixels; white outside the picture.
    fn sample(&self, x: f64, y: f64, out: &mut [u8]) {
        if x < -0.5 || y < -0.5 || x > self.width as f64 - 0.5 || y > self.height as f64 - 0.5 {
            out.fill(255);
            return;
        }
        let x = x.clamp(0.0, (self.width - 1) as f64);
        let y = y.clamp(0.0, (self.height - 1) as f64);
        let (x0, y0) = (x as usize, y as usize);
        let (x1, y1) = ((x0 + 1).min(self.width - 1), (y0 + 1).min(self.height - 1));
        let (fx, fy) = (x - x0 as f64, y - y0 as f64);
        let at = |x: usize, y: usize, c: usize| self.rgb[(y * self.width + x) * 3 + c] as f64;
        for (c, value) in out.iter_mut().enumerate() {
            let top = at(x0, y0, c) * (1.0 - fx) + at(x1, y0, c) * fx;
            let bottom = at(x0, y1, c) * (1.0 - fx) + at(x1, y1, c) * fx;
            *value = (top * (1.0 - fy) + bottom * fy).round() as u8;
        }
    }

    /// Flattens the page inside `quad` into a rectangle, undoing the camera's perspective.
    pub fn straightened(&self, quad: &Quad) -> Result<Picture> {
        let length = |a: (f64, f64), b: (f64, f64)| ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt();
        let width = length(quad[0], quad[1]).max(length(quad[3], quad[2])).round();
        let height = length(quad[0], quad[3]).max(length(quad[1], quad[2])).round();
        if !(8.0..=20_000.0).contains(&width) || !(8.0..=20_000.0).contains(&height) {
            bail!("Those corners don't make a page.");
        }
        let (width, height) = (width as usize, height as usize);
        let corners = [(0.0, 0.0), ((width - 1) as f64, 0.0), ((width - 1) as f64, (height - 1) as f64), (0.0, (height - 1) as f64)];
        let m = homography(&corners, quad).ok_or_else(|| err!("Those corners don't make a page."))?;
        let mut out = Picture::new(width, height);
        for (y, row) in out.rgb.chunks_exact_mut(width * 3).enumerate() {
            let y = y as f64;
            for (x, pixel) in row.chunks_exact_mut(3).enumerate() {
                let x = x as f64;
                let w = m[6] * x + m[7] * y + 1.0;
                self.sample((m[0] * x + m[1] * y + m[2]) / w, (m[3] * x + m[4] * y + m[5]) / w, pixel);
            }
        }
        Ok(out)
    }

    /// Turned by `degrees` (positive is clockwise) about the middle, same size, white corners.
    pub fn turned(&self, degrees: f64) -> Picture {
        let (sin, cos) = degrees.to_radians().sin_cos();
        let (cx, cy) = ((self.width - 1) as f64 / 2.0, (self.height - 1) as f64 / 2.0);
        let mut out = Picture::new(self.width, self.height);
        for (y, row) in out.rgb.chunks_exact_mut(self.width * 3).enumerate() {
            let dy = y as f64 - cy;
            for (x, pixel) in row.chunks_exact_mut(3).enumerate() {
                let dx = x as f64 - cx;
                self.sample(cx + dx * cos + dy * sin, cy - dx * sin + dy * cos, pixel);
            }
        }
        out
    }
}

/// The eight numbers mapping each `from` point onto its `to` point.
fn homography(from: &Quad, to: &Quad) -> Option<[f64; 8]> {
    let mut a = [[0.0f64; 9]; 8];
    for i in 0..4 {
        let (x, y) = from[i];
        let (u, v) = to[i];
        a[i * 2] = [x, y, 1.0, 0.0, 0.0, 0.0, -u * x, -u * y, u];
        a[i * 2 + 1] = [0.0, 0.0, 0.0, x, y, 1.0, -v * x, -v * y, v];
    }
    for column in 0..8 {
        let pivot = (column..8).max_by(|&i, &j| a[i][column].abs().total_cmp(&a[j][column].abs()))?;
        if a[pivot][column].abs() < 1e-9 {
            return None;
        }
        a.swap(column, pivot);
        for row in 0..8 {
            if row != column {
                let factor = a[row][column] / a[column][column];
                for k in column..9 {
                    a[row][k] -= factor * a[column][k];
                }
            }
        }
    }
    let mut m = [0.0; 8];
    for i in 0..8 {
        m[i] = a[i][8] / a[i][i];
    }
    Some(m)
}

/// A smaller gray copy (each pixel the mean of a block) and how much smaller it is.
fn shrink(gray: &[u8], width: usize, height: usize, longest: usize) -> (Vec<u8>, usize, usize, usize) {
    let step = width.max(height).div_ceil(longest).max(1);
    let (w, h) = ((width / step).max(1), (height / step).max(1));
    let mut out = vec![0u8; w * h];
    for y in 0..h {
        for x in 0..w {
            let (mut sum, mut n) = (0u32, 0u32);
            for sy in y * step..((y + 1) * step).min(height) {
                for sx in x * step..((x + 1) * step).min(width) {
                    sum += gray[sy * width + sx] as u32;
                    n += 1;
                }
            }
            out[y * w + x] = (sum / n.max(1)) as u8;
        }
    }
    (out, w, h, step)
}

/// The gray level that best splits the picture into two groups (Otsu's method).
pub fn otsu(gray: &[u8]) -> u8 {
    let mut histogram = [0u64; 256];
    for &v in gray {
        histogram[v as usize] += 1;
    }
    let total = gray.len() as f64;
    let sum: f64 = histogram.iter().enumerate().map(|(i, &n)| i as f64 * n as f64).sum();
    let (mut below, mut sum_below, mut best, mut first, mut last) = (0.0, 0.0, 0.0, 127, 127);
    for (level, &n) in histogram.iter().enumerate() {
        below += n as f64;
        sum_below += level as f64 * n as f64;
        let above = total - below;
        if below == 0.0 || above <= 0.0 {
            continue;
        }
        let spread = below * above * (sum_below / below - (sum - sum_below) / above).powi(2);
        if spread > best * 1.000001 {
            (best, first, last) = (spread, level, level);
        } else if spread >= best * 0.999999 {
            last = level;
        }
    }
    ((first + last) / 2) as u8
}

fn cross(o: (f64, f64), a: (f64, f64), b: (f64, f64)) -> f64 {
    (a.0 - o.0) * (b.1 - o.1) - (a.1 - o.1) * (b.0 - o.0)
}

/// The outline of a set of points.
fn hull(mut points: Vec<(f64, f64)>) -> Vec<(f64, f64)> {
    points.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    points.dedup();
    if points.len() < 3 {
        return points;
    }
    let mut out: Vec<(f64, f64)> = Vec::new();
    for pass in 0..2 {
        let start = out.len();
        let ordered: Box<dyn Iterator<Item = &(f64, f64)>> = if pass == 0 { Box::new(points.iter()) } else { Box::new(points.iter().rev()) };
        for &p in ordered {
            while out.len() >= start + 2 && cross(out[out.len() - 2], out[out.len() - 1], p) <= 0.0 {
                out.pop();
            }
            out.push(p);
        }
        out.pop();
    }
    out
}

/// Looks for a sheet of paper lying on a darker surface in a photo. `None` when there isn't a
/// clear four-cornered page (including a picture that is already all page).
pub fn find_page(picture: &Picture) -> Option<Quad> {
    let (gray, w, h, step) = shrink(&picture.luma(), picture.width, picture.height, 500);
    if w < 32 || h < 32 {
        return None;
    }
    let threshold = otsu(&gray);
    let bright: Vec<bool> = gray.iter().map(|&v| v > threshold).collect();

    // The largest connected bright area.
    let mut seen = vec![false; w * h];
    let mut best: Vec<usize> = Vec::new();
    for start in 0..w * h {
        if !bright[start] || seen[start] {
            continue;
        }
        let mut area = vec![start];
        seen[start] = true;
        let mut next = 0;
        while next < area.len() {
            let i = area[next];
            next += 1;
            let (x, y) = (i % w, i / w);
            let neighbours = [(x > 0).then(|| i - 1), (x + 1 < w).then(|| i + 1), (y > 0).then(|| i - w), (y + 1 < h).then(|| i + w)];
            for j in neighbours.into_iter().flatten() {
                if bright[j] && !seen[j] {
                    seen[j] = true;
                    area.push(j);
                }
            }
        }
        if area.len() > best.len() {
            best = area;
        }
    }
    let frame = (w * h) as f64;
    if (best.len() as f64) < frame * 0.15 {
        return None;
    }

    // Its outline: the first and last pixel of each row and column.
    let mut rows = vec![(usize::MAX, 0); h];
    let mut columns = vec![(usize::MAX, 0); w];
    for &i in &best {
        let (x, y) = (i % w, i / w);
        rows[y] = (rows[y].0.min(x), rows[y].1.max(x));
        columns[x] = (columns[x].0.min(y), columns[x].1.max(y));
    }
    let mut points = Vec::new();
    for (y, &(a, b)) in rows.iter().enumerate() {
        if a != usize::MAX {
            points.push((a as f64, y as f64));
            points.push((b as f64 + 1.0, y as f64 + 1.0));
            points.push((a as f64, y as f64 + 1.0));
            points.push((b as f64 + 1.0, y as f64));
        }
    }
    for (x, &(a, b)) in columns.iter().enumerate() {
        if a != usize::MAX {
            points.push((x as f64, a as f64));
            points.push((x as f64, b as f64 + 1.0));
        }
    }
    let mut outline = hull(points);
    // Drop the least important point until four corners remain.
    while outline.len() > 4 {
        let n = outline.len();
        let cheapest = (0..n).min_by(|&i, &j| {
            let area = |k: usize| cross(outline[(k + n - 1) % n], outline[k], outline[(k + 1) % n]).abs();
            area(i).total_cmp(&area(j))
        })?;
        outline.remove(cheapest);
    }
    if outline.len() != 4 {
        return None;
    }
    let area = (0..4).map(|i| outline[i].0 * outline[(i + 1) % 4].1 - outline[(i + 1) % 4].0 * outline[i].1).sum::<f64>().abs() / 2.0;
    // A page fills its four corners; a blob doesn't. A "page" filling the frame is the frame.
    let filled = best.len() as f64 / area.max(1.0);
    if !(0.80..=1.15).contains(&filled) || area > frame * 0.97 {
        return None;
    }
    // Clockwise from the top left.
    let cx = outline.iter().map(|p| p.0).sum::<f64>() / 4.0;
    let cy = outline.iter().map(|p| p.1).sum::<f64>() / 4.0;
    outline.sort_by(|a, b| (a.1 - cy).atan2(a.0 - cx).total_cmp(&(b.1 - cy).atan2(b.0 - cx)));
    let first = (0..4).min_by(|&i, &j| (outline[i].0 + outline[i].1).total_cmp(&(outline[j].0 + outline[j].1)))?;
    let corner = |i: usize| {
        let p = outline[(first + i) % 4];
        ((p.0 * step as f64).clamp(0.0, (picture.width - 1) as f64), (p.1 * step as f64).clamp(0.0, (picture.height - 1) as f64))
    };
    Some([corner(0), corner(1), corner(2), corner(3)])
}

/// How many degrees the text lines of a scan lean (positive: they fall to the right). 0 when the
/// page is straight or has too little on it to tell.
pub fn skew(picture: &Picture) -> f64 {
    let (gray, w, h, _) = shrink(&picture.luma(), picture.width, picture.height, 900);
    let threshold = otsu(&gray).min(200);
    let margin_x = w / 50;
    let margin_y = h / 50;
    let mut ink = Vec::new();
    for y in margin_y..h - margin_y {
        for x in margin_x..w - margin_x {
            if gray[y * w + x] < threshold {
                ink.push((x as f64, y as f64));
            }
        }
    }
    // Too little to judge, or mostly dark (a photograph).
    if ink.len() < 200 || ink.len() > w * h * 2 / 5 {
        return 0.0;
    }
    let span = w + h;
    let score = |degrees: f64| {
        let (sin, cos) = degrees.to_radians().sin_cos();
        let mut rows = vec![0u64; span * 2];
        for &(x, y) in &ink {
            let row = (y * cos - x * sin).round() as isize + span as isize;
            let last = rows.len() as isize - 1;
            rows[row.clamp(0, last) as usize] += 1;
        }
        // Sharp rows (lines of text falling together) give a large sum of squares.
        rows.iter().map(|&n| (n * n) as f64).sum::<f64>()
    };
    let pick = |from: f64, step: f64, count: i32| {
        (0..=count).map(|i| from + step * i as f64).map(|a| (a, score(a))).max_by(|a, b| a.1.total_cmp(&b.1)).unwrap_or((0.0, 0.0))
    };
    let (coarse, _) = pick(-8.0, 0.5, 32);
    let (angle, best) = pick(coarse - 0.4, 0.1, 8);
    if angle.abs() < 0.15 || best < score(0.0) * 1.08 {
        0.0
    } else {
        angle
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Cleanup {
    Color,
    Gray,
    BlackAndWhite,
    Original,
}

impl Cleanup {
    pub fn parse(s: &str) -> Cleanup {
        match s {
            "gray" => Cleanup::Gray,
            "bw" => Cleanup::BlackAndWhite,
            "original" => Cleanup::Original,
            _ => Cleanup::Color,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Cleanup::Color => "color",
            Cleanup::Gray => "gray",
            Cleanup::BlackAndWhite => "bw",
            Cleanup::Original => "original",
        }
    }
}

/// What the bare paper looks like across the page: writing is painted out of a small copy (the
/// brightest value nearby), which is then smoothed.
fn paper(plane: &[u8], width: usize, height: usize) -> (Vec<u8>, usize, usize, usize) {
    let (small, w, h, step) = shrink(plane, width, height, 200);
    let spread = |src: &[u8], radius: usize, f: &dyn Fn(&[u8]) -> u8| {
        let mut across = vec![0u8; w * h];
        for y in 0..h {
            for x in 0..w {
                across[y * w + x] = f(&src[y * w + x.saturating_sub(radius)..y * w + (x + radius + 1).min(w)]);
            }
        }
        let mut out = vec![0u8; w * h];
        let mut column = Vec::new();
        for x in 0..w {
            for y in 0..h {
                column.clear();
                column.extend((y.saturating_sub(radius)..(y + radius + 1).min(h)).map(|sy| across[sy * w + x]));
                out[y * w + x] = f(&column);
            }
        }
        out
    };
    let brightest = spread(&small, 4, &|v| v.iter().copied().max().unwrap_or(255));
    let smooth = spread(&brightest, 6, &|v| (v.iter().map(|&x| x as u32).sum::<u32>() / v.len().max(1) as u32) as u8);
    (smooth, w, h, step)
}

/// Evens out shadows and makes the paper white, as a scanner would.
pub fn clean(picture: &Picture, cleanup: Cleanup) -> Picture {
    if cleanup == Cleanup::Original {
        return picture.clone();
    }
    let (width, height) = (picture.width, picture.height);
    let luma = picture.luma();
    let (background, w, h, step) = paper(&luma, width, height);
    // Between the small copy's pixels, so the correction has no visible steps.
    let at = |x: usize, y: usize| {
        let fx = ((x as f64 + 0.5) / step as f64 - 0.5).clamp(0.0, (w - 1) as f64);
        let fy = ((y as f64 + 0.5) / step as f64 - 0.5).clamp(0.0, (h - 1) as f64);
        let (x0, y0) = (fx as usize, fy as usize);
        let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1));
        let (tx, ty) = (fx - x0 as f64, fy - y0 as f64);
        let v = |x: usize, y: usize| background[y * w + x] as f64;
        (v(x0, y0) * (1.0 - tx) + v(x1, y0) * tx) * (1.0 - ty) + (v(x0, y1) * (1.0 - tx) + v(x1, y1) * tx) * ty
    };
    let mut out = picture.clone();
    for (i, pixel) in out.rgb.chunks_exact_mut(3).enumerate() {
        let white = at(i % width, i / width).max(64.0);
        for c in pixel.iter_mut() {
            // Paper (within 7% of its own level) goes to white; ink is darkened a little.
            let level = *c as f64 / (white * 0.93);
            *c = ((level - 0.12) / 0.88 * 255.0).clamp(0.0, 255.0).round() as u8;
        }
    }
    match cleanup {
        Cleanup::Gray | Cleanup::BlackAndWhite => {
            let mut gray = out.luma();
            if cleanup == Cleanup::BlackAndWhite {
                let threshold = otsu(&gray).clamp(110, 215);
                gray.iter_mut().for_each(|v| *v = if *v > threshold { 255 } else { 0 });
            }
            for (pixel, v) in out.rgb.chunks_exact_mut(3).zip(gray) {
                pixel.fill(v);
            }
        }
        _ => {}
    }
    out
}

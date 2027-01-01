//! Helpers shared by the tests: scratch folders, drawing text with Windows' fonts, and PDFs.
#![allow(dead_code)]

use ab_glyph::{Font, FontVec, ScaleFont};
use std::path::PathBuf;
use toolshed_tools_ocr::bitmap::Bitmap;

/// A new, empty folder for one test.
pub fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join("toolshed-ocr-tests").join(format!("{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Points `APPDATA` at a scratch folder (tests never touch the real one) and says whether the
/// accurate engine's models are available: set `TOOLSHED_OCR_MODELS` to a folder holding them.
pub fn environment() -> bool {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let dir = std::env::temp_dir().join("toolshed-ocr-tests").join(format!("appdata-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::env::set_var("APPDATA", dir);
    });
    toolshed_tools_ocr::paddle::ready(toolshed_tools_ocr::paddle::Script::Auto)
}

pub fn font(file: &str) -> FontVec {
    let path = std::path::Path::new(r"C:\Windows\Fonts").join(file);
    let data = std::fs::read(&path).unwrap_or_else(|_| panic!("missing font {file}"));
    FontVec::try_from_vec_and_index(data, 0).unwrap()
}

pub fn canvas(width: u32, height: u32, gray: u8) -> Bitmap {
    let mut b = Bitmap::new(width, height);
    for p in b.data.chunks_exact_mut(4) {
        p.copy_from_slice(&[gray, gray, gray, 255]);
    }
    b
}

/// Draws one line with its top left at (x, y); `size` is the em height in pixels. Returns its width.
pub fn text(image: &mut Bitmap, font: &FontVec, size: f32, x: f32, y: f32, value: &str, gray: u8) -> f32 {
    let scale = font.pt_to_px_scale(size * 0.75).unwrap();
    let scaled = font.as_scaled(scale);
    let mut pen = x;
    let baseline = y + scaled.ascent();
    for c in value.chars() {
        let mut glyph = scaled.scaled_glyph(c);
        glyph.position = ab_glyph::point(pen, baseline);
        pen += scaled.h_advance(glyph.id);
        if let Some(outline) = font.outline_glyph(glyph) {
            let bounds = outline.px_bounds();
            outline.draw(|gx, gy, coverage| {
                let (px, py) = (bounds.min.x as i64 + gx as i64, bounds.min.y as i64 + gy as i64);
                if px < 0 || py < 0 || px >= image.width as i64 || py >= image.height as i64 {
                    return;
                }
                let o = (py as usize * image.width as usize + px as usize) * 4;
                let a = coverage.clamp(0.0, 1.0);
                for channel in &mut image.data[o..o + 3] {
                    *channel = (*channel as f32 * (1.0 - a) + gray as f32 * a).round() as u8;
                }
            });
        }
    }
    pen - x
}

/// Turns the picture a little, blurs it and adds grain: a cheap flatbed scan.
pub fn degrade(image: &Bitmap, degrees: f64) -> Bitmap {
    let (w, h) = (image.width as i64, image.height as i64);
    let (s, c) = degrees.to_radians().sin_cos();
    let mut out = canvas(image.width, image.height, 235);
    let at = |x: i64, y: i64| -> f64 {
        if x < 0 || y < 0 || x >= w || y >= h {
            235.0
        } else {
            image.data[((y * w + x) * 4) as usize] as f64
        }
    };
    let mut seed = 0x2545F491u64;
    for y in 0..h {
        for x in 0..w {
            let (dx, dy) = (x as f64 - w as f64 / 2.0, y as f64 - h as f64 / 2.0);
            let (sx, sy) = (dx * c + dy * s + w as f64 / 2.0, -dx * s + dy * c + h as f64 / 2.0);
            let (ix, iy) = (sx.floor() as i64, sy.floor() as i64);
            let mut sum = 0.0;
            for (ox, oy) in [(0, 0), (1, 0), (0, 1), (1, 1), (-1, 0), (0, -1)] {
                sum += at(ix + ox, iy + oy);
            }
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            let noise = (seed % 41) as f64 - 20.0;
            let v = (sum / 6.0 * 0.86 + 20.0 + noise).clamp(0.0, 255.0) as u8;
            let o = ((y * w + x) * 4) as usize;
            out.data[o..o + 3].copy_from_slice(&[v, v, v]);
        }
    }
    out
}

fn distance(a: &[char], b: &[char]) -> usize {
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.iter().enumerate() {
        let mut previous = row[0];
        row[0] = i + 1;
        for (j, y) in b.iter().enumerate() {
            let substitute = previous + usize::from(x != y);
            previous = row[j + 1];
            row[j + 1] = substitute.min(row[j] + 1).min(row[j + 1] + 1);
        }
    }
    row[b.len()]
}

/// The share of the expected characters that were read, line by line (spacing and order ignored).
pub fn accuracy(expected: &[&str], got: &str) -> f64 {
    let squash = |s: &str| s.chars().filter(|c| !c.is_whitespace()).collect::<Vec<char>>();
    let lines: Vec<Vec<char>> = got.lines().map(squash).collect();
    let mut joined = lines.clone();
    // A line read in two or three pieces still counts.
    for n in 2..=3 {
        for w in lines.windows(n) {
            joined.push(w.concat());
        }
    }
    let (mut wrong, mut total) = (0, 0);
    for line in expected {
        let truth = squash(line);
        let best = joined.iter().map(|l| distance(&truth, l)).min().unwrap_or(truth.len()).min(truth.len());
        wrong += best;
        total += truth.len();
    }
    1.0 - wrong as f64 / total.max(1) as f64
}

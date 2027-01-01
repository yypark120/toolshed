//! Color Picker. The app's screen picker supplies the pixel (or a dropped picture its main
//! colors); this formats it and remembers the last twelve.

use crate::codec;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use toolshed_kit::{bail, json, opt_f64, opt_str, Ctx, Result, Value};

pub type Rgb = (u8, u8, u8);

pub fn hex((r, g, b): Rgb) -> String {
    format!("#{r:02X}{g:02X}{b:02X}")
}

pub fn rgb((r, g, b): Rgb) -> String {
    format!("rgb({r}, {g}, {b})")
}

pub fn hsl((r, g, b): Rgb) -> String {
    let (r, g, b) = (r as f64 / 255.0, g as f64 / 255.0, b as f64 / 255.0);
    let (mx, mn) = (r.max(g).max(b), r.min(g).min(b));
    let l = (mx + mn) / 2.0;
    let (mut h, mut s) = (0.0, 0.0);
    if mx != mn {
        let d = mx - mn;
        s = if l > 0.5 { d / (2.0 - mx - mn) } else { d / (mx + mn) };
        h = if mx == r {
            (g - b) / d + if g < b { 6.0 } else { 0.0 }
        } else if mx == g {
            (b - r) / d + 2.0
        } else {
            (r - g) / d + 4.0
        };
        h /= 6.0;
    }
    format!("hsl({}, {}%, {}%)", (h * 360.0).round(), (s * 100.0).round(), (l * 100.0).round())
}

/// CSS that keeps the exact channels, for stylesheets (`color: #RRGGBB;`).
pub fn css(c: Rgb) -> String {
    format!("color: {};", hex(c).to_ascii_lowercase())
}

/// A XAML color value as WinUI and WPF write it: #AARRGGBB.
pub fn xaml((r, g, b): Rgb) -> String {
    format!("<Color>#FF{r:02X}{g:02X}{b:02X}</Color>")
}

fn describe(c: Rgb) -> Value {
    json!({
        "r": c.0, "g": c.1, "b": c.2,
        "hex": hex(c),
        "rows": [
            { "label": "HEX", "value": hex(c) },
            { "label": "RGB", "value": rgb(c) },
            { "label": "HSL", "value": hsl(c) },
            { "label": "CSS", "value": css(c) },
            { "label": "XAML", "value": xaml(c) },
        ],
    })
}

static HISTORY: Mutex<Vec<Rgb>> = Mutex::new(Vec::new());

fn history() -> Value {
    let list = HISTORY.lock().unwrap_or_else(|p| p.into_inner());
    Value::Array(list.iter().map(|c| describe(*c)).collect())
}

/// The colors that cover the most of a picture, largest first, leaving out near-duplicates.
pub fn main_colors(path: &Path, count: usize) -> Result<Vec<Rgb>> {
    let loaded = codec::load(path)?;
    let icc = loaded.color().icc.filter(|_| loaded.image.color().has_color());
    let mut small = codec::fit(loaded.image, 120)?.into_rgba8();
    if let Some(icc) = icc {
        let (w, h) = small.dimensions();
        crate::wic::convert_colors(&mut small, w, h, Some(&icc), None);
    }
    // Group pixels into coarse cells, then average each cell.
    let mut cells: HashMap<u32, [u32; 4]> = HashMap::new();
    for p in small.pixels().filter(|p| p[3] >= 128) {
        let key = (p[0] as u32 >> 4) << 8 | (p[1] as u32 >> 4) << 4 | (p[2] as u32 >> 4);
        let cell = cells.entry(key).or_default();
        cell[0] += 1;
        for c in 0..3 {
            cell[c + 1] += p[c] as u32;
        }
    }
    let total: u32 = cells.values().map(|c| c[0]).sum();
    let mut sorted: Vec<(u32, [u32; 4])> = cells.into_iter().collect();
    sorted.sort_by(|a, b| b.1[0].cmp(&a.1[0]).then(a.0.cmp(&b.0)));
    let mut chosen: Vec<Rgb> = Vec::new();
    for (_, [n, r, g, b]) in sorted {
        // Under 1% is mostly the blend along an edge between two colors.
        if n * 100 < total && !chosen.is_empty() {
            break;
        }
        let c = ((r / n) as u8, (g / n) as u8, (b / n) as u8);
        if !chosen.iter().any(|o| c.0.abs_diff(o.0) as u32 + c.1.abs_diff(o.1) as u32 + (c.2.abs_diff(o.2) as u32) < 48) {
            chosen.push(c);
        }
        if chosen.len() == count {
            break;
        }
    }
    Ok(chosen)
}

fn channel(args: &Value, key: &str) -> Result<u8> {
    let v = opt_f64(args, key, f64::NAN);
    if !(0.0..=255.0).contains(&v) {
        bail!("That isn't a color.");
    }
    Ok(v.round() as u8)
}

/// `pick` {r, g, b} (0…255, from the screen picker) → {color, history}; `show` {r, g, b} → the
/// formats without remembering it; `history` → [color…]; `clear` → [];
/// `colors` {path} → {image, colors: [color…]}, the picture's main colors.
/// A color is {r, g, b, hex, rows: [{label, value}]}.
pub fn call(_ctx: &Ctx, action: &str, args: &Value) -> Result<Value> {
    match action {
        "pick" => {
            let c = (channel(args, "r")?, channel(args, "g")?, channel(args, "b")?);
            {
                let mut list = HISTORY.lock().unwrap_or_else(|p| p.into_inner());
                list.insert(0, c);
                list.truncate(12);
            }
            Ok(json!({ "color": describe(c), "history": history() }))
        }
        "show" => Ok(describe((channel(args, "r")?, channel(args, "g")?, channel(args, "b")?))),
        "history" => Ok(history()),
        "colors" => {
            let path = PathBuf::from(opt_str(args, "path"));
            let colors: Vec<Value> = main_colors(&path, 6)?.into_iter().map(describe).collect();
            let image = crate::preview::preview_image(&path, 800)?;
            static SHOWN: Mutex<Option<PathBuf>> = Mutex::new(None);
            let old = SHOWN.lock().unwrap_or_else(|p| p.into_inner()).replace(image.clone());
            if let Some(folder) = old.as_deref().and_then(Path::parent) {
                let _ = std::fs::remove_dir_all(folder);
            }
            Ok(json!({ "image": image, "colors": colors }))
        }
        "clear" => {
            HISTORY.lock().unwrap_or_else(|p| p.into_inner()).clear();
            Ok(history())
        }
        _ => bail!("Unknown action: {action}"),
    }
}

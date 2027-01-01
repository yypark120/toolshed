//! Text recognition with Windows' built-in engine (Windows.Media.Ocr): offline, and limited to the
//! languages whose recognition pack is installed in Windows.

use crate::bitmap::Bitmap;
use crate::winrt;
use std::path::Path;
use toolshed_kit::{bail, err, Result};
use windows::core::HSTRING;
use windows::Globalization::Language;
use windows::Graphics::Imaging::{
    BitmapAlphaMode, BitmapDecoder, BitmapPixelFormat, BitmapTransform, ColorManagementMode, ExifOrientationMode, SoftwareBitmap,
};
use windows::Media::Ocr::OcrEngine;

/// One recognized word; the box is in pixels of the recognized image, from its top left.
#[derive(Debug, Clone)]
pub struct Word {
    pub text: String,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

#[derive(Debug, Clone)]
pub struct Line {
    pub text: String,
    pub words: Vec<Word>,
}

#[derive(Debug, Clone, Default)]
pub struct Recognized {
    pub lines: Vec<Line>,
    /// How far the text is turned, in degrees, when Windows could tell.
    pub angle: Option<f64>,
}

impl Recognized {
    /// The lines, top to bottom, one per row.
    pub fn text(&self) -> String {
        self.lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join("\n")
    }

    pub fn is_empty(&self) -> bool {
        self.lines.iter().all(|l| l.text.trim().is_empty())
    }
}

/// The option value for "let Windows choose".
pub const AUTO: &str = "auto";

const NO_LANGUAGES: &str = "Windows has no text-recognition language installed. Add one in Settings > Time & language > Language & region: open a language's options and install \"Optical character recognition\".";

/// The recognition languages installed in Windows, as `(tag, name)`: ("en-US", "English (United States)").
pub fn languages() -> Vec<(String, String)> {
    winrt::init();
    let mut out = Vec::new();
    if let Ok(list) = OcrEngine::AvailableRecognizerLanguages() {
        for language in list {
            if let (Ok(tag), Ok(name)) = (language.LanguageTag(), language.DisplayName()) {
                out.push((tag.to_string(), name.to_string()));
            }
        }
    }
    out
}

/// The `(value, label)` choices for a language option: Automatic first, then what's installed.
pub fn language_choices() -> Vec<(String, String)> {
    let mut choices = vec![(AUTO.to_string(), "Automatic".to_string())];
    choices.extend(languages());
    choices
}

struct Engine {
    engine: OcrEngine,
    /// Chinese and Japanese are recognized a character at a time; Windows then joins the
    /// "words" with spaces that don't belong.
    unspaced: bool,
}

fn engine(language: &str) -> Result<Engine> {
    winrt::init();
    let language = language.trim();
    let engine = if language.is_empty() || language.eq_ignore_ascii_case(AUTO) {
        // The first of the user's Windows languages that can be recognized…
        match OcrEngine::TryCreateFromUserProfileLanguages() {
            Ok(engine) => engine,
            // …and when none of them can, any installed one.
            Err(_) => {
                let first = OcrEngine::AvailableRecognizerLanguages().ok().and_then(|l| l.GetAt(0).ok());
                let Some(first) = first else { bail!("{NO_LANGUAGES}") };
                OcrEngine::TryCreateFromLanguage(&first).map_err(|_| err!("{NO_LANGUAGES}"))?
            }
        }
    } else {
        let wanted = Language::CreateLanguage(&HSTRING::from(language)).map_err(|_| err!("“{language}” isn't a language Windows knows."))?;
        OcrEngine::TryCreateFromLanguage(&wanted).map_err(|_| {
            err!("Windows can't recognize text in “{language}”. Install its \"Optical character recognition\" feature in Settings > Time & language > Language & region.")
        })?
    };
    let tag = engine.RecognizerLanguage().and_then(|l| l.LanguageTag()).map(|t| t.to_string().to_lowercase()).unwrap_or_default();
    Ok(Engine { engine, unspaced: tag.starts_with("zh") || tag.starts_with("ja") })
}

/// The longest side Windows accepts.
fn max_dimension() -> u32 {
    OcrEngine::MaxImageDimension().unwrap_or(10_000).max(100)
}

fn is_cjk(c: char) -> bool {
    matches!(c as u32, 0x2E80..=0x9FFF | 0xF900..=0xFAFF | 0xFF00..=0xFFEF | 0x20000..=0x2FA1F)
}

fn run(engine: &Engine, bitmap: &SoftwareBitmap, scale: f64) -> Result<Recognized> {
    let result = engine.engine.RecognizeAsync(bitmap).and_then(|op| op.get()).map_err(|_| err!("Windows couldn't read the text in this image."))?;
    let mut lines = Vec::new();
    for line in result.Lines()? {
        let mut words = Vec::new();
        for word in line.Words()? {
            let rect = word.BoundingRect()?;
            words.push(Word {
                text: word.Text()?.to_string(),
                x: rect.X as f64 / scale,
                y: rect.Y as f64 / scale,
                w: rect.Width as f64 / scale,
                h: rect.Height as f64 / scale,
            });
        }
        let mut text = String::new();
        for (i, word) in words.iter().enumerate() {
            if i > 0 {
                let joins_cjk = text.chars().last().is_some_and(is_cjk) && word.text.chars().next().is_some_and(is_cjk);
                if !(engine.unspaced && joins_cjk) {
                    text.push(' ');
                }
            }
            text.push_str(&word.text);
        }
        if !words.is_empty() {
            lines.push(Line { text, words });
        }
    }
    let angle = result.TextAngle().ok().and_then(|a| a.Value().ok());
    Ok(Recognized { lines, angle })
}

/// Recognizes the text in a pixel buffer. `language` is a tag from [`languages`], or [`AUTO`].
pub fn recognize(bitmap: &Bitmap, language: &str) -> Result<Recognized> {
    let engine = engine(language)?;
    if bitmap.width == 0 || bitmap.height == 0 {
        return Ok(Recognized::default());
    }
    let limit = max_dimension();
    if bitmap.width > limit || bitmap.height > limit {
        // Too big for the engine: halve until it fits (a page this large still reads fine).
        let mut small = bitmap.clone();
        let mut scale = 1.0;
        while small.width > limit || small.height > limit {
            small = halve(&small);
            scale *= 0.5;
        }
        let software = software_bitmap(&small)?;
        return run(&engine, &software, scale);
    }
    let software = software_bitmap(bitmap)?;
    run(&engine, &software, 1.0)
}

fn software_bitmap(bitmap: &Bitmap) -> Result<SoftwareBitmap> {
    let buffer = winrt::buffer(&bitmap.data)?;
    Ok(SoftwareBitmap::CreateCopyWithAlphaFromBuffer(
        &buffer,
        BitmapPixelFormat::Bgra8,
        bitmap.width as i32,
        bitmap.height as i32,
        BitmapAlphaMode::Ignore,
    )?)
}

pub(crate) fn halve(bitmap: &Bitmap) -> Bitmap {
    let (w, h) = ((bitmap.width / 2).max(1) as usize, (bitmap.height / 2).max(1) as usize);
    let source_w = bitmap.width as usize;
    let mut out = Bitmap::new(w as u32, h as u32);
    for y in 0..h {
        for x in 0..w {
            let (sx, sy) = (x * 2, y * 2);
            let sx1 = (sx + 1).min(bitmap.width as usize - 1);
            let sy1 = (sy + 1).min(bitmap.height as usize - 1);
            for c in 0..4 {
                let sum = bitmap.data[(sy * source_w + sx) * 4 + c] as u32
                    + bitmap.data[(sy * source_w + sx1) * 4 + c] as u32
                    + bitmap.data[(sy1 * source_w + sx) * 4 + c] as u32
                    + bitmap.data[(sy1 * source_w + sx1) * 4 + c] as u32;
                out.data[(y * w + x) * 4 + c] = (sum / 4) as u8;
            }
        }
    }
    out
}

/// Decodes an image file with Windows' codecs, which read JPEG, PNG, TIFF, GIF, BMP, and (with
/// their Store extensions) HEIC, WebP and AVIF. The picture is turned the right way up and
/// transparent areas are put on white.
pub fn load_image(path: &Path) -> Result<Bitmap> {
    let name = toolshed_kit::paths::name(path);
    let stream = winrt::file_stream(path)?;
    let decoder = BitmapDecoder::CreateAsync(&stream).and_then(|op| op.get()).map_err(|_| {
        let ext = toolshed_kit::paths::extension(path);
        match ext.as_str() {
            "heic" | "heif" => err!("Windows can't open {name}. HEIC pictures need the HEIF and HEVC extensions from the Microsoft Store."),
            "avif" => err!("Windows can't open {name}. AVIF pictures need the AV1 Video Extension from the Microsoft Store."),
            "webp" => err!("Windows can't open {name}. WebP pictures need the WebP Image Extension from the Microsoft Store."),
            _ => err!("Can't read {name} as an image."),
        }
    })?;
    let (width, height) = (decoder.OrientedPixelWidth()?, decoder.OrientedPixelHeight()?);
    if width == 0 || height == 0 || width as u64 * height as u64 > 200_000_000 {
        bail!("Can't read {name}: the picture is empty or too large.");
    }
    let failed = |_: windows::core::Error| err!("Can't read {name} as an image.");
    let pixels = decoder
        .GetPixelDataTransformedAsync(
            BitmapPixelFormat::Bgra8,
            BitmapAlphaMode::Premultiplied,
            &BitmapTransform::new()?,
            ExifOrientationMode::RespectExifOrientation,
            ColorManagementMode::DoNotColorManage,
        )
        .and_then(|op| op.get())
        .map_err(failed)?;
    let mut data = pixels.DetachPixelData().map_err(failed)?.to_vec();
    if data.len() != width as usize * height as usize * 4 {
        bail!("Can't read {name} as an image.");
    }
    for p in data.chunks_exact_mut(4) {
        let under = 255 - p[3];
        for c in &mut p[..3] {
            *c = c.saturating_add(under);
        }
        p[3] = 255;
    }
    Ok(Bitmap { width, height, data })
}

/// How much to resize an image before recognition: shrink what's over the engine's limit, and
/// enlarge small pictures (screenshots, cropped regions) so letters are tall enough to read.
pub fn ocr_scale(width: u32, height: u32) -> f64 {
    let limit = max_dimension() as f64;
    let longest = width.max(height) as f64;
    if longest > limit {
        return limit / longest;
    }
    // Screen text is roughly 10–16 px tall; the engine is most accurate around twice that.
    if longest <= 2600.0 {
        return (limit / longest).min(2.0);
    }
    1.0
}

/// Enlarges a pixel buffer for recognition when it's small (see [`ocr_scale`]). Returns the
/// recognized text with boxes in the original pixels.
pub fn recognize_small(bitmap: &Bitmap, language: &str) -> Result<Recognized> {
    let scale = ocr_scale(bitmap.width, bitmap.height);
    if scale <= 1.0 {
        return recognize(bitmap, language);
    }
    let engine = engine(language)?;
    let software = software_bitmap(&upscale(bitmap, scale))?;
    run(&engine, &software, scale)
}

/// Bilinear enlargement; plenty for making letters taller.
fn upscale(bitmap: &Bitmap, scale: f64) -> Bitmap {
    let (sw, sh) = (bitmap.width as usize, bitmap.height as usize);
    let (w, h) = (((sw as f64) * scale).round().max(1.0) as usize, ((sh as f64) * scale).round().max(1.0) as usize);
    let mut out = Bitmap::new(w as u32, h as u32);
    for y in 0..h {
        let fy = ((y as f64 + 0.5) / scale - 0.5).clamp(0.0, (sh - 1) as f64);
        let (y0, ty) = (fy.floor() as usize, fy.fract());
        let y1 = (y0 + 1).min(sh - 1);
        for x in 0..w {
            let fx = ((x as f64 + 0.5) / scale - 0.5).clamp(0.0, (sw - 1) as f64);
            let (x0, tx) = (fx.floor() as usize, fx.fract());
            let x1 = (x0 + 1).min(sw - 1);
            for c in 0..4 {
                let p = |xx: usize, yy: usize| bitmap.data[(yy * sw + xx) * 4 + c] as f64;
                let top = p(x0, y0) * (1.0 - tx) + p(x1, y0) * tx;
                let bottom = p(x0, y1) * (1.0 - tx) + p(x1, y1) * tx;
                out.data[(y * w + x) * 4 + c] = (top * (1.0 - ty) + bottom * ty).round() as u8;
            }
        }
    }
    out
}

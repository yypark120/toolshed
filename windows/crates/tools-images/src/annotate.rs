//! Annotate Image: arrows, boxes, highlights and text drawn onto a picture. The page draws the
//! same shapes while you work; this draws them into the saved copy with Direct2D and DirectWrite,
//! at the picture's full size. The port of AnnotateImageTool in NewTools.swift.

use crate::codec::{self, Format, Save};
use crate::preview::preview_image;
use crate::wic::{self, init_com, WinResult};
use image::{DynamicImage, RgbaImage};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use toolshed_kit::{bail, err, json, opt_str, Ctx, Result, Value};
use windows::core::{w, HSTRING};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows_numerics::Vector2;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Shape {
    Arrow,
    Box,
    Highlight,
    Text,
}

/// One thing drawn on the picture, in its pixels with the origin at the top left.
#[derive(Debug, Clone)]
pub struct Mark {
    pub shape: Shape,
    pub start: (f64, f64),
    pub end: (f64, f64),
    pub color: [u8; 3],
    pub width: f64,
    pub text: String,
}

impl Mark {
    pub fn from(v: &Value) -> Option<Mark> {
        let shape = match v["shape"].as_str()? {
            "arrow" => Shape::Arrow,
            "box" => Shape::Box,
            "highlight" => Shape::Highlight,
            "text" => Shape::Text,
            _ => return None,
        };
        let point = |p: &Value| Some((p[0].as_f64().filter(|v| v.is_finite())?, p[1].as_f64().filter(|v| v.is_finite())?));
        Some(Mark {
            shape,
            start: point(&v["start"])?,
            end: point(&v["end"])?,
            color: crate::appicon::parse_color(v["color"].as_str().unwrap_or("")),
            width: v["width"].as_f64().filter(|w| w.is_finite()).unwrap_or(4.0).clamp(0.5, 2000.0),
            text: v["text"].as_str().unwrap_or("").chars().take(2000).collect(),
        })
    }
}

/// A highlight multiplies the picture by its color at 40 %, so dark text stays dark.
fn highlight(image: &mut RgbaImage, mark: &Mark) {
    let (x0, x1) = (mark.start.0.min(mark.end.0), mark.start.0.max(mark.end.0));
    let (y0, y1) = (mark.start.1.min(mark.end.1), mark.start.1.max(mark.end.1));
    let (w, h) = image.dimensions();
    let span = |from: f64, to: f64, at: u32| (to.min(at as f64 + 1.0) - from.max(at as f64)).clamp(0.0, 1.0);
    for y in y0.max(0.0) as u32..(y1.ceil().max(0.0) as u32).min(h) {
        for x in x0.max(0.0) as u32..(x1.ceil().max(0.0) as u32).min(w) {
            let amount = 0.4 * span(x0, x1, x) * span(y0, y1, y);
            let pixel = image.get_pixel_mut(x, y);
            let behind = pixel[3] as f64 / 255.0;
            let out = amount + behind * (1.0 - amount);
            if out <= 0.0 {
                continue;
            }
            for c in 0..3 {
                let (under, over) = (pixel[c] as f64 / 255.0, mark.color[c] as f64 / 255.0);
                // Where the picture is see-through there is nothing to multiply with.
                let mixed = (1.0 - behind) * over + behind * under * over;
                let value = (amount * mixed + behind * (1.0 - amount) * under) / out;
                pixel[c] = (value * 255.0).round().clamp(0.0, 255.0) as u8;
            }
            pixel[3] = (out * 255.0).round() as u8;
        }
    }
}

struct Painter {
    d2d: ID2D1Factory,
    write: IDWriteFactory,
    wic: IWICImagingFactory,
}

impl Painter {
    fn new() -> WinResult<Painter> {
        init_com();
        unsafe {
            Ok(Painter {
                d2d: D2D1CreateFactory(D2D1_FACTORY_TYPE_MULTI_THREADED, None)?,
                write: DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?,
                wic: CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?,
            })
        }
    }

    fn layout(&self, mark: &Mark) -> WinResult<IDWriteTextLayout> {
        unsafe {
            let format = self.write.CreateTextFormat(
                w!("Segoe UI"),
                None,
                DWRITE_FONT_WEIGHT_BOLD,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                (mark.width * 6.0) as f32,
                &HSTRING::new(),
            )?;
            format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            let text: Vec<u16> = mark.text.encode_utf16().collect();
            self.write.CreateTextLayout(&text, &format, 0.0, 0.0)
        }
    }

    /// Draws one arrow, box or line of text over the picture.
    fn paint(&self, image: &mut RgbaImage, mark: &Mark, color: [u8; 3]) -> WinResult<()> {
        let width = mark.width;
        let (mut x0, mut y0) = (mark.start.0.min(mark.end.0), mark.start.1.min(mark.end.1));
        let (mut x1, mut y1) = (mark.start.0.max(mark.end.0), mark.start.1.max(mark.end.1));
        let mut layout = None;
        let pad = if mark.shape == Shape::Text {
            let l = self.layout(mark)?;
            let mut m = DWRITE_TEXT_METRICS::default();
            unsafe { l.GetMetrics(&mut m)? };
            (x0, y0) = mark.end;
            (x1, y1) = (x0 + m.widthIncludingTrailingWhitespace as f64, y0 + m.height as f64);
            layout = Some(l);
            width * 6.0
        } else {
            width * 5.0
        };
        // Only the part of the picture the mark reaches gets its own drawing surface.
        let (w, h) = image.dimensions();
        let left = (x0 - pad).floor().clamp(0.0, w as f64) as u32;
        let top = (y0 - pad).floor().clamp(0.0, h as f64) as u32;
        let right = (x1 + pad).ceil().clamp(0.0, w as f64) as u32;
        let bottom = (y1 + pad).ceil().clamp(0.0, h as f64) as u32;
        let (bw, bh) = (right.saturating_sub(left), bottom.saturating_sub(top));
        if bw == 0 || bh == 0 {
            return Ok(());
        }
        let point = |p: (f64, f64)| Vector2 { X: (p.0 - left as f64) as f32, Y: (p.1 - top as f64) as f32 };
        let mut overlay = vec![0u8; bw as usize * bh as usize * 4];
        unsafe {
            let bitmap = self.wic.CreateBitmap(bw, bh, &GUID_WICPixelFormat32bppPBGRA, WICBitmapCacheOnLoad)?;
            let properties = D2D1_RENDER_TARGET_PROPERTIES {
                pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
                dpiX: 96.0,
                dpiY: 96.0,
                ..Default::default()
            };
            let target = self.d2d.CreateWicBitmapRenderTarget(&bitmap, &properties)?;
            let solid = D2D1_COLOR_F { r: color[0] as f32 / 255.0, g: color[1] as f32 / 255.0, b: color[2] as f32 / 255.0, a: 1.0 };
            let brush = target.CreateSolidColorBrush(&solid, None)?;
            let round = self.d2d.CreateStrokeStyle(
                &D2D1_STROKE_STYLE_PROPERTIES {
                    startCap: D2D1_CAP_STYLE_ROUND,
                    endCap: D2D1_CAP_STYLE_ROUND,
                    lineJoin: D2D1_LINE_JOIN_ROUND,
                    ..Default::default()
                },
                None,
            )?;
            target.BeginDraw();
            target.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            match mark.shape {
                Shape::Box => {
                    let rect = D2D_RECT_F { left: point((x0, y0)).X, top: point((x0, y0)).Y, right: point((x1, y1)).X, bottom: point((x1, y1)).Y };
                    target.DrawRectangle(&rect, &brush, width as f32, &round);
                }
                Shape::Arrow => {
                    let angle = (mark.end.1 - mark.start.1).atan2(mark.end.0 - mark.start.0);
                    let head = width * 4.0;
                    let back = |turn: f64, length: f64| (mark.end.0 - length * (angle + turn).cos(), mark.end.1 - length * (angle + turn).sin());
                    // The line stops inside the head, so the tip stays sharp.
                    target.DrawLine(point(mark.start), point(back(0.0, head * 0.7)), &brush, width as f32, &round);
                    let path = self.d2d.CreatePathGeometry()?;
                    let sink = path.Open()?;
                    sink.BeginFigure(point(mark.end), D2D1_FIGURE_BEGIN_FILLED);
                    sink.AddLine(point(back(std::f64::consts::PI / 7.0, head)));
                    sink.AddLine(point(back(-std::f64::consts::PI / 7.0, head)));
                    sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                    sink.Close()?;
                    target.FillGeometry(&path, &brush, None);
                }
                Shape::Text => {
                    if let Some(layout) = &layout {
                        target.DrawTextLayout(point(mark.end), layout, &brush, D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT);
                    }
                }
                Shape::Highlight => {}
            }
            target.EndDraw(None, None)?;
            bitmap.CopyPixels(std::ptr::null(), bw * 4, &mut overlay)?;
        }
        for (y, row) in overlay.chunks_exact(bw as usize * 4).enumerate() {
            for (x, p) in row.chunks_exact(4).enumerate() {
                if p[3] == 0 {
                    continue;
                }
                let pixel = image.get_pixel_mut(left + x as u32, top + y as u32);
                let a = p[3] as u32;
                let behind = (pixel[3] as u32 * (255 - a) + 127) / 255;
                let out = a + behind;
                // The overlay is premultiplied BGRA.
                for c in 0..3 {
                    pixel[c] = ((p[2 - c] as u32 * 255 + pixel[c] as u32 * behind + out / 2) / out).min(255) as u8;
                }
                pixel[3] = out as u8;
            }
        }
        Ok(())
    }
}

/// The marks, in order, drawn into `image`. `icc` is the picture's color profile: the marks'
/// colors are sRGB and are brought into it.
pub fn draw(image: &mut RgbaImage, marks: &[Mark], icc: Option<&[u8]>) -> Result<()> {
    let painter = Painter::new().map_err(|e| err!("Couldn't draw on this image: {}", e.message()))?;
    for mark in marks {
        let mut color = [mark.color[0], mark.color[1], mark.color[2], 255];
        if icc.is_some() {
            wic::convert_colors(&mut color, 1, 1, None, icc);
        }
        let color = [color[0], color[1], color[2]];
        if mark.shape == Shape::Highlight {
            highlight(image, &Mark { color, ..mark.clone() });
        } else if mark.shape != Shape::Text || !mark.text.is_empty() {
            painter.paint(image, mark, color).map_err(|e| err!("Couldn't draw on this image: {}", e.message()))?;
        }
    }
    Ok(())
}

/// The picture with the marks on it, as a new PNG beside it.
pub fn render(ctx: &Ctx, input: &Path, marks: &[Mark]) -> Result<PathBuf> {
    let loaded = codec::load(input)?;
    ctx.check()?;
    let mut meta = loaded.color();
    meta.icc = meta.icc.filter(|_| loaded.image.color().has_color());
    let alpha = loaded.image.color().has_alpha();
    let mut image = loaded.image.into_rgba8();
    draw(&mut image, marks, meta.icc.as_deref())?;
    ctx.check()?;
    let image = DynamicImage::ImageRgba8(image);
    let image = if alpha { image } else { DynamicImage::ImageRgb8(image.into_rgb8()) };
    codec::save_beside(input, " annotated", "png", &image, Save::new(Format::Png, 1.0), &meta)
}

/// The copy of the open picture the page shows, removed when another one is opened.
static SHOWN: Mutex<Option<PathBuf>> = Mutex::new(None);

/// `open` {path} → {image, width, height}; `save` {path, marks: [{shape, start, end, color, width,
/// text}]} → {output}.
pub fn call(ctx: &Ctx, action: &str, args: &Value) -> Result<Value> {
    let path = PathBuf::from(opt_str(args, "path"));
    match action {
        "open" => {
            let shown = preview_image(&path, 2200)?;
            let (width, height) = crate::codec::dimensions(&path)?;
            let old = SHOWN.lock().unwrap_or_else(|p| p.into_inner()).replace(shown.clone());
            if let Some(folder) = old.as_deref().and_then(Path::parent) {
                let _ = std::fs::remove_dir_all(folder);
            }
            Ok(json!({ "image": shown, "width": width, "height": height }))
        }
        "save" => {
            let marks: Vec<Mark> = args["marks"].as_array().into_iter().flatten().filter_map(Mark::from).collect();
            if marks.is_empty() {
                bail!("Draw something on the picture first.");
            }
            Ok(json!({ "output": render(ctx, &path, &marks)? }))
        }
        _ => bail!("Unknown action: {action}"),
    }
}

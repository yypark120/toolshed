//! PDF pages to pixels with Windows' own renderer (Windows.Data.Pdf): offline, no extra programs.
//! One `Renderer` can be shared between threads; each page renders independently.

use crate::bitmap::Bitmap;
use crate::winrt;
use std::path::Path;
use toolshed_kit::{bail, err, Result, ToolError};
use windows::core::HSTRING;
use windows::Data::Pdf::{PdfDocument, PdfPageRenderOptions};
use windows::Graphics::Imaging::BitmapEncoder;
use windows::Storage::Streams::{IRandomAccessStream, InMemoryRandomAccessStream};
use windows::UI::Color;

pub struct Renderer {
    doc: PdfDocument,
    // The document reads from the stream for as long as it lives.
    _stream: IRandomAccessStream,
}

// SAFETY: `PdfDocument` is itself `Send + Sync`. The stream is only read by the document (never
// touched again from here), and the WinRT stream Windows makes over a COM stream is agile.
unsafe impl Send for Renderer {}
unsafe impl Sync for Renderer {}

/// The most pixels one page may take (about 1.6 GB of working memory at the limit).
const MAX_PIXELS: f64 = 400_000_000.0;

fn open_error(e: windows::core::Error) -> ToolError {
    // ERROR_WRONG_PASSWORD, as an HRESULT.
    if e.code().0 as u32 == 0x8007_052B {
        err!("This PDF is password-protected.")
    } else {
        err!("Can't open this PDF.")
    }
}

impl Renderer {
    pub fn open(path: &Path) -> Result<Renderer> {
        Self::from_stream(winrt::file_stream(path)?, None)
    }

    pub fn open_with_password(path: &Path, password: &str) -> Result<Renderer> {
        Self::from_stream(winrt::file_stream(path)?, Some(password))
    }

    /// Opens a PDF held in memory (a working copy that never touches the disk).
    pub fn open_bytes(bytes: &[u8]) -> Result<Renderer> {
        Self::from_stream(winrt::memory_stream(bytes)?, None)
    }

    fn from_stream(stream: IRandomAccessStream, password: Option<&str>) -> Result<Renderer> {
        let doc = match password.filter(|p| !p.is_empty()) {
            Some(p) => PdfDocument::LoadFromStreamWithPasswordAsync(&stream, &HSTRING::from(p)).and_then(|op| op.get()),
            None => PdfDocument::LoadFromStreamAsync(&stream).and_then(|op| op.get()),
        }
        .map_err(|e| if password.is_some() && e.code().0 as u32 == 0x8007_052B { err!("Wrong password.") } else { open_error(e) })?;
        Ok(Renderer { doc, _stream: stream })
    }

    pub fn page_count(&self) -> usize {
        self.doc.PageCount().unwrap_or(0) as usize
    }

    /// The page as it is displayed (cropped and turned), in points.
    pub fn page_size(&self, index: usize) -> Result<(f64, f64)> {
        let page = self.doc.GetPage(index as u32).map_err(|_| err!("Couldn't read page {}.", index + 1))?;
        let size = page.Size()?;
        // Windows reports 1/96-inch units as single-precision floats; round the noise away.
        let points = |v: f32| (v as f64 * 0.75 * 1000.0).round() / 1000.0;
        Ok((points(size.Width), points(size.Height)))
    }

    /// The pixel size a page renders to at `dpi`: truncated like the Mac's.
    pub fn pixel_size(&self, index: usize, dpi: f64) -> Result<(u32, u32)> {
        let (w, h) = self.page_size(index)?;
        let px = |points: f64| ((points * dpi / 72.0 + 1e-6).floor()).max(1.0);
        let (pw, ph) = (px(w), px(h));
        if pw * ph > MAX_PIXELS {
            bail!("Page {} is too large to render at this resolution. Try a lower DPI.", index + 1);
        }
        Ok((pw as u32, ph as u32))
    }

    /// Renders a page on white at `dpi` (72 = one pixel per point).
    pub fn render(&self, index: usize, dpi: f64) -> Result<Bitmap> {
        let (width, height) = self.pixel_size(index, dpi)?;
        self.render_to(index, width, height)
    }

    /// Renders a page to exactly this many pixels.
    pub fn render_to(&self, index: usize, width: u32, height: u32) -> Result<Bitmap> {
        winrt::init();
        let failed = |_: windows::core::Error| err!("Couldn't render page {}.", index + 1);
        let page = self.doc.GetPage(index as u32).map_err(failed)?;
        let options = PdfPageRenderOptions::new()?;
        options.SetDestinationWidth(width)?;
        options.SetDestinationHeight(height)?;
        options.SetBackgroundColor(Color { A: 255, R: 255, G: 255, B: 255 })?;
        // An uncompressed bitmap: nothing to encode here and nothing to decode on our side.
        options.SetBitmapEncoderId(BitmapEncoder::BmpEncoderId()?)?;
        let stream = InMemoryRandomAccessStream::new()?;
        page.RenderWithOptionsToStreamAsync(&stream, &options).and_then(|op| op.get()).map_err(failed)?;
        let bytes = winrt::stream_bytes(&stream).map_err(|_| err!("Couldn't render page {}.", index + 1))?;
        let _ = page.Close();
        Bitmap::from_bmp(&bytes)
    }
}

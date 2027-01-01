//! Drawing PDF pages to bitmaps with Windows' own PDF engine (`Windows.Data.Pdf`), and decoding
//! the image formats only Windows itself can read (HEIC, AVIF) through `Windows.Graphics.Imaging`.

use toolshed_kit::{bail, err, Result};
use windows::core::HSTRING;
use windows::Data::Pdf::{PdfDocument, PdfPageRenderOptions};
use windows::Graphics::Imaging::{BitmapAlphaMode, BitmapDecoder, BitmapEncoder, BitmapPixelFormat, BitmapTransform, ColorManagementMode, ExifOrientationMode};
use windows::Storage::Streams::{DataReader, DataWriter, InMemoryRandomAccessStream, IRandomAccessStream};
use windows::Win32::System::WinRT::{RoInitialize, RO_INIT_MULTITHREADED};

fn init() {
    // Fails harmlessly when the thread is already initialized.
    let _ = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };
}

fn stream_of(bytes: &[u8]) -> Result<InMemoryRandomAccessStream> {
    init();
    let stream = InMemoryRandomAccessStream::new()?;
    let writer = DataWriter::CreateDataWriter(&stream)?;
    writer.WriteBytes(bytes)?;
    writer.StoreAsync()?.get()?;
    writer.DetachStream()?;
    stream.Seek(0)?;
    Ok(stream)
}

fn bytes_of(stream: &IRandomAccessStream) -> Result<Vec<u8>> {
    let size = stream.Size()?;
    let size = u32::try_from(size).map_err(|_| err!("That image is too large."))?;
    let reader = DataReader::CreateDataReader(&stream.GetInputStreamAt(0)?)?;
    reader.LoadAsync(size)?.get()?;
    let mut bytes = vec![0; size as usize];
    reader.ReadBytes(&mut bytes)?;
    Ok(bytes)
}

/// A PDF loaded into Windows' renderer.
pub struct Renderer {
    doc: PdfDocument,
}

impl Renderer {
    pub fn load(bytes: &[u8], password: Option<&str>) -> Result<Renderer> {
        let stream = stream_of(bytes)?;
        let loading = match password.filter(|p| !p.is_empty()) {
            Some(password) => PdfDocument::LoadFromStreamWithPasswordAsync(&stream, &HSTRING::from(password)),
            None => PdfDocument::LoadFromStreamAsync(&stream),
        };
        let doc = loading.and_then(|op| op.get()).map_err(|_| err!("Windows can't display this PDF."))?;
        Ok(Renderer { doc })
    }

    pub fn page_count(&self) -> Result<u32> {
        Ok(self.doc.PageCount()?)
    }

    /// The page's shown size (after rotation and crop) in points.
    pub fn page_size(&self, index: u32) -> Result<(f64, f64)> {
        let size = self.doc.GetPage(index)?.Size()?;
        Ok((size.Width as f64 * 72.0 / 96.0, size.Height as f64 * 72.0 / 96.0))
    }

    /// The page as an image file (PNG, or BMP which is quicker to make and read) exactly
    /// `width` × `height` pixels, on white.
    pub fn render(&self, index: u32, width: u32, height: u32, bmp: bool) -> Result<Vec<u8>> {
        init();
        let page = self.doc.GetPage(index)?;
        let options = PdfPageRenderOptions::new()?;
        options.SetDestinationWidth(width.max(1))?;
        options.SetDestinationHeight(height.max(1))?;
        if bmp {
            options.SetBitmapEncoderId(BitmapEncoder::BmpEncoderId()?)?;
        }
        let out = InMemoryRandomAccessStream::new()?;
        page.RenderWithOptionsToStreamAsync(&out, &options)?.get()?;
        use windows::core::Interface;
        bytes_of(&out.cast::<IRandomAccessStream>()?)
    }
}

/// Decodes an image with whatever codecs Windows has (HEIC and AVIF need the free HEIF/AV1
/// extensions), upright and in sRGB, as 8-bit RGBA.
pub fn decode_with_windows(bytes: &[u8]) -> Result<(u32, u32, Vec<u8>)> {
    let stream = stream_of(bytes)?;
    let decoder = BitmapDecoder::CreateAsync(&stream)
        .and_then(|op| op.get())
        .map_err(|_| err!("Can't decode this image."))?;
    let width = decoder.OrientedPixelWidth()?;
    let height = decoder.OrientedPixelHeight()?;
    let data = decoder
        .GetPixelDataTransformedAsync(
            BitmapPixelFormat::Rgba8,
            BitmapAlphaMode::Straight,
            &BitmapTransform::new()?,
            ExifOrientationMode::RespectExifOrientation,
            ColorManagementMode::ColorManageToSRgb,
        )
        .and_then(|op| op.get())
        .map_err(|_| err!("Can't decode this image."))?
        .DetachPixelData()?;
    if data.len() != width as usize * height as usize * 4 {
        bail!("Can't decode this image.");
    }
    Ok((width, height, data.to_vec()))
}

/// Writes RGBA pixels as a HEIC file; fails when Windows has no HEIF/HEVC encoder installed.
pub fn encode_heic(width: u32, height: u32, rgba: &[u8]) -> Result<Vec<u8>> {
    init();
    let stream = InMemoryRandomAccessStream::new()?;
    let encoder = BitmapEncoder::CreateAsync(BitmapEncoder::HeifEncoderId()?, &stream)?.get()?;
    encoder.SetPixelData(BitmapPixelFormat::Rgba8, BitmapAlphaMode::Straight, width, height, 96.0, 96.0, rgba)?;
    encoder.FlushAsync()?.get()?;
    use windows::core::Interface;
    bytes_of(&stream.cast::<IRandomAccessStream>()?)
}

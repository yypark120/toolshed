//! A plain pixel buffer, and the fast paths in and out of it (PNG, JPEG, the BMP the PDF renderer
//! hands back).

use std::io::BufWriter;
use std::path::Path;
use toolshed_kit::{bail, err, Result};

/// 8-bit BGRA, rows top to bottom. BGRA because that is what Windows renders and reads.
#[derive(Clone)]
pub struct Bitmap {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

impl Bitmap {
    pub fn new(width: u32, height: u32) -> Bitmap {
        Bitmap { width, height, data: vec![0; width as usize * height as usize * 4] }
    }

    /// Reads the uncompressed BMP the PDF renderer writes (24 or 32 bits, either row order).
    pub fn from_bmp(bytes: &[u8]) -> Result<Bitmap> {
        let bad = || err!("Couldn't render the page.");
        if bytes.len() < 54 || &bytes[..2] != b"BM" {
            return Err(bad());
        }
        let u32_at = |i: usize| u32::from_le_bytes([bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]]);
        let offset = u32_at(10) as usize;
        let width = i32::from_le_bytes([bytes[18], bytes[19], bytes[20], bytes[21]]);
        let height = i32::from_le_bytes([bytes[22], bytes[23], bytes[24], bytes[25]]);
        let bpp = u16::from_le_bytes([bytes[28], bytes[29]]) as usize;
        let compression = u32_at(30);
        if width <= 0 || height == 0 || !(bpp == 24 || bpp == 32) || !(compression == 0 || compression == 3) {
            return Err(bad());
        }
        let (w, h) = (width as usize, height.unsigned_abs() as usize);
        let stride = (w * bpp / 8).div_ceil(4) * 4;
        if bytes.len() < offset + stride * h {
            return Err(bad());
        }
        let mut data = vec![0u8; w * h * 4];
        for row in 0..h {
            let source_row = if height > 0 { h - 1 - row } else { row };
            let source = &bytes[offset + source_row * stride..offset + source_row * stride + w * bpp / 8];
            let target = &mut data[row * w * 4..(row + 1) * w * 4];
            if bpp == 32 {
                target.copy_from_slice(source);
                // The renderer fills the page itself; alpha carries nothing.
                for pixel in target.chunks_exact_mut(4) {
                    pixel[3] = 255;
                }
            } else {
                for (t, s) in target.chunks_exact_mut(4).zip(source.chunks_exact(3)) {
                    t[0] = s[0];
                    t[1] = s[1];
                    t[2] = s[2];
                    t[3] = 255;
                }
            }
        }
        Ok(Bitmap { width: w as u32, height: h as u32, data })
    }

    /// The pixels as packed RGB, dropping alpha.
    pub fn rgb(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.width as usize * self.height as usize * 3);
        for p in self.data.chunks_exact(4) {
            out.extend_from_slice(&[p[2], p[1], p[0]]);
        }
        out
    }

    /// Paints an opaque rectangle (clipped to the image). Coordinates are pixels from the top left.
    pub fn fill_rect(&mut self, x0: f64, y0: f64, x1: f64, y1: f64, bgr: [u8; 3]) {
        let clamp = |v: f64, max: u32| v.max(0.0).min(max as f64) as usize;
        let (left, right) = (clamp(x0.min(x1).floor(), self.width), clamp(x0.max(x1).ceil(), self.width));
        let (top, bottom) = (clamp(y0.min(y1).floor(), self.height), clamp(y0.max(y1).ceil(), self.height));
        let w = self.width as usize;
        for y in top..bottom {
            for pixel in self.data[(y * w + left) * 4..(y * w + right) * 4].chunks_exact_mut(4) {
                pixel[0] = bgr[0];
                pixel[1] = bgr[1];
                pixel[2] = bgr[2];
                pixel[3] = 255;
            }
        }
    }

    /// Writes an opaque PNG. Tuned for speed: pages are big and the files are re-read at once.
    pub fn write_png(&self, path: &Path) -> Result<()> {
        let file = std::fs::File::create(path)?;
        let mut encoder = png::Encoder::new(BufWriter::with_capacity(1 << 16, file), self.width, self.height);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::Fast);
        let mut writer = encoder.write_header()?;
        writer.write_image_data(&self.rgb())?;
        writer.finish()?;
        Ok(())
    }

    /// Writes a PNG that keeps alpha (signatures).
    pub fn write_png_alpha(&self, path: &Path) -> Result<()> {
        let file = std::fs::File::create(path)?;
        let mut encoder = png::Encoder::new(BufWriter::new(file), self.width, self.height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header()?;
        let mut rgba = self.data.clone();
        for p in rgba.chunks_exact_mut(4) {
            p.swap(0, 2);
        }
        writer.write_image_data(&rgba)?;
        writer.finish()?;
        Ok(())
    }

    /// `quality` is 1…100.
    pub fn write_jpeg(&self, path: &Path, quality: u8) -> Result<()> {
        if self.width > u16::MAX as u32 || self.height > u16::MAX as u32 {
            bail!("That page is too large for a JPEG (over 65,535 pixels). Use PNG or a lower DPI.");
        }
        let file = std::fs::File::create(path)?;
        let encoder = jpeg_encoder::Encoder::new(BufWriter::with_capacity(1 << 16, file), quality);
        encoder.encode(&self.data, self.width as u16, self.height as u16, jpeg_encoder::ColorType::Bgra)?;
        Ok(())
    }

    /// JPEG bytes, for embedding in a PDF.
    pub fn jpeg_bytes(&self, quality: u8) -> Result<Vec<u8>> {
        if self.width > u16::MAX as u32 || self.height > u16::MAX as u32 {
            bail!("That page is too large to rebuild as an image.");
        }
        let mut out = Vec::new();
        let encoder = jpeg_encoder::Encoder::new(&mut out, quality);
        encoder.encode(&self.data, self.width as u16, self.height as u16, jpeg_encoder::ColorType::Bgra)?;
        Ok(out)
    }

    /// Decodes a PNG of any colour type into BGRA with straight alpha.
    pub fn from_png(bytes: &[u8]) -> Result<Bitmap> {
        let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
        decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
        let mut reader = decoder.read_info().map_err(|_| err!("That isn't a PNG image."))?;
        let size = reader.output_buffer_size().ok_or_else(|| err!("That image is too large."))?;
        let mut buffer = vec![0u8; size];
        let info = reader.next_frame(&mut buffer).map_err(|_| err!("Couldn't read the PNG image."))?;
        let (w, h) = (info.width as usize, info.height as usize);
        let channels = match info.color_type {
            png::ColorType::Grayscale => 1,
            png::ColorType::GrayscaleAlpha => 2,
            png::ColorType::Rgb => 3,
            png::ColorType::Rgba => 4,
            png::ColorType::Indexed => bail!("Couldn't read the PNG image."),
        };
        let mut data = Vec::with_capacity(w * h * 4);
        for p in buffer[..w * h * channels].chunks_exact(channels) {
            match channels {
                1 => data.extend_from_slice(&[p[0], p[0], p[0], 255]),
                2 => data.extend_from_slice(&[p[0], p[0], p[0], p[1]]),
                3 => data.extend_from_slice(&[p[2], p[1], p[0], 255]),
                _ => data.extend_from_slice(&[p[2], p[1], p[0], p[3]]),
            }
        }
        Ok(Bitmap { width: w as u32, height: h as u32, data })
    }
}

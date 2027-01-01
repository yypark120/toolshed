//! Reading and writing image files. The Windows counterpart of the Mac's `ImageFile` (ImageIO).
//!
//! * Loading turns the picture upright (EXIF orientation) and keeps hold of its color profile and
//!   metadata so an edited copy can carry them.
//! * JPEG decodes with zune-jpeg and encodes with an AVX2 encoder; resizing is SIMD Lanczos.
//! * HEIC and AVIF are read through WIC, which needs the matching Microsoft Store codec.

use crate::{exif, heif, wic};
use fast_image_resize as fir;
use image::metadata::Orientation;
use image::{DynamicImage, ImageBuffer, ImageDecoder, ImageFormat, ImageReader};
use rayon::prelude::*;
use std::borrow::Cow;
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};
use toolshed_kit::{bail, err, paths, Result};

/// What kind of file a picture came from.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Source {
    Jpeg,
    Png,
    Tiff,
    WebP,
    Heic,
    Avif,
    Gif,
    Bmp,
    Ico,
    Other,
}

/// The formats Toolshed writes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Format {
    Jpeg,
    Png,
    Tiff,
    WebP,
    Heic,
}

impl Format {
    pub fn parse(s: &str) -> Option<Format> {
        Some(match s.to_ascii_lowercase().as_str() {
            "jpeg" | "jpg" => Format::Jpeg,
            "png" => Format::Png,
            "tiff" | "tif" => Format::Tiff,
            "webp" => Format::WebP,
            "heic" | "heif" => Format::Heic,
            _ => return None,
        })
    }

    pub fn ext(self) -> &'static str {
        match self {
            Format::Jpeg => "jpg",
            Format::Png => "png",
            Format::Tiff => "tiff",
            Format::WebP => "webp",
            Format::Heic => "heic",
        }
    }

    pub fn lossy(self) -> bool {
        matches!(self, Format::Jpeg | Format::WebP | Format::Heic)
    }
}

/// What travels with a picture besides its pixels.
#[derive(Debug, Clone, Default)]
pub struct Meta {
    pub icc: Option<Vec<u8>>,
    /// EXIF as stored in the source (a TIFF block); it is adjusted when the copy is written.
    pub exif: Option<Vec<u8>>,
    pub xmp: Option<Vec<u8>>,
    /// IPTC as Photoshop image resources (what a JPEG keeps in APP13).
    pub iptc: Option<Vec<u8>>,
}

pub struct Loaded {
    /// Upright, 8 or 16 bits per channel, gray or RGB, with or without alpha.
    pub image: DynamicImage,
    pub source: Source,
    /// A WebP stored without loss: its copies are too.
    pub lossless: bool,
    meta: Meta,
}

impl Loaded {
    /// Everything: color profile, EXIF (date, camera, location), XMP, IPTC.
    pub fn metadata(&self) -> Meta {
        self.meta.clone()
    }

    /// Only the color profile, which is part of how the picture looks rather than data about it.
    pub fn color(&self) -> Meta {
        Meta { icc: self.meta.icc.clone(), ..Meta::default() }
    }

    /// The format an edited copy is saved in: the input's own when Toolshed can write it, else PNG.
    /// (HEIC falls back to JPEG on a PC without an HEVC encoder: both are lossy photo formats.)
    pub fn output_format(&self) -> Format {
        match self.source {
            Source::Jpeg => Format::Jpeg,
            Source::Png => Format::Png,
            Source::Tiff => Format::Tiff,
            Source::WebP => Format::WebP,
            Source::Heic if wic::can_write_heic() => Format::Heic,
            Source::Heic => Format::Jpeg,
            _ => Format::Png,
        }
    }

    /// The extension for a copy in `format`: the input's own spelling when the format is unchanged
    /// (`.JPG`, `.jpeg`, `.tif`), else the usual one.
    pub fn output_ext(&self, input: &Path, format: Format) -> String {
        let own = input.extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_default();
        if !own.is_empty() && Format::parse(&own) == Some(format) {
            own
        } else {
            format.ext().to_string()
        }
    }
}

fn sniff(data: &[u8]) -> Source {
    if let Some(brand) = heif::brand(data) {
        return match brand {
            heif::Brand::Heic => Source::Heic,
            heif::Brand::Avif => Source::Avif,
        };
    }
    match image::guess_format(data) {
        Ok(ImageFormat::Jpeg) => Source::Jpeg,
        Ok(ImageFormat::Png) => Source::Png,
        Ok(ImageFormat::Tiff) => Source::Tiff,
        Ok(ImageFormat::WebP) => Source::WebP,
        Ok(ImageFormat::Gif) => Source::Gif,
        Ok(ImageFormat::Bmp) => Source::Bmp,
        Ok(ImageFormat::Ico) => Source::Ico,
        _ => Source::Other,
    }
}

/// A picture's upright size in pixels, without decoding it when the header says enough.
pub fn dimensions(path: &Path) -> Result<(u32, u32)> {
    let header = || -> Option<(u32, u32)> {
        let reader = ImageReader::open(path).ok()?.with_guessed_format().ok()?;
        let mut decoder = reader.into_decoder().ok()?;
        let turned = matches!(
            decoder.orientation().ok()?,
            Orientation::Rotate90 | Orientation::Rotate270 | Orientation::Rotate90FlipH | Orientation::Rotate270FlipH
        );
        let (w, h) = decoder.dimensions();
        Some(if turned { (h, w) } else { (w, h) })
    };
    match header() {
        Some(size) => Ok(size),
        None => load(path).map(|l| (l.image.width(), l.image.height())),
    }
}

/// Decodes an image with its EXIF orientation applied.
pub fn load(path: &Path) -> Result<Loaded> {
    let data = std::fs::read(path).map_err(|_| err!("Can't read this image."))?;
    let source = sniff(&data);
    let mut loaded = match source {
        Source::Heic | Source::Avif | Source::Other => load_with_wic(path, &data, source)?,
        _ => match load_with_image(&data, source) {
            Ok(l) => l,
            // A second opinion: WIC reads some files the Rust decoders won't (CMYK TIFFs, odd BMPs).
            Err(_) => load_with_wic(path, &data, source)?,
        },
    };
    loaded.image = eight_or_sixteen(loaded.image);
    // A profile for another kind of pixel (CMYK, or gray on a picture that had to become RGB)
    // would be wrong on the copy.
    if let Some(icc) = &loaded.meta.icc {
        if !profile_fits(icc, &loaded.image) {
            loaded.meta.icc = None;
        }
    }
    Ok(loaded)
}

fn load_with_image(data: &[u8], source: Source) -> Result<Loaded> {
    let reader = ImageReader::new(Cursor::new(data)).with_guessed_format()?;
    let mut decoder = reader.into_decoder().map_err(|_| err!("Can't decode this image."))?;
    let meta = Meta {
        icc: decoder.icc_profile().ok().flatten().filter(|p| p.len() >= 128),
        exif: decoder.exif_metadata().ok().flatten(),
        xmp: decoder.xmp_metadata().ok().flatten(),
        iptc: decoder.iptc_metadata().ok().flatten(),
    };
    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let mut image = DynamicImage::from_decoder(decoder).map_err(|_| err!("Can't decode this image."))?;
    image.apply_orientation(orientation);
    let lossless = source == Source::WebP && webp_is_lossless(data);
    Ok(Loaded { image, source, lossless, meta })
}

fn load_with_wic(path: &Path, data: &[u8], source: Source) -> Result<Loaded> {
    let decoded = wic::decode(path).map_err(|_| match source {
        Source::Heic => err!(
            "This PC can't open HEIC photos yet. Install \"HEVC Video Extensions\" and \"HEIF Image Extensions\" from the Microsoft Store, then try again."
        ),
        Source::Avif => err!("This PC can't open AVIF images yet. Install \"AV1 Video Extension\" from the Microsoft Store, then try again."),
        Source::Other => err!("Can't read this image."),
        _ => err!("Can't decode this image."),
    })?;
    let mut image = decoded.image;
    let mut meta = Meta { icc: decoded.icc, ..Meta::default() };
    let heif = matches!(source, Source::Heic | Source::Avif);
    if heif {
        let items = heif::items(data);
        meta.exif = items.exif;
        meta.xmp = items.xmp;
    }
    // The HEIF codec hands out pixels that are already upright and reports no orientation; for every
    // other format WIC leaves the turning to the caller.
    if !heif {
        if let Some(o) = Orientation::from_exif(decoded.orientation as u8) {
            image.apply_orientation(o);
        }
    }
    Ok(Loaded { image, source, lossless: false, meta })
}

/// Float and other unusual layouts become 16-bit; everything else is left as decoded.
fn eight_or_sixteen(image: DynamicImage) -> DynamicImage {
    match image {
        DynamicImage::ImageLuma8(_)
        | DynamicImage::ImageLumaA8(_)
        | DynamicImage::ImageRgb8(_)
        | DynamicImage::ImageRgba8(_)
        | DynamicImage::ImageLuma16(_)
        | DynamicImage::ImageLumaA16(_)
        | DynamicImage::ImageRgb16(_)
        | DynamicImage::ImageRgba16(_) => image,
        other if other.color().has_alpha() => DynamicImage::ImageRgba16(other.to_rgba16()),
        other => DynamicImage::ImageRgb16(other.to_rgb16()),
    }
}

fn profile_fits(icc: &[u8], image: &DynamicImage) -> bool {
    let gray = !image.color().has_color();
    match icc.get(16..20) {
        Some(b"RGB ") => !gray,
        Some(b"GRAY") => gray,
        _ => false,
    }
}

fn webp_is_lossless(data: &[u8]) -> bool {
    let mut at = 12;
    let mut lossless = false;
    while at + 8 <= data.len() {
        let kind = &data[at..at + 4];
        let size = u32::from_le_bytes([data[at + 4], data[at + 5], data[at + 6], data[at + 7]]) as usize;
        match kind {
            b"VP8L" => lossless = true,
            b"VP8 " | b"ANIM" => return false,
            _ => {}
        }
        at = at.saturating_add(8 + size + (size & 1));
    }
    lossless
}

// MARK: Geometry

/// High-quality resampling (Lanczos, alpha handled properly), like CoreGraphics' `.high`.
pub fn resize(image: &DynamicImage, width: u32, height: u32) -> Result<DynamicImage> {
    let (width, height) = (width.max(1), height.max(1));
    if (image.width(), image.height()) == (width, height) {
        return Ok(image.clone());
    }
    if width as u64 * height as u64 > 400_000_000 {
        bail!("That would make an image of {width} × {height} pixels, which is too large.");
    }
    let mut out = DynamicImage::new(width, height, image.color());
    let options = fir::ResizeOptions::new().resize_alg(fir::ResizeAlg::Convolution(fir::FilterType::Lanczos3));
    fir::Resizer::new().resize(image, &mut out, &options).map_err(|_| err!("Couldn't resize."))?;
    Ok(out)
}

/// Shrinks the picture so its longest side is at most `max` pixels. Never enlarges.
pub fn fit(image: DynamicImage, max: u32) -> Result<DynamicImage> {
    let (w, h) = (image.width(), image.height());
    let longest = w.max(h);
    if longest <= max.max(1) {
        return Ok(image);
    }
    let scale = max.max(1) as f64 / longest as f64;
    resize(&image, (w as f64 * scale).round() as u32, (h as f64 * scale).round() as u32)
}

/// A quarter turn, clockwise or counter-clockwise. Works in 64-pixel tiles on every core, because
/// walking a large picture column by column misses the cache on every pixel.
pub fn quarter_turn(image: &DynamicImage, clockwise: bool) -> DynamicImage {
    fn turn<S: Copy + Default + Send + Sync, const N: usize>(src: &[S], w: usize, h: usize, clockwise: bool) -> Vec<S> {
        const TILE: usize = 64;
        let mut out = vec![S::default(); src.len()];
        // The new picture is h wide and w tall.
        out.par_chunks_mut(h * N * TILE).enumerate().for_each(|(band, rows)| {
            let y0 = band * TILE;
            let lines = rows.len() / (h * N);
            for x0 in (0..h).step_by(TILE) {
                for dy in 0..lines {
                    let y = y0 + dy;
                    for x in x0..(x0 + TILE).min(h) {
                        let (sx, sy) = if clockwise { (y, h - 1 - x) } else { (w - 1 - y, x) };
                        let from = (sy * w + sx) * N;
                        let to = (dy * h + x) * N;
                        rows[to..to + N].copy_from_slice(&src[from..from + N]);
                    }
                }
            }
        });
        out
    }
    let (w, h) = (image.width(), image.height());
    macro_rules! go {
        ($buffer:expr, $n:literal, $kind:ident) => {
            ImageBuffer::from_raw(h, w, turn::<_, $n>($buffer.as_raw(), w as usize, h as usize, clockwise)).map(DynamicImage::$kind)
        };
    }
    let turned = match image {
        DynamicImage::ImageLuma8(b) => go!(b, 1, ImageLuma8),
        DynamicImage::ImageLumaA8(b) => go!(b, 2, ImageLumaA8),
        DynamicImage::ImageRgb8(b) => go!(b, 3, ImageRgb8),
        DynamicImage::ImageRgba8(b) => go!(b, 4, ImageRgba8),
        DynamicImage::ImageLuma16(b) => go!(b, 1, ImageLuma16),
        DynamicImage::ImageLumaA16(b) => go!(b, 2, ImageLumaA16),
        DynamicImage::ImageRgb16(b) => go!(b, 3, ImageRgb16),
        DynamicImage::ImageRgba16(b) => go!(b, 4, ImageRgba16),
        _ => None,
    };
    turned.unwrap_or_else(|| if clockwise { image.rotate90() } else { image.rotate270() })
}

// MARK: Writing

#[derive(Debug, Clone, Copy)]
pub struct Save {
    pub format: Format,
    /// 0…1, for the lossy formats.
    pub quality: f64,
    /// WebP only: store without loss.
    pub lossless: bool,
    /// Spend a little longer for a smaller file (Compress Images).
    pub smallest: bool,
}

impl Save {
    pub fn new(format: Format, quality: f64) -> Save {
        Save { format, quality, lossless: false, smallest: false }
    }
}

/// Encodes `image` and writes it beside `input` as `<name><suffix>.<ext>`, never over an existing
/// file, even when several files are being saved at once.
pub fn save_beside(input: &Path, suffix: &str, ext: &str, image: &DynamicImage, save: Save, meta: &Meta) -> Result<PathBuf> {
    let bytes = encode(image, save, meta)?;
    write_beside(input, suffix, ext, &bytes)
}

pub fn write_beside(input: &Path, suffix: &str, ext: &str, bytes: &[u8]) -> Result<PathBuf> {
    for _ in 0..100 {
        let out = paths::beside(input, suffix, Some(ext));
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&out) {
            Ok(mut file) => {
                if let Err(e) = file.write_all(bytes).and_then(|_| file.flush()) {
                    drop(file);
                    let _ = std::fs::remove_file(&out);
                    bail!("Couldn't save the image: {e}");
                }
                return Ok(out);
            }
            // Another file in the same batch took the name first: ask for the next free one.
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => bail!("Couldn't save the image: {e}"),
        }
    }
    bail!("Couldn't save the image.")
}

pub fn encode(image: &DynamicImage, save: Save, meta: &Meta) -> Result<Vec<u8>> {
    let (w, h) = (image.width(), image.height());
    if w == 0 || h == 0 {
        bail!("Couldn't save the image.");
    }
    let mut meta = meta.clone();
    meta.exif = meta.exif.as_deref().and_then(|blob| exif::normalized(blob, w, h));
    if meta.icc.as_deref().is_some_and(|icc| !profile_fits(icc, image)) {
        meta.icc = None;
    }
    match save.format {
        Format::Jpeg => encode_jpeg(image, save, &meta),
        Format::Png => encode_png(image, &meta),
        Format::Tiff => encode_tiff(image, &meta),
        Format::WebP => encode_webp(image, save, &meta),
        Format::Heic => encode_heic(image, save, &meta),
    }
}

/// 8-bit pixels without alpha (gray or RGB), transparent areas filled with white.
fn opaque8(image: &DynamicImage) -> (Cow<'_, [u8]>, bool) {
    match image {
        DynamicImage::ImageLuma8(b) => (Cow::Borrowed(b.as_raw().as_slice()), true),
        DynamicImage::ImageRgb8(b) => (Cow::Borrowed(b.as_raw().as_slice()), false),
        DynamicImage::ImageLumaA8(b) => (Cow::Owned(b.as_raw().chunks_exact(2).map(|p| over_white(p[0], p[1])).collect()), true),
        DynamicImage::ImageRgba8(b) => {
            let mut out = Vec::with_capacity(b.as_raw().len() / 4 * 3);
            for p in b.as_raw().chunks_exact(4) {
                if p[3] == 255 {
                    out.extend_from_slice(&p[..3]);
                } else {
                    out.extend_from_slice(&[over_white(p[0], p[3]), over_white(p[1], p[3]), over_white(p[2], p[3])]);
                }
            }
            (Cow::Owned(out), false)
        }
        DynamicImage::ImageLuma16(_) => (Cow::Owned(image.to_luma8().into_raw()), true),
        other if !other.color().has_color() => {
            let la = other.to_luma_alpha8();
            (Cow::Owned(la.as_raw().chunks_exact(2).map(|p| over_white(p[0], p[1])).collect()), true)
        }
        other if other.color().has_alpha() => {
            let rgba = DynamicImage::ImageRgba8(other.to_rgba8());
            (Cow::Owned(opaque8(&rgba).0.into_owned()), false)
        }
        other => (Cow::Owned(other.to_rgb8().into_raw()), false),
    }
}

fn over_white(value: u8, alpha: u8) -> u8 {
    let a = alpha as u32;
    ((value as u32 * a + 255 * (255 - a) + 127) / 255) as u8
}

/// 8-bit pixels keeping alpha: (bytes, channels).
fn straight8(image: &DynamicImage) -> (Cow<'_, [u8]>, u32) {
    match image {
        DynamicImage::ImageLuma8(b) => (Cow::Borrowed(b.as_raw().as_slice()), 1),
        DynamicImage::ImageRgb8(b) => (Cow::Borrowed(b.as_raw().as_slice()), 3),
        DynamicImage::ImageRgba8(b) => (Cow::Borrowed(b.as_raw().as_slice()), 4),
        other if other.color().has_alpha() => (Cow::Owned(other.to_rgba8().into_raw()), 4),
        other if !other.color().has_color() => (Cow::Owned(other.to_luma8().into_raw()), 1),
        other => (Cow::Owned(other.to_rgb8().into_raw()), 3),
    }
}

fn percent(quality: f64) -> u8 {
    (quality * 100.0).round().clamp(1.0, 100.0) as u8
}

fn encode_jpeg(image: &DynamicImage, save: Save, meta: &Meta) -> Result<Vec<u8>> {
    let (w, h) = (image.width(), image.height());
    if w > 65_535 || h > 65_535 {
        bail!("A JPEG can't be more than 65,535 pixels wide or tall.");
    }
    let (pixels, gray) = opaque8(image);
    let quality = percent(save.quality);
    let mut out = Vec::with_capacity(pixels.len() / 6 + 4096);
    let mut encoder = jpeg_encoder::Encoder::new(&mut out, quality);
    // Full color resolution at the top of the range, 4:2:0 below it, as cameras and ImageIO do.
    encoder.set_sampling_factor(if quality >= 90 { jpeg_encoder::SamplingFactor::F_1_1 } else { jpeg_encoder::SamplingFactor::F_2_2 });
    encoder.set_chroma_subsampling_method(jpeg_encoder::ChromaSubsamplingMethod::Average);
    encoder.set_optimized_huffman_tables(save.smallest);
    let app = |e: &mut jpeg_encoder::Encoder<&mut Vec<u8>>, n: u8, header: &[u8], body: &[u8]| {
        if header.len() + body.len() <= 65_533 {
            let _ = e.add_app_segment(n, [header, body].concat());
        }
    };
    if let Some(exif) = &meta.exif {
        app(&mut encoder, 1, b"Exif\0\0", exif);
    }
    if let Some(xmp) = &meta.xmp {
        app(&mut encoder, 1, b"http://ns.adobe.com/xap/1.0/\0", xmp);
    }
    if let Some(iptc) = &meta.iptc {
        app(&mut encoder, 13, b"Photoshop 3.0\0", iptc);
    }
    if let Some(icc) = &meta.icc {
        let _ = encoder.add_icc_profile(icc);
    }
    let color = if gray { jpeg_encoder::ColorType::Luma } else { jpeg_encoder::ColorType::Rgb };
    encoder.encode(&pixels, w as u16, h as u16, color).map_err(|_| err!("Couldn't save the image."))?;
    Ok(out)
}

fn encode_png(image: &DynamicImage, meta: &Meta) -> Result<Vec<u8>> {
    let (w, h) = (image.width(), image.height());
    let (color, depth) = match image {
        DynamicImage::ImageLuma8(_) => (png::ColorType::Grayscale, png::BitDepth::Eight),
        DynamicImage::ImageLumaA8(_) => (png::ColorType::GrayscaleAlpha, png::BitDepth::Eight),
        DynamicImage::ImageRgb8(_) => (png::ColorType::Rgb, png::BitDepth::Eight),
        DynamicImage::ImageRgba8(_) => (png::ColorType::Rgba, png::BitDepth::Eight),
        DynamicImage::ImageLuma16(_) => (png::ColorType::Grayscale, png::BitDepth::Sixteen),
        DynamicImage::ImageLumaA16(_) => (png::ColorType::GrayscaleAlpha, png::BitDepth::Sixteen),
        DynamicImage::ImageRgb16(_) => (png::ColorType::Rgb, png::BitDepth::Sixteen),
        DynamicImage::ImageRgba16(_) => (png::ColorType::Rgba, png::BitDepth::Sixteen),
        _ => bail!("Couldn't save the image."),
    };
    // PNG stores 16-bit samples big-endian.
    let bytes: Cow<[u8]> = if depth == png::BitDepth::Sixteen {
        let native = image.as_bytes();
        Cow::Owned(native.chunks_exact(2).flat_map(|p| u16::from_ne_bytes([p[0], p[1]]).to_be_bytes()).collect())
    } else {
        Cow::Borrowed(image.as_bytes())
    };
    let mut info = png::Info::with_size(w, h);
    info.color_type = color;
    info.bit_depth = depth;
    if let Some(icc) = &meta.icc {
        info.icc_profile = Some(Cow::Owned(icc.clone()));
    }
    if let Some(exif) = &meta.exif {
        info.exif_metadata = Some(Cow::Owned(exif.clone()));
    }
    let mut out = Vec::with_capacity(bytes.len() / 2 + 4096);
    let mut encoder = png::Encoder::with_info(&mut out, info).map_err(|_| err!("Couldn't save the image."))?;
    // fdeflate: several times faster than zlib's default level for files a few percent larger.
    encoder.set_compression(png::Compression::Fast);
    if let Some(xmp) = meta.xmp.as_deref().and_then(|x| std::str::from_utf8(x).ok()) {
        let _ = encoder.add_itxt_chunk("XML:com.adobe.xmp".to_string(), xmp.to_string());
    }
    let mut writer = encoder.write_header().map_err(|_| err!("Couldn't save the image."))?;
    writer.write_image_data(&bytes).map_err(|_| err!("Couldn't save the image."))?;
    writer.finish().map_err(|_| err!("Couldn't save the image."))?;
    Ok(out)
}

fn encode_tiff(image: &DynamicImage, meta: &Meta) -> Result<Vec<u8>> {
    use tiff::encoder::{colortype, Compression, TiffEncoder};
    use tiff::tags::Tag;
    let (w, h) = (image.width(), image.height());
    let mut cursor = Cursor::new(Vec::with_capacity(image.as_bytes().len() / 2 + 4096));
    {
        let mut encoder = TiffEncoder::new(&mut cursor)
            .map_err(|_| err!("Couldn't save the image."))?
            .with_compression(Compression::Lzw)
            .with_predictor(tiff::tags::Predictor::Horizontal);
        let links = meta.exif.as_deref().map(|exif| crate::tiffmeta::write_directories(&mut encoder, exif)).unwrap_or_default();
        macro_rules! write {
            ($kind:ty, $data:expr) => {{
                let mut frame = encoder.new_image::<$kind>(w, h).map_err(|_| err!("Couldn't save the image."))?;
                if let Some(icc) = &meta.icc {
                    let _ = frame.encoder().write_tag(Tag::IccProfile, icc.as_slice());
                }
                if let Some(xmp) = &meta.xmp {
                    let _ = frame.encoder().write_tag(Tag::Unknown(700), xmp.as_slice());
                }
                for (tag, text) in &links.text {
                    let _ = frame.encoder().write_tag(Tag::from_u16_exhaustive(*tag), text.as_str());
                }
                if let Some(at) = links.exif {
                    let _ = frame.encoder().write_tag(Tag::ExifDirectory, at);
                }
                if let Some(at) = links.gps {
                    let _ = frame.encoder().write_tag(Tag::GpsDirectory, at);
                }
                frame.write_data($data).map_err(|_| err!("Couldn't save the image."))?;
            }};
        }
        match image {
            DynamicImage::ImageLuma8(b) => write!(colortype::Gray8, b.as_raw()),
            DynamicImage::ImageRgb8(b) => write!(colortype::RGB8, b.as_raw()),
            DynamicImage::ImageRgba8(b) => write!(colortype::RGBA8, b.as_raw()),
            DynamicImage::ImageLuma16(b) => write!(colortype::Gray16, b.as_raw()),
            DynamicImage::ImageRgb16(b) => write!(colortype::RGB16, b.as_raw()),
            DynamicImage::ImageRgba16(b) => write!(colortype::RGBA16, b.as_raw()),
            DynamicImage::ImageLumaA8(_) => write!(colortype::RGBA8, image.to_rgba8().as_raw()),
            _ => write!(colortype::RGBA16, image.to_rgba16().as_raw()),
        }
    }
    Ok(cursor.into_inner())
}

fn encode_webp(image: &DynamicImage, save: Save, meta: &Meta) -> Result<Vec<u8>> {
    use libwebp_sys as lw;
    let (w, h) = (image.width(), image.height());
    if w > 16_383 || h > 16_383 {
        bail!("A WebP image can't be more than 16,383 pixels wide or tall.");
    }
    let (pixels, channels) = straight8(image);
    // libwebp has no gray input: feed it RGB.
    let pixels: Cow<[u8]> = if channels == 1 { Cow::Owned(pixels.iter().flat_map(|v| [*v, *v, *v]).collect()) } else { pixels };
    let channels = if channels == 1 { 3 } else { channels };
    let encoded = unsafe {
        let mut config: lw::WebPConfig = std::mem::zeroed();
        if !lw::WebPInitConfig(&mut config) {
            bail!("Couldn't save the image.");
        }
        config.quality = percent(save.quality) as f32;
        config.thread_level = 1;
        if save.lossless {
            config.lossless = 1;
            config.quality = 40.0; // effort, not quality, when lossless
            config.method = 3;
            config.exact = 1;
        } else {
            config.method = if save.smallest { 4 } else { 2 };
        }
        let mut picture: lw::WebPPicture = std::mem::zeroed();
        if !lw::WebPPictureInit(&mut picture) {
            bail!("Couldn't save the image.");
        }
        picture.width = w as i32;
        picture.height = h as i32;
        picture.use_argb = save.lossless as i32;
        let stride = (w * channels) as i32;
        let imported =
            if channels == 4 { lw::WebPPictureImportRGBA(&mut picture, pixels.as_ptr(), stride) } else { lw::WebPPictureImportRGB(&mut picture, pixels.as_ptr(), stride) };
        let mut writer: lw::WebPMemoryWriter = std::mem::zeroed();
        lw::WebPMemoryWriterInit(&mut writer);
        picture.writer = Some(lw::WebPMemoryWrite);
        picture.custom_ptr = &mut writer as *mut _ as *mut std::ffi::c_void;
        let ok = imported != 0 && lw::WebPEncode(&config, &mut picture) != 0;
        let bytes = if ok && !writer.mem.is_null() { Some(std::slice::from_raw_parts(writer.mem, writer.size).to_vec()) } else { None };
        lw::WebPPictureFree(&mut picture);
        lw::WebPMemoryWriterClear(&mut writer);
        bytes.ok_or_else(|| err!("Couldn't save the image."))?
    };
    Ok(webp_with_metadata(encoded, w, h, channels == 4, meta))
}

/// Rebuilds a WebP file in the extended layout so it can carry a color profile, EXIF and XMP.
fn webp_with_metadata(encoded: Vec<u8>, width: u32, height: u32, alpha: bool, meta: &Meta) -> Vec<u8> {
    if meta.icc.is_none() && meta.exif.is_none() && meta.xmp.is_none() {
        return encoded;
    }
    // The picture's own chunks, minus any header libwebp wrote.
    let mut picture = Vec::new();
    let mut at = 12;
    while at + 8 <= encoded.len() {
        let size = u32::from_le_bytes([encoded[at + 4], encoded[at + 5], encoded[at + 6], encoded[at + 7]]) as usize;
        let end = (at + 8 + size + (size & 1)).min(encoded.len());
        if &encoded[at..at + 4] != b"VP8X" {
            picture.extend_from_slice(&encoded[at..end]);
            if (end - at) % 2 == 1 {
                picture.push(0);
            }
        }
        at = end;
    }
    fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], body: &[u8]) {
        out.extend_from_slice(kind);
        out.extend_from_slice(&(body.len() as u32).to_le_bytes());
        out.extend_from_slice(body);
        if body.len() % 2 == 1 {
            out.push(0);
        }
    }
    let mut flags = 0u8;
    if meta.icc.is_some() {
        flags |= 0x20;
    }
    if alpha {
        flags |= 0x10;
    }
    if meta.exif.is_some() {
        flags |= 0x08;
    }
    if meta.xmp.is_some() {
        flags |= 0x04;
    }
    let (cw, ch) = (width - 1, height - 1);
    let header = [flags, 0, 0, 0, cw as u8, (cw >> 8) as u8, (cw >> 16) as u8, ch as u8, (ch >> 8) as u8, (ch >> 16) as u8];
    let mut body = b"WEBP".to_vec();
    chunk(&mut body, b"VP8X", &header);
    if let Some(icc) = &meta.icc {
        chunk(&mut body, b"ICCP", icc);
    }
    body.extend_from_slice(&picture);
    if let Some(exif) = &meta.exif {
        chunk(&mut body, b"EXIF", exif);
    }
    if let Some(xmp) = &meta.xmp {
        chunk(&mut body, b"XMP ", xmp);
    }
    let mut out = b"RIFF".to_vec();
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend_from_slice(&body);
    out
}

fn encode_heic(image: &DynamicImage, save: Save, meta: &Meta) -> Result<Vec<u8>> {
    if !wic::can_write_heic() {
        bail!("This PC can't write HEIC: Windows has no HEVC encoder installed. Choose JPEG or WebP instead.");
    }
    let (pixels, channels) = straight8(image);
    let dir = paths::temp_dir()?;
    let out = dir.join("image.heic");
    let result = wic::encode_heic(&pixels, image.width(), image.height(), channels, save.quality as f32, meta.icc.as_deref(), &out)
        .map_err(|e| err!("Couldn't save the image as HEIC: {}", e.message()))
        .and_then(|_| std::fs::read(&out).map_err(|_| err!("Couldn't save the image.")));
    // The encoder takes the pixels and the color profile; EXIF and XMP are added to the file after.
    let result = result.map(|bytes| heif::add_metadata(&bytes, meta.exif.as_deref(), meta.xmp.as_deref()).unwrap_or(bytes));
    let _ = std::fs::remove_dir_all(&dir);
    result
}

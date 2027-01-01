//! Reading images upright, and putting them into PDFs without losing quality: JPEGs and most PNGs
//! go in byte for byte, everything else as lossless Flate (or JPEG when the source was already a
//! lossy photo format such as HEIC), with transparency kept and EXIF orientation applied.

use crate::render;
use image::{DynamicImage, ImageDecoder, ImageFormat};
use lopdf::{Dictionary, Document, Object, ObjectId, Stream};
use std::io::{Cursor, Read};
use std::path::Path;
use toolshed_kit::{bail, err, paths, Result};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Jpeg,
    Png,
    Tiff,
    Heic,
    Other,
}

fn kind_of(bytes: &[u8]) -> Kind {
    if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        Kind::Jpeg
    } else if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Kind::Png
    } else if bytes.starts_with(b"II*\0") || bytes.starts_with(b"MM\0*") {
        Kind::Tiff
    } else if bytes.len() > 12 && &bytes[4..8] == b"ftyp" && matches!(&bytes[8..12], b"heic" | b"heix" | b"heim" | b"heis" | b"hevc" | b"mif1" | b"msf1") {
        Kind::Heic
    } else {
        Kind::Other
    }
}

fn read(path: &Path) -> Result<Vec<u8>> {
    std::fs::read(path).map_err(|_| err!("Can't read {}.", paths::name(path)))
}

/// A decoded, upright image.
pub struct Raster {
    pub image: DynamicImage,
    pub icc: Option<Vec<u8>>,
    /// EXIF with the orientation reset, ready to write into a copy.
    pub exif: Option<Vec<u8>>,
    pub kind: Kind,
}

pub fn load(path: &Path) -> Result<Raster> {
    decode(&read(path)?)
}

fn decode(bytes: &[u8]) -> Result<Raster> {
    let kind = kind_of(bytes);
    let own = (|| -> Option<Raster> {
        let mut decoder = image::ImageReader::new(Cursor::new(bytes)).with_guessed_format().ok()?.into_decoder().ok()?;
        let orientation = decoder.orientation().ok()?;
        let icc = decoder.icc_profile().ok().flatten();
        let mut exif = decoder.exif_metadata().ok().flatten();
        let mut image = DynamicImage::from_decoder(decoder).ok()?;
        image.apply_orientation(orientation);
        if let Some(exif) = &mut exif {
            let _ = image::metadata::Orientation::remove_from_exif_chunk(exif);
        }
        Some(Raster { image, icc, exif, kind })
    })();
    if let Some(raster) = own {
        return Ok(raster);
    }
    // HEIC, AVIF and the odd TIFF: Windows' codecs. They hand back sRGB, already upright.
    let (width, height, rgba) = render::decode_with_windows(bytes)?;
    let image = image::RgbaImage::from_raw(width, height, rgba).ok_or_else(|| err!("Can't decode this image."))?;
    Ok(Raster { image: DynamicImage::ImageRgba8(image), icc: None, exif: None, kind })
}

/// An image ready to become a PDF XObject.
pub struct XImage {
    width: u32,
    height: u32,
    /// 1 to 8, as in EXIF: how the stored pixels must be turned when placed.
    orientation: u8,
    dict: Dictionary,
    data: Vec<u8>,
    smask: Option<(Dictionary, Vec<u8>)>,
    /// An ICC profile and how many channels it describes.
    icc: Option<(Vec<u8>, i64)>,
}

impl XImage {
    /// Width and height as the image should be seen.
    pub fn shown_size(&self) -> (f64, f64) {
        if self.orientation >= 5 {
            (self.height as f64, self.width as f64)
        } else {
            (self.width as f64, self.height as f64)
        }
    }

    /// The `cm` matrix that fills the rectangle `0 0 w h` with the upright image.
    pub fn matrix(&self, w: f64, h: f64) -> [f64; 6] {
        match self.orientation {
            2 => [-w, 0.0, 0.0, h, w, 0.0],
            3 => [-w, 0.0, 0.0, -h, w, h],
            4 => [w, 0.0, 0.0, -h, 0.0, h],
            5 => [0.0, -h, -w, 0.0, w, h],
            6 => [0.0, -h, w, 0.0, 0.0, h],
            7 => [0.0, h, w, 0.0, 0.0, 0.0],
            8 => [0.0, h, -w, 0.0, w, 0.0],
            _ => [w, 0.0, 0.0, h, 0.0, 0.0],
        }
    }

    /// Adds the image (with its transparency mask and colour profile) to the document.
    pub fn add_to(self, doc: &mut Document) -> ObjectId {
        let mut dict = self.dict;
        if let Some((profile, channels)) = self.icc {
            let device: Object = match channels {
                1 => "DeviceGray".into(),
                4 => "DeviceCMYK".into(),
                _ => "DeviceRGB".into(),
            };
            let mut profile_dict = Dictionary::new();
            profile_dict.set("N", channels);
            profile_dict.set("Alternate", device);
            let mut stream = Stream::new(profile_dict, profile);
            let _ = stream.compress();
            let profile = doc.add_object(stream);
            let space = Object::Array(vec!["ICCBased".into(), Object::Reference(profile)]);
            // An indexed image's palette is what's in the profile's colours.
            match dict.get(b"ColorSpace") {
                Ok(Object::Array(indexed)) => {
                    let mut indexed = indexed.clone();
                    indexed[1] = space;
                    dict.set("ColorSpace", Object::Array(indexed));
                }
                _ => dict.set("ColorSpace", space),
            }
        }
        if let Some((mask_dict, mask)) = self.smask {
            let mask = doc.add_object(Stream::new(mask_dict, mask).with_compression(false));
            dict.set("SMask", Object::Reference(mask));
        }
        doc.add_object(Stream::new(dict, self.data).with_compression(false))
    }
}

fn image_dict(width: u32, height: u32, space: Object, bits: u8, filter: &str) -> Dictionary {
    let mut dict = Dictionary::new();
    dict.set("Type", "XObject");
    dict.set("Subtype", "Image");
    dict.set("Width", width as i64);
    dict.set("Height", height as i64);
    dict.set("ColorSpace", space);
    dict.set("BitsPerComponent", bits as i64);
    dict.set("Filter", filter);
    dict
}

/// A profile is only usable if it describes the same kind of colour as the pixels.
fn matching_icc(icc: Option<Vec<u8>>, channels: i64) -> Option<(Vec<u8>, i64)> {
    let icc = icc?;
    let space: &[u8] = match channels {
        1 => b"GRAY",
        4 => b"CMYK",
        _ => b"RGB ",
    };
    (icc.get(16..20) == Some(space)).then_some((icc, channels))
}

pub fn prepare(path: &Path) -> Result<XImage> {
    let bytes = read(path)?;
    let direct = match kind_of(&bytes) {
        Kind::Jpeg => jpeg_passthrough(&bytes),
        Kind::Png => png_passthrough(&bytes, true),
        _ => None,
    };
    if let Some(image) = direct {
        return Ok(image);
    }
    let raster = decode(&bytes).map_err(|_| err!("Couldn't add {}.", paths::name(path)))?;
    let lossy = matches!(raster.kind, Kind::Heic) || is_lossy_webp(&bytes) || is_avif(&bytes) || raster.kind == Kind::Jpeg;
    encode(raster, lossy).ok_or_else(|| err!("Couldn't add {}.", paths::name(path)))
}

fn is_avif(bytes: &[u8]) -> bool {
    bytes.len() > 12 && &bytes[4..8] == b"ftyp" && matches!(&bytes[8..12], b"avif" | b"avis")
}

fn is_lossy_webp(bytes: &[u8]) -> bool {
    if bytes.len() < 16 || &bytes[..4] != b"RIFF" || &bytes[8..12] != b"WEBP" {
        return false;
    }
    let mut at = 12;
    while at + 8 <= bytes.len() {
        if &bytes[at..at + 4] == b"VP8 " {
            return true;
        }
        let size = u32::from_le_bytes([bytes[at + 4], bytes[at + 5], bytes[at + 6], bytes[at + 7]]) as usize;
        at = at.saturating_add(8 + size + size % 2);
    }
    false
}

fn encode(raster: Raster, lossy: bool) -> Option<XImage> {
    let Raster { image, icc, .. } = raster;
    let (width, height) = (image.width(), image.height());
    let gray = !image.color().has_color();
    let channels: i64 = if gray { 1 } else { 3 };
    let alpha: Option<Vec<u8>> = image
        .color()
        .has_alpha()
        .then(|| image.to_rgba8().pixels().map(|p| p.0[3]).collect::<Vec<u8>>())
        .filter(|a| a.iter().any(|&v| v < 255));
    let color = if gray { DynamicImage::ImageLuma8(image.to_luma8()) } else { DynamicImage::ImageRgb8(image.to_rgb8()) };
    drop(image);

    let space: Object = if gray { "DeviceGray".into() } else { "DeviceRGB".into() };
    let (dict, data) = if lossy && alpha.is_none() && width <= u16::MAX as u32 && height <= u16::MAX as u32 {
        let mut data = Vec::new();
        let encoder = jpeg_encoder::Encoder::new(&mut data, 92);
        let kind = if gray { jpeg_encoder::ColorType::Luma } else { jpeg_encoder::ColorType::Rgb };
        encoder.encode(color.as_bytes(), width as u16, height as u16, kind).ok()?;
        (image_dict(width, height, space, 8, "DCTDecode"), data)
    } else {
        let png = png_passthrough(&encode_png(&color)?, false)?;
        (png.dict, png.data)
    };
    let smask = match alpha {
        Some(alpha) => {
            let mask = DynamicImage::ImageLuma8(image::GrayImage::from_raw(width, height, alpha)?);
            let png = png_passthrough(&encode_png(&mask)?, false)?;
            Some((png.dict, png.data))
        }
        None => None,
    };
    Some(XImage { width, height, orientation: 1, dict, data, smask, icc: matching_icc(icc, channels) })
}

fn encode_png(image: &DynamicImage) -> Option<Vec<u8>> {
    use image::codecs::png::{CompressionType, FilterType, PngEncoder};
    let mut data = Vec::new();
    let encoder = PngEncoder::new_with_quality(&mut data, CompressionType::Default, FilterType::Adaptive);
    image.write_with_encoder(encoder).ok()?;
    Some(data)
}

struct Jpeg {
    width: u32,
    height: u32,
    channels: i64,
    orientation: u8,
    icc: Option<Vec<u8>>,
    /// Written by Adobe software, whose four-channel JPEGs store inverted ink.
    adobe: bool,
}

/// Reads a JPEG's headers. `None` for the rare kinds a PDF viewer can't show (12-bit, lossless,
/// arithmetic), which are decoded and re-encoded instead.
fn jpeg_info(bytes: &[u8]) -> Option<Jpeg> {
    let mut at = 2;
    let mut orientation = 1;
    let mut adobe = false;
    let mut icc_parts: Vec<(u8, &[u8])> = Vec::new();
    loop {
        if *bytes.get(at)? != 0xff {
            return None;
        }
        let marker = *bytes.get(at + 1)?;
        match marker {
            0xff => {
                at += 1;
                continue;
            }
            0x01 | 0xd0..=0xd8 => {
                at += 2;
                continue;
            }
            0xd9 | 0xda => return None, // image data before any frame header
            _ => {}
        }
        let length = u16::from_be_bytes([*bytes.get(at + 2)?, *bytes.get(at + 3)?]) as usize;
        let body = bytes.get(at + 4..at + 2 + length)?;
        match marker {
            0xc0..=0xc2 => {
                if *body.first()? != 8 {
                    return None;
                }
                let height = u16::from_be_bytes([*body.get(1)?, *body.get(2)?]) as u32;
                let width = u16::from_be_bytes([*body.get(3)?, *body.get(4)?]) as u32;
                let channels = *body.get(5)? as i64;
                if width == 0 || height == 0 || !matches!(channels, 1 | 3 | 4) {
                    return None;
                }
                icc_parts.sort_by_key(|p| p.0);
                let icc: Vec<u8> = icc_parts.iter().flat_map(|p| p.1.iter().copied()).collect();
                return Some(Jpeg { width, height, channels, orientation, icc: (!icc.is_empty()).then_some(icc), adobe });
            }
            0xc3 | 0xc5..=0xc7 | 0xc9..=0xcb | 0xcd..=0xcf => return None,
            0xe1 if body.starts_with(b"Exif\0\0") => {
                if let Some(found) = image::metadata::Orientation::from_exif_chunk(&body[6..]) {
                    orientation = found.to_exif();
                }
            }
            0xe2 if body.starts_with(b"ICC_PROFILE\0") && body.len() > 14 => icc_parts.push((body[12], &body[14..])),
            0xee if body.starts_with(b"Adobe") => adobe = true,
            _ => {}
        }
        at += 2 + length;
    }
}

fn jpeg_passthrough(bytes: &[u8]) -> Option<XImage> {
    let info = jpeg_info(bytes)?;
    // A file that was cut off would leave a page that can't be shown.
    let tail = &bytes[bytes.len().saturating_sub(64)..];
    if !tail.windows(2).any(|w| w == [0xff, 0xd9]) && image::load_from_memory_with_format(bytes, ImageFormat::Jpeg).is_err() {
        return None;
    }
    let space: Object = match info.channels {
        1 => "DeviceGray".into(),
        4 => "DeviceCMYK".into(),
        _ => "DeviceRGB".into(),
    };
    let mut dict = image_dict(info.width, info.height, space, 8, "DCTDecode");
    if info.channels == 4 && info.adobe {
        dict.set("Decode", Object::Array([1, 0, 1, 0, 1, 0, 1, 0].into_iter().map(Object::Integer).collect()));
    }
    Some(XImage {
        width: info.width,
        height: info.height,
        orientation: info.orientation,
        dict,
        data: bytes.to_vec(),
        smask: None,
        icc: matching_icc(info.icc, info.channels),
    })
}

/// A PNG's compressed rows are exactly what PDF's Flate filter with a PNG predictor reads, so
/// opaque, non-interlaced PNGs up to 8 bits go in untouched. `check` verifies that the data
/// really unpacks to the promised size (skipped for PNGs we have just made ourselves).
fn png_passthrough(bytes: &[u8], check: bool) -> Option<XImage> {
    let mut at = 8;
    let (mut width, mut height, mut depth, mut color) = (0u32, 0u32, 0u8, 0u8);
    let mut data = Vec::new();
    let mut palette: Vec<u8> = Vec::new();
    let mut icc = None;
    let mut orientation = 1;
    while at + 12 <= bytes.len() {
        let length = u32::from_be_bytes(bytes[at..at + 4].try_into().ok()?) as usize;
        let name = &bytes[at + 4..at + 8];
        let body = bytes.get(at + 8..at.checked_add(8)?.checked_add(length)?)?;
        match name {
            b"IHDR" => {
                if body.len() < 13 || body[12] != 0 {
                    return None; // interlaced
                }
                width = u32::from_be_bytes(body[0..4].try_into().ok()?);
                height = u32::from_be_bytes(body[4..8].try_into().ok()?);
                depth = body[8];
                color = body[9];
                let supported = match color {
                    0 | 3 => matches!(depth, 1 | 2 | 4 | 8),
                    2 => depth == 8,
                    _ => false,
                };
                if !supported || width == 0 || height == 0 {
                    return None;
                }
            }
            b"PLTE" => palette = body.to_vec(),
            b"tRNS" | b"acTL" => return None,
            b"iCCP" => {
                let start = body.iter().position(|&b| b == 0)? + 2;
                let mut profile = Vec::new();
                flate2::read::ZlibDecoder::new(body.get(start..)?).take(16 << 20).read_to_end(&mut profile).ok()?;
                icc = Some(profile);
            }
            b"eXIf" => {
                if let Some(found) = image::metadata::Orientation::from_exif_chunk(body) {
                    orientation = found.to_exif();
                }
            }
            b"IDAT" => data.extend_from_slice(body),
            b"IEND" => break,
            _ => {}
        }
        at += 12 + length;
    }
    if data.is_empty() || width == 0 {
        return None;
    }
    let colors: u64 = if color == 2 { 3 } else { 1 };
    if check {
        let row = (width as u64 * colors * depth as u64).div_ceil(8) + 1;
        let expected = row.checked_mul(height as u64)?;
        let unpacked = std::io::copy(&mut flate2::read::ZlibDecoder::new(&data[..]).take(expected + 1), &mut std::io::sink()).ok()?;
        if unpacked != expected {
            return None;
        }
    }
    let space: Object = match color {
        0 => "DeviceGray".into(),
        2 => "DeviceRGB".into(),
        _ => {
            if palette.len() < 3 {
                return None;
            }
            let last = (palette.len() / 3).min(1 << depth) - 1;
            palette.truncate((last + 1) * 3);
            Object::Array(vec!["Indexed".into(), "DeviceRGB".into(), Object::Integer(last as i64), Object::String(palette, lopdf::StringFormat::Hexadecimal)])
        }
    };
    let mut dict = image_dict(width, height, space, depth, "FlateDecode");
    let mut params = Dictionary::new();
    params.set("Predictor", 15);
    params.set("Colors", colors as i64);
    params.set("BitsPerComponent", depth as i64);
    params.set("Columns", width as i64);
    dict.set("DecodeParms", Object::Dictionary(params));
    let channels = if color == 0 { 1 } else { 3 };
    Some(XImage { width, height, orientation, dict, data, smask: None, icc: matching_icc(icc, channels) })
}

/// Saves `image` as `kind` with the profile and EXIF of the original where the format holds them.
pub fn save(image: &DynamicImage, kind: Kind, icc: Option<&[u8]>, exif: Option<&[u8]>, out: &Path) -> Result<()> {
    let (width, height) = (image.width(), image.height());
    let data = match kind {
        Kind::Jpeg => {
            if width > u16::MAX as u32 || height > u16::MAX as u32 {
                bail!("That image is too large to save as JPEG.");
            }
            let mut data = Vec::new();
            let mut encoder = jpeg_encoder::Encoder::new(&mut data, 92);
            if let Some(exif) = exif.filter(|e| e.len() < 65_500) {
                let mut segment = b"Exif\0\0".to_vec();
                segment.extend_from_slice(exif);
                encoder.add_app_segment(1, segment)?;
            }
            if let Some(icc) = icc {
                encoder.add_icc_profile(icc)?;
            }
            let gray = !image.color().has_color();
            if gray {
                let pixels = image.as_luma8().map_or_else(|| std::borrow::Cow::Owned(image.to_luma8()), std::borrow::Cow::Borrowed);
                encoder.encode(pixels.as_raw(), width as u16, height as u16, jpeg_encoder::ColorType::Luma)?;
            } else {
                let pixels = image.as_rgb8().map_or_else(|| std::borrow::Cow::Owned(image.to_rgb8()), std::borrow::Cow::Borrowed);
                encoder.encode(pixels.as_raw(), width as u16, height as u16, jpeg_encoder::ColorType::Rgb)?;
            }
            data
        }
        Kind::Heic => render::encode_heic(width, height, image.to_rgba8().as_raw())?,
        Kind::Tiff => {
            use image::ImageEncoder;
            let mut data = Cursor::new(Vec::new());
            let mut encoder = image::codecs::tiff::TiffEncoder::new(&mut data);
            if let Some(icc) = icc {
                let _ = encoder.set_icc_profile(icc.to_vec());
            }
            encoder.write_image(image.as_bytes(), width, height, image.color().into())?;
            data.into_inner()
        }
        _ => {
            use image::codecs::png::{CompressionType, FilterType, PngEncoder};
            use image::ImageEncoder;
            let mut data = Vec::new();
            let mut encoder = PngEncoder::new_with_quality(&mut data, CompressionType::Fast, FilterType::Adaptive);
            if let Some(icc) = icc {
                let _ = encoder.set_icc_profile(icc.to_vec());
            }
            if let Some(exif) = exif {
                let _ = encoder.set_exif_metadata(exif.to_vec());
            }
            image.write_with_encoder(encoder)?;
            data
        }
    };
    if let Err(e) = std::fs::write(out, data) {
        let _ = std::fs::remove_file(out);
        bail!("Couldn't save the image: {e}");
    }
    Ok(())
}

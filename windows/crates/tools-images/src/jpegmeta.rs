//! Removes metadata from a JPEG without re-encoding it: the compressed picture is copied byte for
//! byte. Ported from `JPEGMetadata.swift`. Deliberately strict: anything it doesn't fully
//! understand returns `None` and the caller re-encodes instead.

use crate::exif;
use std::collections::HashMap;
use zune_core::bytestream::ZCursor;
use zune_core::options::DecoderOptions;
use zune_jpeg::JpegDecoder;

/// A clean copy of the JPEG in `data`, or `None` unless the result checks out.
pub fn clean(data: &[u8]) -> Option<Vec<u8>> {
    let orientation = source_orientation(data)?;
    let clean = strip(data, orientation)?;
    (is_clean(&clean, orientation) && same_pixels(data, &clean)).then_some(clean)
}

fn headers(data: &[u8]) -> Option<JpegDecoder<ZCursor<&[u8]>>> {
    let mut decoder = JpegDecoder::new_with_options(ZCursor::new(data), DecoderOptions::default().set_strict_mode(false));
    decoder.decode_headers().ok()?;
    Some(decoder)
}

/// The orientation the file asks viewers to apply (1 when it says nothing).
fn source_orientation(data: &[u8]) -> Option<u16> {
    let decoder = headers(data)?;
    Some(decoder.exif().map(|blob| exif::orientation(blob)).unwrap_or(1))
}

/// The JPEG with only what's needed to show it: picture data, a plain JFIF header, ICC profile,
/// Adobe color transform and the orientation. Everything after the end-of-image marker is dropped,
/// which takes motion-photo video and other appended data with it.
pub fn strip(b: &[u8], orientation: u16) -> Option<Vec<u8>> {
    if !(1..=8).contains(&orientation) {
        return None;
    }
    if b.len() <= 4 || b[0] != 0xFF || b[1] != 0xD8 {
        return None;
    }
    let mut out = Vec::with_capacity(b.len());
    out.extend_from_slice(&[0xFF, 0xD8]);
    let mut orientation_at = 2;
    let (mut i, mut components, mut scans, mut has_adobe) = (2usize, 0usize, 0usize, false);
    let mut icc: HashMap<usize, &[u8]> = HashMap::new();
    let mut icc_count = 0usize;

    loop {
        // A marker is 0xFF, optionally more 0xFF fill bytes (not copied), then its code.
        if i >= b.len() || b[i] != 0xFF {
            return None;
        }
        while i < b.len() && b[i] == 0xFF {
            i += 1;
        }
        if i >= b.len() {
            return None;
        }
        let marker = b[i];
        i += 1;
        if marker == 0xD9 {
            break;
        }
        if i + 2 > b.len() {
            return None;
        }
        let length = (b[i] as usize) << 8 | b[i + 1] as usize;
        if length < 2 || i + length > b.len() {
            return None;
        }
        let body = &b[i + 2..i + length];
        i += length;
        let starts = |tag: &[u8]| body.starts_with(tag);
        let keep = |out: &mut Vec<u8>| {
            out.extend_from_slice(&[0xFF, marker, (length >> 8) as u8, (length & 0xFF) as u8]);
            out.extend_from_slice(body);
        };

        match marker {
            0xE0 => {
                if starts(b"JFIF\0") {
                    // Only straight after SOI, with square pixels and no embedded thumbnail. ImageIO
                    // tags the header of a multi-picture file with a trailing "AMPF".
                    let shape_ok = body.len() == 14 || (body.len() == 18 && body.ends_with(b"AMPF"));
                    if !(out.len() == 2 && shape_ok && body[8] == body[10] && body[9] == body[11] && body[12] == 0 && body[13] == 0) {
                        return None;
                    }
                    // Written fresh with the 72 dpi a re-encode would write, not the camera's or scanner's.
                    out.extend_from_slice(&[0xFF, 0xE0, 0, 16]);
                    out.extend_from_slice(b"JFIF\0");
                    out.extend_from_slice(&[1, 1, 0, 0, 72, 0, 72, 0, 0]);
                    orientation_at = out.len();
                } else if !starts(b"JFXX\0") {
                    return None; // JFXX is a thumbnail
                }
            }
            // EXIF (with its thumbnail, GPS, maker notes), XMP and extended XMP
            0xE1 => {
                if !(starts(b"Exif\0") || starts(b"http://ns.adobe.com/xap/1.0/\0") || starts(b"http://ns.adobe.com/xmp/extension/\0")) {
                    return None;
                }
            }
            0xE2 => {
                if starts(b"ICC_PROFILE\0") {
                    if body.len() <= 14 {
                        return None;
                    }
                    let (index, count) = (body[12] as usize, body[13] as usize);
                    if !(index >= 1 && index <= count && (icc_count == 0 || icc_count == count) && !icc.contains_key(&index)) {
                        return None;
                    }
                    icc_count = count;
                    icc.insert(index, &body[14..]);
                    keep(&mut out);
                } else if !starts(b"urn:iso:std:iso:ts:21496:-1\0") {
                    // Includes MPF (HDR gain map, depth and other multi-picture files): those decode
                    // differently from a single image, so the pixel check couldn't pass.
                    return None;
                }
            }
            // ImageIO's decoding index for very large images; its offsets would be stale
            0xEA => {
                if !starts(b"AROT\0") {
                    return None;
                }
            }
            // IPTC
            0xED => {
                if !starts(b"Photoshop 3.0\0") {
                    return None;
                }
            }
            // comment
            0xFE => {}
            0xEE => {
                if !(starts(b"Adobe") && body.len() == 12 && !has_adobe) {
                    return None;
                }
                has_adobe = true;
                keep(&mut out);
            }
            // quantization tables
            0xDB => {
                let mut p = 0;
                while p < body.len() {
                    if !(body[p] >> 4 <= 1 && body[p] & 0x0F <= 3) {
                        return None;
                    }
                    p += 1 + 64 * ((body[p] >> 4) as usize + 1);
                }
                if p != body.len() {
                    return None;
                }
                keep(&mut out);
            }
            // Huffman tables
            0xC4 => {
                let mut p = 0;
                while p < body.len() {
                    if p + 17 > body.len() {
                        return None;
                    }
                    p += 17 + body[p + 1..p + 17].iter().map(|v| *v as usize).sum::<usize>();
                }
                if p != body.len() {
                    return None;
                }
                keep(&mut out);
            }
            // restart interval
            0xDD => {
                if body.len() != 2 {
                    return None;
                }
                keep(&mut out);
            }
            // baseline, extended and progressive Huffman; 8-bit gray or 3-channel
            0xC0 | 0xC1 | 0xC2 => {
                if !(components == 0 && body.len() >= 6 && body[0] == 8) {
                    return None;
                }
                components = body[5] as usize;
                if !((components == 1 || components == 3) && body.len() == 6 + 3 * components) {
                    return None;
                }
                keep(&mut out);
            }
            // a scan: header, then compressed data up to the next real marker
            0xDA => {
                if !(components > 0 && !body.is_empty() && body.len() == 4 + 2 * body[0] as usize) {
                    return None;
                }
                keep(&mut out);
                scans += 1;
                let start = i;
                loop {
                    i += b.get(i..)?.iter().position(|v| *v == 0xFF)?; // None: truncated
                    if i + 1 >= b.len() {
                        return None;
                    }
                    // FF00 is a literal 0xFF and FFD0–FFD7 are restart markers: both are picture data.
                    if b[i + 1] == 0 || (0xD0..=0xD7).contains(&b[i + 1]) {
                        i += 2;
                    } else {
                        break;
                    }
                }
                out.extend_from_slice(&b[start..i]);
            }
            // arithmetic, lossless, hierarchical, unknown APPn…
            _ => return None,
        }
    }

    if scans == 0 {
        return None;
    }
    if icc_count > 0 {
        // The profile must be complete, and no longer than it says it is.
        if icc.len() != icc_count {
            return None;
        }
        let mut profile = Vec::new();
        for index in 1..=icc_count {
            profile.extend_from_slice(icc.get(&index)?);
        }
        let declared = profile.get(..4)?.iter().fold(0usize, |v, x| v << 8 | *x as usize);
        if !(profile.len() >= 128 && declared == profile.len() && &profile[36..40] == b"acsp") {
            return None;
        }
    }
    out.extend_from_slice(&[0xFF, 0xD9]);
    if orientation != 1 {
        // A new EXIF block holding the orientation tag and nothing else.
        let mut block = vec![0xFF, 0xE1, 0, 34];
        block.extend_from_slice(b"Exif\0\0");
        block.extend_from_slice(&exif::orientation_only(orientation as u8));
        out.splice(orientation_at..orientation_at, block);
    }
    Some(out)
}

/// A second opinion, from a separate walk over the result and from the decoder: one picture, nothing
/// after it, and no segment beyond the ones that describe the picture.
pub fn is_clean(data: &[u8], orientation: u16) -> bool {
    let check = || -> Option<bool> {
        if !data.starts_with(&[0xFF, 0xD8]) {
            return Some(false);
        }
        let mut i = 2;
        let mut exif_blocks = 0;
        loop {
            if *data.get(i)? != 0xFF {
                return Some(false);
            }
            let marker = *data.get(i + 1)?;
            i += 2;
            if marker == 0xD9 {
                break;
            }
            let length = (*data.get(i)? as usize) << 8 | *data.get(i + 1)? as usize;
            let body = data.get(i + 2..i + length)?;
            i += length;
            match marker {
                0xE0 => {
                    if body != [b'J', b'F', b'I', b'F', 0, 1, 1, 0, 0, 72, 0, 72, 0, 0] {
                        return Some(false);
                    }
                }
                0xE1 => {
                    // Only the orientation block this module writes.
                    let expected = [&b"Exif\0\0"[..], &exif::orientation_only(orientation as u8)].concat();
                    exif_blocks += 1;
                    if orientation == 1 || exif_blocks > 1 || body != expected {
                        return Some(false);
                    }
                }
                0xE2 => {
                    if !body.starts_with(b"ICC_PROFILE\0") {
                        return Some(false);
                    }
                }
                0xEE | 0xDB | 0xC4 | 0xDD | 0xC0 | 0xC1 | 0xC2 => {}
                0xDA => loop {
                    i += data.get(i..)?.iter().position(|v| *v == 0xFF)?;
                    let next = *data.get(i + 1)?;
                    if next == 0 || (0xD0..=0xD7).contains(&next) {
                        i += 2;
                    } else {
                        break;
                    }
                },
                _ => return Some(false),
            }
        }
        if i != data.len() || (orientation != 1 && exif_blocks != 1) {
            return Some(false);
        }
        // And the decoder agrees about what is left in the file.
        let decoder = headers(data)?;
        let seen = decoder.exif().map(|blob| exif::orientation(blob)).unwrap_or(1);
        Some(seen == orientation && decoder.xmp().is_none() && decoder.iptc().is_none())
    };
    check().unwrap_or(false)
}

/// Both decode to the same bytes, in the same layout, with the same color profile.
pub fn same_pixels(a: &[u8], b: &[u8]) -> bool {
    // (width, height, layout, pixels, profile)
    type Picture = (usize, usize, String, Vec<u8>, Option<Vec<u8>>);
    fn decode(data: &[u8]) -> Option<Picture> {
        let mut decoder = headers(data)?;
        let pixels = decoder.decode().ok()?;
        let (w, h) = decoder.dimensions()?;
        let layout = format!("{:?}", decoder.output_colorspace()?);
        Some((w, h, layout, pixels, decoder.icc_profile()))
    }
    match (decode(a), decode(b)) {
        (Some(x), Some(y)) => x == y,
        _ => false,
    }
}

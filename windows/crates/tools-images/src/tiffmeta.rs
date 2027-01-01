//! Carrying EXIF into a TIFF file, where it isn't one block but part of the file's own directory
//! structure: the camera and date fields sit beside the picture's tags, and the EXIF and GPS
//! directories hang off it.

use crate::exif::{Entry, Tiff};
use std::io::Cursor;
use tiff::encoder::TiffEncoder;
use tiff::tags::{Tag, Type};
use tiff::Directory;

pub type Encoder<'a> = TiffEncoder<&'a mut Cursor<Vec<u8>>>;

#[derive(Default)]
pub struct Links {
    pub exif: Option<u32>,
    pub gps: Option<u32>,
    /// Text fields of the main directory: (tag, text).
    pub text: Vec<(u16, String)>,
}

/// Bytes per unit that has to be byte-swapped, for TIFF types 0…12.
const UNIT: [usize; 13] = [1, 1, 1, 2, 4, 4, 1, 1, 2, 4, 4, 4, 8];

/// The entry's value in this machine's byte order (which is what the encoder writes).
fn native_value(t: &Tiff, e: &Entry) -> Option<Vec<u8>> {
    let (at, size) = t.value_span(e)?;
    let mut bytes = t.d.get(at..at.checked_add(size)?)?.to_vec();
    let unit = *UNIT.get(e.typ as usize)?;
    if unit > 1 && t.le != cfg!(target_endian = "little") {
        for chunk in bytes.chunks_exact_mut(unit) {
            chunk.reverse();
        }
    }
    Some(bytes)
}

fn write_directory(encoder: &mut Encoder, t: &Tiff, entries: &[Entry], skip: &[u16]) -> Option<u32> {
    let mut dir = encoder.extra_directory().ok()?;
    let mut collected = Directory::empty();
    for e in entries {
        if skip.contains(&e.tag) || e.typ == 0 || e.typ > 12 {
            continue;
        }
        let (Some(kind), Some(bytes)) = (Type::from_u16(e.typ), native_value(t, e)) else { continue };
        if bytes.is_empty() {
            continue;
        }
        if let Ok(entry) = dir.write_entry_bytes(kind, &bytes) {
            collected.extend([(Tag::from_u16_exhaustive(e.tag), entry)]);
        }
    }
    if collected.is_empty() {
        return None;
    }
    dir.extend_from(&collected);
    dir.finish_with_offsets().ok().map(|o| o.offset)
}

/// Writes the EXIF and GPS directories of `blob` into the file being encoded, and returns where
/// they are so the picture's directory can point at them. Must be called before the image is
/// started. Anything unreadable is skipped: metadata is never worth failing a save over.
pub fn write_directories(encoder: &mut Encoder, blob: &[u8]) -> Links {
    let mut links = Links::default();
    let Some(t) = Tiff::new(blob) else { return links };
    let Some((ifd0, _)) = t.first_ifd().and_then(|at| t.ifd(at)) else { return links };
    for e in &ifd0 {
        // Description, make, model, software, date, artist, copyright.
        if e.typ == 2 && [270, 271, 272, 305, 306, 315, 33432].contains(&e.tag) {
            if let Some(bytes) = native_value(&t, e) {
                let text = String::from_utf8_lossy(&bytes).trim_end_matches('\0').to_string();
                if !text.is_empty() && text.is_ascii() {
                    links.text.push((e.tag, text));
                }
            }
        }
    }
    // The interoperability directory (a pointer inside EXIF) would dangle, so it is left out.
    if let Some((entries, _)) = t.pointer(&ifd0, 0x8769).and_then(|at| t.ifd(at)) {
        links.exif = write_directory(encoder, &t, &entries, &[0xA005]);
    }
    if let Some((entries, _)) = t.pointer(&ifd0, 0x8825).and_then(|at| t.ifd(at)) {
        links.gps = write_directory(encoder, &t, &entries, &[]);
    }
    links
}

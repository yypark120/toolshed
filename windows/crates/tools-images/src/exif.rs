//! Just enough EXIF (a small TIFF file inside the photo) to read the orientation and to carry a
//! photo's metadata onto an edited copy: orientation reset (the pixels are already upright), the
//! recorded pixel size updated, and the embedded thumbnail dropped because it shows the old picture.
//!
//! The block is patched in place, never rebuilt, so maker notes that point at their own offsets
//! keep working.

const ORIENTATION: u16 = 0x0112;
const EXIF_IFD: u16 = 0x8769;
const GPS_IFD: u16 = 0x8825;
const INTEROP_IFD: u16 = 0xA005;
const PIXEL_X: u16 = 0xA002;
const PIXEL_Y: u16 = 0xA003;

/// Bytes per value for TIFF types 0…12.
const TYPE_SIZE: [usize; 13] = [0, 1, 1, 2, 4, 8, 1, 1, 2, 4, 8, 4, 8];

#[derive(Clone, Copy)]
pub(crate) struct Entry {
    pub tag: u16,
    pub typ: u16,
    pub count: u32,
    /// Where the 12-byte entry starts.
    pub pos: usize,
}

pub(crate) struct Tiff<'a> {
    pub d: &'a [u8],
    pub le: bool,
}

impl<'a> Tiff<'a> {
    pub fn new(d: &'a [u8]) -> Option<Self> {
        let le = match d.get(..4)? {
            [b'I', b'I', 42, 0] => true,
            [b'M', b'M', 0, 42] => false,
            _ => return None,
        };
        Some(Tiff { d, le })
    }

    pub fn u16(&self, at: usize) -> Option<u16> {
        let b: [u8; 2] = self.d.get(at..at.checked_add(2)?)?.try_into().ok()?;
        Some(if self.le { u16::from_le_bytes(b) } else { u16::from_be_bytes(b) })
    }

    pub fn u32(&self, at: usize) -> Option<u32> {
        let b: [u8; 4] = self.d.get(at..at.checked_add(4)?)?.try_into().ok()?;
        Some(if self.le { u32::from_le_bytes(b) } else { u32::from_be_bytes(b) })
    }

    pub fn first_ifd(&self) -> Option<usize> {
        self.u32(4).map(|v| v as usize)
    }

    /// The entries of the directory at `at`, and where its "next directory" pointer is.
    pub fn ifd(&self, at: usize) -> Option<(Vec<Entry>, usize)> {
        let n = self.u16(at)? as usize;
        let end = at.checked_add(2 + n * 12)?;
        if end.checked_add(4)? > self.d.len() {
            return None;
        }
        let mut entries = Vec::with_capacity(n);
        for i in 0..n {
            let pos = at + 2 + i * 12;
            entries.push(Entry { tag: self.u16(pos)?, typ: self.u16(pos + 2)?, count: self.u32(pos + 4)?, pos });
        }
        Some((entries, end))
    }

    /// Size in bytes of an entry's value, and where it is stored.
    pub fn value_span(&self, e: &Entry) -> Option<(usize, usize)> {
        let size = TYPE_SIZE.get(e.typ as usize).copied().unwrap_or(1).checked_mul(e.count as usize)?;
        if size <= 4 {
            Some((e.pos + 8, size))
        } else {
            Some((self.u32(e.pos + 8)? as usize, size))
        }
    }

    /// A pointer entry's target (EXIF, GPS and interoperability directories).
    pub fn pointer(&self, entries: &[Entry], tag: u16) -> Option<usize> {
        let e = entries.iter().find(|e| e.tag == tag)?;
        (e.typ == 4 || e.typ == 13).then(|| self.u32(e.pos + 8)).flatten().map(|v| v as usize)
    }
}

/// The EXIF orientation (1…8); 1 when there is none or it can't be read.
pub fn orientation(blob: &[u8]) -> u16 {
    let read = || {
        let t = Tiff::new(blob)?;
        let (entries, _) = t.ifd(t.first_ifd()?)?;
        let e = entries.iter().find(|e| e.tag == ORIENTATION)?;
        let v = match e.typ {
            3 => t.u16(e.pos + 8)? as u32,
            4 => t.u32(e.pos + 8)?,
            _ => return None,
        };
        (1..=8).contains(&v).then_some(v as u16)
    };
    read().unwrap_or(1)
}

fn put_u16(d: &mut [u8], le: bool, at: usize, v: u16) {
    if let Some(slot) = d.get_mut(at..at + 2) {
        slot.copy_from_slice(&if le { v.to_le_bytes() } else { v.to_be_bytes() });
    }
}

fn put_u32(d: &mut [u8], le: bool, at: usize, v: u32) {
    if let Some(slot) = d.get_mut(at..at + 4) {
        slot.copy_from_slice(&if le { v.to_le_bytes() } else { v.to_be_bytes() });
    }
}

/// A copy of the block for a picture that has been redrawn upright at `width` × `height`.
/// Returns `None` when the block isn't EXIF at all (it is then left out of the new file).
pub fn normalized(blob: &[u8], width: u32, height: u32) -> Option<Vec<u8>> {
    let t = Tiff::new(blob)?;
    let le = t.le;
    let ifd0_at = t.first_ifd()?;
    let (ifd0, next_at) = t.ifd(ifd0_at)?;
    let mut out = blob.to_vec();

    // The furthest byte anything but the thumbnail directory uses.
    let mut used = next_at + 4;
    let mut visit = |t: &Tiff, entries: &[Entry], end: usize| {
        used = used.max(end + 4);
        for e in entries {
            if let Some((at, size)) = t.value_span(e) {
                used = used.max(at.saturating_add(size));
            }
        }
    };
    visit(&t, &ifd0, next_at);

    if let Some(e) = ifd0.iter().find(|e| e.tag == ORIENTATION) {
        match e.typ {
            3 if e.count == 1 => put_u16(&mut out, le, e.pos + 8, 1),
            4 if e.count == 1 => put_u32(&mut out, le, e.pos + 8, 1),
            _ => {}
        }
    }
    if let Some((exif, end)) = t.pointer(&ifd0, EXIF_IFD).and_then(|at| t.ifd(at)) {
        visit(&t, &exif, end);
        for (tag, value) in [(PIXEL_X, width), (PIXEL_Y, height)] {
            if let Some(e) = exif.iter().find(|e| e.tag == tag && e.count == 1) {
                match e.typ {
                    3 if value <= u16::MAX as u32 => put_u16(&mut out, le, e.pos + 8, value as u16),
                    4 => put_u32(&mut out, le, e.pos + 8, value),
                    _ => {}
                }
            }
        }
        if let Some((interop, end)) = t.pointer(&exif, INTEROP_IFD).and_then(|at| t.ifd(at)) {
            visit(&t, &interop, end);
        }
    }
    if let Some((gps, end)) = t.pointer(&ifd0, GPS_IFD).and_then(|at| t.ifd(at)) {
        visit(&t, &gps, end);
    }

    // Unhook the thumbnail directory, and cut its bytes off when they are the tail of the block
    // (they are in every camera file).
    let thumbnail_at = t.u32(next_at)? as usize;
    put_u32(&mut out, le, next_at, 0);
    if thumbnail_at >= used && thumbnail_at < out.len() {
        out.truncate(thumbnail_at);
    }
    Some(out)
}

/// A minimal block that says only "orientation = n" (big-endian), for tests and for the lossless
/// JPEG cleaner.
pub fn orientation_only(orientation: u8) -> Vec<u8> {
    vec![
        0x4D, 0x4D, 0, 42, 0, 0, 0, 8, // big-endian TIFF header
        0, 1, 0x01, 0x12, 0, 3, 0, 0, 0, 1, 0, orientation, 0, 0, // one entry
        0, 0, 0, 0, // no further directory
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_and_resets_orientation() {
        let blob = orientation_only(6);
        assert_eq!(orientation(&blob), 6);
        let fixed = normalized(&blob, 10, 20).unwrap();
        assert_eq!(orientation(&fixed), 1);
        assert_eq!(orientation(b"junk"), 1);
        assert_eq!(orientation(&blob[..12]), 1);
        assert!(normalized(b"not exif at all", 1, 1).is_none());
    }
}

//! Reads the metadata items of a HEIC/HEIF/AVIF file (EXIF and XMP) straight from the container.
//! WIC decodes the pixels; this gets the blocks WIC only hands out field by field.

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Brand {
    Heic,
    Avif,
}

/// Whether the file is an ISO-BMFF still image, and which codec it needs.
pub fn brand(data: &[u8]) -> Option<Brand> {
    if data.len() < 16 || &data[4..8] != b"ftyp" {
        return None;
    }
    let size = (u32::from_be_bytes([data[0], data[1], data[2], data[3]]) as usize).clamp(16, data.len().min(512));
    let mut brands: Vec<&[u8]> = vec![&data[8..12]];
    brands.extend(data[16..size].chunks_exact(4));
    if brands.iter().any(|b| matches!(*b, b"avif" | b"avis")) {
        return Some(Brand::Avif);
    }
    let heic: [&[u8]; 10] = [b"heic", b"heix", b"hevc", b"hevx", b"heim", b"heis", b"hevm", b"hevs", b"mif1", b"msf1"];
    brands.iter().any(|b| heic.contains(b)).then_some(Brand::Heic)
}

#[derive(Default)]
pub struct Items {
    /// The EXIF block, starting at its TIFF header.
    pub exif: Option<Vec<u8>>,
    pub xmp: Option<Vec<u8>>,
}

struct Reader<'a> {
    d: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn new(d: &'a [u8]) -> Self {
        Reader { d, at: 0 }
    }
    fn bytes(&mut self, n: usize) -> Option<&'a [u8]> {
        let s = self.d.get(self.at..self.at.checked_add(n)?)?;
        self.at += n;
        Some(s)
    }
    fn uint(&mut self, n: usize) -> Option<u64> {
        if n > 8 {
            return None;
        }
        Some(self.bytes(n)?.iter().fold(0u64, |v, b| v << 8 | *b as u64))
    }
    fn cstring(&mut self) -> Option<&'a [u8]> {
        let rest = self.d.get(self.at..)?;
        let len = rest.iter().position(|b| *b == 0)?;
        self.at += len + 1;
        Some(&rest[..len])
    }
}

/// The boxes directly inside `d`: (type, body).
fn boxes(d: &[u8]) -> Vec<([u8; 4], &[u8])> {
    let mut out = Vec::new();
    let mut at = 0usize;
    while at + 8 <= d.len() {
        let size32 = u32::from_be_bytes([d[at], d[at + 1], d[at + 2], d[at + 3]]) as u64;
        let kind = [d[at + 4], d[at + 5], d[at + 6], d[at + 7]];
        let (header, size) = match size32 {
            0 => (8usize, (d.len() - at) as u64),
            1 => {
                let Some(b) = d.get(at + 8..at + 16) else { break };
                (16, b.iter().fold(0u64, |v, x| v << 8 | *x as u64))
            }
            n => (8, n),
        };
        if size < header as u64 || size > (d.len() - at) as u64 {
            break;
        }
        let end = at + size as usize;
        out.push((kind, &d[at + header..end]));
        at = end;
    }
    out
}

/// The EXIF and XMP items of a HEIF file. Anything malformed just comes back empty.
pub fn items(data: &[u8]) -> Items {
    read_items(data).unwrap_or_default()
}

fn read_items(data: &[u8]) -> Option<Items> {
    let top = boxes(data);
    let meta = top.iter().find(|(k, _)| k == b"meta")?.1;
    let inner = boxes(meta.get(4..)?); // a FullBox: version and flags first
    let find = |kind: &[u8; 4]| inner.iter().find(|(k, _)| k == kind).map(|(_, b)| *b);

    // Which item ids are EXIF and XMP.
    let iinf = find(b"iinf")?;
    let version = *iinf.first()?;
    let entries = boxes(iinf.get(if version == 0 { 6 } else { 8 }..)?);
    let (mut exif_id, mut xmp_id) = (None, None);
    for (kind, body) in entries {
        if &kind != b"infe" {
            continue;
        }
        let mut r = Reader::new(body);
        let v = r.uint(1)?;
        r.bytes(3)?;
        if v < 2 {
            continue;
        }
        let id = r.uint(if v == 2 { 2 } else { 4 })?;
        r.bytes(2)?; // protection index
        let item_type = r.bytes(4)?;
        if item_type == b"Exif" {
            exif_id.get_or_insert(id);
        } else if item_type == b"mime" {
            r.cstring()?; // item name
            if r.cstring().is_some_and(|t| t == b"application/rdf+xml") {
                xmp_id.get_or_insert(id);
            }
        }
    }
    if exif_id.is_none() && xmp_id.is_none() {
        return Some(Items::default());
    }

    // Where each item's bytes are.
    let iloc = find(b"iloc")?;
    let idat = find(b"idat").unwrap_or(&[]);
    let mut r = Reader::new(iloc);
    let version = r.uint(1)?;
    r.bytes(3)?;
    let sizes = r.uint(2)?;
    let (offset_size, length_size) = ((sizes >> 12 & 15) as usize, (sizes >> 8 & 15) as usize);
    let (base_size, index_size) = ((sizes >> 4 & 15) as usize, (sizes & 15) as usize);
    let count = r.uint(if version < 2 { 2 } else { 4 })?;
    let mut found = Items::default();
    for _ in 0..count {
        let id = r.uint(if version < 2 { 2 } else { 4 })?;
        let method = if version >= 1 { r.uint(2)? & 15 } else { 0 };
        r.bytes(2)?; // data reference index
        let base = r.uint(base_size)?;
        let extents = r.uint(2)?;
        let wanted = Some(id) == exif_id || Some(id) == xmp_id;
        let mut bytes = Vec::new();
        let mut ok = true;
        for _ in 0..extents {
            if version >= 1 && index_size > 0 {
                r.uint(index_size)?;
            }
            let offset = r.uint(offset_size)?;
            let length = r.uint(length_size)?;
            if !wanted {
                continue;
            }
            let source = match method {
                0 => data,
                1 => idat,
                _ => {
                    ok = false;
                    continue;
                }
            };
            let start = base.checked_add(offset).and_then(|s| usize::try_from(s).ok());
            let slice = start.and_then(|s| {
                let end = if length == 0 { source.len() } else { s.checked_add(usize::try_from(length).ok()?)? };
                source.get(s..end)
            });
            match slice {
                Some(s) if s.len() <= 64 << 20 => bytes.extend_from_slice(s),
                _ => ok = false,
            }
        }
        if !wanted || !ok || bytes.is_empty() {
            continue;
        }
        if Some(id) == exif_id {
            // Four bytes say how far in the TIFF header is (past an optional "Exif\0\0").
            if bytes.len() > 4 {
                let skip = u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as usize;
                if let Some(tiff) = bytes.get(4usize.saturating_add(skip)..) {
                    if tiff.starts_with(b"II") || tiff.starts_with(b"MM") {
                        found.exif = Some(tiff.to_vec());
                    }
                }
            }
        } else {
            found.xmp = Some(bytes);
        }
    }
    Some(found)
}

// MARK: Writing

fn full_box(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let mut out = ((body.len() + 8) as u32).to_be_bytes().to_vec();
    out.extend_from_slice(kind);
    out.extend_from_slice(body);
    out
}

fn put(out: &mut Vec<u8>, value: u64, size: usize) -> Option<()> {
    if size < 8 && value >> (size * 8) != 0 {
        return None;
    }
    out.extend_from_slice(&value.to_be_bytes()[8 - size..]);
    Some(())
}

/// The location table with every file offset at or past `moved_from` shifted by `delta`, and one
/// entry added per `(item id, file offset, length)`.
fn rebuild_iloc(body: &[u8], moved_from: u64, delta: u64, added: &[(u64, u64, u64)]) -> Option<Vec<u8>> {
    let mut r = Reader::new(body);
    let version = r.uint(1)?;
    r.bytes(3)?;
    let sizes = r.uint(2)?;
    let (offset_size, length_size) = ((sizes >> 12 & 15) as usize, (sizes >> 8 & 15) as usize);
    let (base_size, index_size) = ((sizes >> 4 & 15) as usize, (sizes & 15) as usize);
    let id_size = if version < 2 { 2 } else { 4 };
    let count = r.uint(id_size)?;
    if offset_size == 0 || length_size == 0 {
        return None;
    }
    let mut out = body[..6].to_vec();
    put(&mut out, count + added.len() as u64, id_size)?;
    for _ in 0..count {
        put(&mut out, r.uint(id_size)?, id_size)?;
        let method = if version >= 1 {
            let m = r.uint(2)?;
            put(&mut out, m, 2)?;
            m & 15
        } else {
            0
        };
        put(&mut out, r.uint(2)?, 2)?;
        let base = r.uint(base_size)?;
        let shift_base = method == 0 && base_size > 0 && base >= moved_from;
        put(&mut out, if shift_base { base + delta } else { base }, base_size)?;
        let extents = r.uint(2)?;
        put(&mut out, extents, 2)?;
        for _ in 0..extents {
            if version >= 1 && index_size > 0 {
                put(&mut out, r.uint(index_size)?, index_size)?;
            }
            let offset = r.uint(offset_size)?;
            let shift = method == 0 && base == 0 && offset >= moved_from;
            put(&mut out, if shift { offset + delta } else { offset }, offset_size)?;
            put(&mut out, r.uint(length_size)?, length_size)?;
        }
    }
    for &(id, offset, length) in added {
        put(&mut out, id, id_size)?;
        if version >= 1 {
            put(&mut out, 0, 2)?;
        }
        put(&mut out, 0, 2)?;
        put(&mut out, 0, base_size)?;
        put(&mut out, 1, 2)?;
        if version >= 1 && index_size > 0 {
            put(&mut out, 0, index_size)?;
        }
        put(&mut out, offset, offset_size)?;
        put(&mut out, length, length_size)?;
    }
    Some(out)
}

/// A copy of a HEIF file that also carries an EXIF block (starting at its TIFF header) and XMP, as
/// items describing the main picture. Windows' HEIF encoder has no way to be handed either.
/// `None` if the file isn't laid out as expected (the caller then keeps the original).
pub fn add_metadata(data: &[u8], exif: Option<&[u8]>, xmp: Option<&[u8]>) -> Option<Vec<u8>> {
    // (item type, content type, bytes)
    let mut items: Vec<(&[u8; 4], &str, Vec<u8>)> = Vec::new();
    if let Some(tiff) = exif {
        items.push((b"Exif", "", [&[0, 0, 0, 6][..], b"Exif\0\0", tiff].concat()));
    }
    if let Some(xmp) = xmp {
        items.push((b"mime", "application/rdf+xml", xmp.to_vec()));
    }
    if items.is_empty() {
        return None;
    }
    // The new data goes in its own box at the end, so the last box must say how long it is.
    let mut at = 0usize;
    let mut meta_at = None;
    while at < data.len() {
        let size = u32::from_be_bytes(data.get(at..at + 4)?.try_into().ok()?) as usize;
        if size < 8 || at.checked_add(size)? > data.len() {
            return None;
        }
        if &data[at + 4..at + 8] == b"meta" {
            meta_at = Some((at, size));
        }
        at += size;
    }
    let (meta_at, meta_size) = meta_at?;
    let meta = &data[meta_at + 8..meta_at + meta_size];
    let children = boxes(meta.get(4..)?);
    let find = |kind: &[u8; 4]| children.iter().find(|(k, _)| k == kind).map(|(_, b)| *b);

    let pitm = find(b"pitm")?;
    let primary = Reader { d: pitm, at: 4 }.uint(if *pitm.first()? == 0 { 2 } else { 4 })?;
    let iinf = find(b"iinf")?;
    let wide_count = *iinf.first()? != 0;
    let entries = boxes(iinf.get(if wide_count { 8 } else { 6 }..)?);
    let mut last_id = primary;
    for (_, body) in &entries {
        let mut r = Reader::new(body);
        let version = r.uint(1)?;
        r.bytes(3)?;
        last_id = last_id.max(r.uint(if version == 3 { 4 } else { 2 })?);
    }
    if last_id + items.len() as u64 >= 0xFFFF || primary >= 0xFFFF {
        return None;
    }

    // Item descriptions.
    let mut new_iinf = iinf[..4].to_vec();
    put(&mut new_iinf, (entries.len() + items.len()) as u64, if wide_count { 4 } else { 2 })?;
    new_iinf.extend_from_slice(iinf.get(if wide_count { 8 } else { 6 }..)?);
    // References: each new item "content describes" the main picture.
    let mut iref = find(b"iref").map(<[u8]>::to_vec).unwrap_or_else(|| vec![0, 0, 0, 0]);
    if *iref.first()? != 0 {
        return None;
    }
    let mut ids = Vec::new();
    for (i, (kind, content_type, _)) in items.iter().enumerate() {
        let id = last_id + 1 + i as u64;
        ids.push(id);
        let mut infe = vec![2, 0, 0, 0];
        put(&mut infe, id, 2)?;
        put(&mut infe, 0, 2)?;
        infe.extend_from_slice(*kind);
        infe.push(0); // no name
        if !content_type.is_empty() {
            infe.extend_from_slice(content_type.as_bytes());
            infe.push(0);
        }
        new_iinf.extend(full_box(b"infe", &infe));
        let mut cdsc = Vec::new();
        put(&mut cdsc, id, 2)?;
        put(&mut cdsc, 1, 2)?;
        put(&mut cdsc, primary, 2)?;
        iref.extend(full_box(b"cdsc", &cdsc));
    }
    let iloc = find(b"iloc")?;

    let moved_from = (meta_at + meta_size) as u64;
    let build = |delta: u64, places: &[(u64, u64, u64)]| -> Option<Vec<u8>> {
        let mut body = meta[..4].to_vec();
        let mut had_iref = false;
        for (kind, child) in &children {
            match kind {
                b"iinf" => body.extend(full_box(b"iinf", &new_iinf)),
                b"iref" => {
                    had_iref = true;
                    body.extend(full_box(b"iref", &iref));
                }
                b"iloc" => body.extend(full_box(b"iloc", &rebuild_iloc(iloc, moved_from, delta, places)?)),
                _ => body.extend(full_box(kind, child)),
            }
        }
        if !had_iref {
            body.extend(full_box(b"iref", &iref));
        }
        Some(full_box(b"meta", &body))
    };
    // Once with empty places to learn how much the header grows, then with the real ones.
    let empty: Vec<_> = ids.iter().map(|id| (*id, 0, 0)).collect();
    let delta = (build(0, &empty)?.len()).checked_sub(meta_size)? as u64;
    let mut offset = data.len() as u64 + delta + 8;
    let mut places = Vec::new();
    let mut payload = Vec::new();
    for (id, (_, _, bytes)) in ids.iter().zip(&items) {
        places.push((*id, offset, bytes.len() as u64));
        offset += bytes.len() as u64;
        payload.extend_from_slice(bytes);
    }
    let new_meta = build(delta, &places)?;
    let mut out = data[..meta_at].to_vec();
    out.extend(new_meta);
    out.extend_from_slice(&data[meta_at + meta_size..]);
    out.extend(full_box(b"mdat", &payload));
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bx(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut v = ((body.len() + 8) as u32).to_be_bytes().to_vec();
        v.extend_from_slice(kind);
        v.extend_from_slice(body);
        v
    }

    #[test]
    fn finds_the_exif_item() {
        let exif = crate::exif::orientation_only(6);
        let mut payload = vec![0, 0, 0, 6];
        payload.extend_from_slice(b"Exif\0\0");
        payload.extend_from_slice(&exif);

        let ftyp = bx(b"ftyp", b"heic\0\0\0\0mif1heic");
        let infe = bx(b"infe", &[&[2u8, 0, 0, 0, 0, 7, 0, 0][..], b"Exif", &[0]].concat());
        let iinf = bx(b"iinf", &[&[0u8, 0, 0, 0, 0, 1][..], &infe].concat());
        // iloc v0: 4-byte offsets and lengths, no base offset; one item, one extent.
        let iloc_len = 8 + 4 + 2 + 2 + 2 + 2 + 2 + 8;
        let meta_len = 8 + 4 + iinf.len() + iloc_len;
        let offset = (ftyp.len() + meta_len) as u32;
        let iloc = bx(
            b"iloc",
            &[&[0u8, 0, 0, 0, 0x44, 0x00, 0, 1, 0, 7, 0, 0, 0, 1][..], &offset.to_be_bytes(), &(payload.len() as u32).to_be_bytes()].concat(),
        );
        assert_eq!(iloc.len(), iloc_len);
        let meta = bx(b"meta", &[&[0u8, 0, 0, 0][..], &iinf, &iloc].concat());
        let file = [ftyp, meta, payload].concat();

        assert_eq!(brand(&file), Some(Brand::Heic));
        assert_eq!(items(&file).exif.as_deref(), Some(&exif[..]));
        // Truncated and hostile input never panics.
        for cut in 0..file.len() {
            let _ = items(&file[..cut]);
            let _ = brand(&file[..cut]);
        }
        assert_eq!(brand(b"\0\0\0\x1cftypavif\0\0\0\0avifmif1miaf"), Some(Brand::Avif));
        assert_eq!(brand(b"\x89PNG\r\n\x1a\n0000000000"), None);
    }
}

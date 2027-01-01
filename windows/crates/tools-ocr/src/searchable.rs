//! An invisible text layer over a page picture, so a scan can be searched, selected and copied.
//!
//! The text is drawn with rendering mode 3 (neither filled nor stroked) in a font with empty
//! glyphs, half an em wide each. Character codes are UTF-16, mapped back to Unicode, so any
//! language the recognizer reads can be written; each word is stretched to the width of its box.

use crate::ocr::Recognized;
use crate::pdf::{self, num, PageBox};
use lopdf::{dictionary, Document, Object, ObjectId, Stream};
use std::fmt::Write as _;
use toolshed_kit::Result;

fn compressed(dict: lopdf::Dictionary, data: Vec<u8>) -> Stream {
    let mut stream = Stream::new(dict, data);
    let _ = stream.compress();
    stream
}

/// A TrueType font with two empty glyphs: enough for a reader to load, nothing to draw.
fn glyphless_truetype() -> Vec<u8> {
    let be16 = |v: &mut Vec<u8>, n: u16| v.extend_from_slice(&n.to_be_bytes());
    let be32 = |v: &mut Vec<u8>, n: u32| v.extend_from_slice(&n.to_be_bytes());
    let mut head = Vec::new();
    be32(&mut head, 0x00010000);
    be32(&mut head, 0x00010000);
    be32(&mut head, 0); // checkSumAdjustment, filled in below
    be32(&mut head, 0x5F0F3CF5);
    be16(&mut head, 0x000B);
    be16(&mut head, 1000); // units per em
    head.extend_from_slice(&[0; 16]); // created, modified
    for v in [0u16, (-200i16) as u16, 500, 800, 0, 8, 2, 0, 0] {
        be16(&mut head, v); // bounding box, style, smallest size, direction, loca format, glyph format
    }
    let mut hhea = Vec::new();
    be32(&mut hhea, 0x00010000);
    for v in [800u16, (-200i16) as u16, 0, 500, 0, 0, 500, 1, 0, 0, 0, 0, 0, 0, 0, 2] {
        be16(&mut hhea, v);
    }
    let mut maxp = Vec::new();
    be32(&mut maxp, 0x00010000);
    for v in [2u16, 0, 0, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0] {
        be16(&mut maxp, v);
    }
    let hmtx: Vec<u8> = [500u16, 0, 500, 0].iter().flat_map(|v| v.to_be_bytes()).collect();
    let loca = vec![0u8; 6];
    let glyf = Vec::new();
    // Tables must be listed in tag order.
    let tables: [(&[u8; 4], Vec<u8>); 6] = [(b"glyf", glyf), (b"head", head), (b"hhea", hhea), (b"hmtx", hmtx), (b"loca", loca), (b"maxp", maxp)];
    let mut font = Vec::new();
    be32(&mut font, 0x00010000);
    for v in [6u16, 64, 2, 32] {
        be16(&mut font, v);
    }
    let sum = |data: &[u8]| {
        data.chunks(4).fold(0u32, |a, c| {
            let mut word = [0u8; 4];
            word[..c.len()].copy_from_slice(c);
            a.wrapping_add(u32::from_be_bytes(word))
        })
    };
    let mut offset = 12 + 16 * tables.len();
    let mut head_at = 0;
    for (tag, data) in &tables {
        font.extend_from_slice(*tag);
        be32(&mut font, sum(data));
        be32(&mut font, offset as u32);
        be32(&mut font, data.len() as u32);
        if *tag == b"head" {
            head_at = offset;
        }
        offset += data.len().div_ceil(4) * 4;
    }
    for (_, data) in &tables {
        font.extend_from_slice(data);
        while font.len() % 4 != 0 {
            font.push(0);
        }
    }
    let adjustment = 0xB1B0AFBAu32.wrapping_sub(sum(&font));
    font[head_at + 8..head_at + 12].copy_from_slice(&adjustment.to_be_bytes());
    font
}

fn to_unicode_cmap() -> Vec<u8> {
    let mut s = String::from(
        "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n/CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n/CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n",
    );
    // A range may not cross a first byte, and a block holds at most 100.
    for block in (0..256u32).collect::<Vec<_>>().chunks(100) {
        let _ = writeln!(s, "{} beginbfrange", block.len());
        for high in block {
            let _ = writeln!(s, "<{high:02X}00> <{high:02X}FF> <{high:02X}00>");
        }
        s.push_str("endbfrange\n");
    }
    s.push_str("endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n");
    s.into_bytes()
}

/// Adds the font to the document once; pass the id to [`add`] for each page.
pub fn font(doc: &mut Document) -> ObjectId {
    let truetype = glyphless_truetype();
    let file = doc.add_object(compressed(dictionary! { "Length1" => truetype.len() as i64 }, truetype));
    let descriptor = doc.add_object(dictionary! {
        "Type" => "FontDescriptor", "FontName" => "GlyphlessFont", "Flags" => 5,
        "FontBBox" => vec![0.into(), (-200).into(), 500.into(), 800.into()],
        "ItalicAngle" => 0, "Ascent" => 800, "Descent" => -200, "CapHeight" => 700, "StemV" => 80, "FontFile2" => file,
    });
    let map = doc.add_object(compressed(dictionary! {}, [0u8, 1].repeat(65536)));
    let descendant = doc.add_object(dictionary! {
        "Type" => "Font", "Subtype" => "CIDFontType2", "BaseFont" => "GlyphlessFont",
        "CIDSystemInfo" => dictionary! {
            "Registry" => Object::string_literal("Adobe"), "Ordering" => Object::string_literal("Identity"), "Supplement" => 0,
        },
        "FontDescriptor" => descriptor, "DW" => 500, "CIDToGIDMap" => map,
    });
    let unicode = doc.add_object(compressed(dictionary! {}, to_unicode_cmap()));
    doc.add_object(dictionary! {
        "Type" => "Font", "Subtype" => "Type0", "BaseFont" => "GlyphlessFont", "Encoding" => "Identity-H",
        "DescendantFonts" => vec![descendant.into()], "ToUnicode" => unicode,
    })
}

/// Writes the recognized words over the page. `scale` is image pixels per displayed point.
pub fn add(doc: &mut Document, page: ObjectId, font: ObjectId, found: &Recognized, scale: f64) -> Result<()> {
    if found.is_empty() || scale <= 0.0 {
        return Ok(());
    }
    let to_page = PageBox::of(doc, page).to_page();
    let mut resources = pdf::own_resources(doc, page);
    let name = pdf::add_resource(doc, &mut resources, "Font", "TsOcr", font);
    let origin = to_page.apply(0.0, 0.0);
    let direction = |x: f64, y: f64| {
        let p = to_page.apply(x, y);
        (p.0 - origin.0, p.1 - origin.1)
    };
    // One displayed point to the right, and one upwards, in page coordinates.
    let (right, up) = (direction(1.0, 0.0), direction(0.0, -1.0));
    let mut ops = String::from("BT\n3 Tr\n");
    for line in &found.lines {
        for (i, word) in line.words.iter().enumerate() {
            let (x, y, w, h) = (word.x / scale, word.y / scale, word.w / scale, word.h / scale);
            let units: Vec<u16> = word.text.encode_utf16().collect();
            let size = (h * 0.9).max(1.0);
            let natural = units.len() as f64 * 0.5 * size;
            if natural <= 0.0 || w <= 0.0 {
                continue;
            }
            let stretch = w / natural * 100.0;
            let at = to_page.apply(x, y + h * 0.8);
            let _ = writeln!(
                ops,
                "/{name} {} Tf {} Tz {} {} {} {} {} {} Tm",
                num(size),
                num(stretch),
                num(right.0),
                num(right.1),
                num(up.0),
                num(up.1),
                num(at.0),
                num(at.1),
            );
            ops.push('<');
            for u in &units {
                let _ = write!(ops, "{u:04X}");
            }
            // The space between words, so copied text keeps them apart.
            if i + 1 < line.words.len() {
                ops.push_str("0020");
            }
            ops.push_str("> Tj\n");
        }
    }
    ops.push_str("ET");
    pdf::overlay(doc, page, resources, ops.into_bytes())
}

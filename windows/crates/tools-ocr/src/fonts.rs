//! Fonts for the text the tools draw into PDFs and signatures. Latin text uses the standard PDF
//! fonts; anything else embeds a subset of a Windows font that has the characters.

use crate::textlayer::{HELVETICA, TIMES};
use lopdf::{dictionary, Document, Object, ObjectId, Stream};
use std::collections::BTreeMap;
use std::path::PathBuf;
use toolshed_kit::{bail, err, Result};

/// A character's code in WinAnsiEncoding.
fn win_ansi(c: char) -> Option<u8> {
    const HIGH: [(char, u8); 27] = [
        ('€', 0x80), ('‚', 0x82), ('ƒ', 0x83), ('„', 0x84), ('…', 0x85), ('†', 0x86), ('‡', 0x87), ('ˆ', 0x88), ('‰', 0x89), ('Š', 0x8A), ('‹', 0x8B),
        ('Œ', 0x8C), ('Ž', 0x8E), ('‘', 0x91), ('’', 0x92), ('“', 0x93), ('”', 0x94), ('•', 0x95), ('–', 0x96), ('—', 0x97), ('˜', 0x98), ('™', 0x99),
        ('š', 0x9A), ('›', 0x9B), ('œ', 0x9C), ('ž', 0x9E), ('Ÿ', 0x9F),
    ];
    match c as u32 {
        32..=126 | 160..=255 => Some(c as u8),
        _ => HIGH.iter().find(|h| h.0 == c).map(|h| h.1),
    }
}

pub fn system_font(file: &str) -> PathBuf {
    let windows = std::env::var_os("SystemRoot").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    windows.join("Fonts").join(file)
}

/// Fonts to try, in order, for characters the standard fonts don't have.
const FALLBACKS: [&str; 7] = ["segoeui.ttf", "msyh.ttc", "YuGothR.ttc", "malgun.ttf", "Nirmala.ttc", "seguisym.ttf", "arial.ttf"];

/// A font ready to set text in a content stream.
pub enum TextFont {
    /// One of the standard fonts (Helvetica, Times, Courier).
    Standard(&'static str),
    /// A Windows font; only the glyphs used are embedded.
    Embedded { data: Vec<u8>, glyphs: subsetter::GlyphRemapper, used: BTreeMap<u16, (char, u16)> },
}

impl TextFont {
    /// `wanted` is the font name in the field's default appearance ("Helv", "TiRo", "Cour").
    pub fn choose(text: &str, wanted: &str) -> Result<TextFont> {
        let plain = |c: char| c.is_control() || win_ansi(c).is_some();
        if text.chars().all(plain) {
            return Ok(TextFont::Standard(if wanted.starts_with("Ti") {
                "Times-Roman"
            } else if wanted.starts_with("Co") {
                "Courier"
            } else {
                "Helvetica"
            }));
        }
        let mut best: Option<(usize, Vec<u8>)> = None;
        for file in FALLBACKS {
            let Ok(data) = std::fs::read(system_font(file)) else { continue };
            let Ok(face) = ttf_parser::Face::parse(&data, 0) else { continue };
            let missing = text.chars().filter(|&c| !c.is_control() && face.glyph_index(c).is_none()).count();
            if best.as_ref().is_none_or(|b| missing < b.0) {
                best = Some((missing, data));
                if missing == 0 {
                    break;
                }
            }
        }
        match best {
            Some((_, data)) => Ok(TextFont::Embedded { data, glyphs: subsetter::GlyphRemapper::new(), used: BTreeMap::new() }),
            None => bail!("No Windows font has these characters."),
        }
    }

    /// The text's width in ems.
    pub fn width(&self, text: &str) -> f64 {
        match self {
            TextFont::Standard(name) => text
                .chars()
                .map(|c| {
                    if *name == "Courier" {
                        return 0.6;
                    }
                    let table = if *name == "Times-Roman" { &TIMES } else { &HELVETICA };
                    match (c as u32).checked_sub(32).and_then(|i| table.get(i as usize)) {
                        Some(&w) => w as f64 / 1000.0,
                        None => 0.556,
                    }
                })
                .sum(),
            TextFont::Embedded { data, .. } => {
                let Ok(face) = ttf_parser::Face::parse(data, 0) else { return text.chars().count() as f64 * 0.6 };
                let units = face.units_per_em() as f64;
                text.chars().map(|c| face.glyph_index(c).and_then(|g| face.glyph_hor_advance(g)).map_or(0.5, |a| a as f64 / units)).sum()
            }
        }
    }

    /// The string operand (with its brackets) that shows this text.
    pub fn encode(&mut self, text: &str) -> String {
        match self {
            TextFont::Standard(_) => {
                let mut out = String::from("(");
                for b in text.chars().filter_map(win_ansi) {
                    match b {
                        b'(' | b')' | b'\\' => {
                            out.push('\\');
                            out.push(b as char);
                        }
                        32..=126 => out.push(b as char),
                        _ => out.push_str(&format!("\\{b:03o}")),
                    }
                }
                out.push(')');
                out
            }
            TextFont::Embedded { data, glyphs, used } => {
                let mut out = String::from("<");
                if let Ok(face) = ttf_parser::Face::parse(data, 0) {
                    let units = face.units_per_em() as u32;
                    for c in text.chars().filter(|c| !c.is_control()) {
                        let old = face.glyph_index(c).map_or(0, |g| g.0);
                        let new = glyphs.remap(old);
                        let width = face.glyph_hor_advance(ttf_parser::GlyphId(old)).map_or(500, |a| (a as u32 * 1000 / units.max(1)) as u16);
                        used.insert(new, (c, width));
                        out.push_str(&format!("{new:04X}"));
                    }
                }
                out.push('>');
                out
            }
        }
    }

    /// Adds the font to the document. Call after the last [`TextFont::encode`].
    pub fn embed(&self, doc: &mut Document) -> Result<ObjectId> {
        match self {
            TextFont::Standard(name) => Ok(doc.add_object(dictionary! {
                "Type" => "Font", "Subtype" => "Type1", "BaseFont" => *name, "Encoding" => "WinAnsiEncoding",
            })),
            TextFont::Embedded { data, glyphs, used } => {
                let face = ttf_parser::Face::parse(data, 0).map_err(|_| err!("Couldn't read the Windows font."))?;
                let subset = subsetter::subset(data, 0, glyphs).map_err(|e| err!("Couldn't embed the font: {e}"))?;
                let compact = |dict, bytes| {
                    let mut s = Stream::new(dict, bytes);
                    let _ = s.compress();
                    s
                };
                let cff = face.raw_face().table(ttf_parser::Tag::from_bytes(b"glyf")).is_none();
                let length = subset.len() as i64;
                let file = doc.add_object(if cff {
                    compact(dictionary! { "Subtype" => "OpenType" }, subset)
                } else {
                    compact(dictionary! { "Length1" => length }, subset)
                });
                let units = face.units_per_em() as f64;
                let scale = |v: i16| Object::Integer((v as f64 * 1000.0 / units) as i64);
                let bbox = face.global_bounding_box();
                let name = "TSHDOC+ToolshedText";
                let mut descriptor = dictionary! {
                    "Type" => "FontDescriptor", "FontName" => name, "Flags" => 4,
                    "FontBBox" => vec![scale(bbox.x_min), scale(bbox.y_min), scale(bbox.x_max), scale(bbox.y_max)],
                    "ItalicAngle" => 0, "Ascent" => scale(face.ascender()), "Descent" => scale(face.descender()),
                    "CapHeight" => scale(face.capital_height().unwrap_or(face.ascender())), "StemV" => 80,
                };
                descriptor.set(if cff { "FontFile3" } else { "FontFile2" }, file);
                let descriptor = doc.add_object(descriptor);
                let mut widths: Vec<Object> = Vec::new();
                let mut map = String::from(
                    "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n/CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n",
                );
                for (&id, &(c, width)) in used {
                    widths.push(Object::Integer(id as i64));
                    widths.push(Object::Array(vec![Object::Integer(width as i64)]));
                    let mut units = [0u16; 2];
                    let hex: String = c.encode_utf16(&mut units).iter().map(|u| format!("{u:04X}")).collect();
                    map.push_str(&format!("1 beginbfchar\n<{id:04X}> <{hex}>\nendbfchar\n"));
                }
                map.push_str("endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n");
                let mut descendant = dictionary! {
                    "Type" => "Font", "Subtype" => if cff { "CIDFontType0" } else { "CIDFontType2" }, "BaseFont" => name,
                    "CIDSystemInfo" => dictionary! {
                        "Registry" => Object::string_literal("Adobe"), "Ordering" => Object::string_literal("Identity"), "Supplement" => 0,
                    },
                    "FontDescriptor" => descriptor, "W" => widths,
                };
                if !cff {
                    descendant.set("CIDToGIDMap", "Identity");
                }
                let descendant = doc.add_object(descendant);
                let unicode = doc.add_object(compact(dictionary! {}, map.into_bytes()));
                Ok(doc.add_object(dictionary! {
                    "Type" => "Font", "Subtype" => "Type0", "BaseFont" => name, "Encoding" => "Identity-H",
                    "DescendantFonts" => vec![descendant.into()], "ToUnicode" => unicode,
                }))
            }
        }
    }
}

//! Drawing on top of existing PDF pages: text that stays text, logos, opacity. The page's own
//! content is left untouched and wrapped so it can't disturb what is drawn over it, and links,
//! bookmarks and form fields stay as they are.

use crate::pdf::{self, Pdf};
use crate::text::{self, Line};
use lopdf::{Dictionary, Document, Object, ObjectId, Stream, StringFormat};
use std::collections::{BTreeMap, HashMap};
use std::fmt::Write;
use toolshed_kit::{err, Result};

static NULL: Object = Object::Null;

/// A number in a content stream.
pub fn num(v: f64) -> String {
    let v = if v.is_finite() { v } else { 0.0 };
    let mut s = format!("{v:.4}");
    if s.contains('.') {
        s.truncate(s.trim_end_matches('0').trim_end_matches('.').len());
    }
    if s == "-0" {
        s = "0".into();
    }
    s
}

pub fn cm(ops: &mut String, m: [f64; 6]) {
    let _ = writeln!(ops, "{} {} {} {} {} {} cm", num(m[0]), num(m[1]), num(m[2]), num(m[3]), num(m[4]), num(m[5]));
}

struct Embedded {
    id: ObjectId,
    mapper: subsetter::GlyphRemapper,
    /// New glyph number → (advance in thousandths of an em, the text it stands for).
    glyphs: BTreeMap<u16, (i64, String)>,
}

/// What one stamping job puts into the document: its fonts, transparency and logo.
pub struct Stamps {
    /// Resource names start with this, so they can't collide with names already on the pages.
    prefix: String,
    ansi: Option<ObjectId>,
    embedded: BTreeMap<usize, Embedded>,
    state: Option<ObjectId>,
    image: Option<ObjectId>,
}

impl Stamps {
    pub fn new(pdf: &Pdf) -> Stamps {
        let mut taken = Vec::new();
        for id in &pdf.pages {
            let Ok(page) = pdf.doc.get_dictionary(*id) else { continue };
            let Object::Dictionary(resources) = pdf::deref(&pdf.doc, page.get(b"Resources").unwrap_or(&NULL)) else { continue };
            for category in [&b"Font"[..], b"ExtGState", b"XObject"] {
                if let Object::Dictionary(entries) = pdf::deref(&pdf.doc, resources.get(category).unwrap_or(&NULL)) {
                    taken.extend(entries.iter().filter(|(name, _)| name.starts_with(b"Ts")).map(|(name, _)| name.clone()));
                }
            }
        }
        let mut prefix = "Ts".to_string();
        let mut n = 1;
        while taken.iter().any(|name| name.starts_with(prefix.as_bytes())) {
            prefix = format!("Ts{n}x");
            n += 1;
        }
        Stamps { prefix, ansi: None, embedded: BTreeMap::new(), state: None, image: None }
    }

    /// Fills and strokes drawn after [`Stamps::use_opacity`] have this opacity.
    pub fn set_opacity(&mut self, doc: &mut Document, opacity: f64) {
        let mut state = Dictionary::new();
        state.set("Type", "ExtGState");
        state.set("ca", pdf::real(opacity));
        state.set("CA", pdf::real(opacity));
        self.state = Some(doc.add_object(state));
    }

    pub fn use_opacity(&self, ops: &mut String) {
        if self.state.is_some() {
            let _ = writeln!(ops, "/{}G gs", self.prefix);
        }
    }

    pub fn set_image(&mut self, id: ObjectId) {
        self.image = Some(id);
    }

    /// Paints the image into the unit square (place it with `cm` first).
    pub fn draw_image(&self, ops: &mut String) {
        let _ = writeln!(ops, "/{}I Do", self.prefix);
    }

    /// Draws `line` in `size` points with its baseline starting at (`x`, `y`). `gray` is 0 for
    /// black, 1 for white.
    pub fn draw_text(&mut self, doc: &mut Document, ops: &mut String, line: &Line, size: f64, x: f64, y: f64, gray: u8) -> Result<()> {
        let _ = writeln!(ops, "BT\n{gray} g");
        if let Some(ansi) = &line.ansi {
            if self.ansi.is_none() {
                let mut font = Dictionary::new();
                font.set("Type", "Font");
                font.set("Subtype", "Type1");
                font.set("BaseFont", "Helvetica-Bold");
                font.set("Encoding", "WinAnsiEncoding");
                self.ansi = Some(doc.add_object(font));
            }
            let hex: String = ansi.iter().map(|b| format!("{b:02X}")).collect();
            let _ = writeln!(ops, "/{}A {} Tf\n1 0 0 1 {} {} Tm\n<{hex}> Tj", self.prefix, num(size), num(x), num(y));
        } else {
            let mut current = None;
            for glyph in &line.glyphs {
                if !self.embedded.contains_key(&glyph.font) {
                    let mapper = subsetter::GlyphRemapper::new();
                    self.embedded.insert(glyph.font, Embedded { id: doc.new_object_id(), mapper, glyphs: BTreeMap::new() });
                }
                let face = text::face(glyph.font).ok_or_else(|| err!("Couldn't load a font from Windows."))?;
                let entry = self.embedded.get_mut(&glyph.font).ok_or_else(|| err!("Couldn't load a font from Windows."))?;
                let id = entry.mapper.remap(glyph.id);
                let advance = face.glyph_hor_advance(ttf_parser::GlyphId(glyph.id)).unwrap_or(0) as f64 * 1000.0 / face.units_per_em() as f64;
                let slot = entry.glyphs.entry(id).or_insert((advance.round() as i64, String::new()));
                if slot.1.is_empty() {
                    slot.1 = glyph.text.clone();
                }
                if current != Some(glyph.font) {
                    let _ = writeln!(ops, "/{}F{} {} Tf", self.prefix, glyph.font, num(size));
                    current = Some(glyph.font);
                }
                let _ = writeln!(ops, "1 0 0 1 {} {} Tm\n<{id:04X}> Tj", num(x + glyph.x * size), num(y + glyph.y * size));
            }
        }
        ops.push_str("ET\n");
        Ok(())
    }

    /// Writes the embedded font subsets. Call once, after every page has been drawn.
    pub fn finish(&mut self, doc: &mut Document) -> Result<()> {
        for (index, font) in std::mem::take(&mut self.embedded) {
            let (data, face_index) = text::font_data(index).ok_or_else(|| err!("Couldn't load a font from Windows."))?;
            let face = text::face(index).ok_or_else(|| err!("Couldn't load a font from Windows."))?;
            let subset = subsetter::subset(data, face_index, &font.mapper).map_err(|e| err!("Couldn't embed a font: {e}"))?;
            let scale = 1000.0 / face.units_per_em() as f64;
            let name = format!(
                "TSHED{}+{}",
                char::from(b'A' + (index % 26) as u8),
                face.names()
                    .into_iter()
                    .filter(|n| n.name_id == ttf_parser::name_id::POST_SCRIPT_NAME)
                    .find_map(|n| n.to_string())
                    .unwrap_or_else(|| format!("Font{index}"))
            );

            let mut program = Dictionary::new();
            program.set("Length1", subset.len() as i64);
            let mut program = Stream::new(program, subset);
            let _ = program.compress();
            let program = doc.add_object(program);

            let bbox = face.global_bounding_box();
            let mut descriptor = Dictionary::new();
            descriptor.set("Type", "FontDescriptor");
            descriptor.set("FontName", Object::Name(name.clone().into_bytes()));
            descriptor.set("Flags", 4);
            descriptor.set("FontBBox", Object::Array([bbox.x_min, bbox.y_min, bbox.x_max, bbox.y_max].iter().map(|&v| Object::Integer((v as f64 * scale).round() as i64)).collect()));
            descriptor.set("ItalicAngle", 0);
            descriptor.set("Ascent", (face.ascender() as f64 * scale).round() as i64);
            descriptor.set("Descent", (face.descender() as f64 * scale).round() as i64);
            descriptor.set("CapHeight", (face.capital_height().unwrap_or(face.ascender()) as f64 * scale).round() as i64);
            descriptor.set("StemV", 120);
            descriptor.set("FontFile2", Object::Reference(program));
            let descriptor = doc.add_object(descriptor);

            let mut widths = Vec::new();
            for (id, (width, _)) in &font.glyphs {
                widths.push(Object::Integer(*id as i64));
                widths.push(Object::Array(vec![Object::Integer(*width)]));
            }
            let mut system = Dictionary::new();
            system.set("Registry", Object::String(b"Adobe".to_vec(), StringFormat::Literal));
            system.set("Ordering", Object::String(b"Identity".to_vec(), StringFormat::Literal));
            system.set("Supplement", 0);
            let mut descendant = Dictionary::new();
            descendant.set("Type", "Font");
            descendant.set("Subtype", "CIDFontType2");
            descendant.set("BaseFont", Object::Name(name.clone().into_bytes()));
            descendant.set("CIDSystemInfo", Object::Dictionary(system));
            descendant.set("FontDescriptor", Object::Reference(descriptor));
            descendant.set("CIDToGIDMap", "Identity");
            descendant.set("W", Object::Array(widths));
            let descendant = doc.add_object(descendant);

            let mut map = String::from(
                "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n/CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n/CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n",
            );
            let named: Vec<(&u16, &String)> = font.glyphs.iter().filter(|(_, g)| !g.1.is_empty()).map(|(id, g)| (id, &g.1)).collect();
            for chunk in named.chunks(100) {
                let _ = writeln!(map, "{} beginbfchar", chunk.len());
                for (id, text) in chunk {
                    let hex: String = text.encode_utf16().map(|u| format!("{u:04X}")).collect();
                    let _ = writeln!(map, "<{id:04X}> <{hex}>");
                }
                map.push_str("endbfchar\n");
            }
            map.push_str("endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n");
            let mut map = Stream::new(Dictionary::new(), map.into_bytes());
            let _ = map.compress();
            let map = doc.add_object(map);

            let mut composite = Dictionary::new();
            composite.set("Type", "Font");
            composite.set("Subtype", "Type0");
            composite.set("BaseFont", Object::Name(name.into_bytes()));
            composite.set("Encoding", "Identity-H");
            composite.set("DescendantFonts", Object::Array(vec![Object::Reference(descendant)]));
            composite.set("ToUnicode", Object::Reference(map));
            doc.set_object(font.id, composite);
        }
        Ok(())
    }

    /// Adds `ops` on top of page `index`. The operations work in the page's visible space: origin
    /// at the bottom left of what is shown (after crop and rotation), y up.
    pub fn apply(&self, pdf: &mut Pdf, index: usize, ops: &str, balance: &mut HashMap<ObjectId, (usize, usize)>) -> Result<()> {
        let page_id = pdf.pages[index];
        let crop = pdf.crop_box(index);
        let (x0, y0, x1, y1) = (crop[0], crop[1], crop[2], crop[3]);
        let to_page = match pdf.rotation(index) {
            90 => [0.0, 1.0, -1.0, 0.0, x1, y0],
            180 => [-1.0, 0.0, 0.0, -1.0, x1, y1],
            270 => [0.0, -1.0, 1.0, 0.0, x0, y1],
            _ => [1.0, 0.0, 0.0, 1.0, x0, y0],
        };

        // How many states the page's own drawing leaves open, or closes without opening.
        let streams = pdf.doc.get_page_contents(page_id);
        let key = streams.first().copied().filter(|_| streams.len() == 1);
        let (under, over) = match key.and_then(|k| balance.get(&k).copied()) {
            Some(found) => found,
            None => {
                let found = state_balance(&pdf.doc.get_page_content(page_id));
                if let Some(k) = key {
                    balance.insert(k, found);
                }
                found
            }
        };

        let before = "q\n".repeat(under + 1);
        let mut after = "Q\n".repeat(over + 1);
        after.push_str("q\n");
        cm(&mut after, to_page);
        after.push_str(ops);
        after.push_str("Q\n");

        let before = pdf.doc.add_object(Stream::new(Dictionary::new(), before.into_bytes()));
        let mut after = Stream::new(Dictionary::new(), after.into_bytes());
        let _ = after.compress();
        let after = pdf.doc.add_object(after);
        let mut contents = vec![Object::Reference(before)];
        contents.extend(streams.into_iter().map(Object::Reference));
        contents.push(Object::Reference(after));

        // A private copy of the page's resources, with ours added.
        let doc = &pdf.doc;
        let page = doc.get_dictionary(page_id).map_err(|_| err!("Couldn't rebuild the PDF."))?;
        let mut resources = match pdf::deref(doc, page.get(b"Resources").unwrap_or(&NULL)) {
            Object::Dictionary(d) => d.clone(),
            _ => Dictionary::new(),
        };
        let add = |resources: &mut Dictionary, category: &str, entries: Vec<(String, ObjectId)>| {
            if entries.is_empty() {
                return;
            }
            let mut own = match pdf::deref(doc, resources.get(category.as_bytes()).unwrap_or(&NULL)) {
                Object::Dictionary(d) => d.clone(),
                _ => Dictionary::new(),
            };
            for (name, id) in entries {
                own.set(name, Object::Reference(id));
            }
            resources.set(category, Object::Dictionary(own));
        };
        let mut fonts: Vec<(String, ObjectId)> = self.embedded.iter().map(|(i, f)| (format!("{}F{i}", self.prefix), f.id)).collect();
        fonts.extend(self.ansi.map(|id| (format!("{}A", self.prefix), id)));
        add(&mut resources, "Font", fonts);
        add(&mut resources, "ExtGState", self.state.map(|id| (format!("{}G", self.prefix), id)).into_iter().collect());
        add(&mut resources, "XObject", self.image.map(|id| (format!("{}I", self.prefix), id)).into_iter().collect());

        let page = pdf.doc.get_dictionary_mut(page_id).map_err(|_| err!("Couldn't rebuild the PDF."))?;
        page.set("Contents", Object::Array(contents));
        page.set("Resources", Object::Dictionary(resources));
        Ok(())
    }
}


/// `(extra Q, unclosed q)` in a content stream: operators that would save or restore graphics
/// state outside our own wrapping.
fn state_balance(content: &[u8]) -> (usize, usize) {
    let white = |b: u8| matches!(b, 0 | 9 | 10 | 12 | 13 | 32);
    let delimiter = |b: u8| matches!(b, b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%');
    let (mut depth, mut lowest) = (0i64, 0i64);
    let mut i = 0;
    while i < content.len() {
        match content[i] {
            b'%' => {
                while i < content.len() && content[i] != b'\n' && content[i] != b'\r' {
                    i += 1;
                }
            }
            b'(' => {
                let mut nesting = 0;
                while i < content.len() {
                    match content[i] {
                        b'\\' => i += 1,
                        b'(' => nesting += 1,
                        b')' => {
                            nesting -= 1;
                            if nesting == 0 {
                                break;
                            }
                        }
                        _ => {}
                    }
                    i += 1;
                }
                i += 1;
            }
            b'<' if content.get(i + 1) != Some(&b'<') => {
                while i < content.len() && content[i] != b'>' {
                    i += 1;
                }
                i += 1;
            }
            b'/' => {
                i += 1;
                while i < content.len() && !white(content[i]) && !delimiter(content[i]) {
                    i += 1;
                }
            }
            b if white(b) || delimiter(b) => i += 1,
            _ => {
                let start = i;
                while i < content.len() && !white(content[i]) && !delimiter(content[i]) {
                    i += 1;
                }
                match &content[start..i] {
                    b"q" => depth += 1,
                    b"Q" => {
                        depth -= 1;
                        lowest = lowest.min(depth);
                    }
                    b"ID" => {
                        // Inline image data runs to a free-standing "EI".
                        while i + 2 < content.len() && !(white(content[i]) && &content[i + 1..i + 3] == b"EI" && content.get(i + 3).is_none_or(|&b| white(b) || delimiter(b))) {
                            i += 1;
                        }
                        i += 3;
                    }
                    _ => {}
                }
            }
        }
    }
    ((-lowest) as usize, (depth - lowest) as usize)
}

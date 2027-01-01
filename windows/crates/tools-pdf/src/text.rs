//! Laying out one line of stamp text, for drawing on PDF pages and on images.
//!
//! The Mac app draws with Helvetica-Bold through Core Text. Here Latin text uses the PDF standard
//! font Helvetica-Bold (nothing embedded), measured and rasterized with Arial Bold, which has the
//! same character widths. Anything Helvetica can't write (Korean, Chinese, Japanese, Cyrillic,
//! Arabic, Indic, symbols…) is shaped with HarfBuzz rules and taken from the Windows fonts that
//! have it, as Core Text's font fallback does on the Mac.

use std::path::PathBuf;
use std::sync::OnceLock;
use toolshed_kit::{bail, Result};

/// Core Text's ascent and descent for Helvetica-Bold, as fractions of the size.
pub const ASCENT: f64 = 0.77;
pub const DESCENT: f64 = 0.23;

/// Bold faces first; the order is the fallback order. `(file, face index)`.
const FONTS: &[(&str, u32)] = &[
    ("arialbd.ttf", 0),
    ("segoeuib.ttf", 0),
    ("malgunbd.ttf", 0),
    ("YuGothB.ttc", 0),
    ("msyhbd.ttc", 0),
    ("msjhbd.ttc", 0),
    ("Nirmala.ttc", 1),
    ("LeelaUIb.ttf", 0),
    ("ebrimabd.ttf", 0),
    ("seguisym.ttf", 0),
    ("seguiemj.ttf", 0),
    ("arial.ttf", 0),
];

pub fn fonts_dir() -> PathBuf {
    std::env::var_os("WINDIR").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Windows")).join("Fonts")
}

static DATA: [OnceLock<Option<Vec<u8>>>; 12] = [const { OnceLock::new() }; 12];

/// The bytes and face index of fallback font `i`, if this PC has it.
pub fn font_data(i: usize) -> Option<(&'static [u8], u32)> {
    let (file, index) = *FONTS.get(i)?;
    let data = DATA[i].get_or_init(|| std::fs::read(fonts_dir().join(file)).ok()).as_deref()?;
    Some((data, index))
}

pub fn face(i: usize) -> Option<ttf_parser::Face<'static>> {
    let (data, index) = font_data(i)?;
    ttf_parser::Face::parse(data, index).ok()
}

pub struct Glyph {
    /// Which entry of the fallback list.
    pub font: usize,
    pub id: u16,
    /// Pen position and baseline offset, in ems.
    pub x: f64,
    pub y: f64,
    /// The text this glyph stands for (empty for the extra glyphs of a cluster).
    pub text: String,
}

pub struct Line {
    pub glyphs: Vec<Glyph>,
    /// Advance width in ems.
    pub width: f64,
    /// The text in WinAnsi encoding, when standard Helvetica-Bold can write all of it.
    pub ansi: Option<Vec<u8>>,
}

fn win_ansi(c: char) -> Option<u8> {
    Some(match c {
        ' '..='~' | '\u{a0}'..='\u{ff}' => c as u32 as u8,
        '€' => 0x80,
        '‚' => 0x82,
        'ƒ' => 0x83,
        '„' => 0x84,
        '…' => 0x85,
        '†' => 0x86,
        '‡' => 0x87,
        'ˆ' => 0x88,
        '‰' => 0x89,
        'Š' => 0x8a,
        '‹' => 0x8b,
        'Œ' => 0x8c,
        'Ž' => 0x8e,
        '‘' => 0x91,
        '’' => 0x92,
        '“' => 0x93,
        '”' => 0x94,
        '•' => 0x95,
        '–' => 0x96,
        '—' => 0x97,
        '˜' => 0x98,
        '™' => 0x99,
        'š' => 0x9a,
        '›' => 0x9b,
        'œ' => 0x9c,
        'ž' => 0x9e,
        'Ÿ' => 0x9f,
        _ => return None,
    })
}

pub fn layout(text: &str) -> Result<Line> {
    let text: String = text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    let Some(primary) = face(0) else { bail!("Couldn't load the Arial Bold font from Windows.") };
    let upem = primary.units_per_em() as f64;

    if let Some(ansi) = text.chars().map(win_ansi).collect::<Option<Vec<u8>>>() {
        let mut glyphs = Vec::with_capacity(ansi.len());
        let mut x = 0.0;
        for c in text.chars() {
            // Helvetica's soft hyphen and no-break space look and measure like hyphen and space.
            let shown = match c {
                '\u{a0}' => ' ',
                '\u{ad}' => '-',
                c => c,
            };
            let id = primary.glyph_index(shown).unwrap_or(ttf_parser::GlyphId(0));
            glyphs.push(Glyph { font: 0, id: id.0, x, y: 0.0, text: c.to_string() });
            x += primary.glyph_hor_advance(id).unwrap_or(0) as f64 / upem;
        }
        return Ok(Line { glyphs, width: x, ansi: Some(ansi) });
    }

    let bidi = unicode_bidi::BidiInfo::new(&text, None);
    let faces: Vec<Option<ttf_parser::Face>> = (0..FONTS.len()).map(|_| None).collect();
    let mut faces = faces;
    let mut has = |i: usize, c: char| -> bool {
        if faces[i].is_none() {
            faces[i] = face(i);
        }
        faces[i].as_ref().is_some_and(|f| f.glyph_index(c).is_some())
    };
    // Which font writes each character. Spaces, marks and joiners stay with the text before them.
    let mut font_of: Vec<(usize, usize)> = Vec::new(); // (byte offset, font)
    let mut last = 0;
    for (at, c) in text.char_indices() {
        let sticky = c == ' ' || matches!(c, '\u{200c}' | '\u{200d}' | '\u{fe00}'..='\u{fe0f}' | '\u{300}'..='\u{36f}');
        let font = if sticky && has(last, c) { last } else { (0..FONTS.len()).find(|&i| has(i, c)).unwrap_or(0) };
        last = font;
        font_of.push((at, font));
    }
    let font_at = |byte: usize| font_of.binary_search_by_key(&byte, |f| f.0).map_or_else(|i| font_of[i.saturating_sub(1)].1, |i| font_of[i].1);

    let mut glyphs = Vec::new();
    let mut pen = 0.0;
    for paragraph in &bidi.paragraphs {
        let (levels, runs) = bidi.visual_runs(paragraph, paragraph.range.clone());
        for run in runs {
            let rtl = levels[run.start].is_rtl();
            // Split the run where the font changes, then put the pieces in visual order.
            let mut pieces: Vec<(std::ops::Range<usize>, usize)> = Vec::new();
            for (at, c) in text[run.clone()].char_indices() {
                let start = run.start + at;
                let font = font_at(start);
                match pieces.last_mut() {
                    Some((range, f)) if *f == font => range.end = start + c.len_utf8(),
                    _ => pieces.push((start..start + c.len_utf8(), font)),
                }
            }
            if rtl {
                pieces.reverse();
            }
            for (range, font) in pieces {
                let Some((data, index)) = font_data(font) else { continue };
                let Some(shaper) = rustybuzz::Face::from_slice(data, index) else { continue };
                let upem = shaper.units_per_em() as f64;
                let piece = &text[range];
                let mut buffer = rustybuzz::UnicodeBuffer::new();
                buffer.push_str(piece);
                buffer.set_direction(if rtl { rustybuzz::Direction::RightToLeft } else { rustybuzz::Direction::LeftToRight });
                buffer.guess_segment_properties();
                let shaped = rustybuzz::shape(&shaper, &[], buffer);
                let infos = shaped.glyph_infos();
                // Where each cluster ends: the next larger cluster start.
                let mut starts: Vec<u32> = infos.iter().map(|g| g.cluster).collect();
                starts.sort_unstable();
                starts.dedup();
                let mut named = std::collections::HashSet::new();
                for (info, position) in infos.iter().zip(shaped.glyph_positions()) {
                    let text = if named.insert(info.cluster) {
                        let end = starts.iter().find(|&&s| s > info.cluster).map_or(piece.len(), |&s| s as usize);
                        piece.get(info.cluster as usize..end).unwrap_or("").to_string()
                    } else {
                        String::new()
                    };
                    glyphs.push(Glyph {
                        font,
                        id: info.glyph_id as u16,
                        x: pen + position.x_offset as f64 / upem,
                        y: position.y_offset as f64 / upem,
                        text,
                    });
                    pen += position.x_advance as f64 / upem;
                }
            }
        }
    }
    Ok(Line { glyphs, width: pen, ansi: None })
}

/// The glyph outlines of a line as one path, with the baseline at y = 0 and y pointing down.
pub fn outline(line: &Line, size: f32) -> Option<tiny_skia::Path> {
    struct Pen<'a> {
        path: &'a mut tiny_skia::PathBuilder,
        scale: f32,
        x: f32,
        y: f32,
    }
    impl ttf_parser::OutlineBuilder for Pen<'_> {
        fn move_to(&mut self, x: f32, y: f32) {
            self.path.move_to(self.x + x * self.scale, self.y - y * self.scale);
        }
        fn line_to(&mut self, x: f32, y: f32) {
            self.path.line_to(self.x + x * self.scale, self.y - y * self.scale);
        }
        fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
            let (s, ox, oy) = (self.scale, self.x, self.y);
            self.path.quad_to(ox + x1 * s, oy - y1 * s, ox + x * s, oy - y * s);
        }
        fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
            let (s, ox, oy) = (self.scale, self.x, self.y);
            self.path.cubic_to(ox + x1 * s, oy - y1 * s, ox + x2 * s, oy - y2 * s, ox + x * s, oy - y * s);
        }
        fn close(&mut self) {
            self.path.close();
        }
    }
    let mut path = tiny_skia::PathBuilder::new();
    let mut faces: std::collections::HashMap<usize, ttf_parser::Face> = Default::default();
    for glyph in &line.glyphs {
        let f = match faces.entry(glyph.font) {
            std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
            std::collections::hash_map::Entry::Vacant(e) => e.insert(face(glyph.font)?),
        };
        let mut pen = Pen { path: &mut path, scale: size / f.units_per_em() as f32, x: glyph.x as f32 * size, y: -(glyph.y as f32) * size };
        f.outline_glyph(ttf_parser::GlyphId(glyph.id), &mut pen);
    }
    path.finish()
}

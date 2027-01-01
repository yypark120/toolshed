//! A small PDF writer for scanned pages: one picture per page, with an optional invisible text
//! layer so the words can be found, selected and copied.

use std::io::Write;
use toolshed_kit::Result;

pub enum Image {
    /// A finished JPEG, embedded as it is.
    Jpeg { data: Vec<u8>, gray: bool },
    /// One bit per pixel (1 = white), each row padded to a whole byte.
    Bits(Vec<u8>),
}

/// A run of recognized text and where it sits, in picture pixels from the top left.
#[derive(Debug, Clone)]
pub struct Line {
    pub text: String,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

pub struct Page {
    pub image: Image,
    pub width_px: usize,
    pub height_px: usize,
    /// The page size in points (1/72 inch).
    pub width_pt: f64,
    pub height_pt: f64,
    pub text: Vec<Line>,
}

fn deflate(bytes: &[u8]) -> Result<Vec<u8>> {
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(bytes)?;
    Ok(encoder.finish()?)
}

struct Writer {
    out: Vec<u8>,
    offsets: Vec<usize>,
}

impl Writer {
    fn object(&mut self, id: usize, body: &str) {
        self.offsets[id - 1] = self.out.len();
        self.out.extend_from_slice(format!("{id} 0 obj\n{body}\nendobj\n").as_bytes());
    }

    fn stream(&mut self, id: usize, dictionary: &str, data: &[u8]) {
        self.offsets[id - 1] = self.out.len();
        self.out.extend_from_slice(format!("{id} 0 obj\n<< {dictionary} /Length {} >>\nstream\n", data.len()).as_bytes());
        self.out.extend_from_slice(data);
        self.out.extend_from_slice(b"\nendstream\nendobj\n");
    }
}

/// Maps every 16-bit code to the character with the same number.
fn to_unicode() -> String {
    let mut out = String::from("/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n/CMapName /Toolshed-Identity def\n/CMapType 2 def\n1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n");
    for block in (0..256).collect::<Vec<_>>().chunks(100) {
        out.push_str(&format!("{} beginbfrange\n", block.len()));
        for high in block {
            out.push_str(&format!("<{high:02X}00> <{high:02X}FF> <{high:02X}00>\n"));
        }
        out.push_str("endbfrange\n");
    }
    out.push_str("endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n");
    out
}

pub fn write(pages: &[Page]) -> Result<Vec<u8>> {
    const FIXED: usize = 6; // catalog, page tree, and the four font objects
    let total = FIXED + pages.len() * 3;
    let mut w = Writer { out: b"%PDF-1.7\n%\xe2\xe3\xcf\xd3\n".to_vec(), offsets: vec![0; total] };
    w.object(1, "<< /Type /Catalog /Pages 2 0 R >>");
    let kids: Vec<String> = (0..pages.len()).map(|i| format!("{} 0 R", FIXED + 1 + i * 3)).collect();
    w.object(2, &format!("<< /Type /Pages /Kids [{}] /Count {} >>", kids.join(" "), pages.len()));
    // The text layer is never drawn, so its font needs no shapes: only widths and meanings.
    w.object(3, "<< /Type /Font /Subtype /Type0 /BaseFont /ToolshedHidden /Encoding /Identity-H /DescendantFonts [4 0 R] /ToUnicode 6 0 R >>");
    w.object(4, "<< /Type /Font /Subtype /CIDFontType2 /BaseFont /ToolshedHidden /CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >> /FontDescriptor 5 0 R /DW 500 /CIDToGIDMap /Identity >>");
    w.object(5, "<< /Type /FontDescriptor /FontName /ToolshedHidden /Flags 4 /FontBBox [0 -200 500 800] /ItalicAngle 0 /Ascent 800 /Descent -200 /CapHeight 700 /StemV 80 >>");
    w.stream(6, "/Filter /FlateDecode", &deflate(to_unicode().as_bytes())?);

    for (i, page) in pages.iter().enumerate() {
        let (page_id, content_id, image_id) = (FIXED + 1 + i * 3, FIXED + 2 + i * 3, FIXED + 3 + i * 3);
        let (pw, ph) = (page.width_pt, page.height_pt);
        w.object(
            page_id,
            &format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {pw:.2} {ph:.2}] /Contents {content_id} 0 R /Resources << /XObject << /Im {image_id} 0 R >> /Font << /F0 3 0 R >> >> >>"),
        );
        let mut content = format!("q {pw:.2} 0 0 {ph:.2} 0 0 cm /Im Do Q\n");
        let (sx, sy) = (pw / page.width_px as f64, ph / page.height_px as f64);
        for line in &page.text {
            let units: Vec<u16> = line.text.encode_utf16().collect();
            if units.is_empty() || line.width <= 0.0 || line.height <= 0.0 {
                continue;
            }
            let size = (line.height * sy * 0.85).max(1.0);
            let natural = units.len() as f64 * 0.5 * size;
            let scale = line.width * sx / natural * 100.0;
            let x = line.x * sx;
            // The baseline sits a little above the bottom of the box.
            let y = ph - (line.y + line.height) * sy + line.height * sy * 0.15;
            let hex: String = units.iter().map(|u| format!("{u:04X}")).collect();
            content.push_str(&format!("BT 3 Tr /F0 {size:.2} Tf {scale:.2} Tz {x:.2} {y:.2} Td <{hex}> Tj ET\n"));
        }
        w.stream(content_id, "/Filter /FlateDecode", &deflate(content.as_bytes())?);
        let head = format!("/Type /XObject /Subtype /Image /Width {} /Height {}", page.width_px, page.height_px);
        match &page.image {
            Image::Jpeg { data, gray } => {
                let space = if *gray { "/DeviceGray" } else { "/DeviceRGB" };
                w.stream(image_id, &format!("{head} /ColorSpace {space} /BitsPerComponent 8 /Filter /DCTDecode"), data);
            }
            Image::Bits(bits) => w.stream(image_id, &format!("{head} /ColorSpace /DeviceGray /BitsPerComponent 1 /Filter /FlateDecode"), &deflate(bits)?),
        }
    }
    let xref = w.out.len();
    w.out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", total + 1).as_bytes());
    for offset in &w.offsets {
        w.out.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
    }
    w.out.extend_from_slice(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", total + 1).as_bytes());
    Ok(w.out)
}

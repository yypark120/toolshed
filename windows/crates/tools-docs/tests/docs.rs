//! The Windows counterpart of the document checks in Tests/ToolChecks/main.swift.
//! Conversions need LibreOffice (TOOLSHED_BIN can point at a portable copy's `program` folder)
//! and skip with a note without it; PDF printing needs Microsoft Edge.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use toolshed_kit::{json, paths, pkg, Ctx, Ui, Value};
use toolshed_tools_docs::{edge, markdown, office, picture, scan, tools, web};

struct Scratch(PathBuf);
impl Scratch {
    fn new() -> Scratch {
        Scratch(paths::temp_dir().expect("temp dir"))
    }
    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
    fn write(&self, name: &str, bytes: impl AsRef<[u8]>) -> PathBuf {
        let path = self.path(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, bytes).unwrap();
        path
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn each(id: &str, ctx: &Ctx, input: &Path, opts: Value) -> Result<PathBuf, String> {
    let def = tools().into_iter().find(|t| t.id == id).unwrap();
    (def.each.unwrap())(ctx, input, &opts).map_err(|e| e.message)
}

fn call(id: &str, action: &str, args: Value) -> Result<Value, String> {
    let def = tools().into_iter().find(|t| t.id == id).unwrap();
    (def.call.unwrap())(&Ctx::silent(), action, &args).map_err(|e| e.message)
}

fn batch_ctx(files: &[PathBuf]) -> Ctx {
    Ctx::new(|_| {}, |_, _| {}, Arc::new(AtomicBool::new(false)), files.to_vec())
}

fn cancelled() -> Ctx {
    Ctx::new(|_| {}, |_, _| {}, Arc::new(AtomicBool::new(true)), Vec::new())
}

fn pdf_pages(path: &Path) -> usize {
    lopdf::Document::load(path).unwrap().get_pages().len()
}

fn pdf_text(path: &Path) -> String {
    let doc = lopdf::Document::load(path).unwrap();
    let pages: Vec<u32> = doc.get_pages().keys().copied().collect();
    doc.extract_text(&pages).unwrap_or_default()
}

/// Width and height of each page in points.
fn page_sizes(path: &Path) -> Vec<(f64, f64)> {
    let doc = lopdf::Document::load(path).unwrap();
    doc.get_pages()
        .values()
        .map(|&id| {
            let mut node = doc.get_dictionary(id).unwrap();
            loop {
                if let Ok(media) = node.get(b"MediaBox") {
                    let v: Vec<f64> = media.as_array().unwrap().iter().map(|n| n.as_float().unwrap() as f64).collect();
                    return (v[2] - v[0], v[3] - v[1]);
                }
                node = doc.get_dictionary(node.get(b"Parent").unwrap().as_reference().unwrap()).unwrap();
            }
        })
        .collect()
}

#[test]
fn registry() {
    let ids: Vec<&str> = tools().iter().map(|t| t.id).collect();
    assert_eq!(ids, ["convert-documents", "word-to-pdf", "powerpoint-to-pdf", "excel-to-pdf", "webpage-to-pdf", "markdown-to-pdf", "scan-document"]);
    for t in tools() {
        match (t.ui)() {
            Ui::Files(_) => assert!(t.each.is_some()),
            Ui::Custom(_) => assert!(t.call.is_some()),
            Ui::Text(_) => panic!("no text tools here"),
        }
    }
}

// MARK: Markdown

#[test]
fn markdown_like_the_mac() {
    let html = markdown::html("# T\n\n**b** `c` [l](https://x.y)\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n```\n1 < 2\n```", "T", "Clean", None);
    for part in ["<h1>T</h1>", "<strong>b</strong>", "<td>2</td>", "1 &lt; 2", "<code>c</code>", "href=\"https://x.y\""] {
        assert!(html.contains(part), "{part} missing");
    }
    assert!(markdown::html("| a | b |\n| 1 | 2 |\n| 3 | 4 |", "T", "Clean", None).contains("<td>2</td>"));
    assert_eq!(
        markdown::inline("`__init__` [x](https://a.com/_foo_/bar) __b__"),
        "<code>__init__</code> <a href=\"https://a.com/_foo_/bar\">x</a> <strong>b</strong>"
    );
    let styles: Vec<String> = ["Clean", "Serif", "GitHub"].iter().map(|s| markdown::html("x", "t", s, None)).collect();
    assert!(styles[0] != styles[1] && styles[1] != styles[2] && styles[0] != styles[2]);
    // CRLF files read the same as LF ones.
    assert_eq!(markdown::body("# A\r\n\r\n- one\r\n- two\r\n"), markdown::body("# A\n\n- one\n- two\n"));
    // Nothing here may panic.
    for odd in ["", "```", "> ", "- ", "1. ", "|", "| a |\n|-", "[", "![](", "**", "`", "<script>", "# ", "\u{0}\u{1}", "***\n___\n", "héllo *wörld* 👩‍👩‍👧"] {
        let _ = markdown::html(odd, odd, "Clean", None);
    }
}

#[test]
fn markdown_to_pdf() {
    if edge::find().is_none() {
        return println!("SKIPPED: Microsoft Edge not found");
    }
    let s = Scratch::new();
    let text = format!("# Report\n\n{}", "Line of text.\n\n".repeat(200));
    let input = s.write("Réport notes.md", &text);
    for style in ["Clean", "Serif", "GitHub"] {
        let out = each("markdown-to-pdf", &Ctx::silent(), &input, json!({ "style": style })).unwrap();
        assert!(pdf_pages(&out) > 1, "{style}: {} pages", pdf_pages(&out));
        assert!(pdf_text(&out).contains("Report"), "{style}: {:?}", pdf_text(&out).chars().take(200).collect::<String>());
        let (w, h) = page_sizes(&out)[0];
        assert!((w - 612.0).abs() < 2.0 && (h - 792.0).abs() < 2.0, "{w} × {h}");
    }
    // Earlier results are never overwritten.
    assert!(s.path("Réport notes.pdf").is_file() && s.path("Réport notes 2.pdf").is_file());
    assert_eq!(std::fs::read_to_string(&input).unwrap(), text);

    // UTF-16, as Windows PowerShell writes it.
    let wide: Vec<u8> = [0xff, 0xfe].into_iter().chain("# Wide heading".encode_utf16().flat_map(u16::to_le_bytes)).collect();
    let input = s.write("wide.md", wide);
    let out = each("markdown-to-pdf", &Ctx::silent(), &input, json!({})).unwrap();
    assert!(pdf_text(&out).contains("Wide"));

    let binary = s.write("binary.md", [0u8, 159, 146, 150, 255]);
    assert!(each("markdown-to-pdf", &Ctx::silent(), &binary, json!({})).unwrap_err().contains("UTF-8"));
    assert!(each("markdown-to-pdf", &cancelled(), &input, json!({})).is_err());
    assert!(!s.path("wide 2.pdf").exists());
}

// MARK: Web Page to PDF

#[test]
fn addresses_and_names() {
    assert_eq!(web::address(" example.com/a ").unwrap(), "https://example.com/a");
    assert_eq!(web::address("http://x.y").unwrap(), "http://x.y");
    for bad in ["", "  ", "javascript://alert(1)", "ftp://x", "https://", "two words"] {
        assert!(web::address(bad).is_err(), "{bad:?}");
    }
    assert_eq!(web::file_name("A/B: C?"), "A-B  C");
    assert_eq!(web::file_name("  "), "Web Page");
    assert_eq!(web::file_name("con.txt"), "_con.txt");
    assert_eq!(web::file_name(&"é".repeat(500)).chars().count(), 120);
}

#[test]
fn webpage_to_pdf() {
    if edge::find().is_none() {
        return println!("SKIPPED: Microsoft Edge not found");
    }
    let s = Scratch::new();
    let body: String = (1..=120).map(|i| format!("<p style='height:40px'>Paragraph {i}</p>")).collect();
    let page = s.write("page.html", format!("<!doctype html><meta charset=utf-8><title>My: Page/One</title><body>{body}<script>document.body.insertAdjacentHTML('beforeend','<p>Added by script</p>')</script>"));
    let link = office::file_url(&page);
    let folder = s.path("out");

    let paged = call("webpage-to-pdf", "save", json!({ "link": link, "folder": folder })).unwrap();
    let paged_path = PathBuf::from(paged["path"].as_str().unwrap());
    assert_eq!(paged["title"], "My: Page/One");
    assert_eq!(paths::name(&paged_path), "My  Page-One.pdf");
    assert!(pdf_pages(&paged_path) > 3);
    assert!(page_sizes(&paged_path).iter().all(|&(w, h)| (w - 612.0).abs() < 2.0 && (h - 792.0).abs() < 2.0));
    assert!(pdf_text(&paged_path).contains("Added by script"));

    let long = call("webpage-to-pdf", "save", json!({ "link": link, "paginate": false, "folder": folder })).unwrap();
    let long_path = PathBuf::from(long["path"].as_str().unwrap());
    assert_eq!(pdf_pages(&long_path), 1, "one long page");
    let (w, h) = page_sizes(&long_path)[0];
    assert!((w - 612.0).abs() < 2.0 && h > 2000.0, "{w} × {h}");
    assert!(pdf_text(&long_path).contains("Paragraph 120"));

    let missing = call("webpage-to-pdf", "save", json!({ "link": office::file_url(&s.path("nothing.html")), "folder": folder }));
    assert!(missing.is_err(), "{missing:?}");
    println!("missing page says: {}", missing.unwrap_err());
    let def = tools().into_iter().find(|t| t.id == "webpage-to-pdf").unwrap();
    assert!((def.call.unwrap())(&cancelled(), "save", &json!({ "link": link, "folder": folder })).is_err());
    assert!(call("webpage-to-pdf", "nonsense", json!({})).is_err());
    assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 2);
}

// MARK: LibreOffice

fn libreoffice() -> bool {
    let there = pkg::find("libreoffice").is_some();
    if !there {
        println!("SKIPPED: LibreOffice not found (set TOOLSHED_BIN to its program folder)");
    }
    there
}

/// A small real .pptx / .xlsx / .docx is made by LibreOffice itself from plain sources.
fn make(source: &Path, format: &str, ext: &str) -> PathBuf {
    office::convert_one(&Ctx::silent(), source, format, ext).unwrap()
}

#[test]
fn documents() {
    if !libreoffice() {
        return;
    }
    let s = Scratch::new();
    let note = s.write("note ü.txt", "Hello from Toolshed\nSecond line with é and 日本\n");

    // The Mac check: txt → docx → pdf.
    let docx = each("convert-documents", &Ctx::silent(), &note, json!({})).unwrap();
    assert_eq!(paths::extension(&docx), "docx");
    let pdf = each("word-to-pdf", &Ctx::silent(), &docx, json!({})).unwrap();
    assert!(pdf_text(&pdf).contains("Hello"), "{:?}", pdf_text(&pdf));

    // Every format on offer, from a formatted document.
    let source = s.write("styled.html", "<html><head><meta charset='utf-8'></head><body><h1>Heading</h1><p><b>Bold</b> and <i>italic</i> text.</p><table border='1'><tr><td>cell</td></tr></table></body></html>");
    let rich = each("convert-documents", &Ctx::silent(), &source, json!({ "format": "docx" })).unwrap();
    for format in ["odt", "rtf", "txt", "html", "epub"] {
        let out = each("convert-documents", &Ctx::silent(), &rich, json!({ "format": format })).unwrap();
        assert_eq!(paths::extension(&out), format);
        let data = std::fs::read(&out).unwrap();
        match format {
            "odt" | "epub" => {
                let mut archive = zip::ZipArchive::new(std::io::Cursor::new(data)).unwrap();
                let mut all = String::new();
                for i in 0..archive.len() {
                    let mut entry = archive.by_index(i).unwrap();
                    let mut bytes = Vec::new();
                    entry.read_to_end(&mut bytes).unwrap();
                    all.push_str(&String::from_utf8_lossy(&bytes));
                }
                assert!(all.contains("Heading") && all.contains("italic"), "{format}");
                assert!(format != "odt" || all.contains("table:table"), "the table survives");
            }
            "rtf" => {
                let text = String::from_utf8_lossy(&data);
                assert!(text.contains("\\b") && text.contains("Heading") && text.contains("\\cell"), "rtf keeps bold and table");
            }
            "html" => {
                let text = String::from_utf8_lossy(&data);
                assert!(text.contains("<h1") && text.contains("<table") && text.contains("<b>"), "html keeps structure");
            }
            _ => assert!(String::from_utf8(data).unwrap().contains("Bold and italic text.")),
        }
    }
    // Markdown is one of the inputs.
    let md = s.write("readme.md", "# Title\n\nSome **words**.\n");
    let out = each("convert-documents", &Ctx::silent(), &md, json!({ "format": "txt" })).unwrap();
    assert!(std::fs::read_to_string(out).unwrap().contains("words"));

    // Spreadsheets and presentations.
    let csv = s.write("table.csv", "name,total\nWidget,42\n");
    let xlsx = make(&csv, "xlsx", "xlsx");
    let out = each("excel-to-pdf", &Ctx::silent(), &xlsx, json!({})).unwrap();
    assert!(pdf_text(&out).contains("Widget"));
    let out = each("excel-to-pdf", &Ctx::silent(), &csv, json!({})).unwrap();
    assert!(pdf_text(&out).contains("Widget"));

    let slides = s.write("deck.fodp", FODP);
    let pptx = make(&slides, "pptx", "pptx");
    let out = each("powerpoint-to-pdf", &Ctx::silent(), &pptx, json!({})).unwrap();
    assert_eq!(pdf_pages(&out), 2);
    assert!(pdf_text(&out).contains("Slide two"));

    // Nothing is overwritten and the sources are as they were.
    let before = std::fs::read(&docx).unwrap();
    let again = each("word-to-pdf", &Ctx::silent(), &docx, json!({})).unwrap();
    assert_ne!(again, pdf);
    assert_eq!(std::fs::read(&docx).unwrap(), before);

    // Plain errors.
    let broken = s.write("broken.docx", b"PK\x03\x04 not really a document");
    let result = each("word-to-pdf", &Ctx::silent(), &broken, json!({}));
    println!("broken docx: {result:?}");
    let gone = each("word-to-pdf", &Ctx::silent(), &s.path("gone.docx"), json!({})).unwrap_err();
    assert!(gone.contains("isn't there"), "{gone}");
    assert!(each("convert-documents", &Ctx::silent(), &note, json!({ "format": "exe" })).is_err());
    assert!(each("word-to-pdf", &cancelled(), &docx, json!({})).is_err());
}

const FODP: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<office:document xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0" xmlns:svg="urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0" office:version="1.3" office:mimetype="application/vnd.oasis.opendocument.presentation">
<office:body><office:presentation>
<draw:page draw:name="one"><draw:frame svg:width="10cm" svg:height="3cm" svg:x="2cm" svg:y="2cm"><draw:text-box><text:p>Slide one</text:p></draw:text-box></draw:frame></draw:page>
<draw:page draw:name="two"><draw:frame svg:width="10cm" svg:height="3cm" svg:x="2cm" svg:y="2cm"><draw:text-box><text:p>Slide two</text:p></draw:text-box></draw:frame></draw:page>
</office:presentation></office:body></office:document>"#;

#[test]
fn a_batch_of_documents() {
    if !libreoffice() {
        return;
    }
    let s = Scratch::new();
    let files: Vec<PathBuf> = (1..=4).map(|i| s.write(&format!("letter {i}.txt"), format!("Letter number {i}\n"))).collect();
    // Same name in another folder: it can't share the first one's output folder.
    let twin = s.write("other/letter 1.txt", "Twin letter\n");
    let mut all = files.clone();
    all.push(twin.clone());
    assert_eq!(office::batch_from(&all, &all[0]).len(), 4);
    let ctx = batch_ctx(&all);
    let started = std::time::Instant::now();
    for (i, file) in all.iter().enumerate() {
        let out = each("word-to-pdf", &ctx, file, json!({})).unwrap();
        assert_eq!(out, file.with_extension("pdf"));
        let expected = if i == 4 { "Twin".to_string() } else { format!("number {}", i + 1) };
        assert!(pdf_text(&out).contains(&expected), "{:?}", pdf_text(&out));
    }
    println!("5 documents in {:.1?}", started.elapsed());

    // Cancelling part-way leaves no half result.
    let flag = Arc::new(AtomicBool::new(false));
    let ctx = Ctx::new(|_| {}, |_, _| {}, flag.clone(), files.clone());
    each("convert-documents", &ctx, &files[0], json!({ "format": "odt" })).unwrap();
    flag.store(true, Ordering::Relaxed);
    assert!(each("convert-documents", &ctx, &files[1], json!({ "format": "odt" })).is_err());
    assert!(!files[1].with_extension("odt").exists());
}

#[test]
fn what_may_share_a_process() {
    let s = Scratch::new();
    assert!(office::can_share(&s.write("a.txt", "plain")));
    assert!(!office::can_share(&s.write("f.html", "<style>@font-face{}</style>")));
    assert!(!office::can_share(&s.write("old.doc", [0xd0u8, 0xcf, 0x11, 0xe0])));
    let mut zipped = Vec::new();
    {
        let mut z = zip::ZipWriter::new(std::io::Cursor::new(&mut zipped));
        z.start_file("word/fontTable.xml", zip::write::SimpleFileOptions::default()).unwrap();
        z.write_all(b"<w:fonts><w:embedRegular/></w:fonts>").unwrap();
        z.finish().unwrap();
    }
    assert!(!office::can_share(&s.write("embedded.docx", zipped)));
    assert_eq!(office::file_url(Path::new(r"C:\a b\ü#.txt")), "file:///C:/a%20b/%C3%BC%23.txt");
}

// MARK: Scan Document

/// A white sheet with rows of "words", in a picture of the given size.
fn sheet(width: usize, height: usize) -> picture::Picture {
    let mut p = picture::Picture::new(width, height);
    for line in (height / 8..height * 7 / 8).step_by(height / 16) {
        for word in (width / 8..width * 7 / 8).step_by(width / 10) {
            for y in line..line + height / 60 {
                for x in word..(word + width / 14).min(width) {
                    p.rgb[(y * width + x) * 3..(y * width + x) * 3 + 3].fill(20);
                }
            }
        }
    }
    p
}

fn save_png(picture: &picture::Picture, path: &Path) {
    let mut encoder = png::Encoder::new(std::fs::File::create(path).unwrap(), picture.width as u32, picture.height as u32);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.write_header().unwrap().write_image_data(&picture.rgb).unwrap();
}

#[test]
fn straightening_a_crooked_scan() {
    let straight = sheet(850, 1100);
    assert_eq!(picture::skew(&straight), 0.0);
    for lean in [-5.0, -1.5, 2.0, 6.0] {
        let crooked = straight.turned(lean);
        let found = picture::skew(&crooked);
        assert!((found - lean).abs() < 0.35, "leaning {lean}, found {found}");
    }
    assert_eq!(picture::skew(&picture::Picture::new(600, 800)), 0.0);
}

/// A photo of the sheet lying at an angle on a dark desk, with a shadow across it.
fn photo() -> (picture::Picture, picture::Quad) {
    let page = sheet(850, 1100);
    let quad: picture::Quad = [(330.0, 160.0), (1230.0, 230.0), (1150.0, 1420.0), (180.0, 1330.0)];
    let mut out = picture::Picture::new(1400, 1600);
    // Inside the four corners, map back onto the sheet by inverting the bilinear shape.
    let inside = |x: f64, y: f64| {
        (0..4).all(|i| {
            let (a, b) = (quad[i], quad[(i + 1) % 4]);
            (b.0 - a.0) * (y - a.1) - (b.1 - a.1) * (x - a.0) >= 0.0
        })
    };
    for y in 0..out.height {
        for x in 0..out.width {
            let at = (y * out.width + x) * 3;
            if inside(x as f64, y as f64) {
                let (mut u, mut v) = (0.5, 0.5);
                for _ in 0..12 {
                    let point = |u: f64, v: f64| {
                        let top = (quad[0].0 + (quad[1].0 - quad[0].0) * u, quad[0].1 + (quad[1].1 - quad[0].1) * u);
                        let bottom = (quad[3].0 + (quad[2].0 - quad[3].0) * u, quad[3].1 + (quad[2].1 - quad[3].1) * u);
                        (top.0 + (bottom.0 - top.0) * v, top.1 + (bottom.1 - top.1) * v)
                    };
                    let here = point(u, v);
                    u += (x as f64 - here.0) / 900.0;
                    v += (y as f64 - here.1) / 1200.0;
                }
                let (sx, sy) = ((u.clamp(0.0, 1.0) * 849.0) as usize, (v.clamp(0.0, 1.0) * 1099.0) as usize);
                let shade = 1.0 - 0.35 * x as f64 / out.width as f64;
                for c in 0..3 {
                    out.rgb[at + c] = (page.rgb[(sy * 850 + sx) * 3 + c] as f64 * shade) as u8;
                }
            } else {
                out.rgb[at..at + 3].copy_from_slice(&[62, 48, 36]);
            }
        }
    }
    (out, quad)
}

#[test]
fn finding_and_cleaning_a_page_in_a_photo() {
    let (shot, quad) = photo();
    let found = picture::find_page(&shot).expect("a page");
    for (a, b) in found.iter().zip(quad) {
        assert!((a.0 - b.0).abs() < 12.0 && (a.1 - b.1).abs() < 12.0, "{found:?}");
    }
    let flat = shot.straightened(&found).unwrap();
    assert!(flat.width > 850 && flat.height > 1100);
    let cleaned = picture::clean(&flat, picture::Cleanup::Color);
    let luma = cleaned.luma();
    let white = luma.iter().filter(|&&v| v > 245).count() as f64 / luma.len() as f64;
    let ink = luma.iter().filter(|&&v| v < 80).count() as f64 / luma.len() as f64;
    assert!(white > 0.7, "paper is white ({white:.2})");
    assert!(ink > 0.05, "writing is still there ({ink:.2})");
    let bw = picture::clean(&flat, picture::Cleanup::BlackAndWhite);
    assert!(bw.luma().iter().all(|&v| v == 0 || v == 255));
    // No page to find: all paper, or a plain surface.
    assert!(picture::find_page(&sheet(850, 1100)).is_none());
    assert!(picture::find_page(&picture::Picture::new(500, 500)).is_none());
    // Odd sizes must not panic.
    for (w, h) in [(1, 1), (3, 900), (900, 3), (33, 33)] {
        let p = picture::Picture::new(w, h);
        let _ = (picture::find_page(&p), picture::skew(&p), picture::clean(&p, picture::Cleanup::Gray));
    }
}

#[test]
fn scan_document_from_photos() {
    let s = Scratch::new();
    let (shot, _) = photo();
    let first = s.path("photo.png");
    save_png(&shot, &first);
    let mut words = picture::Picture::load(&first, 3400).unwrap();
    assert_eq!((words.width, words.height), (1400, 1600));
    words = words.rotated(1).rotated(3);
    assert_eq!(words.rgb, shot.rgb);

    // Real words, drawn by Windows through Edge, so text recognition has something to read.
    let flat = s.path("flat.png");
    save_png(&sheet(850, 1100), &flat);

    let seen = Arc::new(Mutex::new(0));
    let counter = seen.clone();
    let ctx = Ctx::new(|_| {}, move |name, _| {
        if name == "page" {
            *counter.lock().unwrap() += 1;
        }
    }, Arc::new(AtomicBool::new(false)), Vec::new());
    let imported = scan::call(&ctx, "import", &json!({ "paths": [first, flat] })).unwrap();
    assert_eq!(*seen.lock().unwrap(), 2);
    let pages = imported["pages"].as_array().unwrap();
    assert!(pages[0]["corners"].is_array() && pages[1]["corners"].is_null(), "{pages:?}");
    assert!(pages[0]["width"].as_u64().unwrap() < 1100, "cropped to the page");
    let ids: Vec<u64> = pages.iter().map(|p| p["id"].as_u64().unwrap()).collect();

    // Every adjustment.
    let turned = call("scan-document", "adjust", json!({ "id": ids[0], "rotate": 1, "enhance": "gray" })).unwrap();
    assert!(turned["page"]["width"].as_u64() > turned["page"]["height"].as_u64());
    call("scan-document", "adjust", json!({ "id": ids[0], "rotate": -1, "enhance": "original" })).unwrap();
    let whole = call("scan-document", "adjust", json!({ "id": ids[0], "corners": null })).unwrap();
    assert_eq!(whole["page"]["width"], 1400);
    let cropped = call("scan-document", "adjust", json!({ "id": ids[0], "corners": [[330, 160], [1230, 230], [1150, 1420], [180, 1330]], "enhance": "color" })).unwrap();
    assert!(cropped["page"]["width"].as_u64().unwrap() < 1100);
    assert!(call("scan-document", "adjust", json!({ "id": ids[0], "corners": [[1, 1]] })).is_err());
    assert!(call("scan-document", "adjust", json!({ "id": ids[0], "corners": [[1, 1], [1, 1], [1, 1], [1, 1]] })).is_err());
    call("scan-document", "adjust", json!({ "id": ids[1], "enhance": "bw" })).unwrap();

    let folder = s.path("saved");
    let saved = call("scan-document", "save", json!({ "ids": ids, "searchable": false, "folder": folder })).unwrap();
    let out = PathBuf::from(saved["path"].as_str().unwrap());
    assert!(paths::name(&out).starts_with("Scan 20") && paths::extension(&out) == "pdf");
    assert_eq!(pdf_pages(&out), 2);
    assert!((page_sizes(&out)[0].0 - 612.0).abs() < 1.0);
    let again = call("scan-document", "save", json!({ "ids": [ids[1]], "folder": folder })).unwrap();
    assert_ne!(again["path"], saved["path"]);

    assert!(call("scan-document", "save", json!({ "ids": [] })).is_err());
    assert!(call("scan-document", "import", json!({ "paths": [] })).is_err());
    let junk = s.write("junk.jpg", b"not a picture");
    assert!(call("scan-document", "import", json!({ "paths": [junk] })).unwrap_err().contains("junk.jpg"));
    assert!(call("scan-document", "nonsense", json!({})).is_err());
    call("scan-document", "clear", json!({})).unwrap();
    assert!(call("scan-document", "save", json!({ "ids": ids })).is_err());
}

#[test]
fn searchable_scan() {
    if edge::find().is_none() {
        return println!("SKIPPED: Microsoft Edge not found");
    }
    let s = Scratch::new();
    // A page with real words on it: a screenshot of text, drawn by Edge.
    let Some(shot) = screenshot_of_words(&s) else { return println!("SKIPPED: Edge made no screenshot") };
    let imported = call("scan-document", "import", json!({ "paths": [shot] })).unwrap();
    let id = imported["pages"][0]["id"].as_u64().unwrap();
    let saved = call("scan-document", "save", json!({ "ids": [id], "searchable": true, "folder": s.path("out") }));
    match saved {
        Err(e) if e.contains("no text recognition") => println!("SKIPPED: {e}"),
        saved => {
            let out = PathBuf::from(saved.unwrap()["path"].as_str().unwrap());
            let text = pdf_text(&out);
            assert!(text.contains("Invoice") && text.contains("Toolshed"), "{text:?}");
        }
    }
}

fn screenshot_of_words(s: &Scratch) -> Option<PathBuf> {
    let page = s.write("words.html", "<body style='margin:80px;font:48px Segoe UI'><p>Invoice number 4821</p><p>Prepared by Toolshed</p></body>");
    let shot = s.path("words.png");
    std::process::Command::new(edge::find()?)
        .args(["--headless=new", "--disable-gpu", "--window-size=900,1100", "--no-first-run"])
        .arg(format!("--user-data-dir={}", s.path("edge").display()))
        .arg(format!("--screenshot={}", shot.display()))
        .arg(office::file_url(&page))
        .output()
        .ok()?;
    (0..100).find_map(|_| {
        if shot.metadata().map(|m| m.len() > 0).unwrap_or(false) {
            Some(shot.clone())
        } else {
            std::thread::sleep(std::time::Duration::from_millis(100));
            None
        }
    })
}

#[test]
fn looking_for_scanners() {
    let found = call("scan-document", "devices", json!({})).unwrap();
    let list = found["scanners"].as_array().unwrap();
    println!("scanners on this PC: {list:?}");
    if list.is_empty() {
        for (source, dpi) in [("auto", 300), ("flatbed", 150), ("feeder", 600)] {
            let e = call("scan-document", "scan", json!({ "source": source, "dpi": dpi, "color": "gray" })).unwrap_err();
            assert!(e.contains("No scanner found"), "{e}");
        }
    } else {
        println!("SKIPPED: a scanner is attached; not scanning from a test");
    }
}

/// Moves a real scanner head, so it only runs when asked: `-- --ignored scan_from_the_flatbed`.
/// `TOOLSHED_SCANNER` picks a device by part of its id.
#[test]
#[ignore]
fn scan_from_the_flatbed() {
    let found = call("scan-document", "devices", json!({})).unwrap();
    let wanted = std::env::var("TOOLSHED_SCANNER").unwrap_or_default();
    let Some(device) = found["scanners"].as_array().unwrap().iter().filter_map(|d| d["id"].as_str()).find(|id| id.contains(&wanted)) else {
        return println!("SKIPPED: no scanner");
    };
    let started = std::time::Instant::now();
    let result = call("scan-document", "scan", json!({ "device": device, "source": "flatbed", "dpi": 100, "color": "color" }));
    println!("scan with {device}: {:.1?}", started.elapsed());
    let page = &result.unwrap()["pages"][0];
    println!("{} × {} pixels, straightened by {}°", page["width"], page["height"], page["angle"]);
    let s = Scratch::new();
    let saved = call("scan-document", "save", json!({ "ids": [page["id"]], "folder": s.0 }));
    println!("page size {:?}", saved.map(|v| page_sizes(Path::new(v["path"].as_str().unwrap()))));
    call("scan-document", "clear", json!({})).unwrap();
}

/// Needs the internet, so it only runs when asked: `-- --ignored webpage_from_the_network`.
#[test]
#[ignore]
fn webpage_from_the_network() {
    let s = Scratch::new();
    let saved = call("webpage-to-pdf", "save", json!({ "link": "example.com", "folder": s.0 })).unwrap();
    let text = pdf_text(Path::new(saved["path"].as_str().unwrap()));
    assert_eq!(saved["title"], "Example Domain");
    assert!(text.contains("domain"), "{text:?}");
}

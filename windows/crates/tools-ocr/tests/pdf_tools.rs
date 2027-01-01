//! The Windows counterpart of the Mac's tool checks for this crate's seven tools: each tool is run
//! through its registered `ToolDef`, and every PDF it writes has to reload in lopdf and render in
//! Windows.Data.Pdf.
//!
//! Set `TOOLSHED_OCR_MODELS` to a folder with the recognition models to test the accurate engine;
//! without it the tests that read text use Windows' engine and say so.

mod common;

use common::{canvas, environment, font, scratch, text};
use lopdf::{dictionary, Dictionary, Document, Object, ObjectId, Stream};
use std::path::{Path, PathBuf};
use toolshed_kit::{json, Ctx, Opts, ToolDef, Value};
use toolshed_tools_ocr::bitmap::Bitmap;
use toolshed_tools_ocr::forms;
use toolshed_tools_ocr::pdf::Rect;
use toolshed_tools_ocr::render::Renderer;
use toolshed_tools_ocr::textlayer::page_text;

// ---------------------------------------------------------------- running tools

fn tool(id: &str) -> ToolDef {
    toolshed_tools_ocr::tools().into_iter().find(|t| t.id == id).unwrap_or_else(|| panic!("no tool {id}"))
}

fn each(id: &str, input: &Path, opts: Opts) -> PathBuf {
    (tool(id).each.unwrap())(&Ctx::silent(), input, &opts).unwrap_or_else(|e| panic!("{id}: {}", e.message))
}

fn call(id: &str, action: &str, args: Value) -> Value {
    (tool(id).call.unwrap())(&Ctx::silent(), action, &args).unwrap_or_else(|e| panic!("{id}.{action}: {}", e.message))
}

fn call_err(id: &str, action: &str, args: Value) -> String {
    match (tool(id).call.unwrap())(&Ctx::silent(), action, &args) {
        Ok(v) => panic!("{id}.{action} should have failed, got {v}"),
        Err(e) => e.message,
    }
}

/// The engine options to test with: the default (accurate) if its models are here.
fn engine() -> Value {
    if environment() {
        json!({})
    } else {
        println!("note: recognition models not found, using the Windows engine");
        json!({ "engine": "windows" })
    }
}

fn with(mut base: Value, extra: Value) -> Value {
    for (k, v) in extra.as_object().unwrap() {
        base[k] = v.clone();
    }
    base
}

fn path_of(v: &Value) -> PathBuf {
    PathBuf::from(v["path"].as_str().expect("a path"))
}

// ---------------------------------------------------------------- checking outputs

/// Reloads in lopdf and renders page 1 with Windows.
fn strict(path: &Path) -> Document {
    let doc = Document::load(path).unwrap_or_else(|e| panic!("{} doesn't reload: {e}", path.display()));
    let renderer = Renderer::open(path).unwrap_or_else(|e| panic!("{} doesn't open in Windows: {}", path.display(), e.message));
    renderer.render(0, 72.0).unwrap_or_else(|e| panic!("{} doesn't render: {}", path.display(), e.message));
    doc
}

fn render(path: &Path, page: usize, dpi: f64) -> Bitmap {
    Renderer::open(path).unwrap().render(page, dpi).unwrap()
}

fn page(doc: &Document, index: usize) -> ObjectId {
    *doc.get_pages().values().nth(index).expect("page")
}

fn words(path: &Path, index: usize) -> String {
    let doc = Document::load(path).unwrap();
    page_text(&doc, page(&doc, index)).text
}

/// Dark pixels inside a rectangle of a page rendered at 72 DPI (a pixel per point).
fn dark(path: &Path, index: usize, r: Rect) -> usize {
    let image = render(path, index, 72.0);
    let mut n = 0;
    for y in r.y.max(0.0) as u32..((r.y + r.h) as u32).min(image.height) {
        for x in r.x.max(0.0) as u32..((r.x + r.w) as u32).min(image.width) {
            let o = ((y * image.width + x) * 4) as usize;
            if (image.data[o] as u32 + image.data[o + 1] as u32 + image.data[o + 2] as u32) < 300 {
                n += 1;
            }
        }
    }
    n
}

/// Every string and stream in the file, decompressed, as one pile of bytes.
fn everything(path: &Path) -> Vec<u8> {
    fn strings(o: &Object, out: &mut Vec<u8>) {
        match o {
            Object::String(s, _) => {
                out.extend_from_slice(s);
                out.push(b'\n');
            }
            Object::Array(a) => a.iter().for_each(|o| strings(o, out)),
            Object::Dictionary(d) => d.iter().for_each(|(_, o)| strings(o, out)),
            Object::Stream(s) => {
                s.dict.iter().for_each(|(_, o)| strings(o, out));
                out.extend(s.decompressed_content().unwrap_or_else(|_| s.content.clone()));
                out.push(b'\n');
            }
            _ => {}
        }
    }
    let doc = Document::load(path).unwrap();
    let mut out = std::fs::read(path).unwrap();
    doc.objects.values().for_each(|o| strings(o, &mut out));
    strings(&Object::Dictionary(doc.trailer.clone()), &mut out);
    out
}

/// Whether `secret` appears in any of the ways a PDF could hold it.
fn holds(bytes: &[u8], secret: &str) -> bool {
    let utf16: Vec<u8> = secret.encode_utf16().flat_map(u16::to_be_bytes).collect();
    let hex = |b: &[u8]| b.iter().map(|b| format!("{b:02X}")).collect::<String>();
    [secret.as_bytes().to_vec(), utf16.clone(), hex(secret.as_bytes()).into_bytes(), hex(&utf16).into_bytes()]
        .iter()
        .any(|needle| bytes.windows(needle.len()).any(|w| w.eq_ignore_ascii_case(needle)))
}

// ---------------------------------------------------------------- fixtures

fn helvetica(doc: &mut Document) -> ObjectId {
    doc.add_object(dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica", "Encoding" => "WinAnsiEncoding" })
}

/// Lines of 18-point text from the top of a letter page: baselines at 700, 670, 640…
fn lines(values: &[&str]) -> String {
    let mut s = String::from("BT /F1 18 Tf 72 700 Td ");
    for v in values {
        let v = v.replace('\\', "\\\\").replace('(', "\\(").replace(')', "\\)");
        s += &format!("({v}) Tj 0 -30 Td ");
    }
    s + "ET"
}

struct Builder {
    doc: Document,
    tree: ObjectId,
    pages: Vec<ObjectId>,
    catalog: Dictionary,
}

impl Builder {
    fn new() -> Self {
        let mut doc = Document::with_version("1.7");
        let tree = doc.new_object_id();
        Builder { doc, tree, pages: Vec::new(), catalog: dictionary! { "Type" => "Catalog", "Pages" => tree } }
    }

    fn page(&mut self, content: String, resources: Dictionary, extra: Dictionary) -> ObjectId {
        let content = self.doc.add_object(Stream::new(Dictionary::new(), content.into_bytes()));
        let mut node = dictionary! {
            "Type" => "Page", "Parent" => self.tree,
            "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
            "Contents" => content, "Resources" => resources,
        };
        for (k, v) in extra.iter() {
            node.set(k.clone(), v.clone());
        }
        let id = self.doc.add_object(node);
        self.pages.push(id);
        id
    }

    fn text_page(&mut self, values: &[&str]) -> ObjectId {
        let f = helvetica(&mut self.doc);
        self.page(lines(values), dictionary! { "Font" => dictionary! { "F1" => f } }, Dictionary::new())
    }

    fn image(&mut self, image: &Bitmap) -> ObjectId {
        let mut s = Stream::new(
            dictionary! {
                "Type" => "XObject", "Subtype" => "Image", "Width" => image.width as i64, "Height" => image.height as i64,
                "ColorSpace" => "DeviceRGB", "BitsPerComponent" => 8,
            },
            image.rgb(),
        );
        s.compress().unwrap();
        self.doc.add_object(s)
    }

    fn save(mut self, path: &Path) {
        let kids: Vec<Object> = self.pages.iter().map(|&p| p.into()).collect();
        let count = kids.len() as i64;
        let mut tree = dictionary! { "Type" => "Pages", "Kids" => kids, "Count" => count };
        if let Some(Object::Dictionary(shared)) = self.catalog.remove(b"SharedResources") {
            tree.set("Resources", shared);
        }
        self.doc.objects.insert(self.tree, tree.into());
        let catalog = self.doc.add_object(self.catalog);
        self.doc.trailer.set("Root", catalog);
        let id = Object::String(b"toolshed-test-id".to_vec(), lopdf::StringFormat::Hexadecimal);
        self.doc.trailer.set("ID", vec![id.clone(), id]);
        self.doc.save(path).unwrap();
    }
}

fn text_pdf(path: &Path, pages: &[&[&str]]) {
    let mut b = Builder::new();
    for p in pages {
        b.text_page(p);
    }
    b.save(path);
}

/// A picture of a "scanned" page with the words drawn on it.
fn picture(width: u32, height: u32, values: &[&str]) -> Bitmap {
    let mut image = canvas(width, height, 255);
    let face = font("arial.ttf");
    for (i, v) in values.iter().enumerate() {
        text(&mut image, &face, 44.0, 120.0, 140.0 + i as f32 * 90.0, v, 0);
    }
    image
}

const SCAN: [&str; 3] = ["Toolshed scanned page", "Invoice number 48213", "Total due on Friday"];

fn scan_pdf(path: &Path, count: usize) {
    let mut b = Builder::new();
    let image = b.image(&picture(1224, 1584, &SCAN));
    for _ in 0..count {
        b.page("q 612 0 0 792 0 0 cm /Im0 Do Q".into(), dictionary! { "XObject" => dictionary! { "Im0" => image } }, Dictionary::new());
    }
    b.save(path);
}

fn png_file(dir: &Path, name: &str, image: &Bitmap) -> PathBuf {
    let path = dir.join(name);
    image.write_png(&path).unwrap();
    path
}

// ---------------------------------------------------------------- PDF to images

#[test]
fn pdf_to_images() {
    environment();
    let dir = scratch("to-images");
    let input = dir.join("three pages.pdf");
    text_pdf(&input, &[&["One"], &["Two"], &["Three"]]);

    let folder = each("pdf-to-images", &input, json!({}));
    assert_eq!(folder, dir.join("three pages pages"));
    for n in 1..=3 {
        let image = Bitmap::from_png(&std::fs::read(folder.join(format!("three pages {n}.png"))).unwrap()).unwrap();
        assert_eq!((image.width, image.height), (1275, 1650), "150 DPI letter");
    }
    // A second run doesn't touch the first folder.
    let again = each("pdf-to-images", &input, json!({ "format": "jpeg", "dpi": 72 }));
    assert_ne!(again, folder);
    let jpeg = std::fs::read(again.join("three pages 1.jpeg")).unwrap();
    assert_eq!(&jpeg[..2], &[0xFF, 0xD8]);
    assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 3);
}

// ---------------------------------------------------------------- make PDF searchable

#[test]
fn searchable_scan() {
    let opts = engine();
    let dir = scratch("searchable");
    let input = dir.join("scan.pdf");
    scan_pdf(&input, 2);
    let before = std::fs::read(&input).unwrap();

    let out = each("ocr-pdf", &input, opts);
    assert_eq!(out, dir.join("scan searchable.pdf"));
    assert_eq!(std::fs::read(&input).unwrap(), before, "the input is untouched");
    let doc = strict(&out);
    assert_eq!(doc.get_pages().len(), 2);
    for i in 0..2 {
        let found = words(&out, i);
        for line in SCAN {
            assert!(found.contains(line), "page {i} lacks {line:?}: {found:?}");
        }
        assert_eq!(render(&input, i, 100.0).data, render(&out, i, 100.0).data, "page {i} must look the same");
    }
    // Each word sits where it's drawn: "Invoice" starts at (120, 230) px of a 144 DPI page.
    let text = page_text(&doc, page(&doc, 0));
    let at = text.text.find("Invoice").unwrap();
    let boxes = text.rects(at, at + "Invoice".len());
    let r = boxes[0];
    assert!((r.x - 60.0).abs() < 6.0 && (r.y - 118.0).abs() < 10.0 && r.w > 50.0 && r.w < 90.0, "{r:?}");
}

#[test]
fn searchable_leaves_text_pages_alone() {
    let opts = engine();
    let dir = scratch("searchable-text");
    let input = dir.join("typed.pdf");
    text_pdf(&input, &[&["This page already has plenty of real text on it."]]);
    let out = each("ocr-pdf", &input, opts);
    assert_eq!(std::fs::read(&out).unwrap(), std::fs::read(&input).unwrap());
    strict(&out);
}

#[test]
fn searchable_keeps_sideways_pages_links_and_bookmarks() {
    let opts = engine();
    let dir = scratch("searchable-sideways");
    let input = dir.join("sideways.pdf");
    let mut b = Builder::new();
    let image = b.image(&picture(1584, 1224, &SCAN));
    let mut ids = Vec::new();
    for _ in 0..2 {
        ids.push(b.page(
            "q 0 792 -612 0 612 0 cm /Im0 Do Q".into(),
            dictionary! { "XObject" => dictionary! { "Im0" => image } },
            dictionary! { "Rotate" => 90, "CropBox" => vec![10.into(), 20.into(), 600.into(), 720.into()] },
        ));
    }
    let dest = vec![ids[1].into(), "XYZ".into(), 0.into(), 700.into(), 0.into()];
    let link = b.doc.add_object(dictionary! {
        "Type" => "Annot", "Subtype" => "Link", "Rect" => vec![50.into(), 50.into(), 150.into(), 80.into()], "Dest" => dest.clone(),
    });
    b.doc.get_dictionary_mut(ids[0]).unwrap().set("Annots", vec![link.into()]);
    let outlines = b.doc.new_object_id();
    let item = b.doc.add_object(dictionary! { "Title" => Object::string_literal("Second"), "Parent" => outlines, "Dest" => dest });
    b.doc.objects.insert(outlines, dictionary! { "Type" => "Outlines", "First" => item, "Last" => item, "Count" => 1 }.into());
    b.catalog.set("Outlines", outlines);
    b.save(&input);

    let out = each("ocr-pdf", &input, opts);
    let doc = strict(&out);
    let first = page(&doc, 0);
    let node = doc.get_dictionary(first).unwrap();
    assert_eq!(node.get(b"Rotate").unwrap().as_i64().unwrap(), 90);
    assert_eq!(node.get(b"CropBox").unwrap().as_array().unwrap().len(), 4);
    assert_eq!(node.get(b"Annots").unwrap().as_array().unwrap().len(), 1, "link kept");
    assert!(doc.catalog().unwrap().has(b"Outlines"), "bookmarks kept");
    assert_eq!(render(&input, 0, 100.0).data, render(&out, 0, 100.0).data, "looks the same");
    let found = words(&out, 0);
    assert!(found.contains("Invoice number 48213"), "sideways text is read: {found:?}");
}

// ---------------------------------------------------------------- extract text and capture text

#[test]
fn extract_text() {
    let opts = engine();
    let dir = scratch("extract");
    let typed = dir.join("typed.pdf");
    text_pdf(&typed, &[&["The real text layer is used when present."], &["Second page of the document here."]]);
    let scan = dir.join("scan.pdf");
    scan_pdf(&scan, 1);
    let photo = png_file(&dir, "photo.png", &picture(1224, 600, &SCAN));
    let inspect = |p: &Path, o: &Value| (tool("extract-text").inspect.unwrap())(&Ctx::silent(), p, o).unwrap();

    let report = inspect(&typed, &opts);
    assert_eq!(report.text, "The real text layer is used when present.\n\nSecond page of the document here.");
    for input in [&scan, &photo] {
        let report = inspect(input, &opts);
        assert!(report.text.contains("Invoice number 48213"), "{:?}", report.text);
    }
    // Windows' engine, chosen by hand.
    let report = inspect(&photo, &json!({ "engine": "windows" }));
    assert!(report.text.contains("Invoice"), "{:?}", report.text);
    let blank = png_file(&dir, "blank.png", &canvas(300, 200, 255));
    assert_eq!(inspect(&blank, &opts).rows.len(), 1, "says no text was found");
}

#[test]
fn capture_text() {
    let opts = engine();
    let dir = scratch("capture");
    let region = png_file(&dir, "region.png", &picture(900, 320, &SCAN[..2]));
    let path = region.to_string_lossy().into_owned();

    let status = call("capture-text", "status", opts.clone());
    assert!(status["windows_languages"].as_array().is_some_and(|a| !a.is_empty()));
    if environment() {
        assert_eq!(status["accurate_ready"], json!(true));
        assert_eq!(call("capture-text", "prepare", json!({}))["ok"], json!(true));
    }
    let read = call("capture-text", "read", with(opts, json!({ "path": path })));
    assert!(read["text"].as_str().unwrap().contains("Toolshed scanned page"), "{read}");
    assert_eq!(read["found"], json!(true));
    let read = call("capture-text", "read", json!({ "path": path, "engine": "windows" }));
    assert_eq!(read["engine"], json!("windows"));
    assert!(read["text"].as_str().unwrap().contains("Invoice"), "{read}");
    call_err("capture-text", "read", json!({}));
    call_err("capture-text", "read", json!({ "path": dir.join("missing.png") }));
}

// ---------------------------------------------------------------- redaction

#[test]
fn redaction_removes_text() {
    let opts = engine();
    let dir = scratch("redact");
    let input = dir.join("private.pdf");
    text_pdf(&input, &[&["Name: Jane Secretson", "Email: jane.doe@example.com", "SSN 123-45-6789", "Keep this line visible"]]);
    let path = input.to_string_lossy().into_owned();

    assert_eq!(call("redact-pdf", "open", json!({ "path": path }))["pages"][0]["width"], json!(612.0));
    let shown = call("redact-pdf", "render_page", json!({ "path": path, "page": 0, "width": 612 }));
    assert!(Path::new(shown["image"].as_str().unwrap()).is_file());
    let found = call("redact-pdf", "find", json!({ "path": path, "terms": "secretson", "presets": ["emails", "ssn"] }));
    let marks = found["marks"].clone();
    assert_eq!(marks.as_array().unwrap().len(), 3, "{found}");

    for keep in [true, false] {
        let args = with(opts.clone(), json!({ "path": path, "marks": marks, "keep_searchable": keep }));
        let out = path_of(&call("redact-pdf", "save", args));
        strict(&out);
        let bytes = everything(&out);
        for secret in ["Secretson", "jane.doe", "example.com", "123-45-6789"] {
            assert!(!holds(&bytes, secret), "{secret} is still in the file (keep_searchable {keep})");
        }
        let text = words(&out, 0);
        for secret in ["Secretson", "example", "6789"] {
            assert!(!text.contains(secret), "{text:?}");
        }
        assert_eq!(text.contains("Keep this line visible"), keep, "{text:?}");
        // The boxes are painted black.
        let r: Rect = serde_json::from_value(marks[0]["rect"].clone()).unwrap();
        assert!(dark(&out, 0, r) as f64 > r.w * r.h * 0.8);
    }
    call_err("redact-pdf", "save", json!({ "path": path, "marks": [] }));
    call_err("redact-pdf", "find", json!({ "path": path }));
}

#[test]
fn redaction_finds_words_on_scans() {
    let opts = engine();
    let dir = scratch("redact-scan");
    let input = dir.join("scan.pdf");
    scan_pdf(&input, 1);
    let path = input.to_string_lossy().into_owned();
    let off = call("redact-pdf", "find", json!({ "path": path, "terms": ["48213"], "ocr": false }));
    assert_eq!(off["marks"].as_array().unwrap().len(), 0);
    assert_eq!(off["unsearched_pages"], json!([0]));
    let found = call("redact-pdf", "find", with(opts.clone(), json!({ "path": path, "terms": ["48213"] })));
    assert_eq!(found["marks"].as_array().unwrap().len(), 1, "{found}");
    let out = path_of(&call("redact-pdf", "save", with(opts, json!({ "path": path, "marks": found["marks"] }))));
    strict(&out);
    let text = words(&out, 0);
    assert!(!text.contains("48213") && text.contains("Toolshed"), "{text:?}");
}

#[test]
fn redaction_leaves_nothing_behind_elsewhere() {
    let opts = engine();
    let dir = scratch("redact-hidden");
    let input = dir.join("hidden.pdf");
    let mut b = Builder::new();
    let f = helvetica(&mut b.doc);
    let form = b.doc.add_object(Stream::new(
        dictionary! {
            "Type" => "XObject", "Subtype" => "Form", "BBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
            "Resources" => dictionary! { "Font" => dictionary! { "F1" => f } },
        },
        b"BT /F1 18 Tf 72 500 Td (FORMSECRET) Tj ET".to_vec(),
    ));
    // Both pages inherit one resource dictionary from the page tree.
    b.catalog.set("SharedResources", dictionary! { "Font" => dictionary! { "F1" => f }, "XObject" => dictionary! { "Fm1" => form } });
    let mut ids = Vec::new();
    for content in [format!("{} /Fm1 Do", lines(&["PAGESECRET on page one"])), lines(&["The second page stays as it was."])] {
        let id = b.page(content, Dictionary::new(), Dictionary::new());
        b.doc.get_dictionary_mut(id).unwrap().remove(b"Resources");
        ids.push(id);
    }
    let rect = |x0: i64, y0: i64, x1: i64, y1: i64| vec![x0.into(), y0.into(), x1.into(), y1.into()];
    let to = |p: ObjectId| vec![p.into(), "Fit".into()];
    let web = |uri: &str| dictionary! { "S" => "URI", "URI" => Object::string_literal(uri) };
    let link = |b: &mut Builder, r: Vec<Object>, key: &str, value: Object| {
        let mut d = dictionary! { "Type" => "Annot", "Subtype" => "Link", "Rect" => r };
        d.set(key, value);
        b.doc.add_object(d)
    };
    let leaky = link(&mut b, rect(72, 100, 200, 120), "A", web("https://example.com/?who=LINKSECRET-PAGESECRET").into());
    let good = link(&mut b, rect(72, 130, 200, 150), "Dest", to(ids[1]).into());
    let back = link(&mut b, rect(72, 130, 200, 150), "Dest", to(ids[0]).into());
    // A black stamp on the marked page, which a viewer shows and so must the rebuilt page.
    let ap = b.doc.add_object(Stream::new(
        dictionary! { "Type" => "XObject", "Subtype" => "Form", "BBox" => rect(0, 0, 50, 50) },
        b"0 g 0 0 50 50 re f".to_vec(),
    ));
    let stamp = b.doc.add_object(dictionary! {
        "Type" => "Annot", "Subtype" => "Stamp", "Rect" => rect(400, 200, 450, 250), "AP" => dictionary! { "N" => ap },
        "Contents" => Object::string_literal("NOTESECRET"),
    });
    let field = b.doc.add_object(dictionary! {
        "Type" => "Annot", "Subtype" => "Widget", "FT" => "Tx", "T" => Object::string_literal("who"),
        "V" => Object::string_literal("FIELDSECRET"), "Rect" => rect(72, 300, 300, 320),
    });
    b.doc.get_dictionary_mut(ids[0]).unwrap().set("Annots", vec![leaky.into(), good.into(), stamp.into(), field.into()]);
    b.doc.get_dictionary_mut(ids[1]).unwrap().set("Annots", vec![back.into()]);
    b.catalog.set("AcroForm", dictionary! { "Fields" => vec![field.into()] });
    let outlines = b.doc.new_object_id();
    let item = b.doc.add_object(dictionary! { "Title" => Object::string_literal("OUTLINESECRET"), "Parent" => outlines, "Dest" => to(ids[0]) });
    b.doc.objects.insert(outlines, dictionary! { "Type" => "Outlines", "First" => item, "Last" => item, "Count" => 1 }.into());
    b.catalog.set("Outlines", outlines);
    let info = b.doc.add_object(dictionary! { "Title" => Object::string_literal("INFOSECRET") });
    b.doc.trailer.set("Info", info);
    b.save(&input);

    // Boxes over page one's first line, the words drawn by the shared form and the filled field.
    let marks = json!([
        { "page": 0, "rect": { "x": 70, "y": 74, "w": 300, "h": 24 } },
        { "page": 0, "rect": { "x": 70, "y": 272, "w": 200, "h": 28 } },
        { "page": 0, "rect": { "x": 70, "y": 470, "w": 232, "h": 24 } },
    ]);
    let out = path_of(&call("redact-pdf", "save", with(opts, json!({ "path": input, "marks": marks }))));
    let doc = strict(&out);
    let bytes = everything(&out);
    for secret in ["PAGESECRET", "LINKSECRET", "FORMSECRET", "NOTESECRET", "FIELDSECRET", "OUTLINESECRET", "INFOSECRET"] {
        assert!(!holds(&bytes, secret), "{secret} is still in the file");
    }
    let targets = |i: usize| -> Vec<ObjectId> {
        let node = doc.get_dictionary(page(&doc, i)).unwrap();
        let Ok(list) = node.get(b"Annots").and_then(Object::as_array) else { return Vec::new() };
        list.iter()
            .filter_map(|a| doc.get_dictionary(a.as_reference().ok()?).ok()?.get(b"Dest").ok()?.as_array().ok()?[0].as_reference().ok())
            .collect()
    };
    assert_eq!(targets(0), vec![page(&doc, 1)], "the clean link on the redacted page is kept");
    assert_eq!(targets(1), vec![page(&doc, 0)], "the link to the redacted page still works");
    assert!(dark(&out, 0, Rect { x: 405.0, y: 547.0, w: 40.0, h: 40.0 }) > 1200, "the stamp is still shown");
    assert!(words(&out, 1).contains("The second page stays as it was."));
}

// ---------------------------------------------------------------- forms

/// Widget rectangles in PDF coordinates; `shown` turns them into the view's.
const NAME: [i64; 4] = [100, 700, 300, 720];
const NOTES: [i64; 4] = [100, 620, 400, 680];
const AGREE: [i64; 4] = [100, 580, 116, 596];
const RED: [i64; 4] = [100, 540, 116, 556];
const BLUE: [i64; 4] = [140, 540, 156, 556];
const SIZE: [i64; 4] = [100, 500, 200, 520];

fn shown(r: [i64; 4]) -> Rect {
    Rect { x: r[0] as f64 + 2.0, y: 792.0 - r[3] as f64 + 2.0, w: (r[2] - r[0]) as f64 - 4.0, h: (r[3] - r[1]) as f64 - 4.0 }
}

fn form_pdf(path: &Path) {
    let mut b = Builder::new();
    let font = helvetica(&mut b.doc);
    let page = b.text_page(&["Application form"]);
    let rect = |r: [i64; 4]| r.iter().map(|&v| v.into()).collect::<Vec<Object>>();
    let widget = |r: [i64; 4]| dictionary! { "Type" => "Annot", "Subtype" => "Widget", "Rect" => rect(r), "F" => 4, "P" => page };
    let field = |doc: &mut Document, r: [i64; 4], kind: &str, name: &str, flags: i64, extra: Dictionary| {
        let mut d = widget(r);
        d.set("FT", kind);
        d.set("T", Object::string_literal(name));
        d.set("Ff", flags);
        d.set("DA", Object::string_literal("/Helv 12 Tf 0 g"));
        for (k, v) in extra.iter() {
            d.set(k.clone(), v.clone());
        }
        doc.add_object(d)
    };
    let name = field(&mut b.doc, NAME, "Tx", "name", 0, dictionary! { "MaxLen" => 40 });
    let notes = field(&mut b.doc, NOTES, "Tx", "notes", 1 << 12, Dictionary::new());
    let agree = field(&mut b.doc, AGREE, "Btn", "agree", 0, Dictionary::new());
    let options: Vec<Object> = [("S", "Small"), ("L", "Large")]
        .iter()
        .map(|(v, l)| vec![Object::string_literal(*v), Object::string_literal(*l)].into())
        .collect();
    let size = field(&mut b.doc, SIZE, "Ch", "size", 1 << 17, dictionary! { "Opt" => options });
    let locked = field(&mut b.doc, [300, 500, 400, 520], "Tx", "locked", 1, dictionary! { "V" => Object::string_literal("fixed") });
    // A radio group: one field, two widgets with their own "on" names.
    let group = b.doc.new_object_id();
    let mut kids = Vec::new();
    for (state, r) in [("Red", RED), ("Blue", BLUE)] {
        let form = |content: &[u8]| {
            Stream::new(dictionary! { "Type" => "XObject", "Subtype" => "Form", "BBox" => rect([0, 0, 16, 16]) }, content.to_vec())
        };
        let on = b.doc.add_object(form(b"0 g 4 4 8 8 re f"));
        let off = b.doc.add_object(form(b"0.5 w 1 1 14 14 re S"));
        let mut d = widget(r);
        d.set("Parent", group);
        d.set("AS", "Off");
        d.set("AP", dictionary! { "N" => dictionary! { state => on, "Off" => off } });
        kids.push(Object::Reference(b.doc.add_object(d)));
    }
    b.doc.objects.insert(
        group,
        dictionary! { "FT" => "Btn", "Ff" => 1 << 15, "T" => Object::string_literal("color"), "Kids" => kids.clone(), "V" => "Off" }.into(),
    );
    let link = b.doc.add_object(dictionary! {
        "Type" => "Annot", "Subtype" => "Link", "Rect" => rect([72, 60, 200, 80]),
        "A" => dictionary! { "S" => "URI", "URI" => Object::string_literal("https://example.com/help") },
    });
    let mut annots: Vec<Object> = [name, notes, agree, size, locked].iter().map(|&i| i.into()).collect();
    annots.extend(kids);
    annots.push(link.into());
    b.doc.get_dictionary_mut(page).unwrap().set("Annots", annots);
    let fields: Vec<Object> = [name, notes, agree, size, locked, group].iter().map(|&i| i.into()).collect();
    b.catalog.set(
        "AcroForm",
        dictionary! { "Fields" => fields, "NeedAppearances" => true, "DR" => dictionary! { "Font" => dictionary! { "Helv" => font } } },
    );
    b.save(path);
}

fn field(doc: &Document, name: &str) -> forms::Field {
    forms::fields(doc).into_iter().find(|f| f.name == name).unwrap_or_else(|| panic!("no field {name}"))
}

#[test]
fn fill_and_flatten_forms() {
    environment();
    let dir = scratch("forms");
    let input = dir.join("form.pdf");
    form_pdf(&input);
    strict(&input);
    let path = input.to_string_lossy().into_owned();

    let open = call("fill-forms", "open", json!({ "path": path }));
    let list = open["fields"].as_array().unwrap();
    let kind = |n: &str| list.iter().find(|f| f["name"] == n).unwrap_or_else(|| panic!("{n} missing: {open}"));
    assert_eq!(list.len(), 6);
    assert_eq!(kind("name")["type"], "text");
    assert_eq!(kind("name")["max_length"], json!(40));
    assert_eq!(kind("notes")["multiline"], json!(true));
    assert_eq!(kind("agree")["type"], "checkbox");
    assert_eq!(kind("color")["type"], "radio");
    assert_eq!(kind("color")["widgets"].as_array().unwrap().len(), 2);
    assert_eq!(kind("size")["options"][1], json!({ "value": "L", "label": "Large" }));
    assert_eq!(kind("locked")["readonly"], json!(true));
    assert_eq!(kind("name")["widgets"][0]["rect"]["y"], json!(72.0));

    let values = json!({ "name": "Jane Doe", "notes": "First line\nSecond line", "agree": true, "color": "Blue", "size": "L" });
    let preview = call("fill-forms", "render_page", json!({ "path": path, "values": values, "width": 612 }));
    assert!(Path::new(preview["image"].as_str().unwrap()).is_file());
    call("fill-forms", "render_page", json!({ "path": path, "hide_fields": true }));

    let filled = path_of(&call("fill-forms", "save", json!({ "path": path, "values": values })));
    assert_eq!(filled, dir.join("form filled.pdf"));
    let doc = strict(&filled);
    assert_eq!(field(&doc, "name").value, "Jane Doe");
    assert_eq!(field(&doc, "notes").value.lines().count(), 2);
    assert_eq!(field(&doc, "agree").value, "Yes");
    assert_eq!(field(&doc, "color").value, "Blue");
    assert_eq!(field(&doc, "size").value, "L");
    for r in [NAME, NOTES, AGREE, BLUE, SIZE] {
        assert!(dark(&filled, 0, shown(r)) > 8, "nothing drawn in {r:?}");
    }
    assert!(dark(&filled, 0, shown(RED)) < dark(&filled, 0, shown(BLUE)), "only Blue is on");

    let flat = path_of(&call("fill-forms", "save", json!({ "path": path, "values": values, "flatten": true })));
    assert_eq!(flat, dir.join("form flattened.pdf"));
    let doc = strict(&flat);
    assert!(forms::fields(&doc).is_empty());
    assert!(!doc.catalog().unwrap().has(b"AcroForm"));
    let annots = doc.get_dictionary(page(&doc, 0)).unwrap().get(b"Annots").unwrap().as_array().unwrap().len();
    assert_eq!(annots, 1, "only the link is left");
    for r in [NAME, NOTES, AGREE, BLUE, SIZE] {
        assert!(dark(&flat, 0, shown(r)) > 8, "flattened page lost {r:?}");
    }
    let text = words(&flat, 0);
    assert!(text.contains("Jane Doe") && text.contains("Large") && text.contains("fixed"), "{text:?}");

    // Letters Helvetica doesn't have.
    let out = path_of(&call("fill-forms", "save", json!({ "path": path, "values": { "name": "Łukasz 山田" } })));
    let doc = strict(&out);
    assert_eq!(field(&doc, "name").value, "Łukasz 山田");
    assert!(dark(&out, 0, shown(NAME)) > 30);

    assert!(call_err("fill-forms", "save", json!({ "path": path, "values": { "nope": "x" } })).contains("nope"));
}

// ---------------------------------------------------------------- signing

fn base64(bytes: &[u8]) -> String {
    const TABLE: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let n = chunk.iter().enumerate().fold(0u32, |n, (i, &b)| n | (b as u32) << (16 - 8 * i));
        for i in 0..4 {
            out.push(if i <= chunk.len() { TABLE[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    out
}

#[test]
fn sign_pdf() {
    environment();
    let dir = scratch("sign");
    let input = dir.join("tosign.pdf");
    text_pdf(&input, &[&["Please sign below"], &["Second page with a little text"]]);
    let path = input.to_string_lossy().into_owned();

    let start = call("sign-pdf", "start", json!({}));
    assert!(start["saved"].is_null());
    let styles = start["styles"].as_array().unwrap().clone();
    assert_eq!(styles.len(), 4);
    for style in &styles {
        let made = call("sign-pdf", "preview", json!({ "name": "Jordan Example", "style": style["id"] }));
        let png = made["path"].as_str().unwrap();
        std::fs::copy(png, dir.join(format!("typed-{}.png", style["id"].as_str().unwrap()))).unwrap();
        assert!(made["width"].as_u64().unwrap() > 200, "{made}");
    }
    call("sign-pdf", "preview", json!({ "name": "山田 太郎", "style": "script" }));
    call_err("sign-pdf", "preview", json!({ "name": "  " }));

    // A drawn signature arrives from the view's canvas as a data URL.
    let mut drawing = Bitmap::new(360, 130);
    drawing.fill_rect(40.0, 40.0, 240.0, 100.0, [0, 0, 0]);
    let png = dir.join("drawing.png");
    drawing.write_png_alpha(&png).unwrap();
    let url = format!("data:image/png;base64,{}", base64(&std::fs::read(&png).unwrap()));
    let made = call("sign-pdf", "use", json!({ "png": url }));
    assert_eq!((made["width"].as_u64(), made["height"].as_u64()), (Some(212), Some(72)), "trimmed to the ink: {made}");
    let saved = call("sign-pdf", "start", json!({}))["saved"].clone();
    assert!(saved["path"].as_str().unwrap().contains("toolshed-ocr-tests"), "kept in the test's app data: {saved}");

    assert_eq!(call("sign-pdf", "open", json!({ "path": path }))["pages"].as_array().unwrap().len(), 2);
    call("sign-pdf", "render_page", json!({ "path": path, "page": 1 }));
    let spot = Rect { x: 206.0, y: 632.0, w: 200.0, h: 60.0 };
    let placements = json!([{ "page": 0, "x": spot.x, "y": spot.y, "width": spot.w, "height": spot.h }]);
    let out = path_of(&call("sign-pdf", "save", json!({ "path": path, "placements": placements })));
    assert_eq!(out, dir.join("tosign signed.pdf"));
    let doc = strict(&out);
    assert!(dark(&out, 0, spot) > 60 * 200 / 2, "signature is drawn where it was placed");
    assert_eq!(dark(&out, 0, Rect { x: 206.0, y: 500.0, w: 200.0, h: 60.0 }), 0);
    assert!(!doc.get_dictionary(page(&doc, 0)).unwrap().has(b"Annots"), "no annotation left");
    assert!(words(&out, 0).contains("Please sign below"));
    assert_eq!(render(&input, 1, 72.0).data, render(&out, 1, 72.0).data, "other pages unchanged");

    call_err("sign-pdf", "save", json!({ "path": path, "placements": [] }));
    call_err("sign-pdf", "save", json!({ "path": path, "placements": [{ "page": 9, "x": 0, "y": 0, "width": 10 }] }));
}

#[test]
fn sign_rotated_page() {
    environment();
    let dir = scratch("sign-rotated");
    let input = dir.join("turned.pdf");
    let mut b = Builder::new();
    b.page(String::new(), Dictionary::new(), dictionary! { "Rotate" => 90, "CropBox" => vec![10.into(), 20.into(), 600.into(), 720.into()] });
    b.save(&input);
    // Wider than tall, with ink only in its left half, so a turned or mirrored stamp shows.
    let mut drawing = Bitmap::new(400, 100);
    drawing.fill_rect(0.0, 0.0, 200.0, 100.0, [0, 0, 0]);
    drawing.fill_rect(390.0, 0.0, 400.0, 100.0, [0, 0, 0]);
    let png = dir.join("half.png");
    drawing.write_png_alpha(&png).unwrap();
    let placements = json!([{ "page": 0, "x": 40, "y": 30, "width": 200, "height": 50 }]);
    let out = path_of(&call("sign-pdf", "save", json!({ "path": input, "signature": png, "placements": placements })));
    strict(&out);
    assert!(dark(&out, 0, Rect { x: 45.0, y: 35.0, w: 80.0, h: 40.0 }) > 3000);
    assert_eq!(dark(&out, 0, Rect { x: 150.0, y: 35.0, w: 70.0, h: 40.0 }), 0);
}

// ---------------------------------------------------------------- bad input

#[test]
fn locked_and_broken_inputs_fail_politely() {
    use lopdf::{EncryptionState, EncryptionVersion, Permissions};
    let opts = engine();
    let dir = scratch("bad");
    let plain = dir.join("plain.pdf");
    text_pdf(&plain, &[&["Secret plans"]]);
    let locked = dir.join("locked.pdf");
    let mut doc = Document::load(&plain).unwrap();
    let state = EncryptionState::try_from(EncryptionVersion::V2 {
        document: &doc,
        owner_password: "owner",
        user_password: "pw",
        key_length: 128,
        permissions: Permissions::all(),
    })
    .unwrap();
    doc.encrypt(&state).unwrap();
    doc.save(&locked).unwrap();
    let garbage = dir.join("garbage.pdf");
    std::fs::write(&garbage, b"%PDF-1.7\nthis is not really a PDF").unwrap();
    let empty = dir.join("empty.pdf");
    std::fs::write(&empty, b"").unwrap();

    for input in [&locked, &garbage, &empty] {
        let locked = input.ends_with("locked.pdf");
        let mut messages = Vec::new();
        for id in ["pdf-to-images", "ocr-pdf"] {
            let e = (tool(id).each.unwrap())(&Ctx::silent(), input, &opts).expect_err(id);
            messages.push(e.message);
        }
        let e = (tool("extract-text").inspect.unwrap())(&Ctx::silent(), input, &opts).err().expect("extract-text");
        messages.push(e.message);
        for id in ["redact-pdf", "fill-forms", "sign-pdf"] {
            messages.push(call_err(id, "open", json!({ "path": input })));
        }
        for m in messages {
            assert!(!m.is_empty());
            if locked {
                assert!(m.contains("password"), "{m}");
            }
        }
    }
    // No half-made outputs.
    let left = std::fs::read_dir(&dir).unwrap().count();
    assert_eq!(left, 4, "only the four fixtures");
    for id in ["redact-pdf", "fill-forms", "sign-pdf"] {
        call_err(id, "open", json!({}));
        call_err(id, "no-such-action", json!({ "path": plain }));
        call_err(id, "render_page", json!({ "path": plain, "page": 50 }));
    }
}

// ---------------------------------------------------------------- what the pages ask for

#[test]
fn page_helpers() {
    let opts = engine();
    let dir = scratch("helpers");

    // Redact: whether reading pictures will be needed, before it happens.
    let scan = dir.join("scan.pdf");
    scan_pdf(&scan, 2);
    let typed = dir.join("typed.pdf");
    text_pdf(&typed, &[&["A page with plenty of real text on it."]]);
    assert_eq!(call("redact-pdf", "status", json!({ "path": scan }))["scanned_pages"], json!(2));
    assert_eq!(call("redact-pdf", "status", json!({ "path": typed }))["scanned_pages"], json!(0));
    if environment() {
        assert_eq!(call("redact-pdf", "status", json!({ "path": scan }))["download_bytes"], json!(0));
        assert_eq!(call("capture-text", "status", json!({}))["download_bytes"], json!(0));
    }

    // Capture: the app's temporary picture is deleted once read, and only if asked.
    let region = png_file(&dir, "region.png", &picture(900, 240, &SCAN[..1]));
    call("capture-text", "read", with(opts.clone(), json!({ "path": region })));
    assert!(region.is_file());
    call("capture-text", "read", with(opts, json!({ "path": region, "delete": true })));
    assert!(!region.exists());

    // Fill: the preview under live controls keeps what can't be edited.
    let form = dir.join("form.pdf");
    form_pdf(&form);
    let shown_page = call("fill-forms", "render_page", json!({ "path": form, "width": 612, "hide_fields": true }));
    let image = Bitmap::from_png(&std::fs::read(shown_page["image"].as_str().unwrap()).unwrap()).unwrap();
    let ink = |r: Rect| {
        let mut n = 0;
        for y in r.y as u32..(r.y + r.h) as u32 {
            for x in r.x as u32..(r.x + r.w) as u32 {
                n += (image.data[((y * image.width + x) * 4) as usize] < 100) as usize;
            }
        }
        n
    };
    assert!(ink(shown([300, 500, 400, 520])) > 8, "the read-only field stays in the picture");
    assert_eq!(ink(shown(RED)), 0, "editable fields are left to the view");

    // Sign: two different signatures in one save.
    let first = call("sign-pdf", "preview", json!({ "name": "Jordan Example", "style": "script" }));
    let second = call("sign-pdf", "preview", json!({ "name": "JE", "style": "print" }));
    let placements = json!([
        { "page": 0, "x": 60, "y": 400, "width": 200, "signature": first["copy"] },
        { "page": 0, "x": 360, "y": 600, "width": 100, "signature": second["copy"] },
    ]);
    let out = path_of(&call("sign-pdf", "save", json!({ "path": typed, "placements": placements })));
    strict(&out);
    assert!(dark(&out, 0, Rect { x: 60.0, y: 400.0, w: 200.0, h: 50.0 }) > 100);
    assert!(dark(&out, 0, Rect { x: 360.0, y: 600.0, w: 100.0, h: 60.0 }) > 50);
}

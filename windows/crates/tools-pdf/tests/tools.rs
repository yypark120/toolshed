//! The Windows counterpart of the PDF parts of the Mac's `Tests/ToolChecks`. Every output is
//! reloaded with lopdf and drawn with Windows' own PDF engine, to prove it opens.

use image::{DynamicImage, GenericImageView, Rgb, RgbImage, Rgba, RgbaImage};
use lopdf::{Dictionary, Document, Object, ObjectId, Stream, StringFormat};
use std::path::{Path, PathBuf};
use toolshed_kit::{json, paths, Ctx, Value};
use toolshed_tools_pdf::{page_label, pdf, render::Renderer, tools};

// ---- running tools ---------------------------------------------------------------------------

fn opts(id: &str, changes: Value) -> Value {
    let tool = tools().into_iter().find(|t| t.id == id).unwrap();
    let mut opts = (tool.ui)().default_opts();
    for (k, v) in changes.as_object().cloned().unwrap_or_default() {
        opts[k] = v;
    }
    opts
}

fn try_each(id: &str, file: &Path, changes: Value) -> Result<PathBuf, String> {
    let tool = tools().into_iter().find(|t| t.id == id).unwrap();
    (tool.each.unwrap())(&Ctx::silent(), file, &opts(id, changes)).map_err(|e| e.message)
}

fn each(id: &str, file: &Path, changes: Value) -> PathBuf {
    try_each(id, file, changes).unwrap_or_else(|e| panic!("{id}: {e}"))
}

fn try_combine(id: &str, files: &[PathBuf]) -> Result<PathBuf, String> {
    let tool = tools().into_iter().find(|t| t.id == id).unwrap();
    (tool.combine.unwrap())(&Ctx::silent(), files, &opts(id, json!({}))).map_err(|e| e.message)
}

fn folder() -> PathBuf {
    paths::temp_dir().unwrap()
}

// ---- reading results -------------------------------------------------------------------------

fn load(path: &Path) -> Document {
    Document::load(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn pages(doc: &Document) -> Vec<ObjectId> {
    doc.get_pages().into_values().collect()
}

/// Opens the file in both lopdf and Windows and draws every page. Returns the page count.
fn valid(path: &Path) -> usize {
    let doc = load(path);
    let count = pages(&doc).len();
    let renderer = Renderer::load(&std::fs::read(path).unwrap(), None).unwrap_or_else(|e| panic!("{}: {}", path.display(), e.message));
    assert_eq!(renderer.page_count().unwrap() as usize, count, "{}", path.display());
    for page in 0..count.min(8) {
        renderer.render(page as u32, 60, 80, false).unwrap_or_else(|e| panic!("{} page {page}: {}", path.display(), e.message));
    }
    count
}

/// The page as Windows shows it, `width` pixels wide.
fn shot(path: &Path, page: u32, width: u32) -> RgbImage {
    let renderer = Renderer::load(&std::fs::read(path).unwrap(), None).unwrap();
    let (w, h) = renderer.page_size(page).unwrap();
    let height = (width as f64 * h / w).round() as u32;
    let png = renderer.render(page, width, height, false).unwrap();
    image::load_from_memory(&png).unwrap().to_rgb8()
}

fn dark(img: &impl GenericImageView<Pixel = Rgb<u8>>, x: std::ops::Range<u32>, y: std::ops::Range<u32>) -> usize {
    y.flat_map(|row| x.clone().map(move |col| (col, row)))
        .filter(|&(col, row)| {
            let p = img.get_pixel(col, row).0;
            (p[0] as u32 + p[1] as u32 + p[2] as u32) < 450
        })
        .count()
}

fn text_of(path: &Path, page: u32) -> String {
    load(path).extract_text(&[page]).unwrap_or_default()
}

fn resolve<'a>(doc: &'a Document, o: &'a Object) -> &'a Object {
    doc.dereference(o).map(|(_, o)| o).unwrap_or(o)
}

fn annotations<'a>(doc: &'a Document, page: ObjectId) -> Vec<&'a Dictionary> {
    let dict = doc.get_dictionary(page).unwrap();
    let Ok(list) = dict.get(b"Annots") else { return Vec::new() };
    resolve(doc, list).as_array().unwrap().iter().filter_map(|a| resolve(doc, a).as_dict().ok()).collect()
}

fn page_number(doc: &Document, dest: &Object) -> Option<usize> {
    let target = resolve(doc, dest).as_array().ok()?.first()?.as_reference().ok()?;
    pages(doc).iter().position(|p| *p == target)
}

/// The `D` of a link that jumps within the document: written directly, or as a named GoTo action
/// (which pages that were stamped in place keep as they were).
fn destination(doc: &Document, link: &Dictionary) -> Option<Option<Object>> {
    if let Ok(dest) = link.get(b"Dest") {
        return Some(Some(dest.clone()));
    }
    let action = resolve(doc, link.get(b"A").ok()?).as_dict().ok()?;
    if action.get(b"S").and_then(Object::as_name).ok() != Some(b"GoTo") {
        return None;
    }
    let dest = action.get(b"D").ok()?;
    let Ok(name) = dest.as_str() else { return Some(Some(dest.clone())) };
    let names = resolve(doc, doc.catalog().ok()?.get(b"Names").ok()?).as_dict().ok()?;
    let tree = resolve(doc, names.get(b"Dests").ok()?).as_dict().ok()?;
    let pairs = resolve(doc, tree.get(b"Names").ok()?).as_array().ok()?;
    Some(pairs.chunks(2).find(|p| p[0].as_str().ok() == Some(name)).map(|p| p[1].clone()))
}

/// Where the in-document links of a page lead.
fn link_targets(path: &Path, page: usize) -> Vec<Option<usize>> {
    let doc = load(path);
    annotations(&doc, pages(&doc)[page])
        .into_iter()
        .filter(|a| a.get(b"Subtype").and_then(Object::as_name).ok() == Some(b"Link"))
        .filter_map(|a| destination(&doc, a))
        .map(|d| d.and_then(|d| page_number(&doc, &d)))
        .collect()
}

fn web_links(path: &Path, page: usize) -> Vec<String> {
    let doc = load(path);
    annotations(&doc, pages(&doc)[page])
        .into_iter()
        .filter_map(|a| resolve(&doc, a.get(b"A").ok()?).as_dict().ok()?.get(b"URI").ok()?.as_str().ok().map(|s| String::from_utf8_lossy(s).into_owned()))
        .collect()
}

/// Where each top-level bookmark leads.
fn marks(path: &Path) -> Vec<Option<usize>> {
    let doc = load(path);
    let Ok(outlines) = doc.catalog().unwrap().get(b"Outlines") else { return Vec::new() };
    let mut next = resolve(&doc, outlines).as_dict().unwrap().get(b"First").ok().and_then(|o| o.as_reference().ok());
    let mut all = Vec::new();
    while let Some(id) = next {
        let item = doc.get_dictionary(id).unwrap();
        all.push(item.get(b"Dest").ok().and_then(|d| page_number(&doc, d)));
        next = item.get(b"Next").ok().and_then(|o| o.as_reference().ok());
    }
    all
}

fn title(path: &Path) -> Option<String> {
    let doc = load(path);
    let info = resolve(&doc, doc.trailer.get(b"Info").ok()?).as_dict().ok()?;
    info.get(b"Title").ok()?.as_str().ok().map(|s| String::from_utf8_lossy(s).into_owned())
}

// ---- fixtures ---------------------------------------------------------------------------------

struct PageSpec {
    media: [i64; 4],
    crop: Option<[i64; 4]>,
    rotate: i64,
    content: String,
}

impl Default for PageSpec {
    fn default() -> Self {
        PageSpec { media: [0, 0, 612, 792], crop: None, rotate: 0, content: String::new() }
    }
}

fn dict(entries: Vec<(&str, Object)>) -> Dictionary {
    let mut d = Dictionary::new();
    for (k, v) in entries {
        d.set(k, v);
    }
    d
}

fn array(v: &[i64]) -> Object {
    Object::Array(v.iter().map(|&n| Object::Integer(n)).collect())
}

fn literal(s: &str) -> Object {
    Object::String(s.as_bytes().to_vec(), StringFormat::Literal)
}

fn line(text: &str) -> String {
    format!("BT /F1 18 Tf 72 700 Td ({text}) Tj ET")
}

/// A document with a font and resources shared through the page tree, so inheritance is exercised.
fn build(specs: Vec<PageSpec>) -> (Document, Vec<ObjectId>) {
    let mut doc = Document::with_version("1.6");
    let tree = doc.new_object_id();
    let font = doc.add_object(dict(vec![("Type", "Font".into()), ("Subtype", "Type1".into()), ("BaseFont", "Helvetica".into()), ("Encoding", "WinAnsiEncoding".into())]));
    let mut ids = Vec::new();
    for spec in specs {
        let content = doc.add_object(Stream::new(Dictionary::new(), spec.content.into_bytes()));
        let mut page = dict(vec![("Type", "Page".into()), ("Parent", tree.into()), ("Contents", content.into())]);
        page.set("MediaBox", array(&spec.media));
        if let Some(crop) = spec.crop {
            page.set("CropBox", array(&crop));
        }
        if spec.rotate != 0 {
            page.set("Rotate", spec.rotate);
        }
        ids.push(doc.add_object(page));
    }
    let resources = dict(vec![("Font", Object::Dictionary(dict(vec![("F1", font.into())])))]);
    let kids = ids.iter().map(|&id| Object::Reference(id)).collect();
    doc.set_object(tree, dict(vec![("Type", "Pages".into()), ("Count", (ids.len() as i64).into()), ("Kids", Object::Array(kids)), ("Resources", resources.into())]));
    let catalog = doc.add_object(dict(vec![("Type", "Catalog".into()), ("Pages", tree.into())]));
    doc.trailer.set("Root", catalog);
    (doc, ids)
}

fn write(mut doc: Document, dir: &Path, name: &str) -> PathBuf {
    let path = dir.join(name);
    doc.save(&path).unwrap();
    path
}

fn plain(dir: &Path, name: &str, specs: Vec<PageSpec>) -> PathBuf {
    write(build(specs).0, dir, name)
}

/// Three pages: page 1 links to page 2 and to the web; page 2 holds the email; bookmarks name it
/// too. With `form`, page 1 also has a filled text field and a ticked box.
fn linked(dir: &Path, name: &str, form: bool) -> PathBuf {
    let specs = ["Contents", "jane.doe@example.com", "Appendix"].map(|t| PageSpec { content: line(t), ..Default::default() });
    let (mut doc, ids) = build(specs.into());
    let mut annots = Vec::new();
    let mut add_link = |doc: &mut Document, y: i64, entry: (&str, Object)| {
        let d = dict(vec![("Type", "Annot".into()), ("Subtype", "Link".into()), ("Rect", array(&[72, y, 172, y + 30])), entry]);
        annots.push(Object::Reference(doc.add_object(d)));
    };
    // The in-document link goes through a named destination, the way many writers do it.
    let destination = Object::Array(vec![ids[1].into(), "XYZ".into(), 0.into(), 700.into(), Object::Null]);
    let names = doc.add_object(dict(vec![("Names", Object::Array(vec![literal("two"), destination]))]));
    add_link(&mut doc, 500, ("A", Object::Dictionary(dict(vec![("S", "GoTo".into()), ("D", literal("two"))]))));
    for (y, url) in [(450, "mailto:jane.doe@example.com"), (400, "https://ok.test/page")] {
        add_link(&mut doc, y, ("A", Object::Dictionary(dict(vec![("S", "URI".into()), ("URI", literal(url))]))));
    }
    let mut fields = Vec::new();
    if form {
        let text = doc.add_object(dict(vec![
            ("Type", "Annot".into()),
            ("Subtype", "Widget".into()),
            ("FT", "Tx".into()),
            ("T", literal("name")),
            ("V", literal("FILLEDVALUE")),
            ("Rect", array(&[72, 200, 272, 230])),
            ("P", ids[0].into()),
        ]));
        let tick = doc.add_object(dict(vec![
            ("Type", "Annot".into()),
            ("Subtype", "Widget".into()),
            ("FT", "Btn".into()),
            ("T", literal("agree")),
            ("V", "Yes".into()),
            ("AS", "Yes".into()),
            ("Rect", array(&[72, 150, 92, 170])),
            ("P", ids[0].into()),
        ]));
        for field in [text, tick] {
            annots.push(field.into());
            fields.push(Object::Reference(field));
        }
    }
    doc.get_dictionary_mut(ids[0]).unwrap().set("Annots", Object::Array(annots));

    let root = doc.new_object_id();
    let items = [doc.new_object_id(), doc.new_object_id()];
    for (i, (label, page)) in [("jane.doe@example.com", 1), ("Appendix", 2)].into_iter().enumerate() {
        let mut item = dict(vec![("Title", literal(label)), ("Parent", root.into()), ("Dest", Object::Array(vec![ids[page].into(), "Fit".into()]))]);
        item.set(if i == 0 { "Next" } else { "Prev" }, items[1 - i]);
        doc.set_object(items[i], item);
    }
    doc.set_object(root, dict(vec![("Type", "Outlines".into()), ("First", items[0].into()), ("Last", items[1].into()), ("Count", 2.into())]));
    let catalog = doc.catalog_mut().unwrap();
    catalog.set("Outlines", root);
    catalog.set("Names", Object::Dictionary(dict(vec![("Dests", names.into())])));
    if form {
        catalog.set("AcroForm", Object::Dictionary(dict(vec![("Fields", Object::Array(fields))])));
    }
    let info = doc.add_object(dict(vec![("Title", literal("Linked"))]));
    doc.trailer.set("Info", info);
    write(doc, dir, name)
}

fn three(dir: &Path) -> PathBuf {
    plain(dir, "three.pdf", (1..=3).map(|n| PageSpec { content: line(&format!("Body {n}")), ..Default::default() }).collect())
}

fn save_image(img: impl Into<DynamicImage>, dir: &Path, name: &str) -> PathBuf {
    let path = dir.join(name);
    img.into().save(&path).unwrap();
    path
}

fn blank(w: u32, h: u32) -> RgbImage {
    RgbImage::from_pixel(w, h, Rgb([255, 255, 255]))
}

/// Four flat colour quarters: red, green, blue, black.
fn quarters(w: u32, h: u32) -> RgbImage {
    RgbImage::from_fn(w, h, |x, y| match (x < w / 2, y < h / 2) {
        (true, true) => Rgb([220, 30, 30]),
        (false, true) => Rgb([30, 200, 30]),
        (true, false) => Rgb([30, 30, 220]),
        (false, false) => Rgb([20, 20, 20]),
    })
}

/// A JPEG with an EXIF orientation tag.
fn oriented_jpeg(img: &RgbImage, orientation: u8, dir: &Path, name: &str) -> PathBuf {
    let mut jpeg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 95).encode_image(img).unwrap();
    let mut exif = b"Exif\0\0II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0".to_vec();
    exif.extend_from_slice(&[orientation, 0, 0, 0, 0, 0, 0, 0]);
    let mut out = jpeg[..2].to_vec();
    out.extend_from_slice(&[0xff, 0xe1]);
    out.extend_from_slice(&((exif.len() + 2) as u16).to_be_bytes());
    out.extend_from_slice(&exif);
    out.extend_from_slice(&jpeg[2..]);
    let path = dir.join(name);
    std::fs::write(&path, out).unwrap();
    path
}

// ---- tests ------------------------------------------------------------------------------------

#[test]
fn every_tool_is_registered_with_a_handler() {
    let all = tools();
    assert_eq!(all.len(), 13);
    for tool in all {
        let _ = (tool.ui)().default_opts();
        assert!(tool.each.is_some() || tool.combine.is_some() || tool.call.is_some(), "{}", tool.id);
    }
    let dir = folder();
    let three = three(&dir);
    for id in ["delete-pages", "extract-pages"] {
        let call = tools().into_iter().find(|t| t.id == id).unwrap().call.unwrap();
        let answer = call(&Ctx::silent(), "count", &json!({ "path": three.to_string_lossy() })).unwrap();
        assert_eq!(answer["count"], 3);
    }
}

#[test]
fn page_ranges() {
    let ok = |t: &str, n: usize| pdf::parse_ranges(t, n).unwrap();
    assert_eq!(ok("1, 3", 3), [0, 2]);
    assert_eq!(ok("2-", 3), [1, 2]);
    assert_eq!(ok("-2", 3), [0, 1]);
    assert_eq!(ok(" 3 , 1-2 ,, ", 3), [2, 0, 1]);
    assert_eq!(ok("1,1", 3), [0, 0]);
    assert_eq!(ok("-", 2), [0, 1]);
    let bad = |t: &str, n: usize| pdf::parse_ranges(t, n).unwrap_err().message;
    assert_eq!(bad("5", 3), "“5” is outside pages 1–3.");
    assert_eq!(bad("3-1", 3), "“3-1” is outside pages 1–3.");
    assert_eq!(bad("1-2-3", 3), "Can't read “1-2-3”.");
    assert_eq!(bad("", 3), "Enter pages, e.g. 1-3, 5");
    assert_eq!(bad(" , ", 3), "Enter pages, e.g. 1-3, 5");
    for junk in ["99999999999999999999", "0", "1-99999999999999999999", "a", "1.5", "--", "１", "9223372036854775807-", "-0"] {
        assert!(pdf::parse_ranges(junk, 3).is_err(), "{junk}");
    }
    assert!(pdf::parse_ranges("1", 0).is_err());
}

#[test]
fn merge_keeps_links_and_bookmarks() {
    let dir = folder();
    let source = linked(&dir, "linked.pdf", false);
    assert_eq!(valid(&source), 3);
    let merged = try_combine("merge-pdfs", &[source.clone(), source.clone()]).unwrap();
    assert_eq!(merged.file_name().unwrap(), "Merged.pdf");
    assert_eq!(valid(&merged), 6);
    assert_eq!(link_targets(&merged, 0), [Some(1)]);
    assert_eq!(link_targets(&merged, 3), [Some(4)]);
    assert_eq!(marks(&merged), [Some(1), Some(2), Some(4), Some(5)]);
    assert_eq!(web_links(&merged, 0).len(), 2);
    assert!(text_of(&merged, 6).contains("Appendix"));
    assert_eq!(title(&merged), None, "two files have no single title");

    // A different page size and rotation survive.
    let odd = plain(&dir, "odd.pdf", vec![PageSpec { media: [0, 0, 300, 500], rotate: 90, ..Default::default() }]);
    let merged = try_combine("merge-pdfs", &[source, odd]).unwrap();
    assert_eq!(merged.file_name().unwrap(), "Merged 2.pdf");
    assert_eq!(valid(&merged), 4);
    let last = shot(&merged, 3, 100);
    assert!(last.width() > last.height(), "the turned page is shown sideways");
}

#[test]
fn split_extract_and_delete() {
    let dir = folder();
    let source = linked(&dir, "doc.pdf", false);

    let folder = each("split-pdf", &source, json!({}));
    assert_eq!(folder.file_name().unwrap(), "doc split");
    for n in 1..=3 {
        assert_eq!(valid(&folder.join(format!("doc part {n}.pdf"))), 1);
    }
    assert!(text_of(&folder.join("doc part 2.pdf"), 1).contains("jane"));
    let by_two = each("split-pdf", &source, json!({ "every": 2 }));
    assert_eq!(by_two.file_name().unwrap(), "doc split 2");
    assert_eq!(valid(&by_two.join("doc part 1.pdf")), 2);
    assert_eq!(valid(&by_two.join("doc part 2.pdf")), 1);
    assert_eq!(link_targets(&by_two.join("doc part 1.pdf"), 0), [Some(1)]);

    let first = each("extract-pages", &source, json!({ "pages": "1" }));
    assert_eq!(first.file_name().unwrap(), "doc extract.pdf");
    assert_eq!(valid(&first), 1);
    assert!(link_targets(&first, 0).is_empty(), "link to a removed page is dropped");
    assert!(marks(&first).is_empty(), "bookmarks to removed pages are dropped");
    // The removed page's text must not ride along inside the file.
    assert!(load(&first).objects.values().filter_map(|o| o.as_stream().ok()).all(|s| {
        let text = s.decompressed_content().unwrap_or_else(|_| s.content.clone());
        !String::from_utf8_lossy(&text).contains("(jane")
    }));

    let some = each("extract-pages", &source, json!({ "pages": "1, 3" }));
    assert_eq!(valid(&some), 2);
    assert!(text_of(&some, 2).contains("Appendix"));
    let twice = each("extract-pages", &source, json!({ "pages": "1,1,2" }));
    assert_eq!(valid(&twice), 3);
    assert_eq!(link_targets(&twice, 1), [Some(2)]);

    let tail = each("delete-pages", &source, json!({ "pages": "1" }));
    assert_eq!(tail.file_name().unwrap(), "doc edited.pdf");
    assert_eq!(valid(&tail), 2);
    assert_eq!(marks(&tail), [Some(0), Some(1)]);
    assert_eq!(title(&tail).as_deref(), Some("Linked"));

    assert_eq!(try_each("delete-pages", &source, json!({ "pages": "1-3" })).unwrap_err(), "That would leave no pages.");
    assert_eq!(try_each("delete-pages", &source, json!({ "pages": "4" })).unwrap_err(), "“4” is outside pages 1–3.");
    assert_eq!(try_each("extract-pages", &source, json!({})).unwrap_err(), "Enter pages, e.g. 1-3, 5");
}

#[test]
fn form_fields_survive() {
    let dir = folder();
    let source = linked(&dir, "form.pdf", true);
    let copy = each("extract-pages", &source, json!({ "pages": "1-3" }));
    assert_eq!(valid(&copy), 3);
    let doc = load(&copy);
    let found: Vec<&Dictionary> = annotations(&doc, pages(&doc)[0]).into_iter().filter(|a| a.get(b"FT").is_ok()).collect();
    assert_eq!(found.len(), 2);
    assert_eq!(found[0].get(b"V").unwrap().as_str().unwrap(), b"FILLEDVALUE");
    assert_eq!(found[1].get(b"AS").unwrap().as_name().unwrap(), b"Yes");
    let form = doc.catalog().unwrap().get(b"AcroForm").unwrap().as_dict().unwrap();
    assert_eq!(form.get(b"Fields").unwrap().as_array().unwrap().len(), 2);
    assert_eq!(link_targets(&copy, 0), [Some(1)]);

    // Dropping the page that holds the fields drops the form too.
    let without = each("delete-pages", &source, json!({ "pages": "1" }));
    assert!(load(&without).catalog().unwrap().get(b"AcroForm").is_err());
}

#[test]
fn passwords() {
    let dir = folder();
    let source = linked(&dir, "secret.pdf", false);
    assert_eq!(try_each("add-password", &source, json!({})).unwrap_err(), "Enter matching passwords.");
    assert_eq!(try_each("add-password", &source, json!({ "password": "a", "confirm": "b" })).unwrap_err(), "Enter matching passwords.");

    for password in ["pw", "pässwörd 비밀 ✓", "x"] {
        let locked = each("add-password", &source, json!({ "password": password, "confirm": password }));
        let bytes = std::fs::read(&locked).unwrap();
        assert!(!String::from_utf8_lossy(&bytes).contains("Appendix"), "strings are encrypted");
        let raw = String::from_utf8_lossy(&bytes);
        assert!(raw.contains("/AESV3") && raw.contains("/V 5") && raw.contains("/R 6"), "AES-256");
        assert_eq!(pdf::open(&locked, None).err().unwrap().message, "This PDF is password-protected.");
        assert_eq!(pdf::open(&locked, Some("no")).err().unwrap().message, "Wrong password.");
        assert_eq!(pdf::open(&locked, Some("")).err().unwrap().message, "Wrong password.");
        // Windows' own renderer can't read revision 6, so an independent reader checks it: Ghostscript.
        // Its Windows build reads the password argument in the ANSI code page, hence ASCII only.
        if let (Some(gs), true) = (toolshed_kit::pkg::find("ghostscript"), password.is_ascii()) {
            let draw = |pw: &str| {
                let output = std::process::Command::new(&gs)
                    .args([&format!("-sPDFPassword={pw}"), "-dNOPAUSE", "-dBATCH", "-sDEVICE=nullpage"])
                    .arg(&locked)
                    .output()
                    .unwrap();
                String::from_utf8_lossy(&output.stdout).contains("Page 3")
            };
            assert!(draw(password), "Ghostscript opens it with the password");
            assert!(!draw("wrong"));
        }

        assert_eq!(try_each("remove-password", &locked, json!({ "password": "nope" })).unwrap_err(), "Wrong password.");
        let free = each("remove-password", &locked, json!({ "password": password }));
        assert!(free.file_name().unwrap().to_string_lossy().ends_with(" protected unlocked.pdf") || free.to_string_lossy().contains("unlocked"));
        assert_eq!(valid(&free), 3);
        assert!(!load(&free).was_encrypted() && !std::fs::read(&free).unwrap().windows(8).any(|w| w == b"/Encrypt"));
        assert!(text_of(&free, 3).contains("Appendix"));
        assert_eq!(link_targets(&free, 0), [Some(1)]);
        assert_eq!(marks(&free), [Some(1), Some(2)]);
        assert_eq!(title(&free).as_deref(), Some("Linked"));

        // Other tools refuse a locked file in the Mac's words.
        assert_eq!(try_each("split-pdf", &locked, json!({})).unwrap_err(), "This PDF is password-protected.");
        assert!(try_combine("merge-pdfs", &[source.clone(), locked.clone()]).unwrap_err().ends_with("This PDF is password-protected."));
        assert_eq!(try_each("add-password", &locked, json!({ "password": "a", "confirm": "a" })).unwrap_err(), "This PDF is password-protected.");
    }
    // A file that isn't locked comes out as a plain copy, as on the Mac.
    assert_eq!(valid(&each("remove-password", &source, json!({}))), 3);
}

fn crop_box(path: &Path, page: usize) -> Vec<f64> {
    let doc = load(path);
    let d = doc.get_dictionary(pages(&doc)[page]).unwrap();
    d.get(b"CropBox").unwrap().as_array().unwrap().iter().map(|o| o.as_float().unwrap() as f64).collect()
}

fn near(a: &[f64], b: [f64; 4], slack: f64) -> bool {
    a.len() == 4 && a.iter().zip(b).all(|(x, y)| (x - y).abs() <= slack)
}

#[test]
fn crop() {
    let dir = folder();
    let ink = "0 0 0 rg 100 200 150 80 re f";
    let source = plain(
        &dir,
        "ink.pdf",
        vec![
            PageSpec { content: ink.into(), ..Default::default() },
            PageSpec { content: ink.into(), rotate: 90, ..Default::default() },
            PageSpec::default(), // blank
            PageSpec { media: [-50, -30, 562, 762], content: ink.into(), ..Default::default() },
        ],
    );
    let out = each("crop-pdf", &source, json!({}));
    assert_eq!(out.file_name().unwrap(), "ink cropped.pdf");
    assert_eq!(valid(&out), 4);
    // 12 points of padding around the black box, found on turned and shifted pages too.
    for page in [0, 1, 3] {
        assert!(near(&crop_box(&out, page), [88.0, 188.0, 262.0, 292.0], 2.0), "page {page}: {:?}", crop_box(&out, page));
    }
    assert!(load(&out).get_dictionary(pages(&load(&out))[2]).unwrap().get(b"CropBox").is_err(), "a blank page keeps its size");
    let tight = each("crop-pdf", &source, json!({ "padding": 0 }));
    assert!(near(&crop_box(&tight, 0), [100.0, 200.0, 250.0, 280.0], 2.0), "{:?}", crop_box(&tight, 0));
    let seen = shot(&tight, 0, 150);
    assert!(dark(&seen, 0..seen.width(), 0..seen.height()) > (seen.width() * seen.height() * 9 / 10) as usize);

    let fixed = each("crop-pdf", &source, json!({ "mode": "fixed" }));
    assert!(near(&crop_box(&fixed, 0), [36.0, 36.0, 576.0, 756.0], 0.01));
    assert!(near(&crop_box(&fixed, 3), [-14.0, 6.0, 526.0, 726.0], 0.01));
    assert_eq!(valid(&fixed), 4);

    let empty = plain(&dir, "blank.pdf", vec![PageSpec::default()]);
    assert_eq!(try_each("crop-pdf", &empty, json!({})).unwrap_err(), "There are no white margins to trim.");
    let small = plain(&dir, "small.pdf", vec![PageSpec { media: [0, 0, 200, 200], ..Default::default() }]);
    assert_eq!(
        try_each("crop-pdf", &small, json!({ "mode": "fixed", "margin": 144 })).unwrap_err(),
        "Those margins are too big for this page, or it's already cropped that way."
    );
    assert!(!dir.join("blank cropped.pdf").exists());
}

#[test]
fn page_numbers() {
    assert_eq!(page_label("page-of", 2, 9), "Page 2 of 9");
    assert_eq!(page_label("slash", 3, 4), "3 / 4");
    assert_eq!(page_label("dashes", 1, 4), "– 1 –");
    assert_eq!(page_label("plain", 7, 9), "7");
    assert_eq!(page_label("page", 7, 9), "Page 7");

    let dir = folder();
    let source = three(&dir);
    let out = each("page-numbers", &source, json!({ "style": "page-of" }));
    assert_eq!(out.file_name().unwrap(), "three numbered.pdf");
    assert_eq!(valid(&out), 3);
    assert!(text_of(&out, 2).contains("Page 2 of 3"), "{}", text_of(&out, 2));
    assert!(text_of(&out, 3).contains("Page 3 of 3"));
    assert!(text_of(&out, 2).contains("Body 2"), "the page's own text stays");

    let skipped = each("page-numbers", &source, json!({ "style": "page-of", "skip_first": true, "start": 5 }));
    assert!(!text_of(&skipped, 1).contains("Page"));
    assert!(text_of(&skipped, 2).contains("Page 5 of 6"), "{}", text_of(&skipped, 2));

    // Numbering twice must not garble the first numbers.
    let twice = each("page-numbers", &out, json!({ "style": "dashes", "position": "top-right" }));
    assert!(text_of(&twice, 2).contains("Page 2 of 3") && text_of(&twice, 2).contains("– 2 –"), "{}", text_of(&twice, 2));

    let one = plain(&dir, "one.pdf", vec![PageSpec::default()]);
    assert_eq!(try_each("page-numbers", &one, json!({ "skip_first": true })).unwrap_err(), "There are no pages to number.");

    // Links and bookmarks stay.
    let stamped = each("page-numbers", &linked(&dir, "l.pdf", false), json!({}));
    assert_eq!(link_targets(&stamped, 0), [Some(1)]);
    assert_eq!(marks(&stamped), [Some(1), Some(2)]);
    assert_eq!(web_links(&stamped, 0).len(), 2);
}

#[test]
fn numbers_land_where_the_page_is_seen() {
    let dir = folder();
    // Turned every way, with an offset crop box, and with content that leaves its state unbalanced.
    let messy = "q q 0.2 0 0 0.2 300 300 cm";
    let extra = "Q Q 3 0 0 3 0 0 cm";
    let mut specs = Vec::new();
    for rotate in [0, 90, 180, 270] {
        specs.push(PageSpec { media: [0, 0, 400, 300], rotate, ..Default::default() });
        specs.push(PageSpec { media: [-100, -100, 600, 700], crop: Some([50, 60, 450, 360]), rotate, content: messy.into() });
    }
    specs.push(PageSpec { content: extra.into(), ..Default::default() });
    let source = plain(&dir, "turned.pdf", specs);
    for (position, top, side) in [("bottom-center", false, 1), ("top-left", true, 0), ("bottom-right", false, 2), ("top-center", true, 1)] {
        let out = each("page-numbers", &source, json!({ "position": position, "font_size": 24, "style": "page" }));
        for page in 0..9 {
            let img = shot(&out, page, 400);
            let (w, h) = (img.width(), img.height());
            let (ys, other_ys) = if top { (0..h / 4, h / 4..h) } else { (h * 3 / 4..h, 0..h * 3 / 4) };
            let xs = [0..w / 3, w / 3..w * 2 / 3, w * 2 / 3..w][side].clone();
            assert!(dark(&img, xs.clone(), ys.clone()) > 20, "{position} page {page}: nothing where expected");
            assert_eq!(dark(&img, 0..w, other_ys), 0, "{position} page {page}: ink elsewhere");
            assert_eq!(dark(&img, 0..w, ys.clone()), dark(&img, xs.start.saturating_sub(w / 12)..(xs.end + w / 12).min(w), ys), "{position} page {page}: wrong side");
        }
    }
}

#[test]
fn watermark_on_pdfs() {
    let dir = folder();
    let source = three(&dir);
    let out = each("watermark", &source, json!({ "text": "SECRETMARK", "opacity": 30 }));
    assert_eq!(out.file_name().unwrap(), "three watermarked.pdf");
    assert_eq!(valid(&out), 3);
    assert!(text_of(&out, 3).contains("SECRETMARK"), "{}", text_of(&out, 3));

    let center = each("watermark", &source, json!({ "position": "center", "opacity": 100 }));
    let img = shot(&center, 0, 300);
    assert!(dark(&img, 0..300, img.height() / 2 - 30..img.height() / 2 + 30) > 100);
    assert_eq!(dark(&img, 0..300, img.height() - 30..img.height()), 0);
    let light = each("watermark", &source, json!({ "position": "center", "color": "light", "opacity": 100 }));
    let img = shot(&light, 0, 300);
    assert_eq!(dark(&img, 0..300, img.height() / 2 - 30..img.height() / 2 + 30), 0);

    let tiled = each("watermark", &source, json!({ "position": "tiled", "size": 20, "opacity": 100 }));
    let img = shot(&tiled, 0, 300);
    let h = img.height();
    assert!(dark(&img, 0..150, 0..h / 4) > 10 && dark(&img, 150..300, h * 3 / 4..h) > 10);

    // Corners on turned pages.
    let turned = plain(&dir, "turns.pdf", [0, 90, 180, 270].map(|rotate| PageSpec { media: [0, 0, 400, 300], rotate, ..Default::default() }).into());
    let corner = each("watermark", &turned, json!({ "position": "bottom-right", "size": 30, "opacity": 100 }));
    for page in 0..4 {
        let img = shot(&corner, page, 300);
        let (w, h) = (img.width(), img.height());
        let inside = dark(&img, w / 2..w, h * 3 / 4..h);
        assert!(inside > 50, "page {page}");
        assert_eq!(dark(&img, 0..w, 0..h), inside, "page {page}: ink outside the corner");
    }

    assert_eq!(try_each("watermark", &source, json!({ "text": "   " })).unwrap_err(), "Type the watermark text first.");
    assert_eq!(try_each("watermark", &source, json!({ "kind": "logo" })).unwrap_err(), "Choose a logo image first.");
}

#[test]
fn watermark_in_other_scripts() {
    let dir = folder();
    let source = three(&dir);
    for text in ["기밀 자료", "Конфиденциально", "機密", "Ünïcode – “ok” €", "Ω ≈ √2 ✓", "गोपनीय", "سري للغاية"] {
        let out = each("watermark", &source, json!({ "text": text, "position": "center", "size": 80, "opacity": 100 }));
        assert_eq!(valid(&out), 3, "{text}");
        let img = shot(&out, 0, 300);
        let mid = img.height() / 2;
        assert!(dark(&img, 0..300, mid - 40..mid + 40) > 60, "{text} isn't visible");
        let found = text_of(&out, 1);
        // Shaped scripts come back glyph by glyph; check the letters for the simple ones.
        if !["गोपनीय", "سري للغاية"].contains(&text) {
            let compact = |s: &str| s.chars().filter(|c| !c.is_whitespace()).collect::<String>();
            assert!(compact(&found).contains(&compact(text)), "{text} → {found:?}");
        }
        assert!(std::fs::metadata(&out).unwrap().len() < 400_000, "{text}: fonts are subsetted");
    }
}

fn red_logo(dir: &Path) -> PathBuf {
    let logo = RgbaImage::from_fn(80, 40, |x, _| if x < 40 { Rgba([200, 0, 0, 255]) } else { Rgba([0, 0, 0, 0]) });
    save_image(logo, dir, "logo.png")
}

#[test]
fn watermark_logo_on_pdf() {
    let dir = folder();
    let logo = red_logo(&dir);
    let out = each("watermark", &three(&dir), json!({ "kind": "logo", "logo": logo.to_str().unwrap(), "position": "center", "size": 50, "opacity": 100 }));
    assert_eq!(valid(&out), 3);
    let img = shot(&out, 2, 400);
    let (w, h) = (img.width(), img.height());
    let left = img.get_pixel(w / 2 - w / 10, h / 2);
    let right = img.get_pixel(w / 2 + w / 10, h / 2);
    assert!(left[0] > 150 && left[1] < 60, "{left:?}");
    assert!(right[0] > 240 && right[1] > 240, "transparency is kept: {right:?}");

    // A sideways JPEG logo is turned upright.
    let jpeg = oriented_jpeg(&quarters(80, 40), 6, &dir, "logo.jpg");
    let out = each("watermark", &three(&dir), json!({ "kind": "logo", "logo": jpeg.to_str().unwrap(), "position": "center", "size": 40, "opacity": 100 }));
    let img = shot(&out, 0, 400);
    let (cx, cy) = (img.width() / 2, img.height() / 2);
    let p = img.get_pixel(cx + 20, cy - 60);
    assert!(p[0] > 150 && p[1] < 90 && p[2] < 90, "top right is red after turning: {p:?}");
}

#[test]
fn watermark_on_images() {
    let dir = folder();
    let white = save_image(blank(400, 200), &dir, "white.png");
    let out = each("watermark", &white, json!({ "text": "TOOLSHED", "position": "center", "size": 60, "opacity": 100 }));
    assert_eq!(out.file_name().unwrap(), "white watermarked.png");
    let img = image::open(&out).unwrap().to_rgb8();
    assert!(dark(&img, 0..400, 90..110) > 20);
    assert_eq!(dark(&img, 0..400, 0..20), 0);

    let square = save_image(blank(400, 400), &dir, "square.png");
    let tiled = each("watermark", &square, json!({ "text": "T", "position": "tiled", "size": 5, "opacity": 100 }));
    let img = image::open(&tiled).unwrap().to_rgb8();
    assert!(dark(&img, 0..400, 0..100) > 0 && dark(&img, 0..400, 300..400) > 0);

    let logo = save_image(RgbImage::from_pixel(40, 20, Rgb([0, 0, 0])), &dir, "black.png");
    let corner = each("watermark", &white, json!({ "kind": "logo", "logo": logo.to_str().unwrap(), "position": "bottom-right", "size": 20, "opacity": 100 }));
    let img = image::open(&corner).unwrap().to_rgb8();
    assert!(img.get_pixel(360, 185)[0] < 60 && img.get_pixel(20, 20)[0] > 200);

    // Diagonal rises from the bottom left to the top right.
    let diagonal = each("watermark", &square, json!({ "text": "MMMMMM", "size": 80, "opacity": 100 }));
    let img = image::open(&diagonal).unwrap().to_rgb8();
    assert!(dark(&img, 50..200, 200..350) > dark(&img, 50..200, 50..200) + 50);

    // Transparency survives, and half opacity is half as dark.
    let clear = save_image(RgbaImage::from_pixel(200, 100, Rgba([0, 0, 0, 0])), &dir, "clear.png");
    let marked = image::open(each("watermark", &clear, json!({ "position": "center", "opacity": 50 }))).unwrap();
    assert!(marked.color().has_alpha());
    let alpha = marked.to_rgba8().pixels().map(|p| p[3]).max().unwrap();
    assert!((125..=130).contains(&alpha), "{alpha}");

    // A JPEG keeps its format and comes out upright, with the orientation tag reset.
    let photo = oriented_jpeg(&quarters(200, 100), 6, &dir, "photo.jpg");
    let out = each("watermark", &photo, json!({ "position": "top-left", "size": 10 }));
    assert_eq!(out.file_name().unwrap(), "photo watermarked.jpg");
    let img = image::open(&out).unwrap();
    assert_eq!(img.dimensions(), (100, 200));
    let mut decoder = image::ImageReader::open(&out).unwrap().into_decoder().unwrap();
    use image::ImageDecoder;
    assert_eq!(decoder.orientation().unwrap(), image::metadata::Orientation::NoTransforms);
    assert!(decoder.exif_metadata().unwrap().is_some(), "EXIF is kept");

    let tif = save_image(blank(120, 80), &dir, "scan.tif");
    assert_eq!(each("watermark", &tif, json!({})).file_name().unwrap(), "scan watermarked.tif");
    let webp = save_image(blank(120, 80), &dir, "pic.webp");
    assert_eq!(each("watermark", &webp, json!({})).file_name().unwrap(), "pic watermarked.png");

    std::fs::write(dir.join("junk.png"), b"not an image").unwrap();
    assert!(try_each("watermark", &dir.join("junk.png"), json!({})).is_err());
}

fn image_stream(doc: &Document, page: usize) -> &Stream {
    let d = doc.get_dictionary(pages(doc)[page]).unwrap();
    let resources = resolve(doc, d.get(b"Resources").unwrap()).as_dict().unwrap();
    let xobjects = resources.get(b"XObject").unwrap().as_dict().unwrap();
    resolve(doc, xobjects.get(b"Im").unwrap()).as_stream().unwrap()
}

#[test]
fn images_to_pdf_keeps_pixels_and_orientation() {
    let dir = folder();
    // All eight EXIF orientations, compared with what the image library makes of the same file.
    let source = quarters(160, 80);
    let files: Vec<PathBuf> = (1..=8).map(|o| oriented_jpeg(&source, o, &dir, &format!("o{o}.jpg"))).collect();
    let out = try_combine("images-to-pdf", &files).unwrap();
    assert_eq!(out.file_name().unwrap(), "Images.pdf");
    assert_eq!(valid(&out), 8);
    let doc = load(&out);
    for (i, file) in files.iter().enumerate() {
        assert_eq!(image_stream(&doc, i).content, std::fs::read(file).unwrap(), "the JPEG goes in untouched");
        let mut expected = DynamicImage::ImageRgb8(source.clone());
        expected.apply_orientation(image::metadata::Orientation::from_exif(i as u8 + 1).unwrap());
        let expected = expected.to_rgb8();
        let seen = shot(&out, i as u32, expected.width());
        assert_eq!(seen.dimensions(), expected.dimensions(), "orientation {}", i + 1);
        for (fx, fy) in [(1, 1), (3, 1), (1, 3), (3, 3)] {
            let at = (expected.width() * fx / 4, expected.height() * fy / 4);
            let (a, b) = (seen.get_pixel(at.0, at.1), expected.get_pixel(at.0, at.1));
            assert!((0..3).all(|c| a[c].abs_diff(b[c]) < 40), "orientation {} at {at:?}: {a:?} vs {b:?}", i + 1);
        }
    }
}

#[test]
fn images_to_pdf_formats() {
    let dir = folder();
    let color = quarters(120, 90);
    let half_clear = RgbaImage::from_fn(100, 60, |x, _| Rgba([200, 0, 0, if x < 50 { 255 } else { 0 }]));
    let files = vec![
        save_image(color.clone(), &dir, "rgb.png"),
        save_image(half_clear, &dir, "alpha.png"),
        save_image(DynamicImage::ImageRgb8(color.clone()).to_luma8(), &dir, "gray.png"),
        save_image(DynamicImage::ImageRgb8(color.clone()).to_rgb16(), &dir, "deep.png"),
        save_image(color.clone(), &dir, "a.bmp"),
        save_image(color.clone(), &dir, "a.tif"),
        save_image(color.clone(), &dir, "a.webp"),
        save_image(color.clone(), &dir, "a.gif"),
    ];
    let out = try_combine("images-to-pdf", &files).unwrap();
    assert_eq!(valid(&out), 8);
    for (page, size) in [(0, (120, 90)), (1, (100, 60)), (2, (120, 90)), (3, (120, 90)), (7, (120, 90))] {
        let img = shot(&out, page, size.0);
        assert_eq!(img.dimensions(), size, "one point per pixel");
        if page != 1 {
            assert!(img.get_pixel(110, 10)[0] < 200, "page {page}");
        }
    }
    let clear = shot(&out, 1, 100);
    assert!(clear.get_pixel(25, 30)[1] < 60 && clear.get_pixel(75, 30)[1] > 240, "transparency over white");

    // An opaque PNG goes in with its own compressed data, so it costs no extra space.
    let single = try_combine("images-to-pdf", &files[..1]).unwrap();
    assert_eq!(single.file_name().unwrap(), "rgb.pdf");
    let size = |p: &Path| std::fs::metadata(p).unwrap().len();
    assert!(size(&single) < size(&files[0]) + 1500, "{} vs {}", size(&single), size(&files[0]));

    std::fs::write(dir.join("junk.jpg"), [0xff, 0xd8, 0xff, 0xe0, 0, 1]).unwrap();
    assert_eq!(try_combine("images-to-pdf", &[dir.join("junk.jpg")]).unwrap_err(), "Couldn't add junk.jpg.");
    // A cut-off file is either refused or, if Windows can salvage part of it, becomes a valid page.
    let whole = std::fs::read(&files[0]).unwrap();
    std::fs::write(dir.join("cut.png"), &whole[..whole.len() / 2]).unwrap();
    match try_combine("images-to-pdf", &[dir.join("cut.png")]) {
        Ok(out) => assert_eq!(valid(&out), 1),
        Err(message) => assert_eq!(message, "Couldn't add cut.png."),
    }
}

fn size(path: &Path) -> u64 {
    std::fs::metadata(path).unwrap().len()
}

/// A smooth photograph-like picture with a little grain.
fn photo(w: u32, h: u32) -> RgbImage {
    let mut seed = 5u32;
    RgbImage::from_fn(w, h, |x, y| {
        seed = seed.wrapping_mul(1103515245).wrapping_add(12345);
        let grain = (seed >> 16) % 7;
        let wave = |v: u32, over: u32| (v * 200 / over.max(1) + grain) as u8;
        Rgb([wave(x, w), wave(y, h), wave(x + y, w + h)])
    })
}

fn image_object(doc: &mut Document, w: u32, h: u32, space: Object, data: Vec<u8>, extra: Vec<(&str, Object)>) -> ObjectId {
    let mut entries = vec![("Type", "XObject".into()), ("Subtype", "Image".into()), ("Width", (w as i64).into()), ("Height", (h as i64).into()), ("ColorSpace", space), ("BitsPerComponent", 8.into())];
    entries.extend(extra);
    doc.add_object(Stream::new(dict(entries), data))
}

/// Largest difference between the two files' first pages, averaged over all samples.
fn difference(a: &Path, b: &Path) -> f64 {
    let (a, b) = (shot(a, 0, 600), shot(b, 0, 600));
    assert_eq!(a.dimensions(), b.dimensions());
    a.as_raw().iter().zip(b.as_raw()).map(|(&x, &y)| (x as f64 - y as f64).abs()).sum::<f64>() / a.as_raw().len() as f64
}

fn images_of(path: &Path) -> Vec<(i64, i64, String)> {
    let doc = load(path);
    let mut found: Vec<(i64, i64, String)> = doc
        .objects
        .values()
        .filter_map(|o| o.as_stream().ok())
        .filter(|s| s.dict.get(b"Subtype").and_then(Object::as_name).ok() == Some(b"Image"))
        .map(|s| {
            let n = |k: &[u8]| s.dict.get(k).unwrap().as_i64().unwrap();
            let filter = s.filters().unwrap_or_default().iter().map(|f| String::from_utf8_lossy(f).into_owned()).collect::<Vec<_>>().join(" ");
            (n(b"Width"), n(b"Height"), filter)
        })
        .collect();
    found.sort();
    found
}

/// One page holding: a photograph stored losslessly, a palette picture drawn through a form, a
/// picture with a soft mask, a second copy of the photograph, and a line of text.
fn heavy(dir: &Path) -> PathBuf {
    let (mut doc, ids) = build(vec![PageSpec { content: String::new(), ..Default::default() }]);
    let picture = photo(1200, 900);
    let rgb = |doc: &mut Document| image_object(doc, 1200, 900, "DeviceRGB".into(), picture.as_raw().clone(), vec![]);
    let (first, second) = (rgb(&mut doc), rgb(&mut doc));
    let table = vec![220, 30, 30, 30, 90, 220];
    let space = Object::Array(vec!["Indexed".into(), "DeviceRGB".into(), 1.into(), Object::String(table, StringFormat::Hexadecimal)]);
    let stripes: Vec<u8> = (0..800 * 800).map(|i| ((i % 800) / 100 % 2) as u8).collect();
    let palette = image_object(&mut doc, 800, 800, space, stripes, vec![]);
    let fade: Vec<u8> = (0..800 * 800).map(|i| (255 - (i % 800) * 255 / 799) as u8).collect();
    let mask = image_object(&mut doc, 800, 800, "DeviceGray".into(), fade, vec![]);
    let green = image_object(&mut doc, 800, 800, "DeviceRGB".into(), [20u8, 150, 60].repeat(800 * 800), vec![("SMask", mask.into())]);
    let objects = |entries: Vec<(&str, ObjectId)>| Object::Dictionary(dict(entries.into_iter().map(|(k, v)| (k, v.into())).collect()));
    let form = dict(vec![
        ("Type", "XObject".into()),
        ("Subtype", "Form".into()),
        ("BBox", array(&[0, 0, 100, 100])),
        ("Matrix", array(&[1, 0, 0, 1, 0, 0])),
        ("Resources", Object::Dictionary(dict(vec![("XObject", objects(vec![("P", palette)]))]))),
    ]);
    let form = doc.add_object(Stream::new(form, b"q 100 0 0 100 0 0 cm /P Do Q".to_vec()));
    let content = "q 240 0 0 180 36 560 cm /A Do Q q 240 0 0 180 300 560 cm /B Do Q q 1.5 0 0 1.5 36 360 cm /F Do Q q 150 0 0 150 300 360 cm /G Do Q BT /F1 18 Tf 72 300 Td (Words stay words) Tj ET";
    let content = doc.add_object(Stream::new(Dictionary::new(), content.as_bytes().to_vec()));
    let font = doc.add_object(dict(vec![("Type", "Font".into()), ("Subtype", "Type1".into()), ("BaseFont", "Helvetica".into())]));
    let resources = dict(vec![("Font", objects(vec![("F1", font)])), ("XObject", objects(vec![("A", first), ("B", second), ("F", form), ("G", green)]))]);
    let page = doc.get_dictionary_mut(ids[0]).unwrap();
    page.set("Contents", content);
    page.set("Resources", Object::Dictionary(resources));
    write(doc, dir, "스캔 100% résumé.pdf")
}

#[test]
fn compress() {
    let dir = folder();
    let named = heavy(&dir);
    let mut last = 0;
    for (level, photo_width, other_width) in [("strong", 240, 150), ("balanced", 500, 313), ("light", 1200, 800)] {
        let out = each("compress-pdf", &named, json!({ "level": level }));
        assert_eq!(valid(&out), 1);
        let off = difference(&named, &out);
        eprintln!("compress {level}: {} -> {} bytes, off by {off:.2}, {:?}", size(&named), size(&out), images_of(&out));
        assert!(off < 3.0, "{level}: the page changed by {off}");
        assert!(size(&out) < size(&named) / 4 && size(&out) > last);
        last = size(&out);
        assert!(text_of(&out, 1).contains("Words stay words"));
        // The two copies of the photograph became one; 360 and 384 dpi pictures were scaled to
        // the level's resolution, except where it is already close enough.
        let images = images_of(&out);
        assert_eq!(images.len(), 4, "{images:?}");
        assert!(images.iter().any(|i| i.0 == photo_width && i.2 == "DCTDecode"), "{images:?}");
        assert_eq!(images.iter().filter(|i| i.0 == other_width && i.2 == "FlateDecode").count(), 3, "{images:?}");
        assert!(out.file_name().unwrap().to_string_lossy().starts_with("스캔 100% résumé compressed"));
    }

    // A camera picture already stored as JPEG, printed small.
    let jpeg = oriented_jpeg(&photo(2000, 1500), 1, &dir, "camera.jpg");
    let album = try_combine("images-to-pdf", &[jpeg]).unwrap();
    let mut doc = load(&album);
    let page = pages(&doc)[0];
    let content = doc.add_object(Stream::new(Dictionary::new(), b"q 288 0 0 216 36 500 cm /Im Do Q".to_vec()));
    let leaf = doc.get_dictionary_mut(page).unwrap();
    leaf.set("Contents", content);
    leaf.set("MediaBox", array(&[0, 0, 612, 792]));
    let album = write(doc, &dir, "album.pdf");
    let out = each("compress-pdf", &album, json!({ "level": "balanced" }));
    assert_eq!(images_of(&out), [(600, 450, "DCTDecode".to_string())]);
    assert!(size(&out) < size(&album) / 4 && difference(&album, &out) < 3.0);

    // Links and bookmarks are left alone.
    let mut doc = load(&linked(&dir, "links.pdf", true));
    let filler = doc.add_object(Stream::new(Dictionary::new(), vec![b' '; 200_000]));
    doc.catalog_mut().unwrap().set("Filler", filler);
    let linked = write(doc, &dir, "links2.pdf");
    let out = each("compress-pdf", &linked, json!({}));
    assert_eq!(valid(&out), 3);
    assert_eq!(link_targets(&out, 0), link_targets(&linked, 0));
    assert_eq!(web_links(&out, 0), web_links(&linked, 0));
    assert_eq!(marks(&out), marks(&linked));

    // Already tiny: nothing is saved. Locked: refused, by either engine.
    let tiny = plain(&dir, "tiny.pdf", vec![PageSpec::default()]);
    assert_eq!(try_each("compress-pdf", &tiny, json!({})).unwrap_err(), "Already as small as it gets: compressing made it bigger, so nothing was saved.");
    assert!(!dir.join("tiny compressed.pdf").exists());
    let locked = each("add-password", &tiny, json!({ "password": "a", "confirm": "a" }));
    assert_eq!(try_each("compress-pdf", &locked, json!({})).unwrap_err(), "This PDF is password-protected.");

    if toolshed_kit::pkg::find("ghostscript").is_none() {
        let said = try_each("compress-pdf", &named, json!({ "ghostscript": true })).unwrap_err();
        assert!(said.starts_with("Ghostscript isn't installed."), "{said}");
        eprintln!("SKIPPED compress-pdf with Ghostscript: not found (set TOOLSHED_BIN)");
        return;
    }
    assert_eq!(try_each("compress-pdf", &locked, json!({ "ghostscript": true })).unwrap_err(), "This PDF is password-protected.");
    for level in ["strong", "balanced", "light"] {
        let out = each("compress-pdf", &named, json!({ "level": level, "ghostscript": true }));
        assert_eq!(valid(&out), 1);
        eprintln!("compress {level} with Ghostscript: {} -> {} bytes", size(&named), size(&out));
        assert!(size(&out) < size(&named));
    }
}

#[test]
fn organize() {
    let dir = folder();
    let source = linked(&dir, "o.pdf", false);
    let call = tools().into_iter().find(|t| t.id == "organize-pdf").unwrap().call.unwrap();
    let ctx = Ctx::silent();
    let run = |action: &str, args: Value| call(&ctx, action, &args).map_err(|e| e.message);
    let path = source.to_str().unwrap();

    let opened = run("open", json!({ "path": path })).unwrap();
    assert_eq!(opened["count"], 3);
    assert_eq!(opened["pages"][0]["width"], 612.0);

    let thumbs = run("thumbnails", json!({ "path": path, "size": 120 })).unwrap();
    let list = thumbs["thumbnails"].as_array().unwrap();
    assert_eq!(list.len(), 3);
    let first = PathBuf::from(list[0]["path"].as_str().unwrap());
    assert_eq!(image::open(&first).unwrap().height(), 120);

    let saved = run("save", json!({ "path": path, "pages": [{ "page": 2, "rotation": 90 }, { "page": 0, "rotation": 0 }, { "page": 1, "rotation": 0 }] })).unwrap();
    let out = PathBuf::from(saved["path"].as_str().unwrap());
    assert_eq!(out.file_name().unwrap(), "o organized.pdf");
    assert_eq!(valid(&out), 3);
    assert_eq!(link_targets(&out, 1), [Some(2)]);
    assert_eq!(marks(&out), [Some(2), Some(0)]);
    assert_eq!(title(&out).as_deref(), Some("Linked"));
    let turned = shot(&out, 0, 100);
    assert!(turned.width() > turned.height());

    // A locked PDF: thumbnails and saving work with the password.
    let locked = each("add-password", &source, json!({ "password": "pw", "confirm": "pw" }));
    let locked = locked.to_str().unwrap();
    assert_eq!(run("open", json!({ "path": locked })).unwrap_err(), "This PDF is password-protected.");
    let thumbs_locked = run("thumbnails", json!({ "path": locked, "password": "pw" })).unwrap();
    assert_eq!(thumbs_locked["thumbnails"].as_array().unwrap().len(), 3);
    let saved = run("save", json!({ "path": locked, "password": "pw", "pages": [{ "page": 1 }] })).unwrap();
    assert_eq!(valid(Path::new(saved["path"].as_str().unwrap())), 1);

    assert_eq!(run("save", json!({ "path": path, "pages": [] })).unwrap_err(), "That would leave no pages.");
    assert!(run("save", json!({ "path": path, "pages": [{ "page": 9 }] })).is_err());
    assert!(run("open", json!({})).is_err());
    assert!(run("nope", json!({ "path": path })).is_err());
    run("close", json!({})).unwrap();
    assert!(!first.exists(), "thumbnails are removed");
}

#[test]
fn bad_files_are_reported_not_crashed_on() {
    let dir = folder();
    let good = linked(&dir, "g.pdf", true);
    let bytes = std::fs::read(&good).unwrap();
    let samples: Vec<(&str, Vec<u8>)> = vec![
        ("empty.pdf", Vec::new()),
        ("text.pdf", b"hello".to_vec()),
        ("header.pdf", b"%PDF-1.7\n".to_vec()),
        ("half.pdf", bytes[..bytes.len() / 2].to_vec()),
        ("noise.pdf", (0..5000u32).map(|i| (i * 7919 % 251) as u8).collect()),
    ];
    for (name, data) in samples {
        let path = dir.join(name);
        std::fs::write(&path, data).unwrap();
        // Whatever each does, it must come back with a result or a worded error.
        for (id, changes) in [
            ("split-pdf", json!({})),
            ("delete-pages", json!({ "pages": "1" })),
            ("crop-pdf", json!({})),
            ("page-numbers", json!({})),
            ("watermark", json!({})),
            ("remove-password", json!({})),
        ] {
            if let Err(message) = try_each(id, &path, changes) {
                assert!(!message.is_empty(), "{id} {name}");
            }
        }
        let _ = try_combine("merge-pdfs", &[path.clone(), good.clone()]);
    }
    for name in ["text.pdf", "empty.pdf"] {
        assert_eq!(try_each("split-pdf", &dir.join(name), json!({})).unwrap_err(), "Can't open this PDF.");
    }
    assert_eq!(try_each("split-pdf", &dir.join("missing.pdf"), json!({})).unwrap_err(), "Can't open this PDF.");
}

#[test]
fn watermark_pdf_is_the_text_only_watermark_for_pdfs() {
    let tool = toolshed_tools_pdf::tools().into_iter().find(|t| t.id == "watermark-pdf").unwrap();
    let toolshed_kit::Ui::Files(ui) = (tool.ui)() else { panic!("not a files page") };
    assert_eq!(ui.accepts, ["pdf"]);
    let default = |id: &str| ui.options.iter().find(|f| f.id == id).map(|f| serde_json::to_value(f).unwrap()["default"].clone()).unwrap();
    assert_eq!(default("text"), "CONFIDENTIAL");
    assert_eq!(default("position"), "diagonal");
    assert_eq!(default("size").as_f64(), Some(50.0));
    assert_eq!(default("opacity").as_f64(), Some(20.0));
    assert_eq!(default("color"), "dark");
    let dir = folder();
    let source = dir.join("one.pdf");
    let mut doc = Document::with_version("1.5");
    let tree = doc.new_object_id();
    let page = doc.add_object(dict(vec![("Type", "Page".into()), ("Parent", tree.into()), ("MediaBox", vec![0.into(), 0.into(), 612.into(), 792.into()].into())]));
    doc.objects.insert(tree, Object::Dictionary(dict(vec![("Type", "Pages".into()), ("Kids", vec![Object::Reference(page)].into()), ("Count", 1.into())])));
    let catalog = doc.add_object(dict(vec![("Type", "Catalog".into()), ("Pages", tree.into())]));
    doc.trailer.set("Root", catalog);
    doc.save(&source).unwrap();
    let out = each("watermark-pdf", &source, json!({ "text": "DRAFTMARK" }));
    assert_eq!(out.file_name().unwrap(), "one watermarked.pdf");
    assert!(text_of(&out, 1).contains("DRAFTMARK"));
    assert_eq!(try_each("watermark-pdf", &source, json!({ "text": "  " })).unwrap_err(), "Type the watermark text first.");
}

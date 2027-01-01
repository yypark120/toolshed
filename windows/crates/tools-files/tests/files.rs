//! The Windows counterpart of the file-tool checks in Tests/ToolChecks/main.swift.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use toolshed_kit::{json, paths, pkg, Ctx, Ui, Value};
use toolshed_tools_files::{archive, duplicates, organize, qr, rename, replace, tools};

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

fn ctx() -> Ctx {
    Ctx::silent()
}

fn call(id: &str, action: &str, args: Value) -> Result<Value, String> {
    let def = tools().into_iter().find(|t| t.id == id).unwrap();
    (def.call.unwrap())(&ctx(), action, &args).map_err(|e| e.message)
}

fn names(dir: &Path) -> BTreeSet<String> {
    std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect()
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap()
}

#[test]
fn registry() {
    let ids: Vec<&str> = tools().iter().map(|t| t.id).collect();
    assert_eq!(ids, ["qr-code", "batch-rename", "find-duplicates", "zip-unzip", "organize-downloads", "find-replace-files"]);
    for t in tools() {
        match (t.ui)() {
            Ui::Files(_) => assert!(t.each.is_some() || t.combine.is_some()),
            Ui::Custom(_) => assert!(t.call.is_some()),
            Ui::Text(_) => panic!("no text tools here"),
        }
    }
}

// MARK: QR Code

fn decode_qr(png_bytes: &[u8]) -> String {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(png_bytes));
    decoder.set_transformations(png::Transformations::EXPAND);
    let mut reader = decoder.read_info().unwrap();
    let mut buffer = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut buffer).unwrap();
    let (w, h) = (info.width as usize, info.height as usize);
    let mut image = rqrr::PreparedImage::prepare_from_greyscale(w, h, |x, y| buffer[y * w + x]);
    let grids = image.detect_grids();
    assert_eq!(grids.len(), 1, "one code in the picture");
    grids[0].decode().unwrap().1
}

#[test]
fn qr_code_renders_and_reads_back() {
    for (text, level) in [("https://example.com", "M"), ("WIFI:S:home;P:a\\;b;; héllo ✓", "H"), ("12345678901234567890", "L")] {
        let picture = qr::make(text, level).unwrap().unwrap();
        assert_eq!(picture.side, (picture.modules + 2 * qr::QUIET_ZONE) * qr::SCALE);
        assert_eq!(decode_qr(&picture.png().unwrap()), text);
    }
    assert!(qr::make("", "M").unwrap().is_none());
    assert!(qr::make(&"x".repeat(5000), "H").unwrap_err_message().contains("too much text"));

    // Higher correction needs at least as many modules.
    let low = qr::make(&"a".repeat(100), "L").unwrap().unwrap().modules;
    let max = qr::make(&"a".repeat(100), "H").unwrap().unwrap().modules;
    assert!(max > low);

    let scratch = Scratch::new();
    let rendered = call("qr-code", "render", json!({ "text": "hi", "correction": "Q" })).unwrap();
    assert_eq!(rendered["empty"], false);
    assert!(Path::new(rendered["path"].as_str().unwrap()).is_file());
    assert!(rendered["data_url"].as_str().unwrap().starts_with("data:image/png;base64,iVBOR"));
    assert_eq!(call("qr-code", "render", json!({ "text": "", "correction": "M" })).unwrap()["empty"], true);
    let target = scratch.path("code.png");
    call("qr-code", "save", json!({ "text": "saved", "correction": "M", "path": target })).unwrap();
    assert_eq!(decode_qr(&std::fs::read(&target).unwrap()), "saved");
    assert!(call("qr-code", "save", json!({ "text": "saved" })).is_err());
}

trait ErrMessage {
    fn unwrap_err_message(self) -> String;
}
impl<T> ErrMessage for toolshed_kit::Result<T> {
    fn unwrap_err_message(self) -> String {
        match self {
            Ok(_) => panic!("expected an error"),
            Err(e) => e.message,
        }
    }
}

/// Puts a picture on the real clipboard, so it only runs when asked for (`--ignored`).
#[test]
#[ignore = "replaces what is on the clipboard"]
fn qr_code_copy() {
    assert_eq!(call("qr-code", "copy", json!({ "text": "copied", "correction": "M" })).unwrap()["copied"], true);
}

// MARK: Batch Rename

fn run_rename(files: &[PathBuf], opts: Value) -> Vec<Result<PathBuf, String>> {
    let def = tools().into_iter().find(|t| t.id == "batch-rename").unwrap();
    let mut all = (def.ui)().default_opts();
    for (k, v) in opts.as_object().unwrap() {
        all[k] = v.clone();
    }
    let ctx = Ctx::new(|_| {}, |_, _| {}, Arc::new(AtomicBool::new(false)), files.to_vec());
    files.iter().map(|f| (def.each.unwrap())(&ctx, f, &all).map_err(|e| e.message)).collect()
}

#[test]
fn batch_rename_options() {
    let s = Scratch::new();
    let files: Vec<PathBuf> = ["IMG one.jpg", "IMG two.jpg"].iter().map(|n| s.write(n, n)).collect();
    // Defaults change nothing.
    let same = run_rename(&files, json!({}));
    assert_eq!(same[0].as_ref().unwrap(), &files[0]);
    let out = run_rename(&files, json!({ "numbering": true, "base_name": "Trip", "start": 7, "digits": 3, "prefix": "a-", "suffix": "-z", "case_style": "upper" }));
    assert_eq!(names(&s.0), BTreeSet::from(["a-TRIP 007-z.jpg".into(), "a-TRIP 008-z.jpg".into()]));
    assert_eq!(read(out[1].as_ref().unwrap()), "IMG two.jpg");

    let s = Scratch::new();
    let file = s.write("the LORD of the_rings 2nd.TXT", "x");
    let out = run_rename(std::slice::from_ref(&file), json!({ "find": "2nd", "replace": "3rd", "case_style": "title" }));
    assert_eq!(paths::name(out[0].as_ref().unwrap()), "The Lord Of The_rings 3rd.TXT");
}

#[test]
fn rename_never_overwrites_and_allows_case_changes() {
    let s = Scratch::new();
    let photo = s.write("Photo.JPG", "x");
    let lower = s.path("photo.JPG");
    rename::rename(&photo, &lower).unwrap();
    assert!(names(&s.0).contains("photo.JPG"));
    let other = s.write("other.JPG", "y");
    assert_eq!(rename::rename(&other, &lower).unwrap_err().message, "photo.JPG already exists.");
    assert_eq!(read(&lower), "x");
    assert_eq!(read(&other), "y");
}

#[test]
fn rename_refuses_names_windows_cannot_use() {
    for bad in ["a:b.txt", "a?.txt", "CON", "nul.txt", "Com1.log", "end.", "end ", "", "..."] {
        assert!(rename::invalid_reason(bad).is_some(), "{bad:?} should be refused");
    }
    for good in ["a.txt", "COM10", "console.txt", "ünïcode 名.txt", ".gitignore"] {
        assert!(rename::invalid_reason(good).is_none(), "{good:?} should be fine");
    }
    let s = Scratch::new();
    let file = s.write("a.txt", "x");
    let out = run_rename(std::slice::from_ref(&file), json!({ "prefix": "<" }));
    assert!(out[0].as_ref().unwrap_err().contains("can't contain"));
    assert!(file.is_file());
}

#[test]
fn rename_preview() {
    let s = Scratch::new();
    let a = s.write("a.txt", "1");
    let b = s.write("b.txt", "2");
    let c = s.write("c 1.txt", "3");
    let preview = call("batch-rename", "preview", json!({ "files": [a, b], "options": { "find": "b", "replace": "a" } })).unwrap();
    assert_eq!(preview["changes"], 1);
    assert_eq!(preview["rows"][1]["to"], "a.txt");
    assert!(preview["rows"][1]["error"].is_string(), "a name already in use is flagged");
    let preview = call("batch-rename", "preview", json!({ "files": [a, b, c], "options": { "numbering": true } })).unwrap();
    assert_eq!(preview["rows"][2]["to"], "03.txt");
    assert!(preview["rows"][0]["error"].is_null());
}

// MARK: Find Duplicates

#[test]
fn find_duplicates() {
    let s = Scratch::new();
    s.write("one.txt", "x");
    s.write("sub/copy.txt", "x");
    s.write("two.txt", "y");
    s.write("empty-a", "");
    s.write("empty-b", "");
    s.write(".hidden", "x");
    let (groups, scanned) = duplicates::find_duplicates(&ctx(), &s.0, &|_| {}).unwrap();
    assert_eq!(scanned, 3);
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].files.len(), 2);
    assert_eq!(duplicates::default_keep(&groups[0]), &s.path("one.txt"));

    let scan = call("find-duplicates", "scan", json!({ "folder": s.0 })).unwrap();
    assert_eq!(scan["sets"], 1);
    assert_eq!(scan["title"], "1 set of duplicates · 1 bytes reclaimable");
    assert!(call("find-duplicates", "scan", json!({ "folder": s.path("missing") })).is_err());
    let empty = Scratch::new();
    assert_eq!(call("find-duplicates", "scan", json!({ "folder": empty.0 })).unwrap()["message"], "No duplicates found.");
}

/// Large files are sampled at both ends first; a difference only in the middle must still tell them apart.
#[test]
fn find_duplicates_in_large_files() {
    let s = Scratch::new();
    let mut bytes = vec![0u8; 33 << 20];
    s.write("a", &bytes);
    s.write("b", &bytes);
    bytes[16 << 20] = 1;
    s.write("middle", &bytes);
    bytes[0] = 1;
    s.write("head", &bytes);
    let (groups, _) = duplicates::find_duplicates(&ctx(), &s.0, &|_| {}).unwrap();
    let found: Vec<BTreeSet<String>> = groups.iter().map(|g| g.files.iter().map(|f| paths::name(f)).collect()).collect();
    assert_eq!(found, vec![BTreeSet::from(["a".to_string(), "b".to_string()])]);
}

#[test]
fn duplicates_go_to_the_recycle_bin() {
    let s = Scratch::new();
    let keep = s.write("keep-me.toolshedtest", "same");
    let extra = s.write("extra.toolshedtest", "same");
    let result = call("find-duplicates", "trash", json!({ "groups": [{ "keep": keep, "files": [keep, extra] }] })).unwrap();
    assert_eq!(result["moved"], 1);
    assert_eq!(result["message"], "Moved 1 file to the Recycle Bin.");
    assert!(keep.is_file() && !extra.exists());
    // A set whose kept copy is gone is left alone.
    let lone = s.write("lone.toolshedtest", "same");
    let result = call("find-duplicates", "trash", json!({ "groups": [{ "keep": s.path("gone"), "files": [lone] }] })).unwrap();
    assert_eq!(result["moved"], 0);
    assert!(lone.is_file());
    // Take this test's file back out of the Recycle Bin.
    if let Ok(items) = trash::os_limited::list() {
        let ours: Vec<_> = items.into_iter().filter(|i| i.original_path().starts_with(&s.0) || paths::name(&i.original_path()) == "extra.toolshedtest").collect();
        let _ = trash::os_limited::purge_all(ours);
    }
}

// MARK: Zip & Unzip

fn zip(inputs: &[PathBuf]) -> Result<PathBuf, String> {
    archive::combine(&ctx(), inputs, &json!({})).map_err(|e| e.message)
}

fn unzip(input: &Path) -> Result<PathBuf, String> {
    archive::each(&ctx(), input, &json!({})).map_err(|e| e.message)
}

#[test]
fn zip_and_extract_a_folder() {
    let s = Scratch::new();
    s.write("zipme/one.txt", "x");
    s.write("zipme/two.txt", "y".repeat(100_000));
    s.write("zipme/naïve 名前/deep.txt", "z");
    s.write("zipme/.DS_Store", "junk");
    std::fs::create_dir_all(s.path("zipme/empty")).unwrap();
    let archive = zip(&[s.path("zipme")]).unwrap();
    assert_eq!(archive, s.path("zipme.zip"));
    let out = unzip(&archive).unwrap();
    assert_eq!(out, s.path("zipme 2"), "never lands on the original folder");
    assert_eq!(read(&out.join("zipme/two.txt")).len(), 100_000);
    assert_eq!(read(&out.join("zipme/naïve 名前/deep.txt")), "z");
    assert!(out.join("zipme/empty").is_dir());
    assert!(!out.join("zipme/.DS_Store").exists());
    let modified = |p: PathBuf| std::fs::metadata(p).unwrap().modified().unwrap();
    let drift = modified(s.path("zipme/one.txt")).duration_since(modified(out.join("zipme/one.txt"))).unwrap_or_default();
    assert!(drift.as_secs() <= 2, "dates survive to the zip format's 2 seconds");

    // Another program agrees it's a sound zip.
    if let Some(seven) = pkg::find("7zip") {
        assert!(std::process::Command::new(seven).arg("t").arg(&archive).output().unwrap().status.success());
    }
}

#[test]
fn zip_naming_and_grouping() {
    let s = Scratch::new();
    let a = s.write("report.v2.pdf", "a");
    let b = s.write("b.txt", "b");
    assert_eq!(zip(std::slice::from_ref(&a)).unwrap(), s.path("report.v2.zip"));
    assert_eq!(zip(std::slice::from_ref(&a)).unwrap(), s.path("report.v2 2.zip"));
    let both = zip(&[a.clone(), b.clone()]).unwrap();
    assert_eq!(both, s.path("Archive.zip"));
    let out = unzip(&both).unwrap();
    assert_eq!(names(&out), BTreeSet::from(["report.v2.pdf".into(), "b.txt".into()]));
    let elsewhere = s.write("other/c.txt", "c");
    assert_eq!(zip(&[a, elsewhere]).unwrap_err(), "To zip several items together, they need to be in the same folder.");
    // Several archives at once: one folder with a subfolder for each.
    let all = zip(&[s.path("report.v2.zip"), s.path("Archive.zip")]).unwrap();
    assert_eq!(all, s.path("Extracted"));
    assert_eq!(names(&all), BTreeSet::from(["report.v2".into(), "Archive".into()]));
}

/// The command line's separate `zip` and `unzip` actions.
#[test]
fn zip_action_can_be_chosen() {
    let s = Scratch::new();
    let text = s.write("a.txt", "a");
    let inner = zip(std::slice::from_ref(&text)).unwrap();
    let def = tools().into_iter().find(|t| t.id == "zip-unzip").unwrap();
    let each = |input: &Path, action: &str| (def.each.unwrap())(&ctx(), input, &json!({ "action": action })).map_err(|e| e.message);
    let combine = |inputs: &[PathBuf], action: &str| (def.combine.unwrap())(&ctx(), inputs, &json!({ "action": action })).map_err(|e| e.message);

    // "zip" zips archives too, one or several.
    let again = each(&inner, "zip").unwrap();
    assert_eq!(again, s.path("a 2.zip"));
    let both = combine(&[inner.clone(), again.clone()], "zip").unwrap();
    assert_eq!(both, s.path("Archive.zip"));
    assert_eq!(names(&each(&both, "extract").unwrap()), BTreeSet::from(["a.zip".into(), "a 2.zip".into()]));
    let single = combine(std::slice::from_ref(&inner), "zip").unwrap();
    assert_eq!(names(&each(&single, "extract").unwrap()), BTreeSet::from(["a.zip".into()]));

    // "extract" refuses anything that isn't an archive, before doing any work.
    let folder = s.path("folder.zip");
    std::fs::create_dir(&folder).unwrap();
    let before = names(&s.0);
    assert_eq!(each(&text, "extract").unwrap_err(), "Not an archive.");
    assert_eq!(each(&folder, "extract").unwrap_err(), "Not an archive.");
    assert_eq!(combine(&[inner.clone(), text.clone()], "extract").unwrap_err(), "Not an archive.");
    assert_eq!(names(&s.0), before);
    assert_eq!(names(&combine(&[inner.clone(), again], "extract").unwrap()), BTreeSet::from(["a".into(), "a 2".into()]));

    // Without the option nothing changes.
    assert!((def.each.unwrap())(&ctx(), &inner, &json!({})).unwrap().is_dir());
    assert!((def.each.unwrap())(&ctx(), &text, &json!({})).unwrap().extension().is_some_and(|e| e == "zip"));
}

#[test]
fn extract_tar_and_compressed_files() {
    use std::io::Write;
    let s = Scratch::new();
    let mut tar = tar::Builder::new(Vec::new());
    let mut header = tar::Header::new_gnu();
    header.set_size(5);
    header.set_mode(0o644);
    header.set_mtime(1_700_000_000);
    header.set_cksum();
    tar.append_data(&mut header, "dir/hello.txt", &b"hello"[..]).unwrap();
    let tar = tar.into_inner().unwrap();
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), Default::default());
    gz.write_all(&tar).unwrap();
    let mut bz = bzip2::write::BzEncoder::new(Vec::new(), Default::default());
    bz.write_all(&tar).unwrap();
    let mut xz = lzma_rust2::XzWriter::new(Vec::new(), lzma_rust2::XzOptions::default()).unwrap();
    xz.write_all(&tar).unwrap();
    for (name, bytes) in [("plain.tar", tar.clone()), ("a.tar.gz", gz.finish().unwrap()), ("b.tar.bz2", bz.finish().unwrap()), ("c.txz", xz.finish().unwrap())] {
        let out = unzip(&s.write(name, bytes)).unwrap();
        assert_eq!(read(&out.join("dir/hello.txt")), "hello", "{name}");
        assert_eq!(paths::name(&out), name.split('.').next().unwrap(), "{name}");
    }
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), Default::default());
    gz.write_all(b"just one file").unwrap();
    let out = unzip(&s.write("log.txt.gz", gz.finish().unwrap())).unwrap();
    assert_eq!(read(&out.join("log.txt")), "just one file");
}

#[test]
fn extraction_cannot_escape_and_failures_leave_nothing() {
    let s = Scratch::new();
    let mut writer = zip::ZipWriter::new(std::fs::File::create(s.path("evil.zip")).unwrap());
    writer.start_file("ok.txt", zip::write::SimpleFileOptions::default()).unwrap();
    writer.start_file("../escaped.txt", zip::write::SimpleFileOptions::default()).unwrap();
    writer.finish().unwrap();
    let error = unzip(&s.path("evil.zip")).unwrap_err();
    assert!(error.contains("escape"), "{error}");
    assert!(!s.path("escaped.txt").exists());
    assert!(!s.path("evil").exists(), "no half-extracted folder");

    assert!(archive::safe_relative("a/../../b").is_err());
    assert_eq!(archive::safe_relative("/etc/passwd").unwrap().unwrap(), PathBuf::from("etc/passwd"));
    assert_eq!(archive::safe_relative(r"C:\x\CON.txt").unwrap().unwrap(), PathBuf::from(r"C_\x\_CON.txt"));

    for name in ["broken.zip", "broken.tar.gz", "broken.7z", "broken.rar"] {
        let error = unzip(&s.write(name, "not an archive")).unwrap_err();
        assert!(error.starts_with("Couldn't extract"), "{name}: {error}");
        assert!(!s.path("broken").exists(), "{name}");
    }
}

#[test]
fn cancelling_leaves_nothing() {
    let s = Scratch::new();
    s.write("big/a.bin", vec![7u8; 2 << 20]);
    let cancelled = Ctx::new(|_| {}, |_, _| {}, Arc::new(AtomicBool::new(true)), Vec::new());
    assert!(archive::combine(&cancelled, &[s.path("big")], &json!({})).unwrap_err().cancelled);
    assert!(!s.path("big.zip").exists());
    let made = zip(&[s.path("big")]).unwrap();
    std::fs::remove_dir_all(s.path("big")).unwrap();
    assert!(archive::each(&cancelled, &made, &json!({})).unwrap_err().cancelled);
    assert!(!s.path("big").exists());
}

/// A file from the internet keeps its mark after extraction.
#[test]
fn download_mark_follows_the_files() {
    let s = Scratch::new();
    let a = s.write("a.txt", "a");
    let made = zip(&[a]).unwrap();
    std::fs::write(format!("{}:Zone.Identifier", made.display()), "[ZoneTransfer]\r\nZoneId=3\r\n").unwrap();
    let out = unzip(&made).unwrap();
    let zone = std::fs::read_to_string(format!("{}:Zone.Identifier", out.join("a.txt").display())).unwrap();
    assert!(zone.contains("ZoneId=3"));
}

#[test]
fn extract_iso_and_7z() {
    let s = Scratch::new();
    s.write("src/inner/ünï.txt", "content");
    let run = |program: &Path, args: &[&str]| {
        let out = std::process::Command::new(program).args(args).current_dir(&s.0).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    };
    // ISO, made by Windows' own tar.
    run(&archive::system_tar(), &["-cf", "disc.iso", "--format=iso9660", "--options", "joliet", "-C", "src", "inner"]);
    let out = unzip(&s.path("disc.iso")).unwrap();
    assert!(out.join("inner").is_dir(), "{:?}", names(&out));

    // 7z through tar.exe (the fallback when 7-Zip isn't installed).
    run(&archive::system_tar(), &["-cf", "tar-made.7z", "--format=7zip", "-C", "src", "inner"]);
    let dest = s.path("by-tar");
    std::fs::create_dir_all(&dest).unwrap();
    archive::with_tar(&ctx(), &s.path("tar-made.7z"), &dest).unwrap();
    assert_eq!(read(&dest.join("inner/ünï.txt")), "content");

    // zstd goes to tar.exe first.
    run(&archive::system_tar(), &["-cf", "z.tar.zst", "--zstd", "-C", "src", "inner"]);
    let out = unzip(&s.path("z.tar.zst")).unwrap();
    assert_eq!(read(&out.join("inner/ünï.txt")), "content");

    let Some(seven) = pkg::find("7zip") else {
        println!("skipped: 7-Zip isn't installed");
        return;
    };
    // 7z is read natively, names in any script included.
    s.write("src/inner/名前 ✓.txt", "unicode");
    run(&seven, &["a", "-bso0", "made.7z", "./src/inner"]);
    let out = unzip(&s.path("made.7z")).unwrap();
    assert_eq!(read(&out.join("inner/ünï.txt")), "content");
    assert_eq!(read(&out.join("inner/名前 ✓.txt")), "unicode");
    run(&seven, &["a", "-bso0", "-psecret", "-mhe=on", "locked.7z", "./src/inner"]);
    let error = unzip(&s.path("locked.7z")).unwrap_err();
    assert!(error.starts_with("Couldn't extract"), "{error}");
    assert!(!s.path("locked").exists());
    run(&seven, &["a", "-bso0", "-tzip", "-psecret", "locked2.zip", "./src/inner"]);
    let error = unzip(&s.path("locked2.zip")).unwrap_err();
    assert!(error.starts_with("Couldn't extract"), "{error}");
}

// MARK: Organize Downloads

fn downloads_sample() -> Scratch {
    let s = Scratch::new();
    for n in ["a.pdf", "b.png", "c.mp4", "d.zip", "e.txt", "f.py", "g.json", "h.exe", "i.crdownload", ".hidden"] {
        s.write(n, "x");
    }
    s.write("Existing/keep.pdf", "x");
    s
}

#[test]
fn organize_kinds() {
    assert_eq!(organize::kind("pdf"), "PDFs");
    assert_eq!(organize::kind("mp4"), "Videos");
    assert!(["swift", "py", "json", "yaml"].iter().all(|e| organize::kind(e) == "Code"));
    assert_eq!(organize::kind("txt"), "Documents");
    assert_eq!(organize::kind(""), "Other");
}

#[test]
fn organize_plans_moves_and_undoes() {
    let s = downloads_sample();
    let plan = call("organize-downloads", "plan", json!({ "folder": s.0, "mode": "type" })).unwrap();
    assert_eq!(plan["total"], 8, "hidden, unfinished and nested files are left alone");
    let groups: BTreeSet<String> = plan["groups"].as_array().unwrap().iter().map(|g| g["name"].as_str().unwrap().into()).collect();
    for name in ["PDFs", "Images", "Videos", "Documents", "Code", "Apps", "Archives & Installers"] {
        assert!(groups.contains(name), "{name} in {groups:?}");
    }
    // A file already in the target folder is never replaced.
    s.write("PDFs/a.pdf", "already here");
    let done = call("organize-downloads", "organize", json!({ "folder": s.0, "mode": "type" })).unwrap();
    assert_eq!(done["moved"], 8);
    assert_eq!(done["message"], "Moved 8 files.");
    assert_eq!(read(&s.path("PDFs/a.pdf")), "already here");
    assert!(s.path("PDFs/a 2.pdf").is_file());
    assert!(s.path("Existing/keep.pdf").is_file());
    let undone = call("organize-downloads", "undo", json!({})).unwrap();
    assert_eq!(undone["message"], "Put 8 files back.");
    assert!(s.path("a.pdf").is_file() && s.path("b.png").is_file());
    assert!(call("organize-downloads", "undo", json!({})).is_err());
}

#[test]
fn organize_by_month_and_website() {
    let s = Scratch::new();
    let a = s.write("a.bin", "x");
    let b = s.write("b.bin", "x");
    let c = s.write("c.bin", "x");
    std::fs::write(format!("{}:Zone.Identifier", a.display()), "[ZoneTransfer]\r\nZoneId=3\r\nReferrerUrl=https://example.org/page\r\nHostUrl=https://www.files.example.com:443/a.bin\r\n").unwrap();
    std::fs::write(format!("{}:Zone.Identifier", b.display()), "[ZoneTransfer]\r\nZoneId=3\r\nReferrerUrl=https://example.org/page\r\nHostUrl=blob:https://example.org/1234\r\n").unwrap();
    let plan = organize::make_plan(&s.0, organize::By::Website).unwrap();
    assert_eq!(plan, vec![(a, "files.example.com".to_string()), (b, "example.org".to_string()), (c, "Unknown source".to_string())]);
    assert_eq!(organize::source_from_zone("[ZoneTransfer]\nHostUrl=about:internet\n"), None);

    let month = organize::make_plan(&s.0, organize::By::Month).unwrap();
    assert_eq!(month[0].1, organize::month(std::time::SystemTime::now()));
    assert_eq!(month[0].1.len(), 7);
    assert!(organize::make_plan(&s.path("missing"), organize::By::Kind).is_err());
}

// MARK: Find & Replace in Files

fn query(find: &str, with: &str) -> replace::Query {
    replace::Query { find: find.into(), replace: with.into(), ..Default::default() }
}

#[test]
fn find_and_replace() {
    let s = Scratch::new();
    let a = s.write("replace/a.txt", "hello world\nHello again\nshellout");
    s.write("replace/sub/b.md", "nothing here");
    s.write("replace/c.bin", [104u8, 101, 108, 108, 111, 0, 1, 2]);
    s.write("replace/.hidden.txt", "hello");
    s.write("replace/node_modules/x.txt", "hello");
    let root = s.path("replace");
    let list = replace::text_files(&ctx(), &[root.clone()], &[], false).unwrap();
    assert_eq!(list.iter().map(|p| paths::name(p)).collect::<Vec<_>>(), ["a.txt", "b.md"], "skips binary, hidden and node_modules");
    assert_eq!(replace::text_files(&ctx(), &[root.clone()], &[" *.MD".into()], true).unwrap().len(), 1);

    let mut q = query("hello", "bye");
    q.whole_words = true;
    let found = replace::scan(&ctx(), &list, &q).unwrap();
    assert_eq!((found.len(), found[0].count), (1, 2));
    assert_eq!(found[0].samples[1], (2, "Hello again".into(), "bye again".into()));
    let backup = s.path("backup");
    assert_eq!(replace::apply(&ctx(), &found, &q, &backup).unwrap().changed, 1);
    assert_eq!(read(&a), "bye world\nbye again\nshellout");
    assert_eq!(replace::undo(&backup).unwrap(), 1);
    assert_eq!(read(&a), "hello world\nHello again\nshellout");
    assert!(!backup.exists());

    let m = s.write("replace/m.txt", "mail ann@x.com $5");
    let rx = replace::Query { regex: true, ..query(r"(\w+)@x\.com", "$1 at x \\$1") };
    let found = replace::scan(&ctx(), std::slice::from_ref(&m), &rx).unwrap();
    replace::apply(&ctx(), &found, &rx, &s.path("rx")).unwrap();
    assert_eq!(read(&m), "mail ann at x $1 $5");
    // Outside regex mode, everything is literal.
    let lit = query("$5", "$1\\");
    let found = replace::scan(&ctx(), std::slice::from_ref(&m), &lit).unwrap();
    replace::apply(&ctx(), &found, &lit, &s.path("lit")).unwrap();
    assert_eq!(read(&m), "mail ann at x $1 $1\\");
    let bad = replace::Query { regex: true, ..query("(", "") };
    assert_eq!(replace::Search::new(&bad).err().unwrap().message, "That isn't a valid regular expression.");
    // Backreferences and lookahead work, as they do on the Mac.
    let fancy = replace::Query { regex: true, ..query(r"(\w)\1(?=!)", "$1") };
    assert_eq!(replace::Search::new(&fancy).unwrap().replace("woo! zz.").unwrap().1, "wo! zz.");
}

#[test]
fn find_and_replace_keeps_encodings_and_line_endings() {
    let s = Scratch::new();
    let crlf = s.write("crlf.txt", "- one\r\n- two\r\n");
    let bom = s.write("bom.txt", "\u{feff}- three");
    let utf16: Vec<u8> = [0xff, 0xfe].into_iter().chain("- four\r\n- five".encode_utf16().flat_map(u16::to_le_bytes)).collect();
    let wide = s.write("wide.txt", &utf16);
    let q = replace::Query { regex: true, ..query("^- (\\w+)$", "* $1") };
    let files = replace::text_files(&ctx(), &[s.0.clone()], &[], false).unwrap();
    let found = replace::scan(&ctx(), &files, &q).unwrap();
    assert_eq!(found.iter().map(|m| m.count).sum::<usize>(), 5, "^ and $ match every line, CRLF included");
    assert_eq!(replace::apply(&ctx(), &found, &q, &s.path("backup")).unwrap().changed, 3);
    assert_eq!(read(&crlf), "* one\r\n* two\r\n");
    assert_eq!(std::fs::read(&bom).unwrap(), "\u{feff}* three".as_bytes());
    let bytes = std::fs::read(&wide).unwrap();
    assert_eq!(&bytes[..4], &[0xff, 0xfe, b'*', 0]);
    assert_eq!(replace::undo(&s.path("backup")).unwrap(), 3);
    assert_eq!(std::fs::read(&wide).unwrap(), utf16);
}

#[test]
fn a_partial_replace_can_be_undone() {
    let s = Scratch::new();
    let first = s.write("a.md", "- one\n- two");
    let second = s.write("z-locked/b.md", "- three");
    let q = replace::Query { regex: true, ..query("^- ", "* ") };
    let found = replace::scan(&ctx(), &[first.clone(), second.clone()], &q).unwrap();
    assert_eq!(found[0].count, 2);
    let mut perms = std::fs::metadata(&second).unwrap().permissions();
    perms.set_readonly(true);
    std::fs::set_permissions(&second, perms.clone()).unwrap();
    let applied = replace::apply(&ctx(), &found, &q, &s.path("backup")).unwrap();
    assert_eq!(applied.changed, 1);
    assert!(applied.error.as_deref().unwrap().contains("read-only"), "{:?}", applied.error);
    assert_eq!(replace::undo(&s.path("backup")).unwrap(), 1);
    assert_eq!(read(&first), "- one\n- two");
    assert_eq!(read(&second), "- three");
    #[allow(clippy::permissions_set_readonly_false)]
    perms.set_readonly(false);
    std::fs::set_permissions(&second, perms).unwrap();
}

#[test]
fn find_and_replace_actions() {
    let s = Scratch::new();
    let a = s.write("a.txt", "cat cat\ndog");
    s.write("b.log", "cat");
    assert!(call("find-replace-files", "apply", json!({})).is_err(), "nothing previewed yet");
    let preview = call("find-replace-files", "preview", json!({ "paths": [s.0], "find": "cat", "replace": "cow", "extensions": "txt, md" })).unwrap();
    assert_eq!(preview["title"], "2 matches in 1 of 1 files");
    assert_eq!(preview["files"][0]["samples"][0]["after"], "cow cow");
    let done = call("find-replace-files", "apply", json!({})).unwrap();
    assert_eq!(done["message"], "Changed 1 file. The originals are saved, so Undo can put them back.");
    assert_eq!(read(&a), "cow cow\ndog");
    assert_eq!(call("find-replace-files", "undo", json!({})).unwrap()["message"], "Restored 1 file.");
    assert_eq!(read(&a), "cat cat\ndog");
    assert!(call("find-replace-files", "undo", json!({})).is_err());
    let none = call("find-replace-files", "preview", json!({ "paths": [s.0], "find": "zebra" })).unwrap();
    assert_eq!(none["message"], "No matches in 2 text files.");
    assert!(call("find-replace-files", "preview", json!({ "paths": [s.0], "find": "" })).is_err());
}

/// A thread that has run another tool is already in a multithreaded COM apartment, where the
/// `trash` crate can't start the one it wants (`CoInitializeEx` fails with 0x80010106).
#[test]
fn duplicates_go_to_the_recycle_bin_after_another_com_call_on_the_thread() {
    use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};
    let s = Scratch::new();
    s.write("keep.txt", "same");
    s.write("extra.txt", "same");
    // SAFETY: initialises COM for this test's own thread.
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.ok().unwrap();
    let (keep, extra) = (s.path("keep.txt"), s.path("extra.txt"));
    let (moved, failed) = duplicates::trash_extras(&[(keep.clone(), vec![keep.clone(), extra.clone()])]);
    assert_eq!((moved, failed.len()), (1, 0));
    assert!(keep.is_file() && !extra.exists());
    // Only this test's own file is taken back out of the Recycle Bin.
    let folder = s.0.clone();
    std::thread::spawn(move || {
        let mine: Vec<_> = trash::os_limited::list().unwrap().into_iter().filter(|i| i.original_parent == folder).collect();
        assert_eq!(mine.len(), 1);
        trash::os_limited::purge_all(mine).unwrap();
    })
    .join()
    .unwrap();
}

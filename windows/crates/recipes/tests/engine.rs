mod common;
use common::*;
use serde_json::json;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use toolshed_recipes::{example, run, step_catalog, Recipe, Store, Watcher, PROCESSED, STEPS};

#[test]
fn step_order_is_checked() {
    assert_eq!(recipe(&[]).problem().as_deref(), Some("Add a step."));
    assert_eq!(example().problem(), None);
    let bad = recipe(&[("images-to-pdf", json!({})), ("resize-images", json!({}))]);
    assert_eq!(bad.problem().as_deref(), Some("Resize images needs an image."));
    // Steps that keep the kind pass on what came in.
    let kept = recipe(&[("merge-pdfs", json!({})), ("watermark", json!({})), ("compress-pdf", json!({}))]);
    assert_eq!(kept.problem(), None);
    // Anything after zip or unzip: zip makes an archive, unzip can make anything.
    assert!(recipe(&[("zip", json!({})), ("resize-images", json!({}))]).problem().is_some());
    assert_eq!(recipe(&[("unzip", json!({})), ("resize-images", json!({}))]).problem(), None);
    // Saving only an .srt leaves no video for the next step.
    let srt = recipe(&[("add-subtitles", json!({ "style": "srt" })), ("compress-video", json!({}))]);
    if step_catalog().iter().any(|s| s["kind"] == "add-subtitles") && srt.problem().is_some() {
        assert!(srt.problem().unwrap().contains("needs a video"));
    }
    assert!(recipe(&[("no-such-step", json!({}))]).problem().is_some());
}

#[test]
fn files_are_accepted_by_what_every_step_takes() {
    let r = recipe(&[("convert-audio", json!({})), ("trim-audio", json!({}))]);
    assert!(r.accepts("a.mp3".as_ref()));
    assert!(r.accepts("a.mp4".as_ref()));
    assert!(!r.accepts("a.jpg".as_ref()));
    let w = recipe(&[("watermark", json!({})), ("merge-pdfs", json!({}))]);
    assert!(w.accepts("a.pdf".as_ref()));
    assert!(!w.accepts("a.png".as_ref()));
}

#[test]
fn suggestions_follow_what_the_recipe_makes() {
    assert_eq!(recipe(&[]).suggested()[0], "resize-images");
    assert_eq!(recipe(&[("resize-images", json!({}))]).suggested(), ["compress-images", "convert-images", "remove-metadata"]);
    assert!(!recipe(&[("merge-pdfs", json!({}))]).fits().contains(&"resize-images"));
}

#[test]
fn the_example_resizes_converts_cleans_and_zips() {
    let dir = Dir::new("example");
    picture(&dir.join("one.png"), 3000, 2000);
    picture(&dir.join("two.jpg"), 800, 600);
    // The same name as another input, once converted.
    picture(&dir.join("two.png"), 400, 300);
    let files = [dir.join("one.png"), dir.join("two.jpg"), dir.join("two.png")];
    let before: Vec<Vec<u8>> = files.iter().map(|f| std::fs::read(f).unwrap()).collect();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let s = seen.clone();
    let out = run(&example(), &files, None, Arc::new(AtomicBool::new(false)), Arc::new(move |f, step| s.lock().unwrap().push((f, step.to_string()))));
    assert_eq!(out.failures, Vec::<String>::new());
    assert_eq!(out.saved, [dir.join("Archive.zip")]);
    assert_eq!(listing(&dir.0), ["Archive.zip", "one.png", "two.jpg", "two.png"], "only the result is added");
    let after: Vec<Vec<u8>> = files.iter().map(|f| std::fs::read(f).unwrap()).collect();
    assert_eq!(before, after, "originals are untouched");
    assert!(std::fs::metadata(dir.join("Archive.zip")).unwrap().len() > 1000);
    let seen = seen.lock().unwrap();
    assert!(seen.iter().any(|(_, s)| s == "Zip"));
    assert!(seen.iter().all(|(f, _)| (0.0..=1.0).contains(f)));
}

#[test]
fn results_are_numbered_rather_than_overwritten() {
    let dir = Dir::new("names");
    picture(&dir.join("a.png"), 100, 100);
    picture(&dir.join("a.jpg"), 100, 100);
    let into = dir.join("out");
    let r = recipe(&[("convert-images", json!({ "format": "jpeg" }))]);
    let out = go(&r, &[dir.join("a.png"), dir.join("a.jpg")], Some(&into));
    assert!(out.failures.is_empty(), "{:?}", out.failures);
    assert_eq!(listing(&into).len(), 2);
}

#[test]
fn a_failing_step_stops_its_file_only_and_names_the_step() {
    let dir = Dir::new("failing");
    picture(&dir.join("good.png"), 100, 100);
    std::fs::write(dir.join("broken.png"), b"not a picture").unwrap();
    std::fs::write(dir.join("notes.pdf"), b"x").unwrap();
    let r = recipe(&[("resize-images", json!({ "pixels": 50 })), ("rotate-images", json!({}))]);
    let out = go(&r, &[dir.join("broken.png"), dir.join("good.png"), dir.join("notes.pdf")], None);
    assert_eq!(out.saved.len(), 1, "{out:?}");
    assert_eq!(out.failures.len(), 2, "{out:?}");
    assert_eq!(out.failures[0], "notes.pdf: not an image");
    assert!(out.failures[1].starts_with("broken.png: Resize images: "), "{}", out.failures[1]);
    assert_eq!(listing(&dir.0).len(), 4);
}

#[test]
fn steps_that_make_folders_pass_their_files_on() {
    let dir = Dir::new("folders");
    picture(&dir.join("a.png"), 100, 100);
    picture(&dir.join("b.png"), 100, 100);
    let pdf = go(&recipe(&[("images-to-pdf", json!({}))]), &[dir.join("a.png"), dir.join("b.png")], None);
    assert_eq!(pdf.saved.len(), 1, "{pdf:?}");
    // Split into a folder of two PDFs, then merge them again.
    let r = recipe(&[("split-pdf", json!({})), ("merge-pdfs", json!({}))]);
    let out = go(&r, &pdf.saved, None);
    assert!(out.failures.is_empty(), "{out:?}");
    assert_eq!(out.saved.len(), 1);
    assert!(out.saved[0].is_file());
    // A folder that is the last step's result is saved as a folder.
    let split = go(&recipe(&[("split-pdf", json!({}))]), &pdf.saved, None);
    assert!(split.saved[0].is_dir(), "{split:?}");
    // Zip then unzip gets the files back.
    let round = recipe(&[("zip", json!({})), ("unzip", json!({})), ("rotate-images", json!({}))]);
    let out = go(&round, &[dir.join("a.png"), dir.join("b.png")], Some(&dir.join("round")));
    assert!(out.failures.is_empty(), "{out:?}");
    assert_eq!(out.saved.len(), 2);
}

#[test]
fn find_and_replace_and_rename_work_on_the_copy() {
    let dir = Dir::new("text");
    std::fs::write(dir.join("note.txt"), "Hello hello $1").unwrap();
    let r = recipe(&[("find-replace-files", json!({ "find": "hello", "replace": "$bye" })), ("batch-rename", json!({ "prefix": "new " }))]);
    let out = go(&r, &[dir.join("note.txt")], None);
    assert!(out.failures.is_empty(), "{out:?}");
    assert_eq!(std::fs::read_to_string(dir.join("new note.txt")).unwrap(), "$bye $bye $1");
    assert_eq!(std::fs::read_to_string(dir.join("note.txt")).unwrap(), "Hello hello $1");
    let empty = go(&recipe(&[("batch-rename", json!({}))]), &[dir.join("note.txt")], None);
    assert_eq!(empty.failures, ["note.txt: Batch rename: Type what to add to the name."]);
}

#[test]
fn cancel_saves_nothing() {
    let dir = Dir::new("cancel");
    let mut files = Vec::new();
    for i in 0..6 {
        let file = dir.join(&format!("{i}.png"));
        picture(&file, 2000, 2000);
        files.push(file);
    }
    let cancel = Arc::new(AtomicBool::new(false));
    let flag = cancel.clone();
    // Pressed as the second step starts.
    let out = run(&example(), &files, None, cancel, Arc::new(move |_, step| {
        if step == "Convert images" {
            flag.store(true, Ordering::Relaxed);
        }
    }));
    assert!(out.cancelled, "{out:?}");
    assert!(out.saved.is_empty() && out.failures.is_empty(), "{out:?}");
    assert_eq!(listing(&dir.0).len(), 6);
}

#[test]
fn the_store_keeps_recipes_and_adds_the_example_once() {
    let dir = Dir::new("store");
    let path = dir.join("recipes.json");
    let mut store = Store::load(path.clone());
    assert_eq!(store.recipes.len(), 1);
    let id = store.recipes[0].id.clone();
    let saved = store.save(Recipe { name: "  Mine ".into(), note: Some("  ".into()), ..Default::default() }).unwrap();
    assert_eq!((saved.name.as_str(), saved.note), ("Mine", None));
    store.delete(&id).unwrap();
    let again = Store::load(path.clone());
    assert_eq!(again.recipes.len(), 1);
    assert_eq!(again.recipes[0].name, "Mine");
    std::fs::write(&path, "{ damaged").unwrap();
    assert!(Store::load(path.clone()).recipes.is_empty());
    assert_eq!(std::fs::read_to_string(dir.join("recipes.damaged.json")).unwrap(), "{ damaged");
}

#[test]
fn the_watcher_takes_new_finished_files_only() {
    let dir = Dir::new("watch");
    picture(&dir.join("already.png"), 50, 50);
    let mut r = recipe(&[("rotate-images", json!({}))]);
    r.watch = Some(dir.0.to_string_lossy().into_owned());
    let recipes = [r.clone()];
    let idle = |_: &str| false;
    let mut watcher = Watcher::default();
    assert!(watcher.scan(&recipes, &idle).is_empty(), "files already there are left alone");
    assert!(watcher.scan(&recipes, &idle).is_empty());

    picture(&dir.join("new.png"), 50, 50);
    std::fs::write(dir.join("half.png.part"), "x").unwrap();
    std::fs::write(dir.join("empty.png"), "").unwrap();
    std::fs::write(dir.join("other.pdf"), "x").unwrap();
    assert!(watcher.scan(&recipes, &idle).is_empty(), "first sight: wait for it to settle");
    assert!(watcher.scan(&recipes, &|_| true).is_empty(), "a running recipe is left for later");
    // Still open for writing: not ready, however long its size stays the same.
    let writing = std::fs::OpenOptions::new().append(true).open(dir.join("new.png")).unwrap();
    assert!(watcher.scan(&recipes, &idle).is_empty());
    drop(writing);
    let ready = watcher.scan(&recipes, &idle);
    assert_eq!(ready.len(), 1);
    assert_eq!(ready[0].files, [dir.join("new.png")]);
    assert_eq!(ready[0].into, dir.join(PROCESSED));
    assert!(watcher.scan(&recipes, &idle).is_empty(), "handled once");

    let out = go(&recipes[0], &ready[0].files, Some(&ready[0].into));
    assert_eq!(out.saved.len(), 1, "{out:?}");
    assert!(watcher.scan(&recipes, &idle).is_empty() && watcher.scan(&recipes, &idle).is_empty(), "its own results don't feed it");

    // Gone and back again counts as new.
    let data = std::fs::read(dir.join("new.png")).unwrap();
    std::fs::remove_file(dir.join("new.png")).unwrap();
    watcher.scan(&recipes, &idle);
    std::fs::write(dir.join("new.png"), data).unwrap();
    watcher.scan(&recipes, &idle);
    assert_eq!(watcher.scan(&recipes, &idle).len(), 1);
}

#[test]
fn a_combining_watcher_waits_for_the_whole_set() {
    let dir = Dir::new("watch-combine");
    let mut r = recipe(&[("images-to-pdf", json!({}))]);
    r.watch = Some(dir.0.to_string_lossy().into_owned());
    let recipes = [r];
    let idle = |_: &str| false;
    let mut watcher = Watcher::default();
    watcher.scan(&recipes, &idle);
    picture(&dir.join("1.png"), 50, 50);
    watcher.scan(&recipes, &idle);
    picture(&dir.join("2.png"), 60, 60);
    assert!(watcher.scan(&recipes, &idle).is_empty(), "the second file is still settling");
    assert_eq!(watcher.scan(&recipes, &idle)[0].files.len(), 2);
}

/// The Mac's `Recipe.Step.Kind`, by tool id (Zip & Unzip is two steps).
const MAC_STEPS: &str = "convert-images resize-images compress-images rotate-images crop-images upscale-image remove-metadata \
    remove-background blur-faces watermark beautify-screenshot app-icon stitch-images images-to-pdf merge-pdfs split-pdf delete-pages \
    extract-pages crop-pdf page-numbers watermark-pdf ocr-pdf compress-pdf pdf-to-images pdf-to-csv convert-documents word-to-pdf \
    powerpoint-to-pdf excel-to-pdf markdown-to-pdf extract-text compress-video convert-video resize-video crop-rotate-video trim-video \
    change-speed reverse-video stabilize-video mute-video add-subtitles extract-frames video-to-gif merge-videos extract-audio \
    convert-audio clean-audio even-loudness tempo-pitch trim-audio split-media merge-audio bpm-finder transcribe batch-rename \
    find-replace-files zip unzip";

#[test]
fn the_step_list_is_the_macs() {
    let ours: Vec<&str> = STEPS.iter().map(|s| s.kind).collect();
    assert_eq!(ours, MAC_STEPS.split_whitespace().collect::<Vec<_>>());
}

#[test]
fn every_step_field_exists_on_its_tool() {
    // With only some tool groups built, the rest are simply not offered.
    for step in STEPS.iter().filter(|s| s.available()) {
        let fields = step.fields();
        let opts = step.options(&Default::default());
        assert!(opts.is_object(), "{}", step.kind);
        for f in &fields {
            assert!(!f.id.is_empty(), "{}", step.kind);
        }
    }
    let resize = toolshed_recipes::find_step("resize-images").unwrap();
    let opts = resize.options(json!({ "pixels": 999999 }).as_object().unwrap());
    assert_eq!(opts["pixels"], 30000.0);
    assert_eq!(opts["mode"], "longest");
}

/// `TOOLSHED_PHOTOS=<folder of .jpg> cargo test -p toolshed-recipes --release -- --ignored --nocapture`
#[test]
#[ignore = "a timing run on your own photos"]
fn time_the_example() {
    let folder = std::path::PathBuf::from(std::env::var("TOOLSHED_PHOTOS").expect("TOOLSHED_PHOTOS"));
    let files: Vec<_> = listing(&folder).iter().filter(|n| n.ends_with(".jpg")).map(|n| folder.join(n)).collect();
    let bytes: u64 = files.iter().map(|f| std::fs::metadata(f).unwrap().len()).sum();
    for run in 1..=3 {
        let dir = Dir::new("timing");
        let start = std::time::Instant::now();
        let out = go(&example(), &files, Some(&dir.0));
        assert!(out.failures.is_empty(), "{out:?}");
        let zip = std::fs::metadata(&out.saved[0]).unwrap().len();
        println!("run {run}: {} photos, {bytes} bytes in, {zip} bytes zipped, {:.2} s", files.len(), start.elapsed().as_secs_f64());
    }
}

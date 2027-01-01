//! Its own test program, so the temp folder it watches holds nothing but these runs' scratch.
mod common;
use common::*;
use serde_json::json;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

#[test]
fn nothing_is_left_in_temp() {
    let dir = Dir::new("cleanup");
    let temp = dir.join("temp");
    std::fs::create_dir_all(&temp).unwrap();
    std::env::set_var("TMP", &temp);
    std::env::set_var("TEMP", &temp);
    picture(&dir.join("a.png"), 100, 100);
    std::fs::write(dir.join("bad.png"), "x").unwrap();
    let scratch = temp.join("toolshed");
    let r = recipe(&[("resize-images", json!({})), ("zip", json!({}))]);
    assert_eq!(go(&r, &[dir.join("a.png")], None).saved.len(), 1);
    assert!(scratch.exists() && listing(&scratch).is_empty(), "after success");
    assert_eq!(go(&r, &[dir.join("bad.png")], None).failures.len(), 1);
    assert!(listing(&scratch).is_empty(), "after a failure");
    // Cancelled part way, with files already in the scratch folder.
    let cancel = Arc::new(AtomicBool::new(false));
    let flag = cancel.clone();
    let out = toolshed_recipes::run(&r, &[dir.join("a.png")], None, cancel, Arc::new(move |_, step| {
        if step == "Zip" {
            flag.store(true, std::sync::atomic::Ordering::Relaxed);
        }
    }));
    assert!(out.cancelled, "{out:?}");
    assert!(listing(&scratch).is_empty(), "after cancel");
}

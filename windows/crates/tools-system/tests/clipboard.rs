//! Clipboard History's own logic, with its file in a temp folder. The real clipboard is not
//! touched here; `clipboard_private.rs` tests the listener on a clipboard of its own.

mod common;
use common::{call, ok, scratch};
use toolshed_kit::json;
use toolshed_tools_system::{clipboard, testing};

#[test]
fn history_records_pins_searches_and_keeps_secrets_out() {
    let data = scratch("clipboard");
    std::env::set_var("TOOLSHED_DATA_DIR", &data);
    // Pausing first keeps whatever the person copies while this runs out of the test.
    ok("clipboard-history", "pause", json!({ "paused": true }));
    assert!(!testing::record_clip("while paused"));
    ok("clipboard-history", "pause", json!({ "paused": false }));

    assert!(testing::record_clip("alpha test clip"));
    assert!(testing::record_clip("Bravo TEST clip"));
    assert!(testing::record_clip("alpha test clip"), "copied again: moves to the top, not duplicated");
    assert!(!testing::record_clip("  \r\n "));
    let list = ok("clipboard-history", "list", json!({ "search": "test clip" }));
    assert_eq!(list["matching"], json!(2));
    assert_eq!(list["items"][0]["text"], json!("alpha test clip"));
    assert_eq!(ok("clipboard-history", "list", json!({ "search": "bravo" }))["matching"], json!(1));

    let bravo = clipboard::recent(50).into_iter().find(|c| c.text.starts_with("Bravo")).unwrap().id;
    ok("clipboard-history", "pin", json!({ "id": bravo }));
    assert_eq!(clipboard::recent(1)[0].text, "Bravo TEST clip", "pinned first");
    for i in 0..320 {
        testing::record_clip(&format!("filler {i}"));
    }
    let all = ok("clipboard-history", "list", json!({ "limit": 1000 }));
    assert_eq!(all["total"], json!(301), "300 recent plus the pinned one");
    ok("clipboard-history", "clear", json!({}));
    assert_eq!(clipboard::recent(50).len(), 1);

    // Sealed on disk: the text isn't readable in the file.
    let bytes = std::fs::read(data.join("clipboard.dat")).unwrap();
    assert!(!bytes.windows(5).any(|w| w == b"Bravo"));

    // Menu titles, including the inputs that stall a naive version.
    assert_eq!(clipboard::preview("\n\n  hello world  \nsecond"), "hello world");
    assert_eq!(clipboard::preview(&"x".repeat(5_000_000)), "x".repeat(47) + "…");
    assert_eq!(clipboard::preview("\n\n\n"), "\n\n\n");
    assert_eq!(clipboard::preview(&("short".to_string() + &" ".repeat(100))), "short");
    assert_eq!(clipboard::preview(&"é😀".repeat(40)).chars().count(), 48);

    ok("clipboard-history", "delete", json!({ "id": bravo }));
    assert!(clipboard::recent(50).iter().all(|c| c.id != bravo));
    assert!(!clipboard::copy(&bravo));
    assert!(call("clipboard-history", "copy", json!({ "id": bravo })).is_err());
    assert!(call("clipboard-history", "nonsense", json!({})).is_err());
    let _ = std::fs::remove_dir_all(data);
}

//! Tools that work on files, and the parts that need no Windows state: on temp folders only.

mod common;
use common::{call, ok, scratch, tool};
use std::io::{BufRead, BufReader, Read, Write};
use std::sync::{Arc, Mutex};
use toolshed_kit::{json, Ctx, Value};
use toolshed_tools_system::testing;

#[test]
fn storage_explorer_sizes_folders_and_guards_the_important_ones() {
    let root = scratch("storage");
    std::fs::create_dir_all(root.join("big").join("deeper").join("deepest")).unwrap();
    std::fs::create_dir_all(root.join("small")).unwrap();
    std::fs::write(root.join("big").join("a.bin"), vec![1u8; 3 << 20]).unwrap();
    std::fs::write(root.join("big").join("deeper").join("deepest").join("b.bin"), vec![2u8; 2 << 20]).unwrap();
    std::fs::write(root.join("small").join("c.bin"), vec![3u8; 1 << 20]).unwrap();
    std::fs::write(root.join("café 日本.txt"), vec![4u8; 200_000]).unwrap();

    let out = ok("storage-explorer", "scan", json!({ "path": root }));
    let entries = out["entries"].as_array().unwrap();
    let names: Vec<&str> = entries.iter().map(|e| e["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["big", "small", "café 日本.txt"]);
    assert_eq!(entries[0]["logical"], json!(5u64 << 20));
    assert_eq!(entries[0]["files"], json!(2));
    assert!(entries[0]["size"].as_u64().unwrap() >= 5 << 20);
    assert_eq!(out["files"], json!(4));
    assert!(out["disk"]["free"].as_u64().unwrap() > 0);

    // A level down was measured on the way.
    let inner = ok("storage-explorer", "scan", json!({ "path": root.join("big") }));
    assert_eq!(inner["cached"], json!(true));
    assert_eq!(inner["total_logical"], json!(5u64 << 20));

    // A junction back to the root must not loop or be counted twice.
    let link = root.join("small").join("loop");
    let made = std::process::Command::new("cmd").args(["/C", "mklink", "/J"]).arg(&link).arg(&root).output().is_ok_and(|o| o.status.success());
    if made {
        let again = ok("storage-explorer", "scan", json!({ "path": root, "refresh": true }));
        assert_eq!(again["total_logical"], json!((6u64 << 20) + 200_000));
        std::fs::remove_dir(&link).unwrap();
    } else {
        println!("SKIP: couldn't make a junction");
    }

    // Move to the Recycle Bin: a file of our own.
    ok("storage-explorer", "trash", json!({ "path": root.join("café 日本.txt") }));
    // Take our own file back out of the Recycle Bin.
    if let Ok(binned) = trash::os_limited::list() {
        let ours: Vec<_> = binned.into_iter().filter(|i| i.original_path().starts_with(&root)).collect();
        assert_eq!(ours.len(), 1, "it should be in the Recycle Bin");
        let _ = trash::os_limited::purge_all(ours);
    }
    assert!(!root.join("café 日本.txt").exists());
    let after = ok("storage-explorer", "scan", json!({ "path": root }));
    assert_eq!(after["entries"].as_array().unwrap().len(), 2);

    for path in ["C:\\", "C:\\Windows", "C:\\Windows\\System32", &std::env::var("USERPROFILE").unwrap(), &std::env::var("APPDATA").unwrap()] {
        assert!(call("storage-explorer", "trash", json!({ "path": path })).is_err(), "{path}");
    }
    assert!(call("storage-explorer", "scan", json!({ "path": root.join("nothing") })).is_err());
    let _ = std::fs::remove_dir_all(root);
}

/// `cargo test -p toolshed-tools-system storage_speed -- --ignored --nocapture`
#[test]
#[ignore = "measures the real user folder"]
fn storage_speed() {
    let path = std::env::var("TOOLSHED_SCAN").unwrap_or_else(|_| std::env::var("USERPROFILE").unwrap());
    let start = std::time::Instant::now();
    let out = ok("storage-explorer", "scan", json!({ "path": path, "refresh": true }));
    println!("parallel: {} files, {} bytes on disk in {:?}", out["files"], out["total"], start.elapsed());

    // The Mac's approach (one thread, asking each file for its size) for comparison.
    fn walk(dir: &std::path::Path, files: &mut u64, bytes: &mut u64) {
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let Ok(kind) = entry.file_type() else { continue };
            if kind.is_dir() {
                walk(&entry.path(), files, bytes);
            } else if kind.is_file() {
                *files += 1;
                *bytes += std::fs::metadata(entry.path()).map(|m| m.len()).unwrap_or(0);
            }
        }
    }
    let start = std::time::Instant::now();
    let (mut files, mut bytes) = (0, 0);
    walk(std::path::Path::new(&path), &mut files, &mut bytes);
    println!("one thread: {files} files, {bytes} bytes in {:?}", start.elapsed());
}

#[test]
fn disk_speed_measures_and_leaves_nothing_behind() {
    let dir = scratch("disk");
    let (write, read) = testing::measure_disk(&Ctx::silent(), &dir, 64 << 20).unwrap();
    println!("write {write:.0} MB/s, read {read:.0} MB/s (64 MB)");
    assert!(write > 1.0 && read > 1.0);
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0, "the test file was left behind");

    let cancelled = Ctx::new(|_| {}, |_, _| {}, Arc::new(std::sync::atomic::AtomicBool::new(true)), Vec::new());
    assert!(testing::measure_disk(&cancelled, &dir, 64 << 20).unwrap_err().cancelled);
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
    assert!(testing::measure_disk(&Ctx::silent(), &dir.join("missing"), 8 << 20).is_err());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn unblock_removes_the_mark_of_the_web() {
    let dir = scratch("unblock");
    let sub = dir.join("unzipped").join("inner");
    std::fs::create_dir_all(&sub).unwrap();
    let mark = |p: &std::path::Path| {
        std::fs::write(p, "content").unwrap();
        std::fs::write(format!("{}:Zone.Identifier", p.display()), "[ZoneTransfer]\r\nZoneId=3\r\n").unwrap();
    };
    let one = dir.join("setup 100%.exe");
    let read_only = dir.join("manual.chm");
    let nested = [dir.join("unzipped").join("run.ps1"), sub.join("lib.dll")];
    mark(&one);
    mark(&read_only);
    nested.iter().for_each(|p| mark(p));
    std::fs::write(sub.join("clean.txt"), "never blocked").unwrap();
    let mut permissions = std::fs::metadata(&read_only).unwrap().permissions();
    permissions.set_readonly(true);
    std::fs::set_permissions(&read_only, permissions.clone()).unwrap();

    let each = tool("fix-damaged-app").each.unwrap();
    for file in [&one, &read_only] {
        assert!(testing::is_blocked(file));
        assert_eq!(&each(&Ctx::silent(), file, &json!({})).unwrap(), file);
        assert!(!testing::is_blocked(file));
        assert_eq!(std::fs::read_to_string(file).unwrap(), "content");
    }
    assert!(std::fs::metadata(&read_only).unwrap().permissions().readonly(), "read-only is put back");
    each(&Ctx::silent(), &dir.join("unzipped"), &json!({})).unwrap();
    assert!(nested.iter().all(|p| !testing::is_blocked(p)));
    // A second run on a clean file is fine; a missing one is an error.
    each(&Ctx::silent(), &one, &json!({})).unwrap();
    assert!(each(&Ctx::silent(), &dir.join("gone.exe"), &json!({})).is_err());

    #[allow(clippy::permissions_set_readonly_false)]
    permissions.set_readonly(false);
    std::fs::set_permissions(&read_only, permissions).unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn wifi_profiles_and_qr_codes() {
    assert_eq!(testing::wifi_escape("a;b:c"), r"a\;b\:c");
    assert_eq!(testing::wifi_escape(r#"q"\,"#), r#"q\"\\\,"#);
    let xml = r#"<WLANProfile><name>Home &amp; Office 2</name><SSIDConfig><SSID><hex>00</hex><name>Home &amp; Office</name></SSID><nonBroadcast>true</nonBroadcast></SSIDConfig>
        <MSM><security><authEncryption><authentication>WPA2PSK</authentication></authEncryption>
        <sharedKey><keyType>passPhrase</keyType><protected>false</protected><keyMaterial>p&lt;a;s&#x73;</keyMaterial></sharedKey></security></MSM></WLANProfile>"#;
    let profile = testing::parse_profile(xml);
    assert_eq!(profile.ssid, "Home & Office");
    assert_eq!(profile.password.as_deref(), Some("p<a;ss"));
    assert!(profile.hidden && !profile.encrypted);
    assert_eq!(testing::qr_text(&profile), r"WIFI:T:WPA;S:Home & Office;P:p<a\;ss;H:true;;");
    let open = testing::parse_profile("<SSIDConfig><SSID><name>Cafe</name></SSID></SSIDConfig><authentication>open</authentication>");
    assert_eq!(testing::qr_text(&open), "WIFI:T:nopass;S:Cafe;;");
    let sealed = testing::parse_profile("<authentication>WPA2PSK</authentication><protected>true</protected><keyMaterial>0100ABCD</keyMaterial>");
    assert!(sealed.encrypted && sealed.password.is_none());
    let png = testing::qr_png(&testing::qr_text(&profile), 8).unwrap();
    assert_eq!(&png[1..4], b"PNG");
    assert!(testing::qr_png(&"x".repeat(5000), 8).is_err());
}

#[test]
fn input_rules_without_touching_input() {
    // A touch just before a new scroll: the touchpad. A long-ago touch: the mouse wheel.
    assert!(testing::from_touchpad(10_000, 5_000, 9_900, false));
    assert!(!testing::from_touchpad(10_000, 5_000, 9_000, true));
    assert!(!testing::from_touchpad(10_000, 5_000, 0, false));
    // Within a scroll the source doesn't change (a touchpad coasting after fingers lift).
    assert!(testing::from_touchpad(10_000, 9_950, 0, true));
    assert!(!testing::from_touchpad(10_000, 9_950, 9_990, false));

    // The lock's timer, with no hooks installed.
    testing::lock_input(2, true, false).unwrap();
    assert_eq!(testing::locked_for(), Some(2));
    assert_eq!(ok("clean-keyboard", "status", json!({}))["locked"], json!(true));
    std::thread::sleep(std::time::Duration::from_millis(2500));
    assert_eq!(testing::locked_for(), None, "it must unlock by itself");
    testing::lock_input(60, false, false).unwrap();
    assert_eq!(ok("clean-keyboard", "unlock", json!({}))["locked"], json!(false));
    assert!(!testing::reverse_running());
}

/// A stand-in for the speed test server on this PC.
fn local_server() -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            std::thread::spawn(move || {
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut out = stream;
                loop {
                    let mut request = String::new();
                    if reader.read_line(&mut request).unwrap_or(0) == 0 {
                        return;
                    }
                    let mut length = 0u64;
                    loop {
                        let mut header = String::new();
                        if reader.read_line(&mut header).unwrap_or(0) == 0 {
                            return;
                        }
                        if header.trim().is_empty() {
                            break;
                        }
                        if let Some(v) = header.to_ascii_lowercase().strip_prefix("content-length:") {
                            length = v.trim().parse().unwrap_or(0);
                        }
                    }
                    if std::io::copy(&mut reader.by_ref().take(length), &mut std::io::sink()).unwrap_or(0) != length {
                        return;
                    }
                    let mut size: u64 = request.split("bytes=").nth(1).and_then(|s| s.split(' ').next()).and_then(|s| s.parse().ok()).unwrap_or(0);
                    let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {size}\r\ncolo: LOC\r\n\r\n");
                    if out.write_all(head.as_bytes()).is_err() {
                        return;
                    }
                    let chunk = [0u8; 64 * 1024];
                    while size > 0 {
                        let n = size.min(chunk.len() as u64);
                        if out.write_all(&chunk[..n as usize]).is_err() {
                            return;
                        }
                        size -= n;
                    }
                }
            });
        }
    });
    address
}

#[test]
fn speed_test_measures_both_directions_against_a_local_server() {
    let server = local_server();
    let events: Arc<Mutex<Vec<Value>>> = Arc::default();
    let seen = events.clone();
    let ctx = Ctx::new(|_| {}, move |_, v| seen.lock().unwrap().push(v), Arc::default(), Vec::new());
    let result = testing::run_speed_test(&ctx, &server, 2).unwrap();
    println!("{result:?}");
    assert!(result.down_mbps > 10.0 && result.up_mbps > 10.0);
    assert!(result.latency_ms > 0.0 && result.rpm > 0.0);
    assert_eq!(result.server, "LOC");
    let events = events.lock().unwrap();
    for phase in ["latency", "download", "upload"] {
        assert!(events.iter().any(|e| e["phase"] == json!(phase)), "{phase}");
    }
    assert!(testing::run_speed_test(&Ctx::silent(), "http://127.0.0.1:9", 1).is_err());
}

/// The real thing; uses a few hundred megabytes. `-- --ignored real_speed_test --nocapture`
#[test]
#[ignore = "uses the network"]
fn real_speed_test() {
    let result = testing::run_speed_test(&Ctx::silent(), testing::SPEED_SERVER, 4).unwrap();
    println!("{result:?}");
    assert!(result.down_mbps > 0.5 && result.up_mbps > 0.5);
}

/// Several tools set COM up on their thread, and the threads are reused. The Recycle Bin must
/// still work afterwards.
#[test]
fn recycling_works_after_a_tool_has_set_up_com() {
    let root = scratch("recycle-com");
    let file = root.join("mine.txt");
    std::fs::write(&file, "x").unwrap();
    ok("hidden-settings", "list", json!({}));
    ok("storage-explorer", "trash", json!({ "path": file }));
    assert!(!file.exists());
    // Take it back out of the Recycle Bin, on a thread COM hasn't been set up on.
    let ours = root.clone();
    std::thread::spawn(move || {
        let binned = trash::os_limited::list().unwrap();
        trash::os_limited::purge_all(binned.into_iter().filter(|i| i.original_path().starts_with(&ours))).unwrap();
    })
    .join()
    .unwrap();
    let _ = std::fs::remove_dir_all(root);
}

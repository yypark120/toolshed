//! The read-only half of each tool, run against this PC for real. Nothing here changes anything.
//! Run with `--nocapture` to see what was found. No passwords are printed.

mod common;
use common::{call, ok};
use toolshed_kit::{json, Value};
use toolshed_tools_system::{keep_awake, testing};

#[test]
fn every_catalog_id_is_registered_with_a_page() {
    let ids: Vec<&str> = toolshed_tools_system::tools().iter().map(|t| t.id).collect();
    assert_eq!(ids.len(), 16, "{ids:?}");
    let catalog: Value = serde_json::from_str(include_str!("../../../catalog/windows.json")).unwrap();
    let listed: Vec<&str> = catalog["tools"].as_array().unwrap().iter().map(|t| t["id"].as_str().unwrap()).collect();
    for id in &ids {
        assert!(listed.contains(id), "{id} is missing from windows.json");
    }
    assert_eq!(listed.len(), ids.len());
    for def in toolshed_tools_system::tools() {
        let _ = (def.ui)();
        assert!(def.call.is_some() || def.each.is_some(), "{} does nothing", def.id);
    }
}

#[test]
fn unknown_actions_are_errors_not_panics() {
    for def in toolshed_tools_system::tools() {
        if def.call.is_some() && def.id != "clipboard-history" {
            assert!(call(def.id, "no-such-action", json!({})).is_err(), "{}", def.id);
        }
    }
}

#[test]
fn keep_awake_registers_with_windows_and_releases() {
    assert!(!keep_awake::is_on());
    keep_awake::start(Some(60));
    assert!(keep_awake::is_on());
    let left = keep_awake::remaining().unwrap();
    assert!((55..=60).contains(&left), "{left}");
    // The system's combined execution state: bit 0 system required, bit 1 display required.
    assert_eq!(testing::power_state() & 3, 3, "Windows didn't take the request");
    keep_awake::stop();
    assert!(!keep_awake::is_on() && keep_awake::remaining().is_none());

    let status = ok("keep-awake", "start", json!({ "display": false }));
    assert_eq!(status["on"], json!(true));
    assert_eq!(status["display"], json!(false));
    assert_eq!(status["remaining"], Value::Null);
    assert_eq!(ok("keep-awake", "stop", json!({}))["on"], json!(false));

    // A timed request ends on its own.
    keep_awake::start(Some(1));
    std::thread::sleep(std::time::Duration::from_millis(1600));
    assert!(!keep_awake::is_on(), "the timer didn't release it");
}

#[test]
fn drives_are_listed() {
    let out = ok("disk-speed", "drives", json!({}));
    let drives = out["drives"].as_array().unwrap();
    println!("drives: {drives:?}");
    assert!(drives.iter().any(|d| d["path"] == json!("C:\\") && d["total"].as_u64().unwrap() > 0));
    assert!(call("disk-speed", "run", json!({ "drive": "?:\\" })).is_err());
}

#[test]
fn battery_reads_or_says_there_is_none() {
    let out = ok("battery-health", "read", json!({}));
    println!("{out}");
    assert_eq!(out["present"].as_bool().unwrap(), !out["batteries"].as_array().unwrap().is_empty());
    let made = testing::Battery { design: 50_000, full: 41_000, current: 20_500, cycles: 212, plugged_in: true, ..Default::default() };
    let page = testing::describe_battery(&made);
    assert_eq!(page["health"], json!(82));
    assert_eq!(page["condition"], json!("Normal"));
    assert_eq!(page["rows"][1]["value"], json!("50%"));
    assert_eq!(testing::battery_health(0, 100), None);
    assert_eq!(testing::battery_health(100, 0), None);
}

#[test]
fn wifi_lists_saved_networks_and_reads_keys_without_printing_them() {
    match call("wifi-password", "list", json!({})) {
        Err(e) => println!("SKIP: {}", e.message),
        Ok(out) => {
            let names = out["networks"].as_array().unwrap();
            println!("{} saved networks, connected: {}", names.len(), !out["connected"].is_null());
            let (mut shown, mut refused) = (0, Vec::new());
            for name in names.iter().take(40) {
                match call("wifi-password", "reveal", json!({ "name": name })) {
                    Ok(secret) => {
                        assert!(secret["qr_png"].as_str().unwrap().starts_with("iVBOR"));
                        assert!(secret["open"] == json!(true) || !secret["password"].as_str().unwrap().is_empty());
                        shown += 1;
                    }
                    Err(e) => refused.push(e.message.rsplit(" signs ").next().unwrap_or("").to_string()),
                }
            }
            println!("revealed {shown}, not revealable {} ({:?})", refused.len(), refused.first());
        }
    }
    assert!(call("wifi-password", "reveal", json!({ "name": "no such network 9f3a" })).is_err());
}

#[test]
fn displays_answer_and_take_their_own_values_back() {
    let out = ok("display-control", "list", json!({}));
    println!("{out}");
    let displays = out["displays"].as_array().unwrap();
    // Writing the value a monitor already has exercises the write path and changes nothing.
    // Only where a step of rounding can't move it: DDC monitors report 0 to 100.
    for display in displays.iter().filter(|d| d["ddc"] == json!(true)) {
        if let Some(level) = display.get("brightness").and_then(Value::as_u64) {
            let result = call("display-control", "set", json!({ "id": display["id"], "feature": "brightness", "value": level }));
            println!("set brightness of {} to its current {level}: {:?}", display["name"], result.map_err(|e| e.message));
        }
    }
    assert!(call("display-control", "set", json!({ "id": "nowhere#9", "feature": "brightness", "value": 50 })).is_err());
    assert!(call("display-control", "set", json!({ "id": "nowhere#9", "feature": "sharpness", "value": 50 })).is_err());
}

#[test]
fn ejectable_drives_are_listed_and_nothing_is_ejected() {
    let out = ok("eject-disks", "list", json!({}));
    println!("{out}");
    assert!(out["volumes"].as_array().unwrap().iter().all(|v| v["path"] != json!("C:\\")));
    assert!(call("eject-disks", "eject", json!({})).is_err(), "eject needs a drive");
    // A drive that isn't ejectable is simply not in the list.
    assert_eq!(ok("eject-disks", "eject", json!({ "path": "C:\\" }))["ejected"], json!([]));
}

#[test]
fn startup_items_are_listed() {
    let start = std::time::Instant::now();
    let out = ok("login-items", "list", json!({}));
    let items = out["items"].as_array().unwrap();
    println!("{} startup items in {:?}", items.len(), start.elapsed());
    for item in items {
        println!("  {:8} {:5} {:4} {} [{}]", item["source"].as_str().unwrap(), item["enabled"], item["running"], item["name"], item["publisher"]);
    }
    assert!(!items.is_empty());
    assert!(call("login-items", "set", json!({ "id": "run|user|nope|nope", "enabled": false })).is_err());
}

#[test]
fn installed_programs_are_listed_with_their_uninstallers() {
    let start = std::time::Instant::now();
    let out = ok("uninstall-app", "list", json!({}));
    let apps = out["apps"].as_array().unwrap();
    let store = apps.iter().filter(|a| a["store"] == json!(true)).count();
    println!("{} programs ({store} from the Store) in {:?}", apps.len(), start.elapsed());
    assert!(apps.len() > 5 && store > 0);
    assert!(apps.iter().all(|a| !a["name"].as_str().unwrap().is_empty()));
    // Leftovers are only looked for here: nothing is uninstalled or moved.
    let program = apps.iter().find(|a| a["store"] == json!(false) && !a["location"].is_null()).expect("a program with a folder");
    let start = std::time::Instant::now();
    let left = ok("uninstall-app", "leftovers", json!({ "id": program["id"] }));
    println!("leftovers of {}: {:?}\n{}", program["name"], start.elapsed(), serde_json::to_string_pretty(&left["leftovers"]).unwrap());
    assert!(call("uninstall-app", "remove_leftovers", json!({ "id": program["id"], "paths": ["C:\\Windows"] })).is_err());
    assert!(call("uninstall-app", "uninstall", json!({ "id": "user|no-such-program" })).is_err());
}

#[test]
fn privacy_permissions_are_listed() {
    let out = ok("reset-permissions", "list", json!({}));
    let apps = out["apps"].as_array().unwrap();
    println!("{} apps have asked for a permission", apps.len());
    for app in apps.iter().take(8) {
        println!("  {} ({}) {:?}", app["name"], if app["packaged"] == json!(true) { "store" } else { "desktop" }, app["grants"].as_array().unwrap().iter().map(|g| g["label"].as_str().unwrap()).collect::<Vec<_>>());
    }
    assert!(!apps.is_empty());
    assert!(call("reset-permissions", "reset", json!({ "app": "a\\b" })).is_err());
    assert!(call("reset-permissions", "reset", json!({ "app": "" })).is_err());
}

#[test]
fn hidden_settings_show_their_positions() {
    let out = ok("hidden-settings", "list", json!({}));
    for s in out["settings"].as_array().unwrap() {
        println!("  {:5} {}", s["on"], s["title"]);
    }
    println!("screenshots go to {} (default: {})", out["screenshot_folder"], out["screenshot_folder_is_default"]);
    assert!(out["settings"].as_array().unwrap().len() >= 18);
    assert!(!out["screenshot_folder"].is_null());
}

#[test]
fn pointer_acceleration_round_trips_the_current_value() {
    let now = testing::mouse_parameters().unwrap();
    println!("mouse parameters: {now:?}");
    // Writing back what is already there exercises the call without changing the setting.
    testing::set_mouse_parameters(now).unwrap();
    assert_eq!(testing::mouse_parameters().unwrap(), now);
    let status = ok("mouse-fixes", "status", json!({}));
    assert_eq!(status["acceleration_off"].as_bool().unwrap(), now[2] == 0);
}

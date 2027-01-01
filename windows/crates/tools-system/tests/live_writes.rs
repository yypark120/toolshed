//! The write paths, run against this PC for real. Every test is ignored and also needs
//! `TOOLSHED_LIVE=1`; each one records what it changes and puts it back.
//!
//!   TOOLSHED_LIVE=1 cargo test -p toolshed-tools-system --test live_writes -- --ignored --nocapture --test-threads=1

mod common;
use common::{call, ok, scratch};
use toolshed_kit::{json, Value};
use toolshed_tools_system::testing;
use winreg::enums::{HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE};
use winreg::{RegKey, RegValue};

fn live() -> bool {
    let on = std::env::var("TOOLSHED_LIVE").is_ok_and(|v| v == "1");
    if !on {
        println!("SKIP: set TOOLSHED_LIVE=1");
    }
    on
}

/// One per-user value as it was, written back when dropped.
struct Saved {
    key: String,
    name: &'static str,
    value: Option<RegValue<'static>>,
    had_key: bool,
}

fn raw(key: &str, name: &str) -> Option<RegValue<'static>> {
    RegKey::predef(HKEY_CURRENT_USER).open_subkey(key).ok()?.get_raw_value(name).ok()
}

fn shown(value: &Option<RegValue>) -> String {
    value.as_ref().map_or("absent".into(), |v| format!("{:?} {:?}", v.vtype, v.bytes))
}

impl Saved {
    fn new(key: &str, name: &'static str) -> Saved {
        let had_key = RegKey::predef(HKEY_CURRENT_USER).open_subkey(key).is_ok();
        Saved { key: key.into(), name, value: raw(key, name), had_key }
    }
}

impl Drop for Saved {
    fn drop(&mut self) {
        let user = RegKey::predef(HKEY_CURRENT_USER);
        match &self.value {
            Some(value) => {
                let _ = user.create_subkey(&self.key).and_then(|(k, _)| k.set_raw_value(self.name, value));
            }
            None => {
                let _ = user.open_subkey_with_flags(&self.key, KEY_READ | KEY_SET_VALUE).and_then(|k| k.delete_value(self.name));
                // Windows refuses to delete a key that has subkeys; values are checked here.
                if !self.had_key && user.open_subkey(&self.key).is_ok_and(|k| k.enum_values().next().is_none()) {
                    let _ = user.delete_subkey(&self.key);
                }
            }
        }
    }
}

const ADVANCED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced";
const POLICY: &str = r"Software\Policies\Microsoft\Windows\Explorer";

/// The per-user switches. Left out: "verbose_sign_in" (HKLM, would raise a UAC prompt) and
/// "no_recent" (Windows may clear the recent-files lists when it is turned on).
const TWEAKS: &[(&str, &str, &str)] = &[
    ("hidden", ADVANCED, "Hidden"),
    ("extensions", ADVANCED, "HideFileExt"),
    ("system_files", ADVANCED, "ShowSuperHidden"),
    ("full_path", r"Software\Microsoft\Windows\CurrentVersion\Explorer\CabinetState", "FullPath"),
    ("this_pc", ADVANCED, "LaunchTo"),
    ("compact", ADVANCED, "UseCompactMode"),
    ("expand_tree", ADVANCED, "NavPaneExpandToCurrentFolder"),
    ("separate_process", ADVANCED, "SeparateProcess"),
    ("restore_folders", ADVANCED, "PersistBrowsers"),
    ("no_network_thumbs", POLICY, "DisableThumbsDBOnNetworkFolders"),
    ("taskbar_left", ADVANCED, "TaskbarAl"),
    ("clock_seconds", ADVANCED, "ShowSecondsInSystemClock"),
    ("end_task", r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced\TaskbarDeveloperSettings", "TaskbarEndTask"),
    ("no_task_view", ADVANCED, "ShowTaskViewButton"),
    ("no_web_search", POLICY, "DisableSearchBoxSuggestions"),
    ("instant_menus", r"Control Panel\Desktop", "MenuShowDelay"),
    ("print_screen", r"Control Panel\Keyboard", "PrintScreenKeyForSnippingEnabled"),
];

fn position(state: &Value, id: &str) -> bool {
    state["settings"].as_array().unwrap().iter().find(|s| s["id"] == json!(id)).unwrap()["on"].as_bool().unwrap()
}

#[test]
#[ignore = "changes real settings, then restores them"]
fn hidden_settings_for_real() {
    if !live() {
        return;
    }
    for &(id, key, name) in TWEAKS {
        // A key Windows won't let us write would raise a UAC prompt, so look first.
        let user = RegKey::predef(HKEY_CURRENT_USER);
        if user.open_subkey(key).is_ok() && user.open_subkey_with_flags(key, KEY_SET_VALUE).is_err() {
            println!("{id}: SKIP, not writable without elevation");
            continue;
        }
        let saved = Saved::new(key, name);
        let was = position(&ok("hidden-settings", "list", json!({})), id);
        assert_eq!(position(&ok("hidden-settings", "set", json!({ "id": id, "on": !was })), id), !was, "{id}");
        let changed = shown(&raw(key, name));
        assert_eq!(position(&ok("hidden-settings", "set", json!({ "id": id, "on": was })), id), was, "{id}");
        let before = shown(&saved.value);
        let key = saved.key.clone();
        drop(saved);
        assert_eq!(shown(&raw(&key, name)), before, "{id} not restored");
        println!("{id}: on {was} -> {} wrote [{changed}] -> back; original [{before}] restored", !was);
    }

    // The one switch that is a key.
    let clsid = r"Software\Classes\CLSID\{86ca1aa0-34aa-4e8b-a509-50c905bae2a2}";
    let user = RegKey::predef(HKEY_CURRENT_USER);
    if user.open_subkey(clsid).is_ok() {
        println!("classic_menu: SKIP, already on for this user");
    } else {
        assert!(position(&ok("hidden-settings", "set", json!({ "id": "classic_menu", "on": true })), "classic_menu"));
        assert!(user.open_subkey(format!(r"{clsid}\InprocServer32")).is_ok());
        assert!(!position(&ok("hidden-settings", "set", json!({ "id": "classic_menu", "on": false })), "classic_menu"));
        assert!(user.open_subkey(clsid).is_err());
        println!("classic_menu: on -> key created; off -> key removed");
    }
}

#[test]
#[ignore = "moves the screenshot folder, then restores it"]
fn screenshot_folder_for_real() {
    if !live() {
        return;
    }
    const ID: &str = "{B7BEDE81-DF94-4682-A7D8-57A52620B86F}";
    let a = Saved::new(r"Software\Microsoft\Windows\CurrentVersion\Explorer\User Shell Folders", ID);
    let b = Saved::new(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Shell Folders", ID);
    let before = ok("hidden-settings", "list", json!({}));
    println!("original: {} default={} user={} shell={}", before["screenshot_folder"], before["screenshot_folder_is_default"], shown(&a.value), shown(&b.value));
    let folder = scratch("screenshots");
    let moved = ok("hidden-settings", "set_screenshot_folder", json!({ "folder": folder }));
    println!("moved: {} default={}", moved["screenshot_folder"], moved["screenshot_folder_is_default"]);
    assert_eq!(moved["screenshot_folder"], json!(folder));
    let reset = ok("hidden-settings", "reset_screenshot_folder", json!({}));
    println!("reset: {} default={}", reset["screenshot_folder"], reset["screenshot_folder_is_default"]);
    assert_eq!(reset["screenshot_folder_is_default"], json!(true));
    if before["screenshot_folder_is_default"] == json!(false) {
        ok("hidden-settings", "set_screenshot_folder", json!({ "folder": before["screenshot_folder"] }));
    }
    drop((a, b));
    let after = ok("hidden-settings", "list", json!({}));
    println!("after restore: {} default={}", after["screenshot_folder"], after["screenshot_folder_is_default"]);
    assert_eq!(after["screenshot_folder"], before["screenshot_folder"]);
    assert!(call("hidden-settings", "set_screenshot_folder", json!({ "folder": "relative" })).is_err());
    let _ = std::fs::remove_dir_all(folder);
}

#[test]
#[ignore = "changes a monitor setting, then restores it"]
fn display_for_real() {
    if !live() {
        return;
    }
    let list = ok("display-control", "list", json!({}));
    println!("{list}");
    for display in list["displays"].as_array().unwrap() {
        for feature in ["brightness", "contrast", "volume"] {
            let Some(was) = display[feature].as_u64() else { continue };
            let id = display["id"].clone();
            let read = || {
                ok("display-control", "list", json!({}))["displays"].as_array().unwrap().iter().find(|d| d["id"] == id).unwrap()[feature].as_u64()
            };
            let to = if was >= 10 { was - 10 } else { was + 10 };
            let changed = call("display-control", "set", json!({ "id": id, "feature": feature, "value": to }));
            std::thread::sleep(std::time::Duration::from_millis(700));
            let now = read();
            let back = call("display-control", "set", json!({ "id": id, "feature": feature, "value": was }));
            std::thread::sleep(std::time::Duration::from_millis(700));
            println!("{feature}: was {was}, set {to} -> {:?}, reads {now:?}; restore {:?}, reads {:?}", changed.map_err(|e| e.message), back.map_err(|e| e.message), read());
            assert_eq!(read(), Some(was), "{feature} not restored");
        }
    }
    assert!(call("display-control", "set", json!({ "id": "nope", "feature": "brightness", "value": 5 })).is_err());
}

#[test]
#[ignore = "asks Windows to remove a package that doesn't exist"]
fn removing_a_missing_package_is_an_error() {
    if !live() {
        return;
    }
    let error = testing::remove_package("Qx7Labs.NoSuchPackage_1.0.0.0_x64__0000000000000").unwrap_err();
    println!("remove_package: {}", error.message);
}

/// The input hooks, installed on a desktop of their own so they never see the real keyboard or
/// mouse: low-level hooks belong to the desktop of the thread that installs them.
mod hooks {
    use super::*;
    use std::time::Duration;
    use windows::core::{PCWSTR, PWSTR};
    use windows::Win32::Foundation::{CloseHandle, GENERIC_ALL, HANDLE, WAIT_OBJECT_0};
    use windows::Win32::System::StationsAndDesktops::{
        CloseDesktop, CreateDesktopW, GetThreadDesktop, GetUserObjectInformationW, DESKTOP_CONTROL_FLAGS, UOI_NAME,
    };
    use windows::Win32::System::Threading::{
        CreateProcessW, GetCurrentThreadId, GetExitCodeProcess, TerminateProcess, WaitForSingleObject, PROCESS_CREATION_FLAGS, PROCESS_INFORMATION, STARTUPINFOW,
    };

    const CHILD: &str = "TOOLSHED_TEST_HOOK_DESKTOP";
    const DESKTOP: &str = "toolshed-hook-test";

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain([0]).collect()
    }

    fn desktop_name() -> String {
        unsafe {
            let desktop = GetThreadDesktop(GetCurrentThreadId()).unwrap();
            let mut name = [0u16; 128];
            GetUserObjectInformationW(HANDLE(desktop.0), UOI_NAME, Some(name.as_mut_ptr().cast()), 256, None).unwrap();
            String::from_utf16_lossy(&name[..name.iter().position(|c| *c == 0).unwrap_or(0)])
        }
    }

    fn child() {
        // Never install a hook anywhere but on the private desktop.
        assert_eq!(desktop_name(), DESKTOP);
        std::env::set_var("TOOLSHED_DATA_DIR", scratch("hooks"));

        testing::lock_input(3, true, true).unwrap();
        println!("lock with hooks: remaining {:?}", testing::locked_for());
        assert_eq!(ok("clean-keyboard", "status", json!({}))["pointer"], json!(true));
        testing::unlock_input();
        assert_eq!(testing::locked_for(), None);
        println!("unlock: locked {:?}", testing::locked_for());

        let started = std::time::Instant::now();
        let status = ok("clean-keyboard", "lock", json!({ "seconds": 2, "pointer": false }));
        println!("lock action ran {:?}: locked {}", started.elapsed(), status["locked"]);
        assert_eq!(status["locked"], json!(false));

        let on = ok("mouse-fixes", "set_reverse", json!({ "on": true }));
        println!("reverse on: reverse {} reversing {}", on["reverse"], on["reversing"]);
        assert!(testing::reverse_running());
        std::thread::sleep(Duration::from_millis(300));
        let off = ok("mouse-fixes", "set_reverse", json!({ "on": false }));
        println!("reverse off: reverse {} reversing {}", off["reverse"], off["reversing"]);
        assert!(!testing::reverse_running());
    }

    #[test]
    #[ignore = "installs low-level input hooks on a private desktop"]
    fn hooks_install_and_come_off() {
        if std::env::var_os(CHILD).is_some() {
            return child();
        }
        if !live() {
            return;
        }
        unsafe {
            let name = wide(DESKTOP);
            let desktop = CreateDesktopW(PCWSTR(name.as_ptr()), PCWSTR::null(), None, DESKTOP_CONTROL_FLAGS(0), GENERIC_ALL.0, None).expect("a private desktop");
            let mut place = wide(&format!("WinSta0\\{DESKTOP}"));
            let exe = std::env::current_exe().unwrap();
            let mut command = wide(&format!("\"{}\" hooks::hooks_install_and_come_off --exact --ignored --nocapture", exe.display()));
            std::env::set_var(CHILD, "1");
            let startup = STARTUPINFOW { cb: std::mem::size_of::<STARTUPINFOW>() as u32, lpDesktop: PWSTR(place.as_mut_ptr()), ..Default::default() };
            let mut process = PROCESS_INFORMATION::default();
            CreateProcessW(PCWSTR::null(), Some(PWSTR(command.as_mut_ptr())), None, None, true, PROCESS_CREATION_FLAGS(0), None, PCWSTR::null(), &startup, &mut process).expect("start");
            std::env::remove_var(CHILD);
            let mut code = 1;
            if WaitForSingleObject(process.hProcess, 30_000) == WAIT_OBJECT_0 {
                let _ = GetExitCodeProcess(process.hProcess, &mut code);
            } else {
                let _ = TerminateProcess(process.hProcess, 1);
            }
            let _ = CloseHandle(process.hThread);
            let _ = CloseHandle(process.hProcess);
            let _ = CloseDesktop(desktop);
            assert_eq!(code, 0, "the run on the private desktop failed");
        }
    }
}

/// `TOOLSHED_TEST_ISO` is a disc image made for this test.
#[test]
#[ignore = "mounts a disc image and ejects it"]
fn ejecting_a_disc_image_detaches_it() {
    if !live() {
        return;
    }
    let iso = std::env::var("TOOLSHED_TEST_ISO").expect("TOOLSHED_TEST_ISO");
    let powershell = |script: String| toolshed_kit::shell::powershell(&toolshed_kit::Ctx::silent(), &script).unwrap().trim().to_string();
    let quoted = iso.replace('\'', "''");
    let letter = powershell(format!("(Mount-DiskImage -ImagePath '{quoted}' -PassThru | Get-Volume).DriveLetter"));
    let path = format!("{letter}:\\");
    let listed = ok("eject-disks", "list", json!({}));
    println!("listed: {}", listed["volumes"]);
    assert!(listed["volumes"].as_array().unwrap().iter().any(|v| v["path"] == json!(path) && v["kind"] == json!("Disk image")));
    // Only this drive: never "eject_all" here.
    let out = ok("eject-disks", "eject", json!({ "path": path }));
    let attached = powershell(format!("(Get-DiskImage -ImagePath '{quoted}').Attached"));
    println!("ejected {} failed {} attached {attached}", out["ejected"], out["failed"]);
    assert_eq!(out["ejected"].as_array().unwrap().len(), 1);
    assert_eq!(attached, "False");

    // "Eject all", only when the disc image is the one thing that would be ejected.
    powershell(format!("Mount-DiskImage -ImagePath '{quoted}' | Out-Null"));
    std::thread::sleep(std::time::Duration::from_secs(1));
    let listed = ok("eject-disks", "list", json!({}));
    let only_ours = listed["volumes"].as_array().unwrap().iter().all(|v| v["name"].as_str().unwrap().starts_with("ZZQX7DISC"));
    assert!(only_ours && listed["volumes"].as_array().unwrap().len() == 1, "not ejecting: {listed}");
    let out = ok("eject-disks", "eject_all", json!({}));
    let attached = powershell(format!("(Get-DiskImage -ImagePath '{quoted}').Attached"));
    println!("eject_all: ejected {} failed {} attached {attached} message {}", out["ejected"], out["failed"], out["message"]);
    assert_eq!(attached, "False");
    assert!(call("eject-disks", "eject", json!({})).is_err());
}

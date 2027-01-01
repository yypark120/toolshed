//! Hidden Settings: switches for File Explorer, the taskbar, Start and screenshots that Windows
//! keeps out of sight or buries. Each is one per-user registry value (one needs administrator
//! rights), and switching off puts Windows' default back.

use crate::reg::{self, Data, Hive};
use crate::system;
use crate::util::{arg_bool, arg_str, wide};
use std::path::{Path, PathBuf};
use toolshed_kit::{bail, json, shell, Ctx, CustomUi, Result, Ui, Value};

const ADVANCED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced";
const CABINET: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\CabinetState";
const POLICY: &str = r"Software\Policies\Microsoft\Windows\Explorer";
const CLASSIC_MENU: &str = r"Software\Classes\CLSID\{86ca1aa0-34aa-4e8b-a509-50c905bae2a2}";

/// What a switch writes.
#[derive(Clone, Copy)]
enum Set {
    Dword(u32),
    Text(&'static str),
    /// Remove the value, which is Windows' default.
    Remove,
}

struct Tweak {
    id: &'static str,
    group: &'static str,
    title: &'static str,
    hive: Hive,
    key: &'static str,
    value: &'static str,
    on: Set,
    off: Set,
    /// The switch's position when the value isn't there at all.
    default_on: bool,
    /// "explorer" (restart File Explorer), "sign-out" or "".
    needs: &'static str,
}

#[allow(clippy::too_many_arguments)]
const fn t(id: &'static str, group: &'static str, title: &'static str, key: &'static str, value: &'static str, on: Set, off: Set, default_on: bool, needs: &'static str) -> Tweak {
    Tweak { id, group, title, hive: Hive::User, key, value, on, off, default_on, needs }
}

use Set::{Dword, Remove, Text};

static TWEAKS: &[Tweak] = &[
    t("hidden", "File Explorer", "Show hidden files", ADVANCED, "Hidden", Dword(1), Dword(2), false, ""),
    t("extensions", "File Explorer", "Always show file extensions", ADVANCED, "HideFileExt", Dword(0), Dword(1), false, ""),
    t("system_files", "File Explorer", "Show protected operating system files", ADVANCED, "ShowSuperHidden", Dword(1), Dword(0), false, ""),
    t("full_path", "File Explorer", "Show the full path in window titles", CABINET, "FullPath", Dword(1), Dword(0), false, "explorer"),
    t("this_pc", "File Explorer", "Open File Explorer to This PC", ADVANCED, "LaunchTo", Dword(1), Remove, false, ""),
    t("compact", "File Explorer", "Compact view (less space between items)", ADVANCED, "UseCompactMode", Dword(1), Dword(0), false, "explorer"),
    t("expand_tree", "File Explorer", "Expand the side pane to the open folder", ADVANCED, "NavPaneExpandToCurrentFolder", Dword(1), Dword(0), false, ""),
    t("separate_process", "File Explorer", "Open folder windows in a separate process", ADVANCED, "SeparateProcess", Dword(1), Dword(0), false, "sign-out"),
    t("restore_folders", "File Explorer", "Reopen folder windows after signing in", ADVANCED, "PersistBrowsers", Dword(1), Dword(0), false, ""),
    t("no_network_thumbs", "File Explorer", "Don't create Thumbs.db files in network folders", POLICY, "DisableThumbsDBOnNetworkFolders", Dword(1), Remove, false, "explorer"),
    t("taskbar_left", "Taskbar", "Taskbar icons on the left", ADVANCED, "TaskbarAl", Dword(0), Dword(1), false, ""),
    t("clock_seconds", "Taskbar", "Show seconds in the taskbar clock", ADVANCED, "ShowSecondsInSystemClock", Dword(1), Dword(0), false, "explorer"),
    t("end_task", "Taskbar", "“End task” when right-clicking an app on the taskbar", r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced\TaskbarDeveloperSettings", "TaskbarEndTask", Dword(1), Dword(0), false, ""),
    t("no_task_view", "Taskbar", "Hide the Task View button", ADVANCED, "ShowTaskViewButton", Dword(0), Dword(1), false, ""),
    t("no_recent", "Start", "Don't show recently opened files in Start and Jump Lists", ADVANCED, "Start_TrackDocs", Dword(0), Dword(1), false, "explorer"),
    t("no_web_search", "Start", "No web results in Start search", POLICY, "DisableSearchBoxSuggestions", Dword(1), Remove, false, "explorer"),
    t("instant_menus", "Windows", "Open submenus without delay", r"Control Panel\Desktop", "MenuShowDelay", Text("0"), Text("400"), false, "sign-out"),
    t("print_screen", "Screenshots", "Print Screen key opens Snipping Tool", r"Control Panel\Keyboard", "PrintScreenKeyForSnippingEnabled", Dword(1), Dword(0), true, "sign-out"),
    Tweak {
        id: "verbose_sign_in",
        group: "Windows",
        title: "Show detailed messages at sign-in and shutdown (needs administrator)",
        hive: Hive::Machine,
        key: r"SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System",
        value: "VerboseStatus",
        on: Dword(1),
        off: Remove,
        default_on: false,
        needs: "",
    },
];

/// The one switch that is a key rather than a value.
const CLASSIC_ID: &str = "classic_menu";
const CLASSIC_TITLE: &str = "Full right-click menu (the Windows 10 style)";

fn is_on(tweak: &Tweak) -> bool {
    match tweak.on {
        Dword(want) => reg::get_dword(tweak.hive, tweak.key, tweak.value).map_or(tweak.default_on, |v| v == want),
        Text(want) => reg::get_string(tweak.hive, tweak.key, tweak.value).map_or(tweak.default_on, |v| v == want),
        Remove => tweak.default_on,
    }
}

fn classic_on() -> bool {
    reg::exists(Hive::User, &format!(r"{CLASSIC_MENU}\InprocServer32"))
}

/// Whether flipping a switch takes administrator rights on this PC.
fn needs_admin(tweak: &Tweak) -> bool {
    tweak.hive == Hive::Machine || !reg::writable(tweak.hive, tweak.key)
}

/// A failed switch that takes an administrator says so, whatever Windows' own message was.
fn explain(title: &str, admin: bool, result: Result<()>) -> Result<()> {
    match result {
        Err(e) if admin && !e.cancelled => bail!("“{title}” needs an administrator, so it wasn't changed."),
        other => other,
    }
}

/// Every switch with its position now.
pub fn settings() -> Vec<Value> {
    let mut all: Vec<Value> = TWEAKS
        .iter()
        .map(|t| json!({ "id": t.id, "group": t.group, "title": t.title, "on": is_on(t), "needs": t.needs, "admin": needs_admin(t) }))
        .collect();
    all.insert(7, json!({ "id": CLASSIC_ID, "group": "File Explorer", "title": CLASSIC_TITLE, "on": classic_on(), "needs": "explorer", "admin": false }));
    all
}

/// Tells running programs the settings changed, so Explorer picks most of them up at once.
fn refresh_shell() {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::Shell::{SHChangeNotify, SHCNE_ASSOCCHANGED, SHCNF_IDLIST};
    use windows::Win32::UI::WindowsAndMessaging::{SendMessageTimeoutW, HWND_BROADCAST, SMTO_ABORTIFHUNG, WM_SETTINGCHANGE};
    if reg::sandboxed() {
        return;
    }
    let area = wide("TraySettings");
    unsafe {
        SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None);
        let _ = SendMessageTimeoutW(HWND_BROADCAST, WM_SETTINGCHANGE, WPARAM(0), LPARAM(area.as_ptr() as isize), SMTO_ABORTIFHUNG, 200, None);
    }
}

/// Flips one switch. Returns what else is needed for it to show ("explorer", "sign-out" or "").
pub fn apply(ctx: &Ctx, id: &str, on: bool) -> Result<&'static str> {
    if id == CLASSIC_ID {
        if on {
            reg::create_with_default(Hive::User, &format!(r"{CLASSIC_MENU}\InprocServer32"), "")?;
        } else {
            reg::delete_tree(Hive::User, CLASSIC_MENU)?;
        }
        refresh_shell();
        return Ok("explorer");
    }
    let Some(tweak) = TWEAKS.iter().find(|t| t.id == id) else { bail!("There's no setting called {id}.") };
    let admin = needs_admin(tweak);
    let written = match if on { tweak.on } else { tweak.off } {
        Dword(v) => reg::set(ctx, tweak.hive, tweak.key, tweak.value, Data::Dword(v)),
        Text(v) => reg::set(ctx, tweak.hive, tweak.key, tweak.value, Data::Text(v.to_string())),
        Remove => reg::delete_value(ctx, tweak.hive, tweak.key, tweak.value),
    };
    explain(tweak.title, admin, written)?;
    refresh_shell();
    Ok(tweak.needs)
}

/// Closes the taskbar and folder windows and starts File Explorer again.
fn restart_explorer(ctx: &Ctx) -> Result<()> {
    use windows::Win32::UI::WindowsAndMessaging::GetShellWindow;
    shell::run(ctx, "taskkill.exe", &["/F", "/IM", "explorer.exe"])?;
    let shell_is_up = || !unsafe { GetShellWindow() }.is_invalid();
    for _ in 0..15 {
        std::thread::sleep(std::time::Duration::from_millis(200));
        if shell_is_up() {
            return Ok(()); // Windows brought it back by itself
        }
    }
    let windows = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    std::process::Command::new(Path::new(&windows).join("explorer.exe")).spawn().map_err(|e| toolshed_kit::err!("Couldn't start File Explorer again: {e}"))?;
    Ok(())
}

// MARK: Screenshot folder (where Win+Print Screen saves)

fn screenshot_folder(default: bool) -> Option<PathBuf> {
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{FOLDERID_Screenshots, SHGetKnownFolderPath, KF_FLAG_DEFAULT, KF_FLAG_DEFAULT_PATH, KF_FLAG_DONT_VERIFY};
    let flags = if default { KF_FLAG_DEFAULT_PATH | KF_FLAG_DONT_VERIFY } else { KF_FLAG_DEFAULT | KF_FLAG_DONT_VERIFY };
    unsafe {
        let path = SHGetKnownFolderPath(&FOLDERID_Screenshots, flags, None).ok()?;
        let text = path.to_string().ok();
        CoTaskMemFree(Some(path.0 as _));
        text.map(PathBuf::from)
    }
}

fn set_screenshot_folder(folder: &Path) -> Result<()> {
    use windows::Win32::UI::Shell::{FOLDERID_Screenshots, SHSetKnownFolderPath};
    if !folder.is_absolute() {
        bail!("Pick a folder.");
    }
    std::fs::create_dir_all(folder)?;
    let name = wide(folder);
    unsafe { SHSetKnownFolderPath(&FOLDERID_Screenshots, 0, None, windows::core::PCWSTR(name.as_ptr())) }.map_err(|e| toolshed_kit::err!("Windows wouldn't move the screenshot folder: {e}"))
}

fn state() -> Value {
    let folder = screenshot_folder(false);
    let standard = screenshot_folder(true);
    json!({
        "settings": settings(),
        "screenshot_folder": folder,
        "screenshot_folder_is_default": folder == standard,
        "note": "Each switch changes one Windows setting. Switching off restores the default.",
    })
}

pub(crate) fn ui() -> Ui {
    CustomUi::new("hidden-settings").ui()
}

pub(crate) fn call(ctx: &Ctx, action: &str, args: &Value) -> Result<Value> {
    system::init_com();
    match action {
        "list" => Ok(state()),
        // { id, on } → { needs }
        "set" => {
            let needs = apply(ctx, arg_str(args, "id"), arg_bool(args, "on", false))?;
            let mut out = state();
            out["needs"] = json!(needs);
            Ok(out)
        }
        "restart_explorer" => {
            restart_explorer(ctx)?;
            Ok(json!({ "ok": true }))
        }
        // { folder }
        "set_screenshot_folder" => {
            set_screenshot_folder(Path::new(arg_str(args, "folder")))?;
            Ok(state())
        }
        "reset_screenshot_folder" => {
            let Some(standard) = screenshot_folder(true) else { bail!("Windows didn't say where screenshots go by default.") };
            set_screenshot_folder(&standard)?;
            Ok(state())
        }
        _ => bail!("Hidden Settings has no action called {action}."),
    }
}

#[cfg(test)]
mod admin_tests {
    use super::*;
    use toolshed_kit::ToolError;

    #[test]
    fn a_refused_administrator_switch_says_why() {
        let refused = || Err(ToolError::msg("Access is denied. (os error 5)"));
        let said = explain("No web results in Start search", true, refused()).unwrap_err().message;
        assert_eq!(said, "“No web results in Start search” needs an administrator, so it wasn't changed.");
        assert_eq!(explain("x", false, refused()).unwrap_err().message, "Access is denied. (os error 5)");
        assert!(explain("x", true, Err(ToolError::cancelled())).unwrap_err().cancelled);
        assert!(explain("x", true, Ok(())).is_ok());
    }
}

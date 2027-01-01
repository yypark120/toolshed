//! The Windows side of the shell: accent color, File Explorer, the registry entries that make
//! `toolshed://` links, "Open in Toolshed" and launch-at-sign-in work, and the clipboard.

use serde_json::{json, Value};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use winreg::enums::{HKEY_CURRENT_USER, KEY_READ, KEY_WRITE};
use winreg::RegKey;

/// Milliseconds since Windows created this process: the honest start of "cold start".
pub fn process_age_ms() -> f64 {
    use windows::Win32::Foundation::FILETIME;
    use windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime;
    use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
    unsafe {
        let (mut created, mut exited, mut kernel, mut user) =
            (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
        if GetProcessTimes(GetCurrentProcess(), &mut created, &mut exited, &mut kernel, &mut user).is_err() {
            return -1.0;
        }
        let now = GetSystemTimeAsFileTime();
        let ticks = |f: FILETIME| ((f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64) as f64;
        (ticks(now) - ticks(created)) / 10_000.0
    }
}

/// The user's accent color and its lighter and darker steps, as Windows hands them to WinUI.
pub fn accent_colors() -> Value {
    use windows::UI::ViewManagement::{UIColorType, UISettings};
    let fallback = json!({ "accent": "#0078d4", "light1": "#0093f9", "light2": "#60ccfe", "light3": "#98ecfe", "dark1": "#005eb7", "dark2": "#003d92", "dark3": "#001968" });
    let Ok(settings) = UISettings::new() else { return fallback };
    let get = |kind: UIColorType| settings.GetColorValue(kind).ok().map(|c| format!("#{:02x}{:02x}{:02x}", c.R, c.G, c.B));
    match (
        get(UIColorType::Accent),
        get(UIColorType::AccentLight1),
        get(UIColorType::AccentLight2),
        get(UIColorType::AccentLight3),
        get(UIColorType::AccentDark1),
        get(UIColorType::AccentDark2),
        get(UIColorType::AccentDark3),
    ) {
        (Some(a), Some(l1), Some(l2), Some(l3), Some(d1), Some(d2), Some(d3)) => {
            json!({ "accent": a, "light1": l1, "light2": l2, "light3": l3, "dark1": d1, "dark2": d2, "dark3": d3 })
        }
        _ => fallback,
    }
}

/// Opens File Explorer with the file selected.
pub fn reveal(path: &Path) {
    let target = if path.exists() { path.to_path_buf() } else { path.parent().map(Path::to_path_buf).unwrap_or_default() };
    let _ = std::process::Command::new("explorer.exe").raw_arg(format!("/select,\"{}\"", target.display())).spawn();
}

/// The icon File Explorer shows for a file, folder or program, as PNG bytes (the large size: 32
/// pixels at 100% scaling). `None` when nothing is at the path.
pub fn file_icon_png(path: &str) -> Option<Vec<u8>> {
    use std::mem::size_of;
    use std::sync::Mutex;
    use windows::core::HSTRING;
    use windows::Win32::Graphics::Gdi::{DeleteObject, GetDC, GetDIBits, GetObjectW, ReleaseDC, BITMAP, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, HBITMAP};
    use windows::Win32::Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES;
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
    use windows::Win32::UI::Shell::{SHGetFileInfoW, SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON};
    use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, GetIconInfo, ICONINFO};

    // The registry names an app's icon as "C:\app.exe,0": the number picks one of the file's icons.
    let file = match path.rsplit_once(',') {
        Some((before, index)) if !Path::new(path).exists() && index.trim().trim_start_matches('-').chars().all(|c| c.is_ascii_digit()) => before,
        _ => path,
    };
    let file = file.trim().trim_matches('"');
    if !Path::new(file).exists() {
        return None;
    }
    // One at a time, on a thread with COM started: the shell's icon handlers need both, and
    // several lookups at once come back empty.
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    unsafe {
        let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let mut info = SHFILEINFOW::default();
        let found = SHGetFileInfoW(&HSTRING::from(file), FILE_FLAGS_AND_ATTRIBUTES(0), Some(&mut info), size_of::<SHFILEINFOW>() as u32, SHGFI_ICON | SHGFI_LARGEICON);
        if com.is_ok() {
            CoUninitialize();
        }
        if found == 0 || info.hIcon.0.is_null() {
            return None;
        }
        let mut parts = ICONINFO::default();
        let got = GetIconInfo(info.hIcon, &mut parts);
        let _ = DestroyIcon(info.hIcon);
        got.ok()?;
        // A bitmap's pixels, top row first, four bytes each: blue, green, red, alpha.
        let pixels = |bitmap: HBITMAP| -> Option<(u32, u32, Vec<u8>)> {
            if bitmap.0.is_null() {
                return None;
            }
            let mut shape = BITMAP::default();
            if GetObjectW(bitmap.into(), size_of::<BITMAP>() as i32, Some(&mut shape as *mut BITMAP as *mut _)) == 0 {
                return None;
            }
            let (w, h) = (shape.bmWidth as u32, shape.bmHeight as u32);
            let mut header = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w as i32, biHeight: -(h as i32), biPlanes: 1, biBitCount: 32, ..Default::default() },
                ..Default::default()
            };
            let mut data = vec![0u8; (w * h * 4) as usize];
            let dc = GetDC(None);
            let lines = GetDIBits(dc, bitmap, 0, h, Some(data.as_mut_ptr() as *mut _), &mut header, DIB_RGB_COLORS);
            ReleaseDC(None, dc);
            (lines as u32 == h && w > 0).then_some((w, h, data))
        };
        let color = pixels(parts.hbmColor);
        let mask = pixels(parts.hbmMask);
        for bitmap in [parts.hbmColor, parts.hbmMask] {
            if !bitmap.0.is_null() {
                let _ = DeleteObject(bitmap.into());
            }
        }
        let (w, h, mut image) = color?;
        if image.chunks_exact(4).all(|p| p[3] == 0) {
            // An old icon with no alpha channel: its shape is in the mask, where black is drawn.
            match mask {
                Some((mw, mh, mask)) if (mw, mh) == (w, h) => {
                    for (p, m) in image.chunks_exact_mut(4).zip(mask.chunks_exact(4)) {
                        p[3] = if m[0] == 0 { 255 } else { 0 };
                    }
                }
                _ => image.chunks_exact_mut(4).for_each(|p| p[3] = 255),
            }
        } else if image.chunks_exact(4).all(|p| p[0] <= p[3] && p[1] <= p[3] && p[2] <= p[3]) {
            // Colors already multiplied by their alpha; PNG wants them plain.
            for p in image.chunks_exact_mut(4).filter(|p| p[3] > 0 && p[3] < 255) {
                for c in 0..3 {
                    p[c] = (p[c] as u32 * 255 / p[3] as u32).min(255) as u8;
                }
            }
        }
        image.chunks_exact_mut(4).for_each(|p| p.swap(0, 2));
        let mut out = Vec::new();
        let mut encoder = png::Encoder::new(&mut out, w, h);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().ok()?;
        writer.write_image_data(&image).ok()?;
        writer.finish().ok()?;
        Some(out)
    }
}

/// Opens a file, folder or link with whatever Windows uses for it.
pub fn shell_open(target: &str) -> bool {
    use windows::core::{HSTRING, PCWSTR};
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let target = HSTRING::from(target);
    let verb = HSTRING::from("open");
    let result = unsafe { ShellExecuteW(None, &verb, &target, PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL) };
    result.0 as usize > 32
}

/// Copies text. `secret` keeps it out of Win+V history, cloud clipboard and clipboard managers.
pub fn copy_text(text: &str, secret: bool) -> Result<(), String> {
    use arboard::SetExtWindows;
    let mut clipboard = arboard::Clipboard::new().map_err(|e| e.to_string())?;
    let set = clipboard.set();
    let set = if secret { set.exclude_from_history().exclude_from_cloud().exclude_from_monitoring() } else { set };
    set.text(text.to_string()).map_err(|e| e.to_string())
}

pub fn read_clipboard_text() -> String {
    arboard::Clipboard::new().and_then(|mut c| c.get_text()).unwrap_or_default()
}

fn exe() -> PathBuf {
    std::env::current_exe().unwrap_or_else(|_| PathBuf::from("Toolshed.exe"))
}

fn classes() -> Option<RegKey> {
    RegKey::predef(HKEY_CURRENT_USER).create_subkey(r"Software\Classes").ok().map(|(k, _)| k)
}

/// Makes `toolshed://` links open this copy of the app. Per-user, so it needs no elevation.
/// Cheap and idempotent: called on every launch so a moved app keeps working.
pub fn register_protocol() {
    let Some(classes) = classes() else { return };
    let command = format!("\"{}\" \"%1\"", exe().display());
    if let Ok((key, _)) = classes.create_subkey("toolshed") {
        let current: String = key.open_subkey(r"shell\open\command").and_then(|k| k.get_value("")).unwrap_or_default();
        if current == command {
            return;
        }
        let _ = key.set_value("", &"URL:Toolshed");
        let _ = key.set_value("URL Protocol", &"");
        if let Ok((icon, _)) = key.create_subkey("DefaultIcon") {
            let _ = icon.set_value("", &format!("\"{}\",0", exe().display()));
        }
        if let Ok((cmd, _)) = key.create_subkey(r"shell\open\command") {
            let _ = cmd.set_value("", &command);
        }
    }
}

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

/// Launch at sign-in, through the same per-user Run key Task Manager's Startup apps page shows.
pub fn autostart_enabled() -> bool {
    RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey_with_flags(RUN_KEY, KEY_READ)
        .and_then(|k| k.get_value::<String, _>("Toolshed"))
        .is_ok()
}

pub fn set_autostart(on: bool) -> Result<(), String> {
    let key = RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags(RUN_KEY, KEY_WRITE).map_err(|e| e.to_string())?;
    if on {
        // Starts in the notification area, with the window ready to show at once.
        key.set_value("Toolshed", &format!("\"{}\" --hidden", exe().display())).map_err(|e| e.to_string())
    } else {
        match key.delete_value("Toolshed") {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e.to_string()),
        }
    }
}

// MARK: The `toolshed` command
//
// Setup's switch adds the app's `bin` folder to your own PATH (HKCU\Environment), or takes it off.
// The machine's PATH is only ever read.

const MACHINE_ENVIRONMENT: &str = r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment";

/// The key whose `Path` the switch edits. A debug build can be pointed at a scratch key with
/// `TOOLSHED_ENV_KEY`, so the switch can be tried without touching the real PATH.
fn environment_key() -> (String, bool) {
    #[cfg(debug_assertions)]
    if let Ok(key) = std::env::var("TOOLSHED_ENV_KEY") {
        if !key.is_empty() {
            return (key, false);
        }
    }
    ("Environment".to_string(), true)
}

/// `bin` beside the app: where `toolshed.exe` is.
pub fn command_line_folder() -> PathBuf {
    exe().parent().map(|dir| dir.join("bin")).unwrap_or_else(|| PathBuf::from("bin"))
}

/// `%VAR%` filled in from this process's environment; anything unknown stays as written.
fn expand(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find('%') {
        let Some(length) = rest[start + 1..].find('%') else { break };
        out.push_str(&rest[..start]);
        match std::env::var(&rest[start + 1..start + 1 + length]) {
            Ok(value) => out.push_str(&value),
            Err(_) => out.push_str(&rest[start..start + length + 2]),
        }
        rest = &rest[start + length + 2..];
    }
    out + rest
}

/// A PATH entry in a form two spellings of one folder share.
fn same_folder(entry: &str, folder: &Path) -> bool {
    let plain = |text: &str| expand(text.trim().trim_matches('"')).trim_end_matches(['\\', '/']).replace('/', "\\").to_lowercase();
    plain(entry) == plain(&folder.to_string_lossy())
}

fn path_value(root: winreg::HKEY, key: &str) -> String {
    RegKey::predef(root).open_subkey_with_flags(key, KEY_READ).and_then(|k| k.get_value::<String, _>("Path")).unwrap_or_default()
}

/// A `toolshed` that some other program put on the PATH.
fn other_toolshed() -> Option<PathBuf> {
    let ours = command_line_folder();
    let all = format!("{};{}", path_value(winreg::enums::HKEY_LOCAL_MACHINE, MACHINE_ENVIRONMENT), path_value(HKEY_CURRENT_USER, &environment_key().0));
    all.split(';').filter(|entry| !entry.trim().is_empty() && !same_folder(entry, &ours)).find_map(|entry| {
        let folder = PathBuf::from(expand(entry.trim().trim_matches('"')));
        ["exe", "cmd", "bat", "com", "ps1"].iter().map(|ext| folder.join(format!("toolshed.{ext}"))).find(|file| file.is_file())
    })
}

pub fn command_line_status() -> Value {
    let folder = command_line_folder();
    let on = path_value(HKEY_CURRENT_USER, &environment_key().0).split(';').any(|entry| same_folder(entry, &folder));
    let program = folder.join("toolshed.exe");
    json!({
        "folder": folder.to_string_lossy(), "program": program.to_string_lossy(), "exists": program.is_file(),
        "on": on, "other": other_toolshed().map(|p| p.to_string_lossy().into_owned()),
    })
}

pub fn set_command_line(on: bool) -> Result<(), String> {
    use winreg::enums::{RegType, REG_EXPAND_SZ};
    use winreg::RegValue;
    let folder = command_line_folder();
    if on {
        if !folder.join("toolshed.exe").is_file() {
            return Err("toolshed.exe isn’t beside this copy of Toolshed.".into());
        }
        if let Some(other) = other_toolshed() {
            return Err(format!("{} is another program’s toolshed, so your PATH was left alone.", other.display()));
        }
    }
    let (name, real) = environment_key();
    let (key, _) = RegKey::predef(HKEY_CURRENT_USER).create_subkey(&name).map_err(|e| e.to_string())?;
    // The value keeps the type it had: a PATH with %VARIABLES% in it has to stay expandable.
    let kind: RegType = match key.get_raw_value("Path") {
        Ok(value) => value.vtype,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => REG_EXPAND_SZ,
        Err(e) => return Err(e.to_string()),
    };
    let current = match key.get_value::<String, _>("Path") {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e.to_string()),
    };
    let present = current.split(';').any(|entry| same_folder(entry, &folder));
    let next = match (on, present) {
        (true, false) => {
            let head = current.trim_end_matches(';');
            if head.is_empty() { folder.to_string_lossy().into_owned() } else { format!("{head};{}", folder.display()) }
        }
        (false, true) => current.split(';').filter(|entry| !same_folder(entry, &folder)).collect::<Vec<_>>().join(";"),
        _ => return Ok(()),
    };
    let bytes: Vec<u8> = next.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    key.set_raw_value("Path", &RegValue { bytes: bytes.into(), vtype: kind }).map_err(|e| e.to_string())?;
    if real {
        announce_environment();
    }
    Ok(())
}

/// Tells Explorer the environment changed, so terminals opened from now on see the new PATH.
fn announce_environment() {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{SendMessageTimeoutW, HWND_BROADCAST, SMTO_ABORTIFHUNG, WM_SETTINGCHANGE};
    let what: Vec<u16> = "Environment\0".encode_utf16().collect();
    unsafe {
        SendMessageTimeoutW(HWND_BROADCAST, WM_SETTINGCHANGE, WPARAM(0), LPARAM(what.as_ptr() as isize), SMTO_ABORTIFHUNG, 3000, None);
    }
}

/// "Open in Toolshed" on the right-click menu of files and folders (under "Show more options" on
/// Windows 11), and a Toolshed entry in "Send to", which passes every selected file at once.
pub fn explorer_menu_enabled() -> bool {
    RegKey::predef(HKEY_CURRENT_USER).open_subkey(r"Software\Classes\*\shell\Toolshed").is_ok()
}

pub fn set_explorer_menu(on: bool) -> Result<(), String> {
    let classes = classes().ok_or("Couldn't open the registry.")?;
    let send_to = std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join(r"Microsoft\Windows\SendTo\Toolshed.lnk"));
    for root in ["*", "Directory"] {
        let path = format!(r"{root}\shell\Toolshed");
        if on {
            let (key, _) = classes.create_subkey(&path).map_err(|e| e.to_string())?;
            key.set_value("", &"Open in Toolshed").map_err(|e| e.to_string())?;
            key.set_value("Icon", &format!("\"{}\",0", exe().display())).map_err(|e| e.to_string())?;
            let (cmd, _) = key.create_subkey("command").map_err(|e| e.to_string())?;
            cmd.set_value("", &format!("\"{}\" \"%1\"", exe().display())).map_err(|e| e.to_string())?;
        } else {
            let _ = classes.delete_subkey_all(&path);
        }
    }
    if let Some(link) = send_to {
        if on {
            let script = format!(
                "$s = (New-Object -ComObject WScript.Shell).CreateShortcut('{}'); $s.TargetPath = '{}'; $s.Save()",
                link.display().to_string().replace('\'', "''"),
                exe().display().to_string().replace('\'', "''")
            );
            let _ = toolshed_kit::shell::powershell(&toolshed_kit::Ctx::silent(), &script);
        } else {
            let _ = std::fs::remove_file(link);
        }
    }
    Ok(())
}

/// Size, kind and date of files, for lists.
pub fn file_info(paths: &[String]) -> Vec<Value> {
    paths
        .iter()
        .map(|p| {
            let path = Path::new(p);
            let meta = std::fs::metadata(path).ok();
            let modified = meta
                .as_ref()
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_millis() as u64);
            json!({
                "path": p,
                "name": toolshed_kit::paths::name(path),
                "size": meta.as_ref().map(|m| m.len()).unwrap_or(0),
                "isDir": meta.as_ref().map(|m| m.is_dir()).unwrap_or(false),
                "exists": meta.is_some(),
                "modified": modified,
            })
        })
        .collect()
}

//! Small helpers shared by the Windows tools: wide strings, times, arguments, the crate's own
//! settings file.

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};
use toolshed_kit::{json, Result, Value};
use windows::core::PCWSTR;

/// A nul-terminated UTF-16 copy for Win32 calls.
pub fn wide(s: impl AsRef<OsStr>) -> Vec<u16> {
    s.as_ref().encode_wide().chain(std::iter::once(0)).collect()
}

/// A path as Win32 wants it, with the `\\?\` prefix so long paths work.
pub fn wide_path(path: &Path) -> Vec<u16> {
    let raw = path.as_os_str().to_string_lossy();
    if raw.starts_with(r"\\?\") || raw.starts_with(r"\\.\") || !path.is_absolute() {
        return wide(path);
    }
    // Behind the prefix Windows takes the path as it is, so forward slashes must go first.
    let text = raw.replace('/', "\\");
    if let Some(unc) = text.strip_prefix(r"\\") {
        return wide(format!(r"\\?\UNC\{unc}"));
    }
    wide(format!(r"\\?\{text}"))
}

/// The text up to the first nul.
pub fn from_wide(buf: &[u16]) -> String {
    let end = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

pub fn pcwstr(buf: &[u16]) -> PCWSTR {
    PCWSTR(buf.as_ptr())
}

pub fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// 100 ns ticks since 1601, as Windows stores times.
pub fn now_filetime() -> u64 {
    now_ms() * 10_000 + 116_444_736_000_000_000
}

/// A FILETIME as milliseconds since 1970; `None` for zero or times before 1970.
pub fn filetime_to_unix_ms(ft: u64) -> Option<u64> {
    ft.checked_sub(116_444_736_000_000_000).map(|t| t / 10_000).filter(|_| ft != 0)
}

/// A random 128-bit id as hex.
pub fn new_id() -> String {
    use std::collections::hash_map::RandomState;
    use std::hash::{BuildHasher, Hasher};
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let mut parts = [0u64; 2];
    for part in &mut parts {
        // RandomState is seeded from the system's random source.
        let mut h = RandomState::new().build_hasher();
        h.write_u64(COUNTER.fetch_add(1, Ordering::Relaxed));
        h.write_u64(now_ms());
        *part = h.finish();
    }
    format!("{:016x}{:016x}", parts[0], parts[1])
}

pub fn base64(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = (b[0] as u32) << 16 | (b[1] as u32) << 8 | b[2] as u32;
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if chunk.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    out
}

// MARK: Arguments of a `call`

pub fn arg_str<'a>(args: &'a Value, key: &str) -> &'a str {
    args.get(key).and_then(Value::as_str).unwrap_or("")
}

pub fn arg_bool(args: &Value, key: &str, default: bool) -> bool {
    match args.get(key) {
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().unwrap_or(0.0) != 0.0,
        Some(Value::String(s)) => matches!(s.as_str(), "true" | "1" | "yes" | "on"),
        _ => default,
    }
}

pub fn arg_f64(args: &Value, key: &str) -> Option<f64> {
    match args.get(key) {
        Some(Value::Number(n)) => n.as_f64(),
        Some(Value::String(s)) => s.trim().parse().ok(),
        _ => None,
    }
}

pub fn arg_u64(args: &Value, key: &str) -> Option<u64> {
    arg_f64(args, key).filter(|v| v.is_finite() && *v >= 0.0).map(|v| v as u64)
}

// MARK: Where this crate keeps its files

/// `%APPDATA%\Toolshed`, or the folder in `TOOLSHED_DATA_DIR` (tests point it at a scratch folder).
pub fn data_dir() -> PathBuf {
    match std::env::var_os("TOOLSHED_DATA_DIR") {
        Some(dir) if !dir.is_empty() => {
            let dir = PathBuf::from(dir);
            let _ = std::fs::create_dir_all(&dir);
            dir
        }
        _ => toolshed_kit::paths::app_data(),
    }
}

static SETTINGS_LOCK: Mutex<()> = Mutex::new(());

fn settings_file() -> PathBuf {
    data_dir().join("windows-tools.json")
}

/// A switch that must be known at launch, before any page opens (reverse scrolling).
pub fn setting_bool(key: &str) -> bool {
    let _guard = SETTINGS_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    std::fs::read(settings_file())
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .and_then(|v| v.get(key).and_then(Value::as_bool))
        .unwrap_or(false)
}

pub fn set_setting_bool(key: &str, value: bool) -> Result<()> {
    let _guard = SETTINGS_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let file = settings_file();
    let mut all = std::fs::read(&file).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()).filter(Value::is_object).unwrap_or_else(|| json!({}));
    all[key] = json!(value);
    write_atomic(&file, serde_json::to_string_pretty(&all)?.as_bytes())
}

/// Writes beside the file, then swaps it in, so a crash can't leave half a file.
pub fn write_atomic(file: &Path, bytes: &[u8]) -> Result<()> {
    let tmp = file.with_extension(format!("tmp{}", std::process::id()));
    std::fs::write(&tmp, bytes)?;
    if let Err(e) = std::fs::rename(&tmp, file) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e.into());
    }
    Ok(())
}

// MARK: Shell

/// Moves a file or folder to the Recycle Bin, on a thread of its own: the `trash` crate needs a
/// single-threaded COM apartment, and a thread that has run another tool is already multithreaded.
pub fn recycle(path: &Path) -> std::result::Result<(), String> {
    let path = path.to_path_buf();
    std::thread::spawn(move || trash::delete(path).map_err(|e| e.to_string())).join().unwrap_or_else(|_| Err("the Recycle Bin didn't answer".into()))
}

/// Opens a Settings page, a folder or a link the way double-clicking would.
pub fn open_uri(uri: &str) -> Result<()> {
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let target = wide(uri);
    let verb = wide("open");
    let result = unsafe { ShellExecuteW(None, pcwstr(&verb), pcwstr(&target), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL) };
    if result.0 as isize > 32 {
        Ok(())
    } else {
        Err(toolshed_kit::err!("Couldn't open {uri}."))
    }
}

/// `%VAR%` expanded the way Windows does for registry strings.
pub fn expand_env(text: &str) -> String {
    use windows::Win32::System::Environment::ExpandEnvironmentStringsW;
    if !text.contains('%') {
        return text.to_string();
    }
    let source = wide(text);
    let mut buf = vec![0u16; 1024];
    loop {
        let needed = unsafe { ExpandEnvironmentStringsW(pcwstr(&source), Some(&mut buf)) } as usize;
        if needed == 0 {
            return text.to_string();
        }
        if needed <= buf.len() {
            return from_wide(&buf);
        }
        buf = vec![0u16; needed + 1];
    }
}

/// A string from a program's version resource ("CompanyName", "FileDescription", "ProductName").
pub fn version_string(path: &Path, field: &str) -> Option<String> {
    use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
    let file = wide(path);
    unsafe {
        let mut handle = 0u32;
        let size = GetFileVersionInfoSizeW(pcwstr(&file), Some(&mut handle));
        if size == 0 {
            return None;
        }
        let mut data = vec![0u8; size as usize];
        GetFileVersionInfoW(pcwstr(&file), Some(0), size, data.as_mut_ptr().cast()).ok()?;

        // The languages the resource was written in; most files have one.
        let mut pairs: Vec<(u16, u16)> = Vec::new();
        let mut ptr = std::ptr::null_mut();
        let mut len = 0u32;
        let query = wide(r"\VarFileInfo\Translation");
        if VerQueryValueW(data.as_ptr().cast(), pcwstr(&query), &mut ptr, &mut len).as_bool() && !ptr.is_null() {
            let words = std::slice::from_raw_parts(ptr as *const u16, len as usize / 2);
            pairs.extend(words.chunks_exact(2).map(|w| (w[0], w[1])));
        }
        pairs.push((0x0409, 0x04B0));
        pairs.push((0x0409, 0x04E4));
        pairs.push((0x0000, 0x04B0));
        for (lang, codepage) in pairs {
            let query = wide(format!(r"\StringFileInfo\{lang:04x}{codepage:04x}\{field}"));
            let mut ptr = std::ptr::null_mut();
            let mut len = 0u32;
            if VerQueryValueW(data.as_ptr().cast(), pcwstr(&query), &mut ptr, &mut len).as_bool() && !ptr.is_null() && len > 0 {
                let text = from_wide(std::slice::from_raw_parts(ptr as *const u16, len as usize));
                let text = text.trim();
                if !text.is_empty() {
                    return Some(text.to_string());
                }
            }
        }
        None
    }
}

/// Splits a command line as stored in the registry into the program and the rest.
/// `"C:\Program Files\App\app.exe" --min` and `C:\Program Files\App\app.exe --min` both work.
pub fn split_command(command: &str) -> (String, String) {
    let command = command.trim();
    if let Some(rest) = command.strip_prefix('"') {
        return match rest.find('"') {
            Some(end) => (expand_env(&rest[..end]), rest[end + 1..].trim().to_string()),
            None => (expand_env(rest), String::new()),
        };
    }
    let expanded = expand_env(command);
    // Unquoted with spaces: the program is the shortest prefix, ending at a space, that is a file.
    let mut at = 0;
    while let Some(next) = expanded[at..].find(' ') {
        let end = at + next;
        let head = &expanded[..end];
        if looks_like_program(head) {
            return (head.to_string(), expanded[end..].trim().to_string());
        }
        at = end + 1;
    }
    if looks_like_program(&expanded) || !expanded.contains(' ') {
        return (expanded, String::new());
    }
    match expanded.split_once(' ') {
        Some((program, rest)) => (program.to_string(), rest.trim().to_string()),
        None => (expanded, String::new()),
    }
}

fn looks_like_program(text: &str) -> bool {
    let path = Path::new(text);
    path.extension().is_some() && path.is_absolute() && path.is_file()
}

/// Whether this process has administrator rights right now.
pub fn is_elevated() -> bool {
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY};
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    unsafe {
        let mut token = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
            return false;
        }
        let mut elevation = TOKEN_ELEVATION::default();
        let mut len = 0u32;
        let ok = GetTokenInformation(token, TokenElevation, Some((&mut elevation as *mut TOKEN_ELEVATION).cast()), std::mem::size_of::<TOKEN_ELEVATION>() as u32, &mut len).is_ok();
        let _ = CloseHandle(token);
        ok && elevation.TokenIsElevated != 0
    }
}

#[cfg(test)]
mod wide_path_tests {
    #[test]
    fn forward_slashes_are_turned_round() {
        let wide = super::wide_path(std::path::Path::new("C:/Windows/Temp"));
        assert_eq!(super::from_wide(&wide), r"\\?\C:\Windows\Temp");
    }
}

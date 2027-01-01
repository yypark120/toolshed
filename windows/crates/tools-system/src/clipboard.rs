//! Clipboard History: records text copied while Toolshed runs. A hidden message-only window on its
//! own thread gets `WM_CLIPBOARDUPDATE`; nothing polls. Copies that password managers mark as
//! private are skipped, using the formats Windows documents for clipboard monitors.

use crate::util::{arg_bool, arg_str, arg_u64, data_dir, from_wide, new_id, now_ms, pcwstr, wide, write_atomic};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::Duration;
use toolshed_kit::{bail, json, Ctx, CustomUi, Result, Ui, Value};
use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::DataExchange::{
    AddClipboardFormatListener, CloseClipboard, EmptyClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
    RegisterClipboardFormatW, RemoveClipboardFormatListener, SetClipboardData,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, RegisterClassW, TranslateMessage, HWND_MESSAGE, MSG, WINDOW_EX_STYLE, WINDOW_STYLE,
    WM_CLIPBOARDUPDATE, WNDCLASSW,
};

const CF_UNICODETEXT: u32 = 13;
/// Unpinned items kept, newest first (the Mac keeps the same number).
const KEEP: usize = 300;
/// The page shows at most this many rows and this much of each (three lines never need more).
const SHOWN: usize = 150;
const SHOWN_CHARS: usize = 20_000;

/// One entry, as the tray menu needs it.
#[derive(Debug, Clone)]
pub struct Clip {
    pub id: String,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Item {
    id: String,
    text: String,
    /// Milliseconds since 1970.
    date: u64,
    #[serde(default)]
    pinned: bool,
}

struct History {
    items: Vec<Item>,
    paused: bool,
    /// The saved history has been read (or there is none). Until then nothing is written, so a
    /// failed read can't replace the saved history with an empty one.
    loaded: bool,
    /// Counts changes, for the page's `watch`.
    revision: u64,
}

static HISTORY: Mutex<History> = Mutex::new(History { items: Vec::new(), paused: false, loaded: false, revision: 0 });
static CHANGED: Condvar = Condvar::new();
static STARTED: AtomicBool = AtomicBool::new(false);

fn lock() -> MutexGuard<'static, History> {
    let mut history = HISTORY.lock().unwrap_or_else(|e| e.into_inner());
    if !history.loaded {
        load(&mut history);
    }
    history
}

fn file() -> std::path::PathBuf {
    data_dir().join("clipboard.dat")
}

// MARK: Public API (tray menu, startup)

/// The newest entries, pinned ones first, as the tray menu shows them.
pub fn recent(limit: usize) -> Vec<Clip> {
    let history = lock();
    sorted(&history.items).into_iter().take(limit).map(|i| Clip { id: i.id.clone(), text: i.text.clone() }).collect()
}

/// Puts an entry back on the clipboard. False if the id is gone or the clipboard is busy.
pub fn copy(id: &str) -> bool {
    let text = {
        let history = lock();
        history.items.iter().find(|i| i.id == id).map(|i| i.text.clone())
    };
    match text {
        Some(text) => set_clipboard_text(&text, false).is_ok(),
        None => false,
    }
}

/// A menu title for an entry: its first non-empty line, trimmed and cut to 48 characters. Reads
/// only as far as it has to, since a clip can be many megabytes.
pub fn preview(text: &str) -> String {
    let is_newline = |c: char| matches!(c, '\n' | '\r' | '\u{0B}' | '\u{0C}' | '\u{85}' | '\u{2028}' | '\u{2029}');
    let is_space = |c: char| c.is_whitespace() && !is_newline(c);
    let start = text.trim_start_matches(is_newline);
    if start.is_empty() {
        let mut chars = text.chars();
        let head: String = chars.by_ref().take(48).collect();
        return if chars.next().is_none() { head } else { head.chars().take(47).collect::<String>() + "…" };
    }
    let body = start.trim_start_matches(is_space);
    let mut chars = body.chars();
    let head: Vec<char> = chars.by_ref().take(48).collect();
    // More than 48 characters follow only if something other than a space does, before the line ends.
    let rest = chars.find(|c| !is_space(*c));
    if matches!(rest, Some(c) if !is_newline(c)) && !head.iter().any(|c| is_newline(*c)) {
        return head[..47].iter().collect::<String>() + "…";
    }
    let line: String = head.into_iter().take_while(|c| !is_newline(*c)).collect();
    line.trim_matches(is_space).to_string()
}

/// Starts watching the clipboard. Returns at once; safe to call more than once.
pub fn start() {
    if STARTED.swap(true, Ordering::SeqCst) {
        return;
    }
    let spawned = std::thread::Builder::new().name("toolshed-clipboard".into()).spawn(|| {
        drop(lock()); // reads the saved history here, off the caller's thread
        unsafe { watch_clipboard() };
        STARTED.store(false, Ordering::SeqCst);
    });
    if spawned.is_err() {
        STARTED.store(false, Ordering::SeqCst);
    }
}

pub fn is_watching() -> bool {
    STARTED.load(Ordering::SeqCst)
}

// MARK: The history

/// Pinned first, then newest first.
fn sorted(items: &[Item]) -> Vec<&Item> {
    let mut all: Vec<&Item> = items.iter().collect();
    all.sort_by(|a, b| b.pinned.cmp(&a.pinned).then(b.date.cmp(&a.date)));
    all
}

/// Pinned items, then the newest unpinned ones up to the limit.
fn trim(items: Vec<Item>) -> Vec<Item> {
    let (pinned, recent): (Vec<Item>, Vec<Item>) = items.into_iter().partition(|i| i.pinned);
    pinned.into_iter().chain(recent.into_iter().take(KEEP)).collect()
}

fn load(history: &mut History) {
    let path = file();
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            history.loaded = true;
            return;
        }
        Err(_) => return, // busy or unreadable right now: try again on the next use
    };
    match unprotect(&bytes).and_then(|plain| serde_json::from_slice::<Vec<Item>>(&plain).ok()) {
        Some(saved) => {
            // Anything copied while waiting goes on top.
            if history.items.is_empty() {
                history.items = saved;
            } else {
                let new: std::collections::HashSet<&str> = history.items.iter().map(|i| i.text.as_str()).collect();
                let older: Vec<Item> = saved.into_iter().filter(|i| i.pinned || !new.contains(i.text.as_str())).collect();
                let mut all = std::mem::take(&mut history.items);
                all.extend(older);
                history.items = trim(all);
            }
        }
        None => {
            // Written by another Windows account or damaged: set it aside so history works again.
            let _ = std::fs::rename(&path, path.with_extension("bad"));
        }
    }
    history.loaded = true;
}

fn save(history: &mut History) {
    history.revision += 1;
    CHANGED.notify_all();
    if !history.loaded {
        return;
    }
    if let Ok(plain) = serde_json::to_vec(&history.items) {
        if let Some(sealed) = protect(&plain) {
            let _ = write_atomic(&file(), &sealed);
        }
    }
}

/// Adds copied text on top. False if it was skipped (paused, or nothing but white space).
pub(crate) fn record(text: &str) -> bool {
    let mut history = lock();
    if history.paused || text.trim().is_empty() {
        return false;
    }
    history.items.retain(|i| i.pinned || i.text != text);
    history.items.insert(0, Item { id: new_id(), text: text.to_string(), date: now_ms(), pinned: false });
    history.items = trim(std::mem::take(&mut history.items));
    save(&mut history);
    true
}

// MARK: Encryption at rest
// The Mac's file is protected while the screen is locked. Here the file is sealed with the
// Windows account's key (DPAPI), so other accounts and anyone reading the disk can't open it.

fn protect(plain: &[u8]) -> Option<Vec<u8>> {
    crypt(plain, true)
}

fn unprotect(sealed: &[u8]) -> Option<Vec<u8>> {
    crypt(sealed, false)
}

fn crypt(input: &[u8], seal: bool) -> Option<Vec<u8>> {
    use windows::Win32::Foundation::{LocalFree, HLOCAL};
    use windows::Win32::Security::Cryptography::{CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB};
    let source = CRYPT_INTEGER_BLOB { cbData: input.len() as u32, pbData: input.as_ptr() as *mut u8 };
    let mut out = CRYPT_INTEGER_BLOB::default();
    unsafe {
        let result = if seal {
            CryptProtectData(&source, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out)
        } else {
            CryptUnprotectData(&source, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out)
        };
        result.ok()?;
        if out.pbData.is_null() {
            return None;
        }
        let bytes = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        let _ = LocalFree(Some(HLOCAL(out.pbData.cast())));
        Some(bytes)
    }
}

// MARK: The clipboard itself

fn format(name: &str) -> u32 {
    let name = wide(name);
    unsafe { RegisterClipboardFormatW(pcwstr(&name)) }
}

/// Opens the clipboard, waiting briefly if another program has it.
fn open_clipboard(owner: Option<HWND>) -> bool {
    for _ in 0..12 {
        if unsafe { OpenClipboard(owner) }.is_ok() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    false
}

/// The clipboard's text, unless the copy is marked as not for clipboard histories.
pub(crate) fn read_clipboard_text() -> Option<String> {
    unsafe {
        // Set by password managers and by Windows' own "copy without history" paths.
        if IsClipboardFormatAvailable(format("ExcludeClipboardContentFromMonitorProcessing")).is_ok() {
            return None;
        }
        if IsClipboardFormatAvailable(format("Clipboard Viewer Ignore")).is_ok() {
            return None;
        }
        if IsClipboardFormatAvailable(CF_UNICODETEXT).is_err() {
            return None;
        }
        if !open_clipboard(None) {
            return None;
        }
        let text = (|| {
            // "CanIncludeInClipboardHistory" holds a DWORD: 0 means keep it out of histories.
            let can_include = format("CanIncludeInClipboardHistory");
            if IsClipboardFormatAvailable(can_include).is_ok() {
                if let Ok(handle) = GetClipboardData(can_include) {
                    let global = HGLOBAL(handle.0);
                    let ptr = GlobalLock(global) as *const u8;
                    if !ptr.is_null() {
                        let size = GlobalSize(global);
                        let value = if size >= 4 { std::ptr::read_unaligned(ptr as *const u32) } else { 1 };
                        let _ = GlobalUnlock(global);
                        if value == 0 {
                            return None;
                        }
                    }
                }
            }
            let handle = GetClipboardData(CF_UNICODETEXT).ok()?;
            let global = HGLOBAL(handle.0);
            let ptr = GlobalLock(global) as *const u16;
            if ptr.is_null() {
                return None;
            }
            let units = GlobalSize(global) / 2;
            let text = from_wide(std::slice::from_raw_parts(ptr, units));
            let _ = GlobalUnlock(global);
            Some(text)
        })();
        let _ = CloseClipboard();
        text
    }
}

/// Replaces the clipboard with text. `secret` marks it so clipboard histories (this one and
/// Windows' own) leave it out.
pub(crate) fn set_clipboard_text(text: &str, secret: bool) -> Result<()> {
    unsafe {
        if !open_clipboard(None) {
            bail!("The clipboard is busy. Try again.");
        }
        let result = (|| -> Result<()> {
            EmptyClipboard()?;
            let units: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
            put(CF_UNICODETEXT, units.as_ptr().cast(), units.len() * 2)?;
            if secret {
                let zero = 0u32.to_le_bytes();
                put(format("ExcludeClipboardContentFromMonitorProcessing"), zero.as_ptr(), 4)?;
                put(format("CanIncludeInClipboardHistory"), zero.as_ptr(), 4)?;
                put(format("CanUploadToCloudClipboard"), zero.as_ptr(), 4)?;
            }
            Ok(())
        })();
        let _ = CloseClipboard();
        result
    }
}

/// Hands one format's bytes to the open clipboard.
unsafe fn put(format: u32, bytes: *const u8, len: usize) -> Result<()> {
    let global = GlobalAlloc(GMEM_MOVEABLE, len)?;
    let ptr = GlobalLock(global) as *mut u8;
    if ptr.is_null() {
        let _ = GlobalFree(Some(global));
        bail!("Out of memory.");
    }
    std::ptr::copy_nonoverlapping(bytes, ptr, len);
    let _ = GlobalUnlock(global);
    if SetClipboardData(format, Some(HANDLE(global.0))).is_err() {
        // The clipboard owns the memory only once it has accepted it.
        let _ = GlobalFree(Some(global));
        bail!("Couldn't write to the clipboard.");
    }
    Ok(())
}

unsafe extern "system" fn window_proc(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if message == WM_CLIPBOARDUPDATE {
        if let Some(text) = read_clipboard_text() {
            record(&text);
        }
        return LRESULT(0);
    }
    DefWindowProcW(hwnd, message, wparam, lparam)
}

/// Runs the hidden window's message loop. Returns only if the window can't be made.
unsafe fn watch_clipboard() {
    let class = wide("ToolshedClipboardWatcher");
    let Ok(module) = GetModuleHandleW(None) else { return };
    let wc = WNDCLASSW { lpfnWndProc: Some(window_proc), hInstance: module.into(), lpszClassName: pcwstr(&class), ..Default::default() };
    RegisterClassW(&wc); // fails harmlessly if a previous watcher registered it
    let Ok(hwnd) = CreateWindowExW(WINDOW_EX_STYLE(0), pcwstr(&class), pcwstr(&class), WINDOW_STYLE(0), 0, 0, 0, 0, Some(HWND_MESSAGE), None, Some(module.into()), None)
    else {
        return;
    };
    if AddClipboardFormatListener(hwnd).is_err() {
        return;
    }
    let mut msg = MSG::default();
    while GetMessageW(&mut msg, None, 0, 0).as_bool() {
        let _ = TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
    let _ = RemoveClipboardFormatListener(hwnd);
}

// MARK: The page

pub(crate) fn ui() -> Ui {
    CustomUi::new("clipboard-history").ui()
}

fn list(args: &Value) -> Value {
    let search = arg_str(args, "search").to_lowercase();
    let limit = arg_u64(args, "limit").map(|n| n as usize).unwrap_or(SHOWN).clamp(1, 1000);
    let history = lock();
    let matching: Vec<&Item> = sorted(&history.items).into_iter().filter(|i| search.is_empty() || i.text.to_lowercase().contains(&search)).collect();
    let items: Vec<Value> = matching
        .iter()
        .take(limit)
        .map(|i| {
            let cut = i.text.char_indices().nth(SHOWN_CHARS).map(|(at, _)| at);
            json!({
                "id": i.id,
                "text": match cut { Some(at) => &i.text[..at], None => &i.text[..] },
                "truncated": cut.is_some(),
                "length": i.text.len(),
                "time": i.date,
                "pinned": i.pinned,
            })
        })
        .collect();
    json!({
        "items": items,
        "matching": matching.len(),
        "total": history.items.len(),
        "paused": history.paused,
        "watching": is_watching(),
        "revision": history.revision,
    })
}

pub(crate) fn call(ctx: &Ctx, action: &str, args: &Value) -> Result<Value> {
    // Opening the page is enough to start recording, in case the app didn't at launch.
    start();
    let id = arg_str(args, "id");
    match action {
        "list" => {}
        "copy" => {
            if !copy(id) {
                bail!("That item is no longer in the history.");
            }
        }
        "pin" => {
            let mut history = lock();
            if let Some(item) = history.items.iter_mut().find(|i| i.id == id) {
                item.pinned = !item.pinned;
                save(&mut history);
            }
        }
        "delete" => {
            let mut history = lock();
            history.items.retain(|i| i.id != id);
            save(&mut history);
        }
        "clear" => {
            let mut history = lock();
            history.items.retain(|i| i.pinned);
            save(&mut history);
        }
        "pause" => {
            let mut history = lock();
            history.paused = arg_bool(args, "paused", !history.paused);
            history.revision += 1;
            CHANGED.notify_all();
        }
        "watch" => {
            // Runs until cancelled, telling the page whenever the history changes.
            let mut seen = lock().revision;
            while !ctx.is_cancelled() {
                let history = lock();
                let (history, _) = CHANGED.wait_timeout_while(history, Duration::from_millis(250), |h| h.revision == seen).unwrap_or_else(|e| e.into_inner());
                if history.revision != seen {
                    seen = history.revision;
                    drop(history);
                    ctx.emit("changed", json!({ "revision": seen }));
                }
            }
            return Ok(json!({ "revision": seen }));
        }
        _ => bail!("Clipboard History has no action called {action}."),
    }
    Ok(list(args))
}

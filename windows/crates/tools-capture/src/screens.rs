//! The displays and windows that can be recorded.

use windows::core::{BOOL, PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows::Win32::Graphics::Gdi::{EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO};
use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
use windows::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION};
use windows::Win32::UI::HiDpi::{SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
use windows::Win32::UI::WindowsAndMessaging::*;

pub struct Display {
    pub id: u64,
    pub width: u32,
    pub height: u32,
    pub primary: bool,
}

pub struct WindowInfo {
    pub id: u64,
    pub app: String,
    pub title: String,
}

/// Runs `f` seeing real pixels, whatever the calling thread's scaling mode.
fn in_physical_pixels<T>(f: impl FnOnce() -> T) -> T {
    // SAFETY: changes only this thread's DPI context, and puts it back.
    unsafe {
        let before = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let value = f();
        SetThreadDpiAwarenessContext(before);
        value
    }
}

unsafe extern "system" fn add_monitor(monitor: HMONITOR, _: HDC, _: *mut RECT, list: LPARAM) -> BOOL {
    let list = &mut *(list.0 as *mut Vec<Display>);
    let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    if GetMonitorInfoW(monitor, &mut info).as_bool() {
        let r = info.rcMonitor;
        list.push(Display {
            id: monitor.0 as usize as u64,
            width: (r.right - r.left).max(0) as u32,
            height: (r.bottom - r.top).max(0) as u32,
            primary: info.dwFlags & 1 != 0, // MONITORINFOF_PRIMARY
        });
    }
    true.into()
}

/// The main display first.
pub fn displays() -> Vec<Display> {
    let mut list: Vec<Display> = Vec::new();
    in_physical_pixels(|| {
        // SAFETY: the callback only touches `list`, which outlives the call.
        unsafe {
            let _ = EnumDisplayMonitors(None, None, Some(add_monitor), LPARAM(&mut list as *mut _ as isize));
        }
    });
    list.sort_by_key(|d| !d.primary);
    list
}

unsafe extern "system" fn add_window(window: HWND, list: LPARAM) -> BOOL {
    (*(list.0 as *mut Vec<HWND>)).push(window);
    true.into()
}

fn top_level() -> Vec<HWND> {
    let mut list: Vec<HWND> = Vec::new();
    // SAFETY: the callback only touches `list`, which outlives the call.
    unsafe {
        let _ = EnumWindows(Some(add_window), LPARAM(&mut list as *mut _ as isize));
    }
    list
}

fn process_of(window: HWND) -> u32 {
    let mut pid = 0;
    // SAFETY: writes to the local only.
    unsafe {
        GetWindowThreadProcessId(window, Some(&mut pid));
    }
    pid
}

/// This process's own top-level windows.
pub fn own_windows() -> Vec<HWND> {
    let me = std::process::id();
    top_level().into_iter().filter(|&w| process_of(w) == me).collect()
}

fn executable(pid: u32) -> Option<Vec<u16>> {
    // SAFETY: the handle is closed before returning; the buffer length is passed along.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut name = vec![0u16; 1024];
        let mut len = name.len() as u32;
        let ok = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(name.as_mut_ptr()), &mut len);
        let _ = CloseHandle(process);
        ok.ok()?;
        name.truncate(len as usize);
        name.push(0);
        Some(name)
    }
}

/// The name a program calls itself ("Microsoft Edge"), from its version information.
fn description(path: &[u16]) -> Option<String> {
    // SAFETY: sizes come from the API itself and the block outlives the pointers into it.
    unsafe {
        let size = GetFileVersionInfoSizeW(PCWSTR(path.as_ptr()), None);
        if size == 0 {
            return None;
        }
        let mut block = vec![0u8; size as usize];
        GetFileVersionInfoW(PCWSTR(path.as_ptr()), None, size, block.as_mut_ptr() as *mut _).ok()?;
        let query = |sub: &str| -> Option<(*const u16, u32)> {
            let sub: Vec<u16> = sub.encode_utf16().chain([0]).collect();
            let mut ptr = std::ptr::null_mut();
            let mut len = 0u32;
            (VerQueryValueW(block.as_ptr() as *const _, PCWSTR(sub.as_ptr()), &mut ptr, &mut len).as_bool() && len > 0)
                .then_some((ptr as *const u16, len))
        };
        let (translation, len) = query("\\VarFileInfo\\Translation")?;
        if len < 4 {
            return None;
        }
        let (language, page) = (*translation, *translation.add(1));
        let (text, len) = query(&format!("\\StringFileInfo\\{language:04x}{page:04x}\\FileDescription"))?;
        let text = String::from_utf16_lossy(std::slice::from_raw_parts(text, len as usize));
        let text = text.trim_end_matches('\0').trim();
        (!text.is_empty()).then(|| text.to_string())
    }
}

fn app_name(pid: u32) -> String {
    let Some(path) = executable(pid) else { return "App".into() };
    description(&path).unwrap_or_else(|| {
        let full = String::from_utf16_lossy(&path);
        std::path::Path::new(full.trim_end_matches('\0')).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "App".into())
    })
}

/// The size of a window as it looks on screen (without the invisible resize border).
fn size(window: HWND) -> (i32, i32) {
    let mut r = RECT::default();
    // SAFETY: writes to the local, with its size.
    unsafe {
        if DwmGetWindowAttribute(window, DWMWA_EXTENDED_FRAME_BOUNDS, &mut r as *mut _ as *mut _, std::mem::size_of::<RECT>() as u32).is_err() {
            let _ = GetWindowRect(window, &mut r);
        }
    }
    (r.right - r.left, r.bottom - r.top)
}

/// Real app windows only: on screen, titled, a reasonable size, not Toolshed itself. Sorted by app.
pub fn windows() -> Vec<WindowInfo> {
    let me = std::process::id();
    let mut list: Vec<WindowInfo> = in_physical_pixels(|| {
        top_level()
            .into_iter()
            .filter_map(|window| {
                // SAFETY: queries on a window handle; a window that has gone just fails them.
                unsafe {
                    if !IsWindowVisible(window).as_bool() || IsIconic(window).as_bool() {
                        return None;
                    }
                    if GetWindowLongW(window, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0 != 0 {
                        return None;
                    }
                    let mut cloaked = 0u32;
                    let _ = DwmGetWindowAttribute(window, DWMWA_CLOAKED, &mut cloaked as *mut _ as *mut _, 4);
                    if cloaked != 0 {
                        return None;
                    }
                    let pid = process_of(window);
                    let (w, h) = size(window);
                    if pid == me || w < 120 || h < 80 {
                        return None;
                    }
                    let mut title = [0u16; 512];
                    let n = GetWindowTextW(window, &mut title).max(0) as usize;
                    // The desktop and other bare shell surfaces have no title.
                    if n == 0 {
                        return None;
                    }
                    let mut class = [0u16; 64];
                    let c = GetClassNameW(window, &mut class).max(0) as usize;
                    if String::from_utf16_lossy(&class[..c]) == "Progman" {
                        return None;
                    }
                    Some(WindowInfo { id: window.0 as usize as u64, app: app_name(pid), title: String::from_utf16_lossy(&title[..n]) })
                }
            })
            .collect()
    });
    list.sort_by_key(|w| w.app.to_lowercase());
    list
}

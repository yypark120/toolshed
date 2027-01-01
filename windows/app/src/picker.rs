//! The screen picker: freezes the monitor under the pointer in a full-screen overlay with a
//! magnifier, and hands back a point, a color or a region. Color Picker, Coordinate Picker and
//! Capture Text build on it (the Mac uses NSColorSampler and its own overlay windows).

use serde_json::{json, Value};
use std::sync::mpsc::{channel, Sender};
use std::sync::Mutex;
use tauri::{AppHandle, Manager, PhysicalPosition, PhysicalSize};

struct Shot {
    /// Top-left of the captured monitor on the virtual screen, in physical pixels.
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    /// RGBA, top row first.
    pixels: Vec<u8>,
}

static SHOT: Mutex<Option<Shot>> = Mutex::new(None);
static WAITING: Mutex<Option<Sender<Option<Value>>>> = Mutex::new(None);

/// Copies the monitor under the pointer off the screen.
fn capture() -> Result<Shot, String> {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::Graphics::Gdi::*;
    use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;
    unsafe {
        let mut point = POINT::default();
        let _ = GetCursorPos(&mut point);
        let monitor = MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        if !GetMonitorInfoW(monitor, &mut info).as_bool() {
            return Err("Couldn't read the display.".into());
        }
        let rect = info.rcMonitor;
        let (width, height) = (rect.right - rect.left, rect.bottom - rect.top);
        let screen = GetDC(None);
        let memory = CreateCompatibleDC(Some(screen));
        let header = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height, // top row first
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let bitmap = CreateDIBSection(Some(memory), &header, DIB_RGB_COLORS, &mut bits, None, 0).map_err(|e| e.to_string())?;
        let old = SelectObject(memory, bitmap.into());
        let copied = BitBlt(memory, 0, 0, width, height, Some(screen), rect.left, rect.top, SRCCOPY | CAPTUREBLT);
        let mut pixels = Vec::new();
        if copied.is_ok() && !bits.is_null() {
            let bgra = std::slice::from_raw_parts(bits as *const u8, (width * height * 4) as usize);
            pixels = Vec::with_capacity(bgra.len());
            for px in bgra.chunks_exact(4) {
                pixels.extend_from_slice(&[px[2], px[1], px[0], 255]);
            }
        }
        SelectObject(memory, old);
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(memory);
        ReleaseDC(None, screen);
        if pixels.is_empty() {
            return Err("Couldn't capture the screen.".into());
        }
        Ok(Shot { x: rect.left, y: rect.top, width: width as u32, height: height as u32, pixels })
    }
}

/// `mode` is "point", "color" or "region". `None` when the user pressed Esc.
pub fn pick(app: &AppHandle, mode: &str) -> Result<Option<Value>, String> {
    if WAITING.lock().unwrap().is_some() {
        return Err("A screen pick is already open.".into());
    }
    let main = app.get_webview_window("main");
    let was_visible = main.as_ref().map(|w| w.is_visible().unwrap_or(false)).unwrap_or(false);
    if let Some(window) = &main {
        // Out of the way, so what's behind Toolshed can be picked. Give the desktop a moment to repaint.
        let _ = window.hide();
        std::thread::sleep(std::time::Duration::from_millis(160));
    }
    let restore = |app: &AppHandle| {
        if was_visible {
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.show();
                let _ = window.set_focus();
            }
        }
    };
    let shot = match capture() {
        Ok(shot) => shot,
        Err(e) => {
            restore(app);
            return Err(e);
        }
    };
    let (x, y, width, height) = (shot.x, shot.y, shot.width, shot.height);
    *SHOT.lock().unwrap() = Some(shot);
    let (sender, receiver) = channel();
    *WAITING.lock().unwrap() = Some(sender);

    let script = format!("window.__PICK__ = {};", json!({ "mode": mode, "width": width, "height": height, "x": x, "y": y }));
    let built = tauri::WebviewWindowBuilder::new(app, "picker", tauri::WebviewUrl::App("picker.html".into()))
        .title("Toolshed screen picker")
        .initialization_script(&script)
        .decorations(false)
        .shadow(false)
        .resizable(false)
        .skip_taskbar(true)
        .always_on_top(true)
        .visible(false)
        .build();
    let window = match built {
        Ok(window) => window,
        Err(e) => {
            *WAITING.lock().unwrap() = None;
            *SHOT.lock().unwrap() = None;
            restore(app);
            return Err(e.to_string());
        }
    };
    let _ = window.set_position(PhysicalPosition::new(x, y));
    let _ = window.set_size(PhysicalSize::new(width, height));

    let picked = receiver.recv().unwrap_or(None);
    *WAITING.lock().unwrap() = None;
    if let Some(window) = app.get_webview_window("picker") {
        let _ = window.destroy();
    }
    let result = picked.and_then(|value| finish(mode, &value));
    *SHOT.lock().unwrap() = None;
    restore(app);
    Ok(result)
}

/// Turns the page's answer (pixels inside the shot) into the tool's result (screen pixels).
fn finish(mode: &str, picked: &Value) -> Option<Value> {
    let guard = SHOT.lock().unwrap();
    let shot = guard.as_ref()?;
    let int = |key: &str| picked.get(key).and_then(Value::as_f64).unwrap_or(0.0).round() as i64;
    let px = int("x").clamp(0, shot.width as i64 - 1);
    let py = int("y").clamp(0, shot.height as i64 - 1);
    match mode {
        "color" => {
            let at = ((py as u32 * shot.width + px as u32) * 4) as usize;
            let (r, g, b) = (shot.pixels[at], shot.pixels[at + 1], shot.pixels[at + 2]);
            Some(json!({ "x": shot.x as i64 + px, "y": shot.y as i64 + py, "r": r, "g": g, "b": b, "hex": format!("#{r:02X}{g:02X}{b:02X}") }))
        }
        "region" => {
            let w = int("width").clamp(1, shot.width as i64 - px);
            let h = int("height").clamp(1, shot.height as i64 - py);
            let mut crop = Vec::with_capacity((w * h * 4) as usize);
            for row in py..py + h {
                let start = ((row as u32 * shot.width + px as u32) * 4) as usize;
                crop.extend_from_slice(&shot.pixels[start..start + (w * 4) as usize]);
            }
            let dir = toolshed_kit::paths::temp_dir().ok()?;
            let path = dir.join("region.png");
            let file = std::fs::File::create(&path).ok()?;
            let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), w as u32, h as u32);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            encoder.set_compression(png::Compression::Fast);
            encoder.write_header().ok()?.write_image_data(&crop).ok()?;
            Some(json!({ "x": shot.x as i64 + px, "y": shot.y as i64 + py, "width": w, "height": h, "path": path.to_string_lossy() }))
        }
        // A click is a point; a drag is the rectangle it covered.
        "measure" if picked.get("width").is_some() => {
            let w = int("width").clamp(1, shot.width as i64 - px);
            let h = int("height").clamp(1, shot.height as i64 - py);
            Some(json!({ "x": shot.x as i64 + px, "y": shot.y as i64 + py, "width": w, "height": h }))
        }
        _ => Some(json!({ "x": shot.x as i64 + px, "y": shot.y as i64 + py })),
    }
}

/// The frozen screen, as raw RGBA for the overlay's canvas.
#[tauri::command]
pub fn picker_image() -> tauri::ipc::Response {
    let pixels = SHOT.lock().unwrap().as_ref().map(|s| s.pixels.clone()).unwrap_or_default();
    tauri::ipc::Response::new(pixels)
}

#[tauri::command]
pub fn picker_ready(app: AppHandle) {
    if let Some(window) = app.get_webview_window("picker") {
        let _ = window.show();
        let _ = window.set_focus();
    }
}

/// The overlay's answer; `null` cancels.
#[tauri::command]
pub fn picker_done(result: Option<Value>) {
    cancel_with(result);
}

pub fn cancel_with(result: Option<Value>) {
    if let Some(sender) = WAITING.lock().unwrap().as_ref() {
        let _ = sender.send(result);
    }
}

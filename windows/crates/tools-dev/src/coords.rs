//! Coordinate Picker. The app's screen picker does the overlay; this keeps the picked points,
//! measures drags and names the display. Positions are physical pixels from the top-left corner of
//! the main display, the convention Windows tools and scripts use.

use std::sync::Mutex;
use toolshed_kit::{bail, json, opt_f64, Ctx, CustomUi, Result, Ui, Value};

const KEPT: usize = 20;

#[derive(Clone)]
struct Picked {
    x: i64,
    y: i64,
    display: String,
}

static HISTORY: Mutex<Vec<Picked>> = Mutex::new(Vec::new());

fn history() -> std::sync::MutexGuard<'static, Vec<Picked>> {
    HISTORY.lock().unwrap_or_else(|e| e.into_inner())
}

/// "Display 1", "Display 2 (main)"…, as numbered in Windows Settings for most setups.
#[cfg(windows)]
fn display_at(x: i64, y: i64) -> String {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITORINFOEXW, MONITOR_DEFAULTTONEAREST};
    const PRIMARY: u32 = 1;
    let point = POINT { x: x.clamp(i32::MIN.into(), i32::MAX.into()) as i32, y: y.clamp(i32::MIN.into(), i32::MAX.into()) as i32 };
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
    // SAFETY: `info` is a MONITORINFOEXW whose size is set, which the call accepts through the base type.
    let ok = unsafe {
        let monitor = MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST);
        GetMonitorInfoW(monitor, &mut info as *mut MONITORINFOEXW as *mut MONITORINFO).as_bool()
    };
    if !ok {
        return "Display".into();
    }
    let len = info.szDevice.iter().position(|&c| c == 0).unwrap_or(info.szDevice.len());
    let device = String::from_utf16_lossy(&info.szDevice[..len]);
    let number: String = device.chars().rev().take_while(char::is_ascii_digit).collect::<String>().chars().rev().collect();
    let main = if info.monitorInfo.dwFlags & PRIMARY != 0 { " (main)" } else { "" };
    format!("Display {number}{main}")
}

#[cfg(not(windows))]
fn display_at(_x: i64, _y: i64) -> String {
    "Display".into()
}

#[cfg(windows)]
fn cursor() -> Option<(i64, i64)> {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;
    let mut point = POINT::default();
    // SAFETY: the call only writes the point it is given.
    unsafe { GetCursorPos(&mut point) }.ok()?;
    Some((point.x.into(), point.y.into()))
}

#[cfg(not(windows))]
fn cursor() -> Option<(i64, i64)> {
    None
}

/// Width, height and straight-line distance between two points.
pub fn measure(from: (i64, i64), to: (i64, i64)) -> (i64, i64, f64) {
    let (w, h) = ((to.0 - from.0).abs(), (to.1 - from.1).abs());
    (w, h, (w as f64).hypot(h as f64))
}

fn listed() -> Value {
    let rows: Vec<Value> = history().iter().map(|p| json!({ "label": p.display, "value": format!("{}, {}", p.x, p.y) })).collect();
    json!(rows)
}

fn point(v: &Value) -> Result<(i64, i64)> {
    let x = opt_f64(v, "x", f64::NAN);
    let y = opt_f64(v, "y", f64::NAN);
    if !x.is_finite() || !y.is_finite() {
        bail!("No point was picked.");
    }
    Ok((x as i64, y as i64))
}

pub fn ui() -> Ui {
    CustomUi::new("coordinate-picker").ui()
}

/// Actions: `add` (the screen picker's result: {x, y} for a click, {x, y, width, height} for a
/// drag) → {rows, copy?}; `measure` {from, to} → {width, height, distance, copy}; `cursor`;
/// `list`; `clear`.
pub fn call(_ctx: &Ctx, action: &str, args: &Value) -> Result<Value> {
    match action {
        "add" => {
            let (x, y) = point(args)?;
            let width = opt_f64(args, "width", 0.0).abs();
            let height = opt_f64(args, "height", 0.0).abs();
            // A drag also copies its size; the recorded point is where it starts.
            let copy = (width.hypot(height) > 4.0).then(|| format!("{} × {} px", width as i64, height as i64));
            let display = display_at(x, y);
            let mut list = history();
            list.insert(0, Picked { x, y, display });
            list.truncate(KEPT);
            drop(list);
            Ok(json!({ "rows": listed(), "copy": copy }))
        }
        "measure" => {
            let (width, height, distance) = measure(point(&args["from"])?, point(&args["to"])?);
            Ok(json!({ "width": width, "height": height, "distance": distance, "copy": format!("{width} × {height} px") }))
        }
        "cursor" => {
            let Some((x, y)) = cursor() else { bail!("Couldn't read the pointer position.") };
            Ok(json!({ "x": x, "y": y, "display": display_at(x, y) }))
        }
        "list" => Ok(json!({ "rows": listed() })),
        "clear" => {
            history().clear();
            Ok(json!({ "rows": [] }))
        }
        other => bail!("Unknown action {other}."),
    }
}

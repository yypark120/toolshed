//! Display Control: DDC/CI for external monitors (built into Windows, so no helper program like
//! the Mac's m1ddc) and WMI for a laptop's own panel.

use crate::util::{arg_f64, arg_str, from_wide};
use toolshed_kit::{bail, json, shell, Ctx, CustomUi, Result, Ui, Value};
use windows::core::BOOL;
use windows::Win32::Devices::Display::{
    DestroyPhysicalMonitors, DisplayConfigGetDeviceInfo, GetDisplayConfigBufferSizes, GetNumberOfPhysicalMonitorsFromHMONITOR, GetPhysicalMonitorsFromHMONITOR,
    GetVCPFeatureAndVCPFeatureReply, QueryDisplayConfig, SetVCPFeature, DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
    DISPLAYCONFIG_DEVICE_INFO_HEADER, DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_PATH_INFO, DISPLAYCONFIG_SOURCE_DEVICE_NAME, DISPLAYCONFIG_TARGET_DEVICE_NAME,
    PHYSICAL_MONITOR, QDC_ONLY_ACTIVE_PATHS,
};
use windows::Win32::Foundation::{LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFOEXW};

/// VCP codes from the MCCS standard.
const FEATURES: [(&str, u8); 3] = [("brightness", 0x10), ("contrast", 0x12), ("volume", 0x62)];

/// (GDI device name, friendly name, is the built-in panel) for each active screen.
fn names() -> Vec<(String, String, bool)> {
    let mut found = Vec::new();
    unsafe {
        let (mut paths_len, mut modes_len) = (0u32, 0u32);
        if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut paths_len, &mut modes_len).0 != 0 {
            return found;
        }
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); paths_len as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); modes_len as usize];
        if QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS, &mut paths_len, paths.as_mut_ptr(), &mut modes_len, modes.as_mut_ptr(), None).0 != 0 {
            return found;
        }
        paths.truncate(paths_len as usize);
        for path in &paths {
            let mut source = DISPLAYCONFIG_SOURCE_DEVICE_NAME {
                header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                    r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
                    size: std::mem::size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32,
                    adapterId: path.sourceInfo.adapterId,
                    id: path.sourceInfo.id,
                },
                ..Default::default()
            };
            let mut target = DISPLAYCONFIG_TARGET_DEVICE_NAME {
                header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                    r#type: DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
                    size: std::mem::size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32,
                    adapterId: path.targetInfo.adapterId,
                    id: path.targetInfo.id,
                },
                ..Default::default()
            };
            if DisplayConfigGetDeviceInfo(&mut source.header) != 0 || DisplayConfigGetDeviceInfo(&mut target.header) != 0 {
                continue;
            }
            // LVDS, embedded DisplayPort, embedded UDI and "internal".
            let technology = target.outputTechnology.0 as u32;
            let internal = matches!(technology, 6 | 11 | 13 | 0x8000_0000);
            found.push((from_wide(&source.viewGdiDeviceName), from_wide(&target.monitorFriendlyDeviceName), internal));
        }
    }
    found
}

unsafe extern "system" fn collect(monitor: HMONITOR, _: HDC, _: *mut RECT, out: LPARAM) -> BOOL {
    (*(out.0 as *mut Vec<HMONITOR>)).push(monitor);
    true.into()
}

/// The physical monitors, closed again when dropped.
struct Physical(Vec<PHYSICAL_MONITOR>);

impl Drop for Physical {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyPhysicalMonitors(&self.0);
        }
    }
}

/// Calls `f(id, friendly name, internal, monitor)` for every physical monitor.
fn each_monitor(mut f: impl FnMut(String, String, bool, &PHYSICAL_MONITOR)) {
    let mut screens: Vec<HMONITOR> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(collect), LPARAM(&mut screens as *mut _ as isize));
    }
    let names = names();
    for screen in screens {
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        if !unsafe { GetMonitorInfoW(screen, (&mut info as *mut MONITORINFOEXW).cast()) }.as_bool() {
            continue;
        }
        let device = from_wide(&info.szDevice);
        let mut count = 0u32;
        if unsafe { GetNumberOfPhysicalMonitorsFromHMONITOR(screen, &mut count) }.is_err() || count == 0 {
            continue;
        }
        let mut monitors = Physical(vec![PHYSICAL_MONITOR::default(); count as usize]);
        if unsafe { GetPhysicalMonitorsFromHMONITOR(screen, &mut monitors.0) }.is_err() {
            monitors.0.clear();
            continue;
        }
        let matched: Vec<&(String, String, bool)> = names.iter().filter(|(d, _, _)| *d == device).collect();
        for (index, monitor) in monitors.0.iter().enumerate() {
            let description = { monitor.szPhysicalMonitorDescription };
            let (name, internal) = match matched.get(index) {
                Some((_, friendly, internal)) if !friendly.is_empty() => (friendly.clone(), *internal),
                Some((_, _, internal)) => (if *internal { "Built-in display".into() } else { from_wide(&description) }, *internal),
                None => (from_wide(&description), false),
            };
            f(format!("{device}#{index}"), name, internal, monitor);
        }
    }
}

/// A feature's current value and maximum, if the monitor answers for it.
fn read_feature(monitor: &PHYSICAL_MONITOR, code: u8) -> Option<(u32, u32)> {
    let (mut current, mut maximum) = (0u32, 0u32);
    // The bus is slow and now and then drops a message.
    for _ in 0..2 {
        if unsafe { GetVCPFeatureAndVCPFeatureReply(monitor.hPhysicalMonitor, code, None, &mut current, Some(&mut maximum)) } != 0 && maximum > 0 {
            return Some((current, maximum));
        }
    }
    None
}

fn percent(current: u32, maximum: u32) -> u32 {
    (current as f64 * 100.0 / maximum.max(1) as f64).round().min(100.0) as u32
}

/// The laptop panel's brightness, through WMI. `None` on a desktop PC.
fn panel_brightness(ctx: &Ctx) -> Option<u32> {
    let out = shell::powershell(ctx, "$ErrorActionPreference='SilentlyContinue'; (Get-CimInstance -Namespace root\\wmi -ClassName WmiMonitorBrightness | Select-Object -First 1).CurrentBrightness; exit 0").ok()?;
    out.trim().parse().ok()
}

fn set_panel_brightness(ctx: &Ctx, value: u32) -> Result<()> {
    let script = format!(
        "$ErrorActionPreference='Stop'; $m = Get-CimInstance -Namespace root\\wmi -ClassName WmiMonitorBrightnessMethods | Select-Object -First 1; Invoke-CimMethod -InputObject $m -MethodName WmiSetBrightness -Arguments @{{ Timeout = [uint32]0; Brightness = [byte]{value} }} | Out-Null"
    );
    shell::powershell(ctx, &script).map(|_| ()).map_err(|e| if e.cancelled { e } else { toolshed_kit::err!("Windows couldn't set the screen's brightness.") })
}

/// Every display and what it lets us change.
pub fn list(ctx: &Ctx) -> Vec<Value> {
    let mut found = Vec::new();
    each_monitor(|id, name, internal, monitor| {
        let mut entry = json!({ "id": id, "name": name, "internal": internal, "ddc": false });
        if !internal {
            for (feature, code) in FEATURES {
                if let Some((current, maximum)) = read_feature(monitor, code) {
                    entry[feature] = json!(percent(current, maximum));
                    entry["ddc"] = json!(true);
                }
            }
        }
        found.push(entry);
    });
    if let Some(panel) = found.iter_mut().find(|d| d["internal"] == json!(true)) {
        if let Some(level) = panel_brightness(ctx) {
            panel["brightness"] = json!(level);
        }
    }
    found
}

/// Sets "brightness", "contrast" or "volume" (0–100) on one display.
pub fn set(ctx: &Ctx, id: &str, feature: &str, value: u32) -> Result<()> {
    let Some((_, code)) = FEATURES.iter().find(|(name, _)| *name == feature) else {
        bail!("Display Control can't change {feature}.");
    };
    let value = value.min(100);
    let mut outcome: Option<Result<bool>> = None;
    each_monitor(|found, _, internal, monitor| {
        if found != id {
            return;
        }
        outcome = Some(if internal {
            Ok(true)
        } else {
            match read_feature(monitor, *code) {
                Some((_, maximum)) => {
                    let raw = (value as f64 * maximum as f64 / 100.0).round() as u32;
                    if unsafe { SetVCPFeature(monitor.hPhysicalMonitor, *code, raw) } != 0 {
                        Ok(false)
                    } else {
                        Err(toolshed_kit::err!("The display didn't accept the change."))
                    }
                }
                None => Err(toolshed_kit::err!("This display doesn't let its {feature} be changed.")),
            }
        });
    });
    match outcome {
        Some(Ok(true)) if feature == "brightness" => set_panel_brightness(ctx, value),
        Some(Ok(true)) => bail!("The built-in screen only has a brightness control."),
        Some(Ok(false)) => Ok(()),
        Some(Err(e)) => Err(e),
        None => bail!("That display isn't connected any more."),
    }
}

pub(crate) fn ui() -> Ui {
    CustomUi::new("display-control").ui()
}

pub(crate) fn call(ctx: &Ctx, action: &str, args: &Value) -> Result<Value> {
    match action {
        "list" => {
            let displays = list(ctx);
            let usable = displays.iter().any(|d| FEATURES.iter().any(|(f, _)| d.get(*f).is_some()));
            let note = (!usable).then_some("No displays that support DDC/CI were found. Check that DDC/CI is on in the monitor's own menu.");
            Ok(json!({ "displays": displays, "note": note }))
        }
        // { id, feature, value }
        "set" => {
            let value = arg_f64(args, "value").filter(|v| v.is_finite()).ok_or_else(|| toolshed_kit::err!("No value to set."))?;
            set(ctx, arg_str(args, "id"), arg_str(args, "feature"), value.clamp(0.0, 100.0).round() as u32)?;
            Ok(json!({ "ok": true }))
        }
        _ => bail!("Display Control has no action called {action}."),
    }
}

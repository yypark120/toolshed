//! Battery Health, read straight from the battery driver (`IOCTL_BATTERY_QUERY_*`, the source of
//! `powercfg /batteryreport`). No administrator rights, no WMI, answers in milliseconds.

use crate::util::{from_wide, open_uri};
use std::ffi::c_void;
use toolshed_kit::{bail, json, paths, shell, Ctx, CustomUi, Result, Ui, Value};
use windows::Win32::Devices::DeviceAndDriverInstallation::{
    SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInterfaces, SetupDiGetClassDevsW, SetupDiGetDeviceInterfaceDetailW, DIGCF_DEVICEINTERFACE, DIGCF_PRESENT,
    SP_DEVICE_INTERFACE_DATA, SP_DEVICE_INTERFACE_DETAIL_DATA_W,
};
use windows::Win32::Foundation::{CloseHandle, GENERIC_READ, GENERIC_WRITE, HANDLE};
use windows::Win32::Storage::FileSystem::{CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING};
use windows::Win32::System::Power::{
    BatteryInformation, BatteryManufactureName, BatteryDeviceName, BatteryTemperature, GetSystemPowerStatus, BATTERY_INFORMATION, BATTERY_QUERY_INFORMATION,
    BATTERY_QUERY_INFORMATION_LEVEL, BATTERY_STATUS, BATTERY_WAIT_STATUS, GUID_DEVICE_BATTERY, IOCTL_BATTERY_QUERY_INFORMATION, IOCTL_BATTERY_QUERY_STATUS,
    IOCTL_BATTERY_QUERY_TAG, SYSTEM_POWER_STATUS,
};
use windows::Win32::System::IO::DeviceIoControl;

const BATTERY_CAPACITY_RELATIVE: u32 = 0x4000_0000;
const UNKNOWN_CAPACITY: u32 = 0xFFFF_FFFF;

/// What one battery says about itself. Capacities are in mWh unless `relative` (a few batteries
/// report in their own units, where only the ratio means anything).
#[derive(Debug, Clone, Default)]
pub struct Battery {
    pub name: String,
    pub manufacturer: String,
    pub chemistry: String,
    pub design: u32,
    pub full: u32,
    pub current: u32,
    pub cycles: u32,
    pub charging: bool,
    pub plugged_in: bool,
    pub voltage_mv: u32,
    /// Charge or discharge rate in mW (negative while discharging).
    pub rate_mw: i32,
    pub temperature_c: Option<f64>,
    pub relative: bool,
}

/// Full charge as a percentage of the original design.
pub fn health(design: u32, full: u32) -> Option<u32> {
    (design > 0 && full > 0 && design != UNKNOWN_CAPACITY && full != UNKNOWN_CAPACITY).then(|| (full as f64 / design as f64 * 100.0).round() as u32)
}

/// The page's view of one battery.
pub fn describe(b: &Battery) -> Value {
    let percent = health(b.design, b.full);
    let charge = health(b.full, b.current).map(|p| p.min(100));
    // Apple's wording; Windows doesn't rate a battery, so 80% is the usual replacement line.
    let condition = percent.map(|p| if p >= 80 { "Normal" } else { "Service recommended" });
    let colour = percent.map(|p| if p >= 80 { "good" } else if p >= 60 { "fair" } else { "poor" });
    let unit = if b.relative { "units" } else { "mWh" };
    let mut rows = Vec::new();
    let mut row = |label: &str, value: String| rows.push(json!({ "label": label, "value": value }));
    row("Cycle count", if b.cycles == 0 { "Not reported".into() } else { b.cycles.to_string() });
    row("Charge", charge.map(|c| format!("{c}%")).unwrap_or_else(|| "Unknown".into()));
    row("Charging", if b.charging { "Yes" } else { "No" }.into());
    row("Plugged in", if b.plugged_in { "Yes" } else { "No" }.into());
    if let Some(t) = b.temperature_c {
        row("Temperature", format!("{t:.1} °C"));
    }
    if b.rate_mw != 0 && !b.relative {
        row("Power", format!("{:.1} W {}", b.rate_mw.unsigned_abs() as f64 / 1000.0, if b.rate_mw > 0 { "in" } else { "out" }));
    }
    if b.voltage_mv > 0 && b.voltage_mv != UNKNOWN_CAPACITY {
        row("Voltage", format!("{:.2} V", b.voltage_mv as f64 / 1000.0));
    }
    if !b.chemistry.is_empty() {
        row("Chemistry", b.chemistry.clone());
    }
    json!({
        "name": b.name,
        "manufacturer": b.manufacturer,
        "health": percent,
        "condition": condition,
        "color": colour,
        "capacity_text": (percent.is_some()).then(|| format!("A full charge holds about {} of the original {} {unit}.", b.full, b.design)),
        "rows": rows,
    })
}

unsafe fn query<T: Default + Copy>(device: HANDLE, code: u32, input: *const c_void, input_len: u32, output: &mut T) -> bool {
    let mut returned = 0u32;
    DeviceIoControl(device, code, Some(input), input_len, Some((output as *mut T).cast()), std::mem::size_of::<T>() as u32, Some(&mut returned), None).is_ok() && returned > 0
}

unsafe fn text_info(device: HANDLE, tag: u32, level: BATTERY_QUERY_INFORMATION_LEVEL) -> String {
    let request = BATTERY_QUERY_INFORMATION { BatteryTag: tag, InformationLevel: level, AtRate: 0 };
    let mut buffer = [0u16; 128];
    let mut returned = 0u32;
    let ok = DeviceIoControl(
        device,
        IOCTL_BATTERY_QUERY_INFORMATION,
        Some((&request as *const BATTERY_QUERY_INFORMATION).cast()),
        std::mem::size_of::<BATTERY_QUERY_INFORMATION>() as u32,
        Some(buffer.as_mut_ptr().cast()),
        256,
        Some(&mut returned),
        None,
    )
    .is_ok();
    if ok {
        from_wide(&buffer).trim().to_string()
    } else {
        String::new()
    }
}

unsafe fn read_one(device: HANDLE) -> Option<Battery> {
    let wait = 0u32;
    let mut tag = 0u32;
    if !query(device, IOCTL_BATTERY_QUERY_TAG, (&wait as *const u32).cast(), 4, &mut tag) || tag == 0 {
        return None; // an empty battery bay
    }
    let request = BATTERY_QUERY_INFORMATION { BatteryTag: tag, InformationLevel: BatteryInformation, AtRate: 0 };
    let mut info = BATTERY_INFORMATION::default();
    if !query(device, IOCTL_BATTERY_QUERY_INFORMATION, (&request as *const BATTERY_QUERY_INFORMATION).cast(), std::mem::size_of::<BATTERY_QUERY_INFORMATION>() as u32, &mut info) {
        return None;
    }
    let wait_status = BATTERY_WAIT_STATUS { BatteryTag: tag, ..Default::default() };
    let mut status = BATTERY_STATUS::default();
    let has_status = query(device, IOCTL_BATTERY_QUERY_STATUS, (&wait_status as *const BATTERY_WAIT_STATUS).cast(), std::mem::size_of::<BATTERY_WAIT_STATUS>() as u32, &mut status);

    let temperature = {
        let request = BATTERY_QUERY_INFORMATION { BatteryTag: tag, InformationLevel: BatteryTemperature, AtRate: 0 };
        let mut tenths_kelvin = 0u32;
        query(device, IOCTL_BATTERY_QUERY_INFORMATION, (&request as *const BATTERY_QUERY_INFORMATION).cast(), std::mem::size_of::<BATTERY_QUERY_INFORMATION>() as u32, &mut tenths_kelvin)
            .then(|| tenths_kelvin as f64 / 10.0 - 273.15)
            .filter(|c| (-40.0..120.0).contains(c))
    };
    let known = |v: u32| if v == UNKNOWN_CAPACITY { 0 } else { v };
    Some(Battery {
        name: text_info(device, tag, BatteryDeviceName),
        manufacturer: text_info(device, tag, BatteryManufactureName),
        chemistry: String::from_utf8_lossy(&info.Chemistry).trim_matches(char::from(0)).trim().to_string(),
        design: known(info.DesignedCapacity),
        full: known(info.FullChargedCapacity),
        current: if has_status { known(status.Capacity) } else { 0 },
        cycles: info.CycleCount,
        charging: has_status && status.PowerState & 0x4 != 0,
        plugged_in: has_status && status.PowerState & 0x1 != 0,
        voltage_mv: if has_status { known(status.Voltage) } else { 0 },
        rate_mw: if has_status && status.Rate != i32::MIN { status.Rate } else { 0 },
        temperature_c: temperature,
        relative: info.Capabilities & BATTERY_CAPACITY_RELATIVE != 0,
    })
}

/// Every battery installed. Empty on a desktop PC.
pub fn batteries() -> Vec<Battery> {
    let mut found = Vec::new();
    unsafe {
        let Ok(set) = SetupDiGetClassDevsW(Some(&GUID_DEVICE_BATTERY), None, None, DIGCF_PRESENT | DIGCF_DEVICEINTERFACE) else {
            return found;
        };
        for index in 0..16 {
            let mut data = SP_DEVICE_INTERFACE_DATA { cbSize: std::mem::size_of::<SP_DEVICE_INTERFACE_DATA>() as u32, ..Default::default() };
            if SetupDiEnumDeviceInterfaces(set, None, &GUID_DEVICE_BATTERY, index, &mut data).is_err() {
                break;
            }
            let mut buffer = vec![0u64; 256];
            let detail = buffer.as_mut_ptr() as *mut SP_DEVICE_INTERFACE_DETAIL_DATA_W;
            (*detail).cbSize = std::mem::size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32;
            if SetupDiGetDeviceInterfaceDetailW(set, &data, Some(detail), 2048, None, None).is_err() {
                continue;
            }
            let path = std::ptr::addr_of!((*detail).DevicePath) as *const u16;
            let opened = CreateFileW(
                windows::core::PCWSTR(path),
                GENERIC_READ.0 | GENERIC_WRITE.0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                None,
            );
            if let Ok(device) = opened {
                found.extend(read_one(device));
                let _ = CloseHandle(device);
            }
        }
        let _ = SetupDiDestroyDeviceInfoList(set);
    }
    found
}

/// Windows' own estimate of the time left on battery, in minutes.
fn minutes_left() -> Option<u32> {
    let mut status = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut status) }.ok()?;
    (status.ACLineStatus == 0 && status.BatteryLifeTime != u32::MAX).then_some(status.BatteryLifeTime / 60)
}

pub(crate) fn ui() -> Ui {
    CustomUi::new("battery-health").ui()
}

pub(crate) fn call(ctx: &Ctx, action: &str, _args: &Value) -> Result<Value> {
    match action {
        "read" => {
            let found = batteries();
            Ok(json!({
                "present": !found.is_empty(),
                "batteries": found.iter().map(describe).collect::<Vec<_>>(),
                "minutes_left": minutes_left(),
                "note": found.is_empty().then_some("No battery found. This PC is probably a desktop."),
            }))
        }
        // Windows' full history report (capacity over time, recent usage) as an HTML file.
        "report" => {
            let file = paths::temp_dir()?.join("battery-report.html");
            let out = file.to_string_lossy().into_owned();
            shell::run(ctx, "powercfg.exe", &["/batteryreport", "/output", &out]).map_err(|e| if e.cancelled { e } else { toolshed_kit::err!("Windows couldn't make a battery report. This PC may not have a battery.") })?;
            Ok(json!({ "path": file }))
        }
        "open_settings" => {
            open_uri("ms-settings:batterysaver")?;
            Ok(json!({ "ok": true }))
        }
        _ => bail!("Battery Health has no action called {action}."),
    }
}

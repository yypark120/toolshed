//! Eject All Disks: every removable or external drive, "safely removed" the way the taskbar icon
//! does it (`CM_Request_Device_Eject`), or by unmounting the media for card readers and mounted
//! disc images.

use crate::util::{arg_str, from_wide, pcwstr, wide};
use std::ffi::c_void;
use toolshed_kit::{bail, json, shell, Ctx, CustomUi, Result, Ui, Value};
use windows::Win32::Devices::DeviceAndDriverInstallation::{
    CM_Get_Parent, CM_Request_Device_EjectW, SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInterfaces, SetupDiGetClassDevsW, SetupDiGetDeviceInterfaceDetailW,
    CR_SUCCESS, DIGCF_DEVICEINTERFACE, DIGCF_PRESENT, PNP_VETO_TYPE, SP_DEVICE_INTERFACE_DATA, SP_DEVICE_INTERFACE_DETAIL_DATA_W, SP_DEVINFO_DATA,
};
use windows::Win32::Foundation::{CloseHandle, GENERIC_READ, GENERIC_WRITE, HANDLE};
use windows::Win32::Storage::FileSystem::{CreateFileW, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING};
use windows::Win32::System::Ioctl::{
    PropertyStandardQuery, StorageDeviceProperty, FSCTL_DISMOUNT_VOLUME, FSCTL_LOCK_VOLUME, GUID_DEVINTERFACE_CDROM, GUID_DEVINTERFACE_DISK,
    IOCTL_STORAGE_EJECT_MEDIA, IOCTL_STORAGE_GET_DEVICE_NUMBER, IOCTL_STORAGE_MEDIA_REMOVAL, IOCTL_STORAGE_QUERY_PROPERTY, STORAGE_DEVICE_DESCRIPTOR,
    STORAGE_DEVICE_NUMBER, STORAGE_PROPERTY_QUERY,
};
use windows::Win32::System::IO::DeviceIoControl;

// STORAGE_BUS_TYPE values.
const BUS_1394: i32 = 4;
const BUS_USB: i32 = 7;
const BUS_SD: i32 = 12;
const BUS_MMC: i32 = 13;
const BUS_VIRTUAL: i32 = 14;
const BUS_FILE_BACKED: i32 = 15;

const DRIVE_REMOVABLE: u32 = 2;
const DRIVE_FIXED: u32 = 3;
const DRIVE_CDROM: u32 = 5;

#[derive(Debug, Clone, serde::Serialize)]
pub struct Volume {
    /// "E:\"
    pub path: String,
    pub name: String,
    /// "USB drive", "SD card", "Disc", "External drive", "Disk image".
    pub kind: &'static str,
    #[serde(skip)]
    disc: bool,
}

struct Device(HANDLE);

impl Device {
    /// `access` 0 is enough to ask questions, without administrator rights.
    fn open(path: &[u16], access: u32) -> Option<Device> {
        unsafe { CreateFileW(pcwstr(path), access, FILE_SHARE_READ | FILE_SHARE_WRITE, None, OPEN_EXISTING, FILE_FLAGS_AND_ATTRIBUTES(0), None) }.ok().map(Device)
    }

    fn volume(letter: char, access: u32) -> Option<Device> {
        Device::open(&wide(format!(r"\\.\{letter}:")), access)
    }

    fn control(&self, code: u32, input: Option<(*const c_void, u32)>, output: Option<(*mut c_void, u32)>) -> bool {
        let mut returned = 0u32;
        unsafe {
            DeviceIoControl(self.0, code, input.map(|i| i.0), input.map_or(0, |i| i.1), output.map(|o| o.0), output.map_or(0, |o| o.1), Some(&mut returned), None)
        }
        .is_ok()
    }

    /// The physical device behind a volume, as (device type, number).
    fn number(&self) -> Option<(u32, u32)> {
        let mut number = STORAGE_DEVICE_NUMBER::default();
        let size = std::mem::size_of::<STORAGE_DEVICE_NUMBER>() as u32;
        self.control(IOCTL_STORAGE_GET_DEVICE_NUMBER, None, Some(((&mut number as *mut STORAGE_DEVICE_NUMBER).cast(), size))).then_some((number.DeviceType, number.DeviceNumber))
    }

    /// (bus type, removable media).
    fn describe(&self) -> Option<(i32, bool)> {
        let query = STORAGE_PROPERTY_QUERY { PropertyId: StorageDeviceProperty, QueryType: PropertyStandardQuery, AdditionalParameters: [0] };
        let mut buffer = vec![0u64; 128];
        let ok = self.control(
            IOCTL_STORAGE_QUERY_PROPERTY,
            Some(((&query as *const STORAGE_PROPERTY_QUERY).cast(), std::mem::size_of::<STORAGE_PROPERTY_QUERY>() as u32)),
            Some((buffer.as_mut_ptr().cast(), 1024)),
        );
        if !ok {
            return None;
        }
        let descriptor = unsafe { &*(buffer.as_ptr() as *const STORAGE_DEVICE_DESCRIPTOR) };
        Some((descriptor.BusType.0, descriptor.RemovableMedia))
    }
}

impl Drop for Device {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

/// What kind of ejectable drive this is; `None` for internal disks.
pub(crate) fn classify(drive_type: u32, bus: i32, removable_media: bool) -> Option<&'static str> {
    match drive_type {
        DRIVE_CDROM if matches!(bus, BUS_VIRTUAL | BUS_FILE_BACKED) => Some("Disk image"),
        DRIVE_CDROM => Some("Disc"),
        DRIVE_REMOVABLE | DRIVE_FIXED => match bus {
            BUS_SD | BUS_MMC => Some("SD card"),
            BUS_USB if drive_type == DRIVE_REMOVABLE || removable_media => Some("USB drive"),
            BUS_USB | BUS_1394 => Some("External drive"),
            BUS_VIRTUAL | BUS_FILE_BACKED => Some("Disk image"),
            _ if drive_type == DRIVE_REMOVABLE => Some("Removable drive"),
            _ => None,
        },
        _ => None,
    }
}

/// The drives that can be ejected right now.
pub fn volumes() -> Vec<Volume> {
    let mask = unsafe { GetLogicalDrives() };
    let system = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into()).to_ascii_uppercase();
    (0..26u8)
        .filter(|i| mask & (1 << i) != 0)
        .filter_map(|i| {
            let letter = (b'A' + i) as char;
            if system.starts_with(letter) {
                return None;
            }
            let root = format!("{letter}:\\");
            let root_w = wide(&root);
            let drive_type = unsafe { GetDriveTypeW(pcwstr(&root_w)) };
            if !matches!(drive_type, DRIVE_REMOVABLE | DRIVE_FIXED | DRIVE_CDROM) {
                return None;
            }
            // An empty reader or tray has nothing to eject.
            let mut label = [0u16; 261];
            unsafe { GetVolumeInformationW(pcwstr(&root_w), Some(&mut label), None, None, None, None) }.ok()?;
            let (bus, removable) = Device::volume(letter, 0).and_then(|d| d.describe()).unwrap_or((0, false));
            let kind = classify(drive_type, bus, removable)?;
            let label = from_wide(&label);
            let name = format!("{} ({letter}:)", if label.is_empty() { kind } else { &label });
            Some(Volume { path: root, name, kind, disc: drive_type == DRIVE_CDROM })
        })
        .collect()
}

/// The device instance of the disk (or optical drive) with this device number.
fn device_instance(number: (u32, u32), disc: bool) -> Option<u32> {
    let guid = if disc { GUID_DEVINTERFACE_CDROM } else { GUID_DEVINTERFACE_DISK };
    unsafe {
        let set = SetupDiGetClassDevsW(Some(&guid), None, None, DIGCF_PRESENT | DIGCF_DEVICEINTERFACE).ok()?;
        let mut found = None;
        for index in 0..128 {
            let mut data = SP_DEVICE_INTERFACE_DATA { cbSize: std::mem::size_of::<SP_DEVICE_INTERFACE_DATA>() as u32, ..Default::default() };
            if SetupDiEnumDeviceInterfaces(set, None, &guid, index, &mut data).is_err() {
                break;
            }
            let mut buffer = vec![0u64; 256];
            let detail = buffer.as_mut_ptr() as *mut SP_DEVICE_INTERFACE_DETAIL_DATA_W;
            (*detail).cbSize = std::mem::size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32;
            let mut info = SP_DEVINFO_DATA { cbSize: std::mem::size_of::<SP_DEVINFO_DATA>() as u32, ..Default::default() };
            if SetupDiGetDeviceInterfaceDetailW(set, &data, Some(detail), 2048, None, Some(&mut info)).is_err() {
                continue;
            }
            let path = std::ptr::addr_of!((*detail).DevicePath) as *const u16;
            let length = (0..1000).take_while(|i| *path.add(*i) != 0).count();
            let name: Vec<u16> = std::slice::from_raw_parts(path, length + 1).to_vec();
            if Device::open(&name, 0).and_then(|d| d.number()) == Some(number) {
                found = Some(info.DevInst);
                break;
            }
        }
        let _ = SetupDiDestroyDeviceInfoList(set);
        found
    }
}

/// Asks Windows to remove the device, as "Safely Remove Hardware" does. False if something vetoed.
fn request_eject(disk: u32) -> bool {
    unsafe {
        // The disk's parent is the USB or 1394 device the person plugged in.
        let mut parent = 0u32;
        if CM_Get_Parent(&mut parent, disk, 0) != CR_SUCCESS {
            return false;
        }
        for _ in 0..3 {
            let mut veto = PNP_VETO_TYPE::default();
            let mut culprit = [0u16; 260];
            if CM_Request_Device_EjectW(parent, Some(&mut veto), Some(&mut culprit), 0) == CR_SUCCESS && veto.0 == 0 {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(300));
        }
        false
    }
}

/// Flushes and unmounts a volume, then ejects the media (card readers, discs, disc images).
fn eject_media(letter: char, disc: bool) -> bool {
    let access = if disc { GENERIC_READ.0 } else { GENERIC_READ.0 | GENERIC_WRITE.0 };
    let Some(device) = Device::volume(letter, access) else { return false };
    let locked = (0..10).any(|_| {
        let ok = device.control(FSCTL_LOCK_VOLUME, None, None);
        if !ok {
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
        ok
    });
    // A file is open on it: pulling it now could lose data.
    if !locked || !device.control(FSCTL_DISMOUNT_VOLUME, None, None) {
        return false;
    }
    let allow = 0u8; // PREVENT_MEDIA_REMOVAL { FALSE }
    let _ = device.control(IOCTL_STORAGE_MEDIA_REMOVAL, Some(((&allow as *const u8).cast(), 1)), None);
    device.control(IOCTL_STORAGE_EJECT_MEDIA, None, None)
}

/// A mounted `.iso` stays attached after its media is ejected: an empty drive, and the file still
/// in use. Detach it as File Explorer's Eject does. Needs no administrator rights; another
/// program's virtual drive is left as the eject left it.
fn detach_image(cdrom: u32) {
    let script = format!(r"Dismount-DiskImage -DevicePath '\\.\CDROM{cdrom}' -ErrorAction SilentlyContinue | Out-Null; exit 0");
    let _ = shell::powershell(&Ctx::silent(), &script);
}

fn gone(path: &str) -> bool {
    let root = wide(path);
    unsafe { GetVolumeInformationW(pcwstr(&root), None, None, None, None, None) }.is_err()
}

fn eject(volume: &Volume) -> bool {
    let Some(letter) = volume.path.chars().next() else { return false };
    // Ejecting one partition ejects its whole disk, so a sibling can already be gone.
    if gone(&volume.path) {
        return true;
    }
    match volume.kind {
        // Unmounting the media keeps the card reader or drive itself for next time.
        "SD card" | "Disc" => eject_media(letter, volume.disc),
        "Disk image" => {
            // Asked now: the number is the virtual drive's, needed once the media is gone.
            let number = Device::volume(letter, 0).and_then(|d| d.number());
            let ejected = eject_media(letter, volume.disc);
            if let (true, true, Some((_, number))) = (ejected, volume.disc, number) {
                detach_image(number);
            }
            ejected
        }
        _ => {
            let number = Device::volume(letter, 0).and_then(|d| d.number());
            let removed = number.and_then(|n| device_instance(n, volume.disc)).is_some_and(request_eject);
            removed || (volume.kind == "USB drive" && eject_media(letter, false))
        }
    }
}

/// Ejects the drives named (or all). Returns (ejected, still busy).
pub fn eject_drives(which: Option<&str>) -> (Vec<String>, Vec<String>) {
    let (mut ejected, mut failed) = (Vec::new(), Vec::new());
    for volume in volumes().into_iter().filter(|v| which.is_none_or(|w| v.path.eq_ignore_ascii_case(w))) {
        if eject(&volume) {
            ejected.push(volume.name);
        } else {
            failed.push(volume.name);
        }
    }
    (ejected, failed)
}

fn message(ejected: &[String], failed: &[String]) -> String {
    if !failed.is_empty() {
        format!("Couldn't eject {}. A file on it may be open.", failed.join(", "))
    } else if ejected.is_empty() {
        "There was nothing to eject.".into()
    } else {
        "Ejected. Safe to unplug.".into()
    }
}

pub(crate) fn ui() -> Ui {
    CustomUi::new("eject-disks").ui()
}

pub(crate) fn call(_ctx: &Ctx, action: &str, args: &Value) -> Result<Value> {
    match action {
        "list" => Ok(json!({ "volumes": volumes(), "note": volumes().is_empty().then_some("No external drives or disk images are mounted.") })),
        // { path? } → one drive, or all of them.
        "eject" | "eject_all" => {
            let path = arg_str(args, "path");
            if action == "eject" && path.is_empty() {
                bail!("Pick a drive to eject.");
            }
            let (ejected, failed) = eject_drives((action == "eject").then_some(path));
            Ok(json!({ "ejected": ejected, "failed": failed, "message": message(&ejected, &failed), "volumes": volumes() }))
        }
        _ => bail!("Eject All Disks has no action called {action}."),
    }
}

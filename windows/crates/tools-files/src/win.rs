//! The few Win32 calls the file tools need.

use std::fs::Metadata;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, FILETIME, HANDLE, SYSTEMTIME};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, GetDriveTypeW, MoveFileExW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, MOVE_FILE_FLAGS, OPEN_EXISTING,
};
use windows::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToFileTime, SystemTimeToTzSpecificLocalTime, TzSpecificLocalTimeToSystemTime};

const FILE_ATTRIBUTE_HIDDEN: u32 = 0x2;
const FILE_ATTRIBUTE_SYSTEM: u32 = 0x4;
const FILE_ATTRIBUTE_OFFLINE: u32 = 0x1000;
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
const FILE_ATTRIBUTE_RECALL_ON_OPEN: u32 = 0x4_0000;
const FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS: u32 = 0x40_0000;

fn io_error(e: windows::core::Error) -> std::io::Error {
    let code = e.code().0 as u32;
    if code & 0xffff_0000 == 0x8007_0000 {
        std::io::Error::from_raw_os_error((code & 0xffff) as i32)
    } else {
        std::io::Error::other(e.to_string())
    }
}

/// A path as a NUL-terminated wide string. Long absolute paths get the `\\?\` prefix the raw API
/// needs (the standard library adds it by itself; direct calls have to).
fn wide(path: &Path) -> Vec<u16> {
    let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let text = absolute.as_os_str();
    let mut out: Vec<u16> = Vec::with_capacity(text.len() + 8);
    let units: Vec<u16> = text.encode_wide().collect();
    let verbatim = units.starts_with(&[b'\\' as u16, b'\\' as u16, b'?' as u16, b'\\' as u16]);
    if units.len() >= 240 && !verbatim {
        if units.starts_with(&[b'\\' as u16, b'\\' as u16]) {
            out.extend(r"\\?\UNC\".encode_utf16());
            out.extend_from_slice(&units[2..]);
        } else {
            out.extend(r"\\?\".encode_utf16());
            out.extend_from_slice(&units);
        }
    } else {
        out.extend_from_slice(&units);
    }
    out.push(0);
    out
}

/// Renames or moves within a drive and fails if something is already at `to`. (The standard
/// library's rename replaces the target on Windows.) A change of letter case only is fine: the
/// target "exists" because it is the file itself.
pub fn move_no_replace(from: &Path, to: &Path) -> std::io::Result<()> {
    let (from, to) = (wide(from), wide(to));
    unsafe { MoveFileExW(PCWSTR(from.as_ptr()), PCWSTR(to.as_ptr()), MOVE_FILE_FLAGS(0)) }.map_err(io_error)
}

/// Hidden the way File Explorer means it, or a dot-file (hidden on the Mac, and by convention).
pub fn is_hidden(name: &str, meta: &Metadata) -> bool {
    name.starts_with('.') || meta.file_attributes() & (FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM) != 0
}

/// A symbolic link or junction rather than a real file or folder. (Cloud placeholders are reparse
/// points too, but not links.)
pub fn is_link(meta: &Metadata) -> bool {
    meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 && meta.file_type().is_symlink()
}

/// A cloud file that isn't on this PC yet (OneDrive "online-only"): reading it would download it.
pub fn is_online_only(meta: &Metadata) -> bool {
    meta.file_attributes() & (FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS | FILE_ATTRIBUTE_RECALL_ON_OPEN | FILE_ATTRIBUTE_OFFLINE) != 0
}

fn filetime(time: SystemTime) -> FILETIME {
    let ticks = match time.duration_since(UNIX_EPOCH) {
        Ok(d) => 116_444_736_000_000_000u64.saturating_add((d.as_nanos() / 100) as u64),
        Err(e) => 116_444_736_000_000_000u64.saturating_sub((e.duration().as_nanos() / 100) as u64),
    };
    FILETIME { dwLowDateTime: ticks as u32, dwHighDateTime: (ticks >> 32) as u32 }
}

/// A calendar date and time: year, month, day, hour, minute, second.
pub type Civil = (u16, u8, u8, u8, u8, u8);

/// The time on this PC's clock (its time zone) for a point in time.
pub fn local_time(time: SystemTime) -> Option<Civil> {
    let ft = filetime(time);
    let mut utc = SYSTEMTIME::default();
    let mut local = SYSTEMTIME::default();
    unsafe {
        FileTimeToSystemTime(&ft, &mut utc).ok()?;
        SystemTimeToTzSpecificLocalTime(None, &utc, &mut local).ok()?;
    }
    Some((local.wYear, local.wMonth as u8, local.wDay as u8, local.wHour as u8, local.wMinute as u8, local.wSecond as u8))
}

/// The point in time for a date and time on this PC's clock.
pub fn from_local_time(civil: Civil) -> Option<SystemTime> {
    let local = SYSTEMTIME { wYear: civil.0, wMonth: civil.1 as u16, wDay: civil.2 as u16, wHour: civil.3 as u16, wMinute: civil.4 as u16, wSecond: civil.5 as u16, ..Default::default() };
    let mut utc = SYSTEMTIME::default();
    let mut ft = FILETIME::default();
    unsafe {
        TzSpecificLocalTimeToSystemTime(None, &local, &mut utc).ok()?;
        SystemTimeToFileTime(&utc, &mut ft).ok()?;
    }
    let ticks = (ft.dwHighDateTime as u64) << 32 | ft.dwLowDateTime as u64;
    let since_1970 = ticks.checked_sub(116_444_736_000_000_000)?;
    Some(UNIX_EPOCH + Duration::from_nanos(since_1970.checked_mul(100)?))
}

/// How many files to read at once from the drive `path` is on: several from an SSD, where reads
/// don't queue behind a moving head; one at a time from removable and network drives.
pub fn read_width(path: &Path) -> usize {
    let cores = crate::util::cores();
    let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let Some(std::path::Component::Prefix(prefix)) = absolute.components().next() else { return 1 };
    let letter = match prefix.kind() {
        std::path::Prefix::Disk(d) | std::path::Prefix::VerbatimDisk(d) => d as char,
        _ => return 1, // a network share
    };
    const DRIVE_FIXED: u32 = 3;
    let root: Vec<u16> = format!("{letter}:\\").encode_utf16().chain([0]).collect();
    if unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) } != DRIVE_FIXED {
        return 1;
    }
    match seek_penalty(letter) {
        Some(false) => cores.min(8),
        Some(true) => 1,
        None => cores.min(4), // the Mac's figure for an internal drive
    }
}

/// Whether the drive is a spinning disk (`true`) or solid state (`false`), if Windows can tell.
fn seek_penalty(letter: char) -> Option<bool> {
    use windows::Win32::System::Ioctl::{PropertyStandardQuery, StorageDeviceSeekPenaltyProperty, DEVICE_SEEK_PENALTY_DESCRIPTOR, IOCTL_STORAGE_QUERY_PROPERTY, STORAGE_PROPERTY_QUERY};
    use windows::Win32::System::IO::DeviceIoControl;
    let volume: Vec<u16> = format!(r"\\.\{letter}:").encode_utf16().chain([0]).collect();
    unsafe {
        let handle: HANDLE =
            CreateFileW(PCWSTR(volume.as_ptr()), 0, FILE_SHARE_READ | FILE_SHARE_WRITE, None, OPEN_EXISTING, FILE_FLAGS_AND_ATTRIBUTES(0), None).ok()?;
        let query = STORAGE_PROPERTY_QUERY { PropertyId: StorageDeviceSeekPenaltyProperty, QueryType: PropertyStandardQuery, AdditionalParameters: [0] };
        let mut answer = DEVICE_SEEK_PENALTY_DESCRIPTOR::default();
        let mut returned = 0u32;
        let result = DeviceIoControl(
            handle,
            IOCTL_STORAGE_QUERY_PROPERTY,
            Some(&query as *const _ as *const core::ffi::c_void),
            std::mem::size_of::<STORAGE_PROPERTY_QUERY>() as u32,
            Some(&mut answer as *mut _ as *mut core::ffi::c_void),
            std::mem::size_of::<DEVICE_SEEK_PENALTY_DESCRIPTOR>() as u32,
            Some(&mut returned),
            None,
        );
        let _ = CloseHandle(handle);
        result.ok()?;
        (returned as usize >= std::mem::size_of::<DEVICE_SEEK_PENALTY_DESCRIPTOR>()).then_some(answer.IncursSeekPenalty)
    }
}

/// Puts a picture on the clipboard: as a bitmap every program takes, and as PNG for those that
/// prefer it. `bgra` is top-down, 4 bytes a pixel.
pub fn copy_image(width: u32, height: u32, bgra: &[u8], png: &[u8]) -> std::io::Result<()> {
    use windows::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, RegisterClipboardFormatW, SetClipboardData};
    use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
    const CF_DIB: u32 = 8;

    // BITMAPINFOHEADER, then the rows bottom-up.
    let row = width as usize * 4;
    let mut dib = Vec::with_capacity(40 + bgra.len());
    dib.extend_from_slice(&40u32.to_le_bytes());
    dib.extend_from_slice(&(width as i32).to_le_bytes());
    dib.extend_from_slice(&(height as i32).to_le_bytes());
    dib.extend_from_slice(&1u16.to_le_bytes());
    dib.extend_from_slice(&32u16.to_le_bytes());
    dib.extend_from_slice(&[0u8; 24]);
    for y in (0..height as usize).rev() {
        dib.extend_from_slice(&bgra[y * row..(y + 1) * row]);
    }

    unsafe fn global(bytes: &[u8]) -> std::io::Result<HANDLE> {
        unsafe {
            let memory = GlobalAlloc(GMEM_MOVEABLE, bytes.len())?;
            let target = GlobalLock(memory) as *mut u8;
            if target.is_null() {
                return Err(std::io::Error::last_os_error());
            }
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), target, bytes.len());
            let _ = GlobalUnlock(memory);
            Ok(HANDLE(memory.0))
        }
    }

    unsafe {
        // Another program can hold the clipboard for a moment; try a few times.
        let mut opened = OpenClipboard(None);
        for _ in 0..10 {
            if opened.is_ok() {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
            opened = OpenClipboard(None);
        }
        opened?;
        let result = (|| -> std::io::Result<()> {
            EmptyClipboard()?;
            SetClipboardData(CF_DIB, Some(global(&dib)?))?;
            let name: Vec<u16> = "PNG".encode_utf16().chain([0]).collect();
            let format = RegisterClipboardFormatW(PCWSTR(name.as_ptr()));
            if format != 0 {
                if let Ok(handle) = global(png) {
                    let _ = SetClipboardData(format, Some(handle));
                }
            }
            Ok(())
        })();
        let _ = CloseClipboard();
        result
    }
}

/// The folder a path is in, for messages and for `paths::named`.
pub fn parent(path: &Path) -> PathBuf {
    match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
        _ => PathBuf::from("."),
    }
}

/// Swaps `replacement` into `target`'s place, keeping the target's permissions, attributes and
/// alternate streams.
pub fn replace_file(target: &Path, replacement: &Path) -> std::io::Result<()> {
    use windows::Win32::Storage::FileSystem::{ReplaceFileW, REPLACE_FILE_FLAGS};
    let (target, replacement) = (wide(target), wide(replacement));
    unsafe { ReplaceFileW(PCWSTR(target.as_ptr()), PCWSTR(replacement.as_ptr()), PCWSTR::null(), REPLACE_FILE_FLAGS(0), None, None) }
        .map_err(io_error)
}

/// The user's Downloads folder, wherever they've moved it to.
pub fn downloads() -> PathBuf {
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{FOLDERID_Downloads, SHGetKnownFolderPath, KF_FLAG_DEFAULT};
    unsafe {
        if let Ok(found) = SHGetKnownFolderPath(&FOLDERID_Downloads, KF_FLAG_DEFAULT, None) {
            let text = found.to_string().ok();
            CoTaskMemFree(Some(found.0 as *const core::ffi::c_void));
            if let Some(text) = text {
                return PathBuf::from(text);
            }
        }
    }
    toolshed_kit::paths::user_folder("Downloads")
}

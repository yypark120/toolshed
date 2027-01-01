//! Disk Speed Test: writes a temporary file in 8 MB blocks with caching off, reads it back, and
//! removes it. Windows deletes the file itself when the handle closes, even if Toolshed dies.

use crate::util::{arg_str, arg_u64, from_wide, pcwstr, wide, wide_path};
use std::alloc::{alloc, dealloc, Layout};
use std::path::{Path, PathBuf};
use std::time::Instant;
use toolshed_kit::{bail, format_bytes, json, Ctx, CustomUi, Result, Ui, Value};
use windows::Win32::Foundation::{CloseHandle, GENERIC_READ, GENERIC_WRITE, HANDLE};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FlushFileBuffers, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW, ReadFile, SetFilePointerEx, WriteFile, CREATE_NEW,
    FILE_ATTRIBUTE_HIDDEN, FILE_BEGIN, FILE_FLAG_DELETE_ON_CLOSE, FILE_FLAG_NO_BUFFERING, FILE_FLAG_SEQUENTIAL_SCAN, FILE_FLAG_WRITE_THROUGH, FILE_SHARE_MODE,
};

const CHUNK: usize = 8 << 20;

#[derive(Debug, Clone, serde::Serialize)]
pub struct Drive {
    /// "C:\"
    pub path: String,
    pub name: String,
    /// "fixed", "removable", "network" or "ram".
    pub kind: &'static str,
    pub free: u64,
    pub total: u64,
    pub file_system: String,
}

/// Drives that are ready to take a test file.
pub fn drives() -> Vec<Drive> {
    let mask = unsafe { GetLogicalDrives() };
    (0..26u8)
        .filter(|i| mask & (1 << i) != 0)
        .filter_map(|i| {
            let letter = (b'A' + i) as char;
            let root = format!("{letter}:\\");
            let root_w = wide(&root);
            let kind = match unsafe { GetDriveTypeW(pcwstr(&root_w)) } {
                2 => "removable",
                3 => "fixed",
                4 => "network",
                6 => "ram",
                _ => return None, // optical drives and unknowns
            };
            let (mut label, mut fs) = ([0u16; 261], [0u16; 261]);
            unsafe { GetVolumeInformationW(pcwstr(&root_w), Some(&mut label), None, None, None, Some(&mut fs)) }.ok()?;
            let (free, total) = crate::storage::disk_space(Path::new(&root))?;
            let label = from_wide(&label);
            let fallback = match kind {
                "removable" => "USB Drive",
                "network" => "Network Drive",
                _ => "Local Disk",
            };
            let name = format!("{} ({letter}:)", if label.is_empty() { fallback } else { &label });
            Some(Drive { path: root, name, kind, free, total, file_system: from_wide(&fs) })
        })
        .collect()
}

/// A page-aligned buffer, as unbuffered IO requires.
struct Buffer(*mut u8, Layout);

impl Buffer {
    fn new(len: usize) -> Result<Buffer> {
        let layout = Layout::from_size_align(len, 4096)?;
        let ptr = unsafe { alloc(layout) };
        if ptr.is_null() {
            bail!("Out of memory.");
        }
        Ok(Buffer(ptr, layout))
    }
    fn slice(&mut self) -> &mut [u8] {
        unsafe { std::slice::from_raw_parts_mut(self.0, self.1.size()) }
    }
}

impl Drop for Buffer {
    fn drop(&mut self) {
        unsafe { dealloc(self.0, self.1) }
    }
}

struct TestFile(HANDLE);

impl Drop for TestFile {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

/// Write and read speed in MB/s (1,048,576 bytes), for `bytes` in `dir`.
pub fn measure(ctx: &Ctx, dir: &Path, bytes: u64) -> Result<(f64, f64)> {
    let path: PathBuf = dir.join(format!(".toolshed-speedtest-{}", crate::util::new_id()));
    let wide_name = wide_path(&path);
    let handle = unsafe {
        CreateFileW(
            pcwstr(&wide_name),
            GENERIC_READ.0 | GENERIC_WRITE.0,
            FILE_SHARE_MODE(0),
            None,
            CREATE_NEW,
            FILE_ATTRIBUTE_HIDDEN | FILE_FLAG_NO_BUFFERING | FILE_FLAG_WRITE_THROUGH | FILE_FLAG_SEQUENTIAL_SCAN | FILE_FLAG_DELETE_ON_CLOSE,
            None,
        )
    }
    .map_err(|_| toolshed_kit::err!("Can't write to this drive."))?;
    let file = TestFile(handle);

    let mut buffer = Buffer::new(CHUNK)?;
    // Noise, so a drive or file system that compresses can't flatter the numbers.
    let mut seed = crate::util::now_filetime() | 1;
    for word in buffer.slice().chunks_exact_mut(8) {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        word.copy_from_slice(&seed.to_le_bytes());
    }
    let chunks = (bytes / CHUNK as u64).max(1);
    let total_mb = (chunks * CHUNK as u64) as f64 / 1_048_576.0;

    let report = |phase: &str, done: u64, start: Instant, from: f64| {
        let mbps = (done * CHUNK as u64) as f64 / 1_048_576.0 / start.elapsed().as_secs_f64().max(1e-9);
        ctx.progress(from + 0.5 * done as f64 / chunks as f64);
        ctx.emit("progress", json!({ "phase": phase, "mbps": mbps }));
    };

    let start = Instant::now();
    for i in 0..chunks {
        ctx.check()?;
        let mut written = 0u32;
        unsafe { WriteFile(file.0, Some(buffer.slice()), Some(&mut written), None) }.map_err(|_| toolshed_kit::err!("Write failed (drive full?)."))?;
        if written as usize != CHUNK {
            bail!("Write failed (drive full?).");
        }
        report("write", i + 1, start, 0.0);
    }
    unsafe {
        let _ = FlushFileBuffers(file.0);
    }
    let write_speed = total_mb / start.elapsed().as_secs_f64().max(1e-9);

    unsafe { SetFilePointerEx(file.0, 0, None, FILE_BEGIN) }.map_err(|_| toolshed_kit::err!("Can't read the test file."))?;
    let start = Instant::now();
    let mut total_read = 0u64;
    for i in 0..chunks {
        ctx.check()?;
        let mut read = 0u32;
        unsafe { ReadFile(file.0, Some(buffer.slice()), Some(&mut read), None) }.map_err(|_| toolshed_kit::err!("Can't read the test file."))?;
        total_read += read as u64;
        report("read", i + 1, start, 0.5);
    }
    let read_speed = total_read as f64 / 1_048_576.0 / start.elapsed().as_secs_f64().max(1e-9);
    Ok((write_speed, read_speed))
}

/// Where on a drive the test file goes: the temp folder if it's on that drive, else its root.
fn test_folder(drive: &str) -> PathBuf {
    let temp = std::env::temp_dir();
    let same = temp.to_string_lossy().get(..2).is_some_and(|p| drive.get(..2).is_some_and(|d| d.eq_ignore_ascii_case(p)));
    if same {
        temp
    } else {
        PathBuf::from(drive)
    }
}

pub(crate) fn ui() -> Ui {
    CustomUi::new("disk-speed").ui()
}

pub(crate) fn call(ctx: &Ctx, action: &str, args: &Value) -> Result<Value> {
    match action {
        "drives" => Ok(json!({ "drives": drives(), "sizes_gb": [1, 2, 5], "default_gb": 1 })),
        // { drive, size_gb? } → { write, read } in MB/s.
        "run" => {
            let drive = arg_str(args, "drive");
            let Some(chosen) = drives().into_iter().find(|d| d.path.eq_ignore_ascii_case(drive)) else {
                bail!("That drive isn't connected.");
            };
            let size_gb = match arg_u64(args, "size_gb") {
                Some(2) => 2,
                Some(5) => 5,
                _ => 1,
            };
            let bytes = size_gb << 30;
            if chosen.free < bytes + (256 << 20) {
                bail!("{} has only {} free. The test needs {size_gb} GB.", chosen.name, format_bytes(chosen.free));
            }
            let (write, read) = measure(ctx, &test_folder(&chosen.path), bytes)?;
            Ok(json!({ "write": write, "read": read, "drive": chosen.path, "size_gb": size_gb }))
        }
        _ => bail!("Disk Speed Test has no action called {action}."),
    }
}

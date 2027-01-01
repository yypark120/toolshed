//! Storage Explorer: what's taking up space in a folder. Every folder is listed with one handle
//! and a large buffer (`GetFileInformationByHandleEx`, which returns size on disk with each name, so
//! no file is opened), and subfolders are measured on all cores at once.

use crate::util::{arg_bool, arg_str, wide_path};
use rayon::prelude::*;
use std::collections::HashMap;
use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;
use toolshed_kit::{bail, json, Ctx, CustomUi, Result, Ui, Value};
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FileFullDirectoryInfo, GetDiskFreeSpaceExW, GetFileInformationByHandleEx, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT,
    FILE_FLAG_BACKUP_SEMANTICS, FILE_FULL_DIR_INFO, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};

const FILE_LIST_DIRECTORY: u32 = 0x0001;
const IO_REPARSE_TAG_MOUNT_POINT: u32 = 0xA000_0003;
const IO_REPARSE_TAG_SYMLINK: u32 = 0xA000_000C;
/// Rows kept per folder, largest first; the rest are summed into "more".
const ROWS: usize = 200;

/// One name in a folder.
pub(crate) struct DirItem {
    pub name: OsString,
    pub is_dir: bool,
    /// A junction or symbolic link: shown, never followed (it would count another folder twice).
    pub is_link: bool,
    /// Length of the contents.
    pub logical: u64,
    /// Space it takes on the disk (less for compressed, sparse and online-only files).
    pub allocated: u64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct Measured {
    pub size: u64,
    pub logical: u64,
    pub files: u64,
    pub folders: u64,
}

impl Measured {
    fn add(self, other: Measured) -> Measured {
        Measured { size: self.size + other.size, logical: self.logical + other.logical, files: self.files + other.files, folders: self.folders + other.folders }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Entry {
    pub path: PathBuf,
    pub name: String,
    pub is_folder: bool,
    pub is_link: bool,
    pub measured: Measured,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Listing {
    /// The largest items, biggest first.
    pub entries: Vec<Entry>,
    /// Everything in the folder, including items beyond `entries`.
    pub total: Measured,
    pub items: usize,
}

/// Finished scans, so going back (and one level down) doesn't walk the folder again.
static CACHE: Mutex<Option<HashMap<PathBuf, Listing>>> = Mutex::new(None);

fn pool() -> &'static rayon::ThreadPool {
    static POOL: OnceLock<rayon::ThreadPool> = OnceLock::new();
    POOL.get_or_init(|| {
        let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).clamp(2, 32);
        rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .stack_size(8 << 20) // folders nest deep, and each level is a frame
            .thread_name(|i| format!("toolshed-storage-{i}"))
            .build()
            .expect("thread pool")
    })
}

/// Lists a folder. `None` if it can't be opened (no permission, gone).
pub(crate) fn list_dir(path: &Path) -> Option<Vec<DirItem>> {
    let wide = wide_path(path);
    let handle = unsafe {
        CreateFileW(
            windows::core::PCWSTR(wide.as_ptr()),
            FILE_LIST_DIRECTORY,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS,
            None,
        )
    }
    .ok()?;
    let items = unsafe { read_entries(handle) };
    unsafe {
        let _ = CloseHandle(handle);
    }
    items.or_else(|| list_dir_slow(path))
}

unsafe fn read_entries(handle: HANDLE) -> Option<Vec<DirItem>> {
    // 64 KB of 8-byte-aligned space: several hundred names per system call.
    let mut buffer = vec![0u64; 8192];
    let bytes = (buffer.len() * 8) as u32;
    let mut items = Vec::new();
    let mut first = true;
    loop {
        if GetFileInformationByHandleEx(handle, FileFullDirectoryInfo, buffer.as_mut_ptr().cast(), bytes).is_err() {
            // The end of the folder (ERROR_NO_MORE_FILES), or a file system without this call.
            return if first { None } else { Some(items) };
        }
        first = false;
        let base = buffer.as_ptr() as *const u8;
        let mut offset = 0usize;
        loop {
            let info = &*(base.add(offset) as *const FILE_FULL_DIR_INFO);
            let name = std::slice::from_raw_parts(info.FileName.as_ptr(), info.FileNameLength as usize / 2);
            let dots = name == [b'.' as u16] || name == [b'.' as u16, b'.' as u16];
            if !dots {
                let is_dir = info.FileAttributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0;
                // For reparse points EaSize holds the tag. Only links lead elsewhere; cloud
                // placeholders and the like are ordinary items.
                let is_link = info.FileAttributes & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 && matches!(info.EaSize, IO_REPARSE_TAG_MOUNT_POINT | IO_REPARSE_TAG_SYMLINK);
                items.push(DirItem {
                    name: OsString::from_wide(name),
                    is_dir,
                    is_link,
                    logical: if is_dir { 0 } else { info.EndOfFile.max(0) as u64 },
                    allocated: if is_dir { 0 } else { info.AllocationSize.max(0) as u64 },
                });
            }
            if info.NextEntryOffset == 0 {
                break;
            }
            offset += info.NextEntryOffset as usize;
        }
    }
}

/// The portable way, for file systems that don't answer the fast call. Sizes are content lengths.
fn list_dir_slow(path: &Path) -> Option<Vec<DirItem>> {
    let mut items = Vec::new();
    for entry in std::fs::read_dir(path).ok()?.flatten() {
        let Ok(kind) = entry.file_type() else { continue };
        let size = if kind.is_file() { entry.metadata().map(|m| m.len()).unwrap_or(0) } else { 0 };
        items.push(DirItem { name: entry.file_name(), is_dir: kind.is_dir(), is_link: kind.is_symlink(), logical: size, allocated: size });
    }
    Some(items)
}

/// The size of everything under a folder. Runs inside the pool, splitting at every subfolder.
pub(crate) fn measure(path: &Path, cancel: &AtomicBool, counter: &AtomicU64) -> Measured {
    if cancel.load(Ordering::Relaxed) {
        return Measured::default();
    }
    let Some(items) = list_dir(path) else { return Measured::default() };
    let mut total = Measured::default();
    let mut folders = Vec::new();
    for item in &items {
        if item.is_dir {
            total.folders += 1;
            if !item.is_link {
                folders.push(path.join(&item.name));
            }
        } else {
            total.files += 1;
            total.size += item.allocated;
            total.logical += item.logical;
        }
    }
    counter.fetch_add(total.files, Ordering::Relaxed);
    drop(items);
    match folders.len() {
        0 => total,
        1 => total.add(measure(&folders[0], cancel, counter)),
        _ => total.add(folders.par_iter().map(|f| measure(f, cancel, counter)).reduce(Measured::default, Measured::add)),
    }
}

/// The items of one folder with their sizes, largest first. With `levels` above 1, the listings
/// of its subfolders come out too (in `found`), since they were measured on the way.
fn scan_folder(path: &Path, levels: u32, cancel: &AtomicBool, counter: &AtomicU64, found: &Mutex<Vec<(PathBuf, Listing)>>, on_item: &(dyn Fn() + Sync)) -> Option<Listing> {
    let items = list_dir(path)?;
    let mut entries: Vec<Entry> = items
        .par_iter()
        .map(|item| {
            let child = path.join(&item.name);
            let measured = if item.is_dir && !item.is_link {
                let inner = if levels > 1 { scan_folder(&child, levels - 1, cancel, counter, found, &|| {}) } else { None };
                match inner {
                    Some(listing) => {
                        let total = listing.total;
                        found.lock().unwrap_or_else(|e| e.into_inner()).push((child.clone(), listing));
                        total
                    }
                    None => measure(&child, cancel, counter),
                }
            } else {
                counter.fetch_add(u64::from(!item.is_dir), Ordering::Relaxed);
                Measured { size: item.allocated, logical: item.logical, files: u64::from(!item.is_dir), folders: 0 }
            };
            on_item();
            Entry { name: item.name.to_string_lossy().into_owned(), path: child, is_folder: item.is_dir, is_link: item.is_link, measured }
        })
        .collect();
    let mut total = entries.iter().fold(Measured::default(), |sum, e| sum.add(e.measured));
    total.folders += entries.iter().filter(|e| e.is_folder).count() as u64;
    entries.sort_by(|a, b| b.measured.size.cmp(&a.measured.size).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    let count = entries.len();
    entries.truncate(ROWS);
    Some(Listing { entries, total, items: count })
}

/// Measures a folder's items, reporting progress as each top-level item finishes.
pub(crate) fn scan(ctx: &Ctx, folder: &Path) -> Result<Listing> {
    if !folder.is_dir() {
        bail!("{} isn't a folder.", folder.display());
    }
    let cancel = ctx.cancel_flag();
    let counter = AtomicU64::new(0);
    let found = Mutex::new(Vec::new());
    let top = list_dir(folder).map(|items| items.len()).unwrap_or(0).max(1);
    let done = AtomicUsize::new(0);
    let report = || {
        let n = done.fetch_add(1, Ordering::Relaxed) + 1;
        ctx.progress(n as f64 / top as f64);
        ctx.emit("progress", json!({ "done": n, "of": top, "files": counter.load(Ordering::Relaxed) }));
    };
    let listing = pool().install(|| scan_folder(folder, 2, &cancel, &counter, &found, &report));
    ctx.check()?;
    let Some(listing) = listing else { bail!("Couldn't open {}. You may not have permission.", folder.display()) };
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let map = cache.get_or_insert_with(HashMap::new);
    // Keep the memory bounded: a drive has far more folders than anyone visits.
    if map.len() > 20_000 {
        map.clear();
    }
    for (path, inner) in found.into_inner().unwrap_or_else(|e| e.into_inner()) {
        map.insert(path, inner);
    }
    map.insert(folder.to_path_buf(), listing.clone());
    Ok(listing)
}

pub(crate) fn forget_cache() {
    *CACHE.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

fn cached(folder: &Path) -> Option<Listing> {
    CACHE.lock().unwrap_or_else(|e| e.into_inner()).as_ref().and_then(|map| map.get(folder).cloned())
}

/// Free and total bytes of the drive a path is on.
pub(crate) fn disk_space(path: &Path) -> Option<(u64, u64)> {
    let wide = wide_path(path);
    let (mut free, mut total) = (0u64, 0u64);
    unsafe { GetDiskFreeSpaceExW(windows::core::PCWSTR(wide.as_ptr()), Some(&mut free), Some(&mut total), None) }.ok()?;
    Some((free, total))
}

/// Folders nobody should send to the Recycle Bin from a list of "large items".
pub(crate) fn is_protected(path: &Path) -> bool {
    if path.parent().is_none() {
        return true; // a drive
    }
    let lower = path.to_string_lossy().trim_end_matches('\\').to_lowercase();
    let env = |name: &str| std::env::var(name).map(|v| v.trim_end_matches('\\').to_lowercase()).unwrap_or_default();
    let mut fixed = vec![env("SystemRoot"), env("ProgramFiles"), env("ProgramFiles(x86)"), env("ProgramData"), env("USERPROFILE"), env("APPDATA"), env("LOCALAPPDATA")];
    if let Some(users) = Path::new(&env("USERPROFILE")).parent() {
        fixed.push(users.to_string_lossy().to_lowercase());
    }
    let windows = env("SystemRoot");
    fixed.iter().any(|f| !f.is_empty() && *f == lower) || (!windows.is_empty() && lower.starts_with(&format!("{windows}\\")))
}

fn listing_json(folder: &Path, listing: &Listing, elapsed_ms: Option<u128>, from_cache: bool) -> Value {
    let shown: u64 = listing.entries.iter().map(|e| e.measured.size).sum();
    json!({
        "path": folder,
        "name": folder.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| folder.display().to_string()),
        "parent": folder.parent(),
        "disk": disk_space(folder).map(|(free, total)| json!({ "free": free, "total": total })),
        "entries": listing.entries.iter().map(|e| json!({
            "path": e.path,
            "name": e.name,
            "size": e.measured.size,
            "logical": e.measured.logical,
            "files": e.measured.files,
            "is_folder": e.is_folder && !e.is_link,
            "is_link": e.is_link,
        })).collect::<Vec<_>>(),
        "more": { "items": listing.items.saturating_sub(listing.entries.len()), "size": listing.total.size.saturating_sub(shown) },
        "total": listing.total.size,
        "total_logical": listing.total.logical,
        "files": listing.total.files,
        "elapsed_ms": elapsed_ms.map(|ms| ms as u64),
        "cached": from_cache,
    })
}

pub(crate) fn ui() -> Ui {
    CustomUi::new("storage-explorer").accepts(&["folder"]).ui()
}

pub(crate) fn call(ctx: &Ctx, action: &str, args: &Value) -> Result<Value> {
    match action {
        // { path?, refresh? } → the folder's items, largest first. Starts in the user's folder.
        "scan" => {
            let path = arg_str(args, "path");
            let folder = if path.is_empty() { std::env::var_os("USERPROFILE").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\")) } else { PathBuf::from(path) };
            if arg_bool(args, "refresh", false) {
                forget_cache();
            } else if let Some(listing) = cached(&folder) {
                return Ok(listing_json(&folder, &listing, None, true));
            }
            let start = Instant::now();
            let listing = scan(ctx, &folder)?;
            Ok(listing_json(&folder, &listing, Some(start.elapsed().as_millis()), false))
        }
        // { path } → moved to the Recycle Bin.
        "trash" => {
            let path = PathBuf::from(arg_str(args, "path"));
            if !path.exists() {
                bail!("{} is no longer there.", path.display());
            }
            if is_protected(&path) {
                bail!("{} is part of Windows or your account, so Toolshed won't move it.", path.display());
            }
            crate::util::recycle(&path).map_err(|e| toolshed_kit::err!("Couldn't move {} to the Recycle Bin: {e}", toolshed_kit::paths::name(&path)))?;
            // The removed item changes the size of every folder above it.
            forget_cache();
            Ok(json!({ "ok": true }))
        }
        _ => bail!("Storage Explorer has no action called {action}."),
    }
}

/// The size on disk of everything in a folder, for other tools.
pub(crate) fn folder_size(path: &Path) -> u64 {
    let cancel = AtomicBool::new(false);
    let counter = AtomicU64::new(0);
    pool().install(|| measure(path, &cancel, &counter)).size
}

//! Ctrl+Z: moves the files the last save made to the Recycle Bin. Only files a tool recorded here,
//! that were created by that save and haven't changed since, so originals are never touched.
//! Ported from `Components/SaveUndo.swift`.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

#[derive(Clone, PartialEq)]
struct Stamp {
    size: u64,
    count: u64,
    modified: Option<SystemTime>,
}

impl Stamp {
    /// A folder is stamped by what's inside it: editing a file in place doesn't change the folder's date.
    fn of(path: &Path) -> Option<Stamp> {
        let meta = std::fs::metadata(path).ok()?;
        if !meta.is_dir() {
            return Some(Stamp { size: meta.len(), count: 0, modified: meta.modified().ok() });
        }
        let mut stamp = Stamp { size: 0, count: 0, modified: None };
        let mut stack = vec![path.to_path_buf()];
        while let Some(dir) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(&dir) else { continue };
            for entry in entries.flatten() {
                // Explorer writes these just by showing a folder.
                let name = entry.file_name();
                if name == "desktop.ini" || name == "Thumbs.db" {
                    continue;
                }
                let Ok(meta) = entry.metadata() else { continue };
                stamp.count += 1;
                if meta.is_dir() {
                    stack.push(entry.path());
                    continue;
                }
                stamp.size += meta.len();
                if let Ok(date) = meta.modified() {
                    stamp.modified = Some(stamp.modified.map_or(date, |m| m.max(date)));
                }
            }
        }
        Some(stamp)
    }
}

struct Saved {
    path: PathBuf,
    stamp: Stamp,
}

#[derive(Default)]
pub struct SaveUndo {
    saves: Vec<Vec<Saved>>,
}

impl SaveUndo {
    /// Call with what a tool just wrote. `since` drops anything that existed before the save began.
    pub fn record(&mut self, paths: &[PathBuf], since: Option<SystemTime>) {
        let files: Vec<Saved> = paths
            .iter()
            .filter_map(|path| {
                if let Some(start) = since {
                    let created = std::fs::metadata(path).ok()?.created().ok()?;
                    if created < start - std::time::Duration::from_secs(1) {
                        return None;
                    }
                }
                Stamp::of(path).map(|stamp| Saved { path: path.clone(), stamp })
            })
            .collect();
        if !files.is_empty() {
            self.saves.push(files);
        }
    }

    /// Call after a save that can't be undone (it replaced or renamed a file), so Ctrl+Z doesn't
    /// reach past it to something older.
    pub fn forget(&mut self) {
        self.saves.clear();
    }

    /// Keeps undo pointing at a result after "Move To…".
    pub fn moved(&mut self, old: &Path, new: &Path) {
        for save in &mut self.saves {
            for file in save.iter_mut() {
                if file.path == old {
                    file.path = new.to_path_buf();
                }
            }
        }
    }

    /// Moves the last save to the Recycle Bin. `None` when there is no save left to undo; otherwise
    /// the files that were moved and how many were left alone because they changed since.
    pub fn undo(&mut self) -> Option<(Vec<PathBuf>, usize)> {
        while let Some(files) = self.saves.pop() {
            let present: Vec<&Saved> = files.iter().filter(|f| f.path.exists()).collect();
            if present.is_empty() {
                continue; // already thrown away by hand
            }
            let mut trashed = Vec::new();
            for file in &present {
                if Stamp::of(&file.path).as_ref() == Some(&file.stamp) && recycle(&file.path) {
                    trashed.push(file.path.clone());
                }
            }
            let kept = present.len() - trashed.len();
            return Some((trashed, kept));
        }
        None
    }
}

/// The `trash` crate needs a single-threaded COM apartment and fails (`RPC_E_CHANGED_MODE`) on a
/// thread something else already set up as multithreaded, as a thread that has run a tool may be.
/// So every call gets a thread of its own.
fn on_own_thread<T: Send>(work: impl FnOnce() -> T + Send) -> Option<T> {
    std::thread::scope(|scope| scope.spawn(work).join().ok())
}

fn recycle(path: &Path) -> bool {
    on_own_thread(|| trash::delete(path).is_ok()).unwrap_or(false)
}

/// Moves files to the Recycle Bin; returns the ones that went.
pub fn trash_files(paths: &[PathBuf]) -> Vec<PathBuf> {
    paths.iter().filter(|p| recycle(p)).cloned().collect()
}

/// "Put Back": restores files from the Recycle Bin to where they were. Returns the ones restored.
pub fn restore_files(paths: &[PathBuf]) -> Vec<PathBuf> {
    on_own_thread(|| restore_here(paths)).unwrap_or_default()
}

fn restore_here(paths: &[PathBuf]) -> Vec<PathBuf> {
    let Ok(items) = trash::os_limited::list() else { return Vec::new() };
    let mut restored = Vec::new();
    for path in paths {
        if path.exists() {
            continue;
        }
        // The newest deleted item that came from this path.
        let newest = items.iter().filter(|item| item.original_path() == *path).max_by_key(|item| item.time_deleted);
        if let Some(item) = newest {
            if trash::os_limited::restore_all([item.clone()]).is_ok() {
                restored.push(path.clone());
            }
        }
    }
    restored
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};

    /// Really uses the Recycle Bin, from a thread set up the way one that has run a tool can be.
    #[test]
    fn undo_and_put_back_work_on_a_multithreaded_com_thread() {
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.ok().unwrap();
        let path = std::env::temp_dir().join(format!("toolshed-undo-test-{}.txt", std::process::id()));
        std::fs::write(&path, "saved by a tool").unwrap();
        let mut undo = SaveUndo::default();
        undo.record(&[path.clone()], None);
        assert_eq!(undo.undo(), Some((vec![path.clone()], 0)));
        assert!(!path.exists());
        assert_eq!(restore_files(&[path.clone()]), vec![path.clone()]);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "saved by a tool");
        assert_eq!(trash_files(&[path.clone()]), vec![path.clone()]);
        assert_eq!(restore_files(&[path.clone()]), vec![path.clone()]);
        std::fs::remove_file(&path).unwrap();
    }
}

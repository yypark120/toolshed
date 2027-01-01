//! Output paths that never overwrite anything. Tools write their result next to the input; the
//! app then moves it to the chosen save folder if there is one.

use crate::Result;
use std::path::{Path, PathBuf};

fn stem(path: &Path) -> String {
    path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

fn parent(path: &Path) -> PathBuf {
    path.parent().map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from("."))
}

/// `photo.jpg` + `" compressed"` → `photo compressed.jpg` beside the input (or `photo compressed 2.jpg`
/// if that exists). `ext` replaces the extension; `None` keeps the input's.
pub fn beside(input: &Path, suffix: &str, ext: Option<&str>) -> PathBuf {
    let ext = ext.map(str::to_string).or_else(|| input.extension().map(|e| e.to_string_lossy().into_owned()));
    let mut name = stem(input) + suffix;
    if let Some(ext) = ext.filter(|e| !e.is_empty()) {
        name.push('.');
        name.push_str(&ext);
    }
    unique(&parent(input).join(name))
}

/// A file called `name.ext` in `dir`, numbered if it exists.
pub fn named(name: &str, dir: &Path, ext: &str) -> PathBuf {
    unique(&dir.join(format!("{name}.{ext}")))
}

/// Creates and returns a new folder beside the input: `report.pdf` + `" pages"` → `report pages/`.
pub fn folder_beside(input: &Path, suffix: &str) -> Result<PathBuf> {
    let base = if input.is_dir() { input.to_path_buf() } else { parent(input).join(stem(input).trim_matches('.')) };
    let base = PathBuf::from(format!("{}{suffix}", base.display()));
    let mut candidate = base.clone();
    let mut n = 2;
    while candidate.exists() {
        candidate = PathBuf::from(format!("{} {n}", base.display()));
        n += 1;
    }
    std::fs::create_dir_all(&candidate)?;
    Ok(candidate)
}

/// The path itself if nothing is there, else the same name with " 2", " 3"… before the extension.
pub fn unique(path: &Path) -> PathBuf {
    if !path.exists() {
        return path.to_path_buf();
    }
    // A folder's dot is part of its name ("site v1.2"), so the number goes at the end.
    let folder = path.is_dir();
    let base = if folder {
        path.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
    } else {
        stem(path)
    };
    let ext = if folder { String::new() } else { path.extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_default() };
    let dir = parent(path);
    let mut n = 2;
    loop {
        let name = if ext.is_empty() { format!("{base} {n}") } else { format!("{base} {n}.{ext}") };
        let candidate = dir.join(name);
        if !candidate.exists() {
            return candidate;
        }
        n += 1;
    }
}

/// A new, empty folder for scratch files, under the system temp folder. The caller removes it.
pub fn temp_dir() -> Result<PathBuf> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let dir = std::env::temp_dir().join("toolshed").join(format!(
        "{}-{nanos:x}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

/// The lowercase extension without the dot ("" if none).
pub fn extension(path: &Path) -> String {
    path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default()
}

/// The file name for messages.
pub fn name(path: &Path) -> String {
    path.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| path.display().to_string())
}

/// The user's Downloads, Documents, Pictures… folder, or their home folder if it can't be found.
pub fn user_folder(which: &str) -> PathBuf {
    let home = std::env::var_os("USERPROFILE").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
    let dir = home.join(which);
    if dir.is_dir() {
        dir
    } else {
        home
    }
}

/// Where Toolshed keeps its own files: `%APPDATA%\Toolshed`. `TOOLSHED_DATA` names another folder,
/// so tests and development runs leave the real settings alone.
pub fn app_data() -> PathBuf {
    let dir = match std::env::var_os("TOOLSHED_DATA") {
        Some(dir) => PathBuf::from(dir),
        None => std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("Toolshed"),
    };
    let _ = std::fs::create_dir_all(&dir);
    dir
}

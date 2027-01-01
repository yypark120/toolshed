//! Unblock Downloaded Files, the counterpart of the Mac's Fix "App Is Damaged". A download carries
//! a Mark of the Web (the `Zone.Identifier` stream) that makes Windows show "Windows protected your
//! PC", block scripts and .chm files, and pass the block on to files unzipped from it.

use crate::reg;
use crate::util::wide_path;
use std::path::{Path, PathBuf};
use toolshed_kit::{bail, Ctx, Field, FilesUi, Opts, Preview, Result, Ui};
use windows::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND};
use windows::Win32::Storage::FileSystem::{DeleteFileW, GetFileAttributesW, SetFileAttributesW, FILE_ATTRIBUTE_READONLY, FILE_FLAGS_AND_ATTRIBUTES, INVALID_FILE_ATTRIBUTES};

/// The types a download is usually blocked in, plus folders (a dropped folder is cleared inside).
const ACCEPTS: &[&str] = &[
    "folder", "exe", "msi", "msix", "msixbundle", "appx", "appxbundle", "appinstaller", "msp", "zip", "7z", "rar", "iso", "img", "cab", "chm", "ps1", "psm1", "psd1",
    "bat", "cmd", "vbs", "js", "wsf", "hta", "reg", "scr", "cpl", "dll", "ocx", "sys", "jar", "lnk", "url", "xll", "xlam", "docx", "docm", "doc", "xlsx", "xlsm", "xls",
    "pptx", "pptm", "ppt", "pdf", "mht", "html", "htm", "txt", "rtf", "jpg", "jpeg", "png", "gif", "mp3", "mp4", "mov", "mkv",
];

fn stream(path: &Path) -> Vec<u16> {
    let mut name = wide_path(path);
    name.pop();
    name.extend(":Zone.Identifier\0".encode_utf16());
    name
}

/// Whether Windows considers the file downloaded from elsewhere.
pub fn is_blocked(path: &Path) -> bool {
    let name = stream(path);
    unsafe { GetFileAttributesW(windows::core::PCWSTR(name.as_ptr())) != INVALID_FILE_ATTRIBUTES }
}

enum Outcome {
    Cleared,
    NotBlocked,
    Denied,
    Failed(String),
}

fn clear(path: &Path) -> Outcome {
    let name = stream(path);
    let name = windows::core::PCWSTR(name.as_ptr());
    let delete = || match unsafe { DeleteFileW(name) } {
        Ok(()) => Outcome::Cleared,
        Err(e) if e.code() == ERROR_FILE_NOT_FOUND.to_hresult() || e.code() == ERROR_PATH_NOT_FOUND.to_hresult() => Outcome::NotBlocked,
        Err(e) if e.code() == ERROR_ACCESS_DENIED.to_hresult() => Outcome::Denied,
        Err(e) => Outcome::Failed(e.message()),
    };
    match delete() {
        // A read-only file refuses too: lift the flag for a moment.
        Outcome::Denied => {
            let file = wide_path(path);
            let file = windows::core::PCWSTR(file.as_ptr());
            let attributes = unsafe { GetFileAttributesW(file) };
            if attributes == INVALID_FILE_ATTRIBUTES || attributes & FILE_ATTRIBUTE_READONLY.0 == 0 {
                return Outcome::Denied;
            }
            if unsafe { SetFileAttributesW(file, FILE_FLAGS_AND_ATTRIBUTES(attributes & !FILE_ATTRIBUTE_READONLY.0)) }.is_err() {
                return Outcome::Denied;
            }
            let result = delete();
            unsafe {
                let _ = SetFileAttributesW(file, FILE_FLAGS_AND_ATTRIBUTES(attributes));
            }
            result
        }
        other => other,
    }
}

/// Every file under a folder, without following links out of it.
fn files_under(ctx: &Ctx, folder: &Path) -> Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    let mut pending = vec![folder.to_path_buf()];
    while let Some(dir) = pending.pop() {
        ctx.check()?;
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for entry in entries.flatten() {
            let Ok(kind) = entry.file_type() else { continue };
            if kind.is_dir() {
                pending.push(entry.path());
            } else if kind.is_file() {
                files.push(entry.path());
            }
        }
    }
    Ok(files)
}

/// Removes the mark from a file, or from everything in a folder. Returns how many had it.
pub fn unblock(ctx: &Ctx, path: &Path) -> Result<usize> {
    if !path.exists() {
        bail!("{} is no longer there.", toolshed_kit::paths::name(path));
    }
    let files = if path.is_dir() { files_under(ctx, path)? } else { vec![path.to_path_buf()] };
    let (mut cleared, mut denied, mut failed) = (0, Vec::new(), None);
    for (i, file) in files.iter().enumerate() {
        ctx.check()?;
        match clear(file) {
            Outcome::Cleared => cleared += 1,
            Outcome::NotBlocked => {}
            Outcome::Denied => denied.push(file.clone()),
            Outcome::Failed(why) => failed = Some(why),
        }
        ctx.progress((i + 1) as f64 / files.len() as f64);
    }
    if !denied.is_empty() {
        // Files in Program Files and the like: ask for administrator rights, as the Mac does.
        reg::powershell_as_admin(ctx, &unblock_script(path))?;
        cleared += denied.len();
    }
    if let Some(why) = failed {
        bail!("Couldn't unblock {}: {why}", toolshed_kit::paths::name(path));
    }
    Ok(cleared)
}

/// What unblocks a file, or everything in a folder, with administrator rights.
fn unblock_script(path: &Path) -> String {
    let target = reg::ps_quote(&path.to_string_lossy());
    if path.is_dir() {
        format!("Get-ChildItem -LiteralPath {target} -Recurse -File -Force | Unblock-File")
    } else {
        format!("Unblock-File -LiteralPath {target}")
    }
}

pub(crate) fn ui() -> Ui {
    FilesUi::new(ACCEPTS, "Unblock")
        .preview(Preview::None)
        .moves_inputs()
        .options(vec![Field::note(
            "Only do this for files you trust. It removes Windows' “downloaded from the internet” mark, so SmartScreen no longer checks them. Drop a folder to clear everything inside it.",
        )])
        .note("Files that weren't blocked are left as they are.")
        .ui()
}

pub(crate) fn each(ctx: &Ctx, path: &Path, _opts: &Opts) -> Result<PathBuf> {
    unblock(ctx, path)?;
    Ok(path.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_elevated_script_unblocks_a_file_and_a_folder() {
        let dir = std::env::temp_dir().join(format!("toolshed-unblock-script [1] o'x {}", std::process::id()));
        std::fs::create_dir_all(dir.join("inner")).unwrap();
        let files = [dir.join("a [1].exe"), dir.join("inner").join("b.dll")];
        let mark = || {
            for file in &files {
                std::fs::write(file, "x").unwrap();
                std::fs::write(format!("{}:Zone.Identifier", file.display()), "[ZoneTransfer]\r\nZoneId=3\r\n").unwrap();
            }
        };
        mark();
        assert!(reg::run_unelevated(&unblock_script(&files[0])));
        assert!(!is_blocked(&files[0]) && is_blocked(&files[1]));
        mark();
        assert!(reg::run_unelevated(&unblock_script(&dir)));
        assert!(files.iter().all(|f| !is_blocked(f)));
        std::fs::remove_dir_all(dir).unwrap();
    }
}

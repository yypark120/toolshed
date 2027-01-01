//! The free command-line programs some tools depend on, and where to find them. On the Mac these
//! come from Homebrew; here they come from winget, except FFmpeg, which Toolshed downloads itself
//! (`get.rs`) unless a copy came with the app.

use serde::Serialize;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, Serialize)]
pub struct Package {
    /// What tools name in `requires`.
    pub id: &'static str,
    pub name: &'static str,
    /// The winget package id: `winget install --id <winget> -e`. Empty when winget doesn't carry
    /// the program; `download_page` then says where it comes from.
    pub winget: &'static str,
    /// A copy may sit beside the app (a local build puts FFmpeg there); Setup then says it is
    /// included.
    pub bundled: bool,
    pub used_by: &'static str,
    #[serde(skip)]
    exes: &'static [&'static str],
    /// Install folders to look in when the program isn't on PATH. `*` matches one folder name.
    #[serde(skip)]
    places: &'static [&'static str],
}

pub const PACKAGES: &[Package] = &[
    Package {
        id: "ffmpeg",
        name: "FFmpeg",
        winget: "Gyan.FFmpeg",
        bundled: true,
        used_by: "Video and audio tools",
        exes: &["ffmpeg.exe"],
        places: &[r"%ProgramFiles%\ffmpeg\bin", r"C:\ffmpeg\bin", r"%USERPROFILE%\scoop\shims", r"%ChocolateyInstall%\bin"],
    },
    Package {
        id: "yt-dlp",
        name: "yt-dlp",
        winget: "yt-dlp.yt-dlp",
        bundled: false,
        used_by: "Download Video",
        exes: &["yt-dlp.exe"],
        places: &[r"%USERPROFILE%\scoop\shims", r"%ChocolateyInstall%\bin"],
    },
    Package {
        id: "deno",
        name: "Deno",
        winget: "DenoLand.Deno",
        bundled: false,
        used_by: "Download Video (some YouTube formats need it)",
        exes: &["deno.exe"],
        places: &[r"%USERPROFILE%\.deno\bin", r"%USERPROFILE%\scoop\shims"],
    },
    Package {
        id: "ghostscript",
        name: "Ghostscript",
        // Not in winget, and its installer needs an administrator. Compress PDF works without
        // it; a copy someone installed themselves is found and offered as an option.
        winget: "",
        bundled: false,
        used_by: "Compress PDF (optional: shrinks PDFs that carry whole fonts further)",
        exes: &["gswin64c.exe", "gswin32c.exe", "gs.exe"],
        places: &[r"%ProgramFiles%\gs\*\bin", r"%ProgramFiles(x86)%\gs\*\bin", r"%APPDATA%\Toolshed\bin\gs\bin"],
    },
    Package {
        id: "libreoffice",
        name: "LibreOffice",
        winget: "TheDocumentFoundation.LibreOffice",
        bundled: false,
        used_by: "Word, PowerPoint and Excel to PDF; Convert Documents",
        exes: &["soffice.com", "soffice.exe"],
        places: &[r"%ProgramFiles%\LibreOffice\program", r"%ProgramFiles(x86)%\LibreOffice\program"],
    },
    Package {
        id: "7zip",
        name: "7-Zip",
        winget: "7zip.7zip",
        bundled: false,
        used_by: "Zip & Unzip (rar, 7z and iso archives)",
        exes: &["7z.exe", "7zz.exe"],
        places: &[r"%ProgramFiles%\7-Zip", r"%ProgramFiles(x86)%\7-Zip"],
    },
];

pub fn package(id: &str) -> Option<&'static Package> {
    PACKAGES.iter().find(|p| p.id == id)
}

/// The full path of a package's program, or `None` if it isn't installed.
pub fn find(id: &str) -> Option<PathBuf> {
    let package = package(id)?;
    // A folder of your own programs wins: `%APPDATA%\Toolshed\bin` (where Toolshed's own FFmpeg
    // download goes), or TOOLSHED_BIN. After those come programs that came with the app: `bin`
    // beside it, which for the `toolshed` command is the folder it is in.
    let mut own = vec![crate::paths::app_data().join("bin")];
    if let Some(dir) = std::env::var_os("TOOLSHED_BIN") {
        own.insert(0, PathBuf::from(dir));
    }
    if let Some(dir) = std::env::current_exe().ok().and_then(|exe| exe.parent().map(Path::to_path_buf)) {
        own.push(dir.join("bin"));
        own.push(dir);
    }
    for exe in package.exes {
        for dir in &own {
            if dir.join(exe).is_file() {
                return Some(dir.join(exe));
            }
        }
        if let Some(found) = on_path(exe) {
            return Some(found);
        }
    }
    // winget puts shims here; PATH only picks the folder up in newly started programs.
    let mut places: Vec<String> = vec![r"%LOCALAPPDATA%\Microsoft\WinGet\Links".into()];
    places.extend(package.places.iter().map(|s| s.to_string()));
    for place in places {
        for dir in expand(&place) {
            for exe in package.exes {
                if dir.join(exe).is_file() {
                    return Some(dir.join(exe));
                }
            }
        }
    }
    // A winget "portable" package that hasn't been linked: look inside its folder.
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        let packages = Path::new(&local).join(r"Microsoft\WinGet\Packages");
        if let Ok(entries) = std::fs::read_dir(&packages) {
            for entry in entries.flatten() {
                if !package.winget.is_empty() && entry.file_name().to_string_lossy().starts_with(package.winget) {
                    for exe in package.exes {
                        if let Some(found) = find_in(&entry.path(), exe, 3) {
                            return Some(found);
                        }
                    }
                }
            }
        }
    }
    None
}

pub fn is_installed(id: &str) -> bool {
    find(id).is_some()
}

/// Where to get a package that winget doesn't carry.
pub fn download_page(id: &str) -> Option<&'static str> {
    match id {
        "ghostscript" => Some("https://ghostscript.com/releases/gsdnld.html"),
        _ => None,
    }
}

/// The command that installs a package, to show and to copy. For a package winget doesn't carry,
/// its download page; for the one Toolshed downloads itself, the `toolshed` command that does it.
pub fn install_command(id: &str) -> String {
    if crate::get::download_size(id).is_some() {
        return format!("toolshed get {id}");
    }
    match package(id) {
        Some(p) if p.winget.is_empty() => download_page(id).unwrap_or_default().to_string(),
        Some(p) => format!("winget install --id {} -e", p.winget),
        None => format!("winget install {id}"),
    }
}

/// Looks a program up on PATH ("ffmpeg.exe").
pub fn on_path(exe: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).map(|dir| dir.join(exe)).find(|p| p.is_file())
}

fn find_in(dir: &Path, exe: &str, depth: usize) -> Option<PathBuf> {
    let direct = dir.join(exe);
    if direct.is_file() {
        return Some(direct);
    }
    if depth == 0 {
        return None;
    }
    std::fs::read_dir(dir).ok()?.flatten().filter(|e| e.path().is_dir()).find_map(|e| find_in(&e.path(), exe, depth - 1))
}

/// Expands `%VAR%` and one `*` folder wildcard into the folders that exist.
fn expand(pattern: &str) -> Vec<PathBuf> {
    let mut text = String::new();
    let mut rest = pattern;
    while let Some(start) = rest.find('%') {
        text.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        match after.find('%') {
            Some(end) => {
                match std::env::var(&after[..end]) {
                    Ok(v) => text.push_str(&v),
                    Err(_) => return Vec::new(),
                }
                rest = &after[end + 1..];
            }
            None => {
                text.push('%');
                rest = after;
            }
        }
    }
    text.push_str(rest);
    match text.split_once('*') {
        None => vec![PathBuf::from(text)],
        Some((before, after)) => {
            let after = after.trim_start_matches(['\\', '/']);
            let mut found: Vec<PathBuf> = std::fs::read_dir(before)
                .map(|entries| entries.flatten().map(|e| e.path().join(after)).filter(|p| p.is_dir()).collect())
                .unwrap_or_default();
            found.sort();
            found.reverse(); // newest version first
            found
        }
    }
}

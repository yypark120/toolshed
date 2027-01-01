//! Organize Downloads: sorts the loose files in a folder into subfolders by kind, month or the
//! website they came from, with Undo.
//!
//! Custom page. `mode` is "type", "month" or "source". Actions:
//! * `plan` `{ folder?, mode }` → `{ folder, moves: [{ path, name, group }], groups: [{ name,
//!   count }], total, title }`. An empty `folder` means Downloads. Changes nothing.
//! * `organize` `{ folder?, mode, files?: [paths] }` → `{ moved, failed, message, can_undo }`.
//!   `files` limits the run to what the page showed.
//! * `undo` → `{ restored, message, can_undo }`.

use crate::util::{arg_paths, arg_str, path_text, plural};
use crate::win;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::SystemTime;
use toolshed_kit::{bail, json, paths, Ctx, CustomUi, Result, Ui, Value};

pub fn ui() -> Ui {
    CustomUi::new("organize-downloads").accepts(&["folder"]).ui()
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum By {
    Kind,
    Month,
    Website,
}

impl By {
    pub fn parse(mode: &str) -> By {
        match mode {
            "month" => By::Month,
            "source" | "website" => By::Website,
            _ => By::Kind,
        }
    }
}

/// The folder a file of this extension belongs in: the same groups as the Mac.
pub fn kind(extension: &str) -> &'static str {
    match extension.to_ascii_lowercase().as_str() {
        "swift" | "py" | "pyw" | "js" | "mjs" | "cjs" | "jsx" | "tsx" | "c" | "h" | "cc" | "cpp" | "cxx" | "hpp" | "m" | "mm" | "cs" | "java" | "kt" | "rb" | "go" | "rs"
        | "php" | "pl" | "lua" | "r" | "sh" | "bash" | "zsh" | "ps1" | "psm1" | "bat" | "cmd" | "vbs" | "sql" | "css" | "scss" | "json" | "yaml" | "yml" | "toml" | "ipynb" => "Code",
        "jpg" | "jpeg" | "jfif" | "png" | "gif" | "bmp" | "tif" | "tiff" | "heic" | "heif" | "webp" | "avif" | "ico" | "svg" | "psd" | "dng" | "cr2" | "cr3" | "nef" | "arw"
        | "orf" | "raf" | "rw2" | "jxl" | "tga" => "Images",
        "mp4" | "mov" | "m4v" | "mkv" | "webm" | "avi" | "wmv" | "flv" | "mpg" | "mpeg" | "ts" | "mts" | "m2ts" | "3gp" | "ogv" | "vob" => "Videos",
        "mp3" | "m4a" | "wav" | "flac" | "aac" | "ogg" | "oga" | "opus" | "aiff" | "aif" | "wma" | "caf" | "m4b" | "mid" | "midi" => "Audio",
        "pdf" => "PDFs",
        "zip" | "rar" | "7z" | "tar" | "gz" | "tgz" | "bz2" | "tbz" | "xz" | "txz" | "zst" | "lzma" | "cab" | "jar" | "iso" | "img" | "dmg" | "pkg" | "msi" | "msix"
        | "msixbundle" | "appx" | "appxbundle" | "appinstaller" | "apk" | "deb" | "rpm" => "Archives & Installers",
        "txt" | "text" | "md" | "markdown" | "rtf" | "doc" | "docx" | "docm" | "odt" | "pages" | "xls" | "xlsx" | "xlsm" | "ods" | "csv" | "tsv" | "numbers" | "ppt" | "pptx"
        | "pps" | "ppsx" | "odp" | "key" | "htm" | "html" | "xml" | "log" | "tex" | "ics" | "vcf" | "srt" | "vtt" => "Documents",
        "exe" | "appref-ms" => "Apps",
        _ => "Other",
    }
}

/// The host of a web address, without "www.".
fn host(address: &str) -> Option<String> {
    let (scheme, rest) = address.trim().split_once("://")?;
    if scheme.is_empty() || !scheme.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.')) {
        return None; // "blob:https://…" has no host of its own
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let authority = authority.rsplit('@').next().unwrap_or("");
    let host = if let Some(inside) = authority.strip_prefix('[') { inside.split(']').next().unwrap_or("") } else { authority.split(':').next().unwrap_or("") };
    let host = host.trim().trim_end_matches('.');
    let host = host.strip_prefix("www.").unwrap_or(host);
    let clean: String = host.chars().map(|c| if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || (c as u32) < 32 { '_' } else { c }).collect();
    (!clean.is_empty() && crate::rename::invalid_reason(&clean).is_none()).then_some(clean)
}

/// The site a file was downloaded from, out of the text of its `Zone.Identifier` stream.
pub fn source_from_zone(zone: &str) -> Option<String> {
    let value = |key: &str| {
        zone.lines().find_map(|line| {
            let (k, v) = line.trim().split_once('=')?;
            k.trim().eq_ignore_ascii_case(key).then(|| v.trim().to_string())
        })
    };
    ["HostUrl", "ReferrerUrl"].iter().find_map(|key| value(key).and_then(|v| host(&v)))
}

/// Browsers record where a download came from in a hidden stream beside the file's contents.
pub fn source(path: &Path) -> Option<String> {
    let mut stream = path.as_os_str().to_os_string();
    stream.push(":Zone.Identifier");
    let bytes = std::fs::read(PathBuf::from(stream)).ok()?;
    let text = match bytes.as_slice() {
        [0xff, 0xfe, rest @ ..] => String::from_utf16_lossy(&rest.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>()),
        _ => String::from_utf8_lossy(&bytes).into_owned(),
    };
    source_from_zone(&text)
}

/// "03-2027", as the Mac writes it in English.
pub fn month(time: SystemTime) -> String {
    match win::local_time(time) {
        Some((year, month, ..)) => format!("{month:02}-{year}"),
        None => "Unknown date".into(),
    }
}

/// A download that is still running; moving it would break it.
fn unfinished(extension: &str) -> bool {
    matches!(extension, "crdownload" | "part" | "partial" | "opdownload" | "download")
}

/// Each loose file at the top level of `folder` with the name of the folder it would go to.
pub fn make_plan(folder: &Path, by: By) -> Result<Vec<(PathBuf, String)>> {
    let entries = std::fs::read_dir(folder).map_err(|e| toolshed_kit::err!("Couldn't open {}: {e}", paths::name(folder)))?;
    let mut plan = Vec::new();
    for entry in entries.flatten() {
        let Ok(meta) = entry.metadata() else { continue };
        let name = entry.file_name().to_string_lossy().into_owned();
        if !meta.is_file() || win::is_hidden(&name, &meta) || win::is_link(&meta) {
            continue;
        }
        let path = entry.path();
        let extension = paths::extension(&path);
        if unfinished(&extension) {
            continue;
        }
        let group = match by {
            By::Kind => kind(&extension).to_string(),
            By::Month => month(meta.created().or_else(|_| meta.modified()).unwrap_or_else(|_| SystemTime::now())),
            By::Website => (!win::is_online_only(&meta)).then(|| source(&path)).flatten().unwrap_or_else(|| "Unknown source".into()),
        };
        plan.push((path, group));
    }
    plan.sort();
    Ok(plan)
}

/// Folder names and how many files each gets, the fullest first.
pub fn groups(plan: &[(PathBuf, String)]) -> Vec<(String, usize)> {
    let mut counts: Vec<(String, usize)> = Vec::new();
    for (_, group) in plan {
        match counts.iter_mut().find(|(name, _)| name == group) {
            Some((_, n)) => *n += 1,
            None => counts.push((group.clone(), 1)),
        }
    }
    counts.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    counts
}

/// Moves each planned file into its folder, never over another file. Returns (from, to) for each
/// one moved, and the ones that couldn't be.
pub fn apply_plan(folder: &Path, plan: &[(PathBuf, String)]) -> (Vec<(PathBuf, PathBuf)>, Vec<PathBuf>) {
    let mut moves = Vec::new();
    let mut failed = Vec::new();
    for (path, group) in plan {
        let dir = folder.join(group);
        let Some(name) = path.file_name() else { continue };
        if std::fs::create_dir_all(&dir).is_err() {
            failed.push(path.clone());
            continue;
        }
        let destination = paths::unique(&dir.join(name));
        match win::move_no_replace(path, &destination) {
            Ok(()) => moves.push((path.clone(), destination)),
            Err(_) => failed.push(path.clone()),
        }
    }
    (moves, failed)
}

/// Puts moved files back where they were, last first. A spot that is taken again is left alone.
pub fn undo_moves(moves: &[(PathBuf, PathBuf)]) -> usize {
    moves.iter().rev().filter(|(from, to)| win::move_no_replace(to, from).is_ok()).count()
}

fn last_moves() -> &'static Mutex<Vec<(PathBuf, PathBuf)>> {
    static LAST: OnceLock<Mutex<Vec<(PathBuf, PathBuf)>>> = OnceLock::new();
    LAST.get_or_init(|| Mutex::new(Vec::new()))
}

fn chosen_folder(args: &Value) -> PathBuf {
    let text = arg_str(args, "folder").trim();
    if text.is_empty() {
        win::downloads()
    } else {
        PathBuf::from(text)
    }
}

pub fn call(_ctx: &Ctx, action: &str, args: &Value) -> Result<Value> {
    match action {
        "plan" => {
            let folder = chosen_folder(args);
            let plan = make_plan(&folder, By::parse(arg_str(args, "mode")))?;
            let groups = groups(&plan);
            let moves: Vec<Value> = plan.iter().map(|(p, g)| json!({ "path": path_text(p), "name": paths::name(p), "group": g })).collect();
            Ok(json!({
                "folder": path_text(&folder),
                "moves": moves,
                "total": plan.len(),
                "title": format!("{} \u{2192} {}", plural(plan.len(), "file", "files"), plural(groups.len(), "folder", "folders")),
                "groups": groups.into_iter().map(|(name, count)| json!({ "name": name, "count": count })).collect::<Vec<_>>(),
            }))
        }
        "organize" => {
            let folder = chosen_folder(args);
            let mut plan = make_plan(&folder, By::parse(arg_str(args, "mode")))?;
            let shown = arg_paths(args, "files");
            if !shown.is_empty() {
                plan.retain(|(p, _)| shown.contains(p));
            }
            let (moves, failed) = apply_plan(&folder, &plan);
            let mut message = format!("Moved {}.", plural(moves.len(), "file", "files"));
            if !failed.is_empty() {
                message.push_str(&format!(" {} couldn't be moved (open in another program?).", plural(failed.len(), "file", "files")));
            }
            let mut last = last_moves().lock().unwrap_or_else(|e| e.into_inner());
            let moved = moves.len();
            *last = moves;
            Ok(json!({ "moved": moved, "failed": failed.iter().map(|p| path_text(p)).collect::<Vec<_>>(), "message": message, "can_undo": !last.is_empty() }))
        }
        "undo" => {
            let moves = std::mem::take(&mut *last_moves().lock().unwrap_or_else(|e| e.into_inner()));
            if moves.is_empty() {
                bail!("There's nothing to undo.");
            }
            let restored = undo_moves(&moves);
            let mut message = format!("Put {} back.", plural(restored, "file", "files"));
            if restored < moves.len() {
                message.push_str(&format!(" {} stayed put because something else is there now.", plural(moves.len() - restored, "file", "files")));
            }
            Ok(json!({ "restored": restored, "message": message, "can_undo": false }))
        }
        other => bail!("Organize Downloads has no action called {other}."),
    }
}

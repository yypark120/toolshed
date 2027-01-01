//! Find Duplicates: identical files in a folder, and moving the extra copies to the Recycle Bin.
//!
//! Custom page. Actions:
//! * `scan` `{ folder }` → `{ groups: [{ id, size, size_text, label, keep, files: [{ path, display }] }],
//!   sets, scanned, reclaimable, reclaimable_text, title, message }`. Emits `scanned { count }` while
//!   it lists files, then reports progress while it compares them. Cancellable.
//! * `trash` `{ groups: [{ keep, files: [paths] }] }` → `{ moved, paths, failed: [paths], message }`.

use crate::util::{arg_str, concurrent_map, path_text, plural};
use crate::win;
use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use toolshed_kit::{bail, format_bytes, json, Ctx, CustomUi, Result, Ui, Value};

pub fn ui() -> Ui {
    CustomUi::new("find-duplicates").accepts(&["folder"]).ui()
}

/// Files with the same contents.
#[derive(Debug, Clone)]
pub struct Group {
    pub size: u64,
    pub files: Vec<PathBuf>,
}

const EDGE_BYTES: u64 = 64 * 1024;

/// Every regular, visible, non-empty file under `folder`, by size.
fn list(ctx: &Ctx, folder: &Path, progress: &dyn Fn(usize)) -> Result<(HashMap<u64, Vec<PathBuf>>, usize)> {
    let mut by_size: HashMap<u64, Vec<PathBuf>> = HashMap::new();
    let mut count = 0;
    let mut pending = vec![folder.to_path_buf()];
    while let Some(dir) = pending.pop() {
        ctx.check()?;
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for entry in entries.flatten() {
            // On Windows this comes with the directory listing: no extra call per file.
            let Ok(meta) = entry.metadata() else { continue };
            let name = entry.file_name();
            if win::is_hidden(&name.to_string_lossy(), &meta) || win::is_link(&meta) {
                continue;
            }
            if meta.is_dir() {
                pending.push(entry.path());
            } else if meta.is_file() && meta.len() > 0 && !win::is_online_only(&meta) {
                by_size.entry(meta.len()).or_default().push(entry.path());
                count += 1;
                if count % 500 == 0 {
                    progress(count);
                }
            }
        }
    }
    Ok((by_size, count))
}

/// The hash of the first and last 64 KB, or `None` if the file can't be read.
fn edge_hash(path: &Path, size: u64) -> Option<blake3::Hash> {
    let mut file = File::open(path).ok()?;
    let mut hasher = blake3::Hasher::new();
    let mut buffer = vec![0u8; EDGE_BYTES as usize];
    for offset in [0, size.saturating_sub(EDGE_BYTES)] {
        file.seek(SeekFrom::Start(offset)).ok()?;
        let mut filled = 0;
        // A read can return less than asked (network drives), so keep going to the end.
        while filled < buffer.len() {
            match file.read(&mut buffer[filled..]).ok()? {
                0 => break,
                n => filled += n,
            }
        }
        hasher.update(&buffer[..filled]);
    }
    Some(hasher.finalize())
}

/// The hash of the whole file, or `None` if it can't be read or the run was cancelled.
fn full_hash(ctx: &Ctx, path: &Path, read: &AtomicU64, report: &dyn Fn(u64)) -> Option<blake3::Hash> {
    let mut file = File::open(path).ok()?;
    let mut hasher = blake3::Hasher::new();
    let mut buffer = vec![0u8; 1 << 20];
    loop {
        if ctx.is_cancelled() {
            return None;
        }
        match file.read(&mut buffer).ok()? {
            0 => break,
            n => {
                hasher.update(&buffer[..n]);
                report(read.fetch_add(n as u64, Ordering::Relaxed) + n as u64);
            }
        }
    }
    Some(hasher.finalize())
}

/// Groups by size, rules out large files whose first and last 64 KB differ from every other file
/// of that size, then confirms with a hash of the whole file. Only the full hash decides what
/// counts as a duplicate.
pub fn find_duplicates(ctx: &Ctx, folder: &Path, progress: &dyn Fn(usize)) -> Result<(Vec<Group>, usize)> {
    if !folder.is_dir() {
        bail!("Choose a folder to scan.");
    }
    let (by_size, count) = list(ctx, folder, progress)?;
    progress(count);
    let mut buckets: Vec<(u64, Vec<PathBuf>)> = by_size.into_iter().filter(|(_, files)| files.len() > 1).collect();
    buckets.sort_by_key(|(size, _)| *size);

    let width = win::read_width(folder);
    // Small files are cheaper to hash outright than to open twice. The bar is higher when reading
    // one file at a time, where the extra seeks would show on a spinning disk.
    let sample_above: u64 = if width > 1 { 1 << 20 } else { 32 << 20 };
    let large: Vec<(&PathBuf, u64)> = buckets.iter().filter(|(size, _)| *size > sample_above).flat_map(|(size, files)| files.iter().map(move |f| (f, *size))).collect();
    let sampled = concurrent_map(&large, width, |(path, size)| if ctx.is_cancelled() { None } else { edge_hash(path, *size) });
    ctx.check()?;
    let edges: HashMap<&PathBuf, Option<blake3::Hash>> = large.iter().map(|(path, _)| *path).zip(sampled).collect();

    let candidates: Vec<Vec<&PathBuf>> = buckets
        .iter()
        .map(|(_, files)| {
            let found: Vec<blake3::Hash> = files.iter().filter_map(|f| edges.get(f).copied().flatten()).collect();
            // Small files, or one that couldn't be sampled: hash the whole set.
            if found.len() != files.len() {
                return files.iter().collect();
            }
            let mut seen: HashMap<blake3::Hash, usize> = HashMap::new();
            for hash in &found {
                *seen.entry(*hash).or_default() += 1;
            }
            files.iter().zip(&found).filter(|(_, hash)| seen[*hash] > 1).map(|(f, _)| f).collect()
        })
        .collect();

    let to_hash: Vec<&PathBuf> = candidates.iter().flatten().copied().collect();
    let total: u64 = buckets.iter().zip(&candidates).map(|((size, _), files)| size * files.len() as u64).sum();
    let read = AtomicU64::new(0);
    let report = |done: u64| {
        if total > 0 {
            ctx.progress(done as f64 / total as f64);
        }
    };
    let hashes = concurrent_map(&to_hash, width, |path| full_hash(ctx, path, &read, &report));
    ctx.check()?;

    let mut next = 0;
    let mut groups = Vec::new();
    for ((size, _), files) in buckets.iter().zip(&candidates) {
        let mut by_hash: HashMap<blake3::Hash, Vec<PathBuf>> = HashMap::new();
        for file in files {
            if let Some(hash) = hashes[next] {
                by_hash.entry(hash).or_default().push((*file).clone());
            }
            next += 1;
        }
        for (_, mut same) in by_hash {
            if same.len() > 1 {
                same.sort();
                groups.push(Group { size: *size, files: same });
            }
        }
    }
    // The sets that waste the most space come first.
    groups.sort_by(|a, b| (b.size * b.files.len() as u64).cmp(&(a.size * a.files.len() as u64)).then_with(|| a.files[0].cmp(&b.files[0])));
    Ok((groups, count))
}

/// The copy kept by default: the one with the shortest path.
pub fn default_keep(group: &Group) -> &PathBuf {
    group.files.iter().min_by_key(|f| f.as_os_str().len()).unwrap_or(&group.files[0])
}

/// Runs a Recycle Bin request on a thread of its own: the `trash` crate needs a single-threaded
/// COM apartment, and a thread that has run another tool is already multithreaded.
fn on_fresh_thread(request: impl FnOnce() -> std::result::Result<(), trash::Error> + Send + 'static) -> bool {
    std::thread::spawn(request).join().is_ok_and(|done| done.is_ok())
}

/// Moves every file but `keep` of each set to the Recycle Bin. A set whose kept copy has gone
/// missing is left alone. Returns how many moved and which didn't.
pub fn trash_extras(sets: &[(PathBuf, Vec<PathBuf>)]) -> (usize, Vec<PathBuf>) {
    let mut extras: Vec<PathBuf> = Vec::new();
    let mut failed: Vec<PathBuf> = Vec::new();
    for (keep, files) in sets {
        if !keep.is_file() {
            failed.extend(files.iter().filter(|f| *f != keep).cloned());
            continue;
        }
        extras.extend(files.iter().filter(|f| *f != keep && f.is_file()).cloned());
    }
    if extras.is_empty() {
        return (0, failed);
    }
    // One request for all of them is far quicker; fall back to one at a time to see which failed.
    let all = extras.clone();
    if on_fresh_thread(move || trash::delete_all(all)) {
        return (extras.len(), failed);
    }
    let mut moved = 0;
    for file in extras {
        let one = file.clone();
        if !file.exists() || on_fresh_thread(move || trash::delete(one)) {
            moved += 1;
        } else {
            failed.push(file);
        }
    }
    (moved, failed)
}

pub fn call(ctx: &Ctx, action: &str, args: &Value) -> Result<Value> {
    match action {
        "scan" => {
            let folder = PathBuf::from(arg_str(args, "folder").trim());
            let (groups, scanned) = find_duplicates(ctx, &folder, &|n| ctx.emit("scanned", json!({ "count": n })))?;
            let root = path_text(&folder);
            let reclaimable: u64 = groups.iter().map(|g| g.size * (g.files.len() as u64 - 1)).sum();
            let rows: Vec<Value> = groups
                .iter()
                .enumerate()
                .map(|(id, g)| {
                    let files: Vec<Value> = g
                        .files
                        .iter()
                        .map(|f| {
                            let text = path_text(f);
                            let display = match text.strip_prefix(&root) {
                                Some(rest) if !root.is_empty() => format!("\u{2026}{rest}"),
                                _ => text.clone(),
                            };
                            json!({ "path": text, "display": display })
                        })
                        .collect();
                    json!({
                        "id": id,
                        "size": g.size,
                        "size_text": format_bytes(g.size),
                        "label": format!("{} copies \u{00b7} {} each", g.files.len(), format_bytes(g.size)),
                        "keep": path_text(default_keep(g)),
                        "files": files,
                    })
                })
                .collect();
            Ok(json!({
                "groups": rows,
                "sets": groups.len(),
                "scanned": scanned,
                "reclaimable": reclaimable,
                "reclaimable_text": format_bytes(reclaimable),
                "title": format!("{} of duplicates \u{00b7} {} reclaimable", plural(groups.len(), "set", "sets"), format_bytes(reclaimable)),
                "message": if groups.is_empty() { json!("No duplicates found.") } else { Value::Null },
            }))
        }
        "trash" => {
            let sets: Vec<(PathBuf, Vec<PathBuf>)> = args
                .get("groups")
                .and_then(Value::as_array)
                .map(|groups| {
                    groups
                        .iter()
                        .filter_map(|g| {
                            let keep = g.get("keep").and_then(Value::as_str).filter(|s| !s.is_empty())?;
                            let files = g.get("files")?.as_array()?.iter().filter_map(|f| f.as_str().or_else(|| f.get("path").and_then(Value::as_str))).map(PathBuf::from).collect();
                            Some((PathBuf::from(keep), files))
                        })
                        .collect()
                })
                .unwrap_or_default();
            if sets.is_empty() {
                bail!("There are no duplicates to move.");
            }
            // What is there to be moved, so the page can offer to put it back.
            let there: Vec<PathBuf> = sets.iter().flat_map(|(keep, files)| files.iter().filter(move |f| *f != keep && f.is_file()).cloned()).collect();
            let (moved, failed) = trash_extras(&sets);
            let gone: Vec<String> = there.iter().filter(|f| !f.exists()).map(|f| path_text(f)).collect();
            let mut message = format!("Moved {} to the Recycle Bin.", plural(moved, "file", "files"));
            if !failed.is_empty() {
                message.push_str(&format!(" {} couldn't be moved.", plural(failed.len(), "file", "files")));
            }
            Ok(json!({ "moved": moved, "paths": gone, "failed": failed.iter().map(|f| path_text(f)).collect::<Vec<_>>(), "message": message }))
        }
        other => bail!("Find Duplicates has no action called {other}."),
    }
}

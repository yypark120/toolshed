//! Zip & Unzip: archives are extracted into a folder beside them; anything else is zipped
//! together into one zip beside the inputs.
//!
//! Zip, 7z, tar and gzip/bzip2/xz are read natively. rar, iso, cpio, lzma and zstd go to 7-Zip
//! when it's installed, else to the `tar.exe` that ships with Windows (libarchive, the library the
//! Mac tool uses; the Windows build of it can't handle file names outside the PC's code page).

use crate::util::{concurrent_map, cores, discard_on_error, path_text};
use crate::win;
use std::fs::{File, OpenOptions};
use std::io::{BufReader, BufWriter, Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::time::SystemTime;
use sevenz_rust2::{ArchiveReader, Password};
use toolshed_kit::{bail, err, opt_str, paths, pkg, shell, Ctx, FilesUi, Opts, Preview, Result, ToolError, Ui};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, DateTime, PreparedZipFile, ZipArchive, ZipWriter};

pub const ARCHIVE_EXTENSIONS: &[&str] = &["zip", "rar", "7z", "tar", "gz", "tgz", "bz2", "xz", "tbz", "tbz2", "txz", "cpio", "iso", "lzma", "zst", "tzst"];

pub fn ui() -> Ui {
    FilesUi::new(&["*", "folder"], "Zip / Extract")
        .combine()
        .preview(Preview::None)
        .note("Drop archives to extract them (zip, rar, 7z, tar.gz, iso\u{2026}), or drop files and folders to zip them.")
        .ui()
}

pub fn is_archive(path: &Path) -> bool {
    !path.is_dir() && ARCHIVE_EXTENSIONS.contains(&paths::extension(path).as_str())
}

/// Whether to extract rather than zip. The page decides by what was dropped; the command line and
/// MCP server have separate actions and say which with `action`: "zip" or "extract".
fn wants_extract(inputs: &[PathBuf], opts: &Opts) -> Result<bool> {
    let all_archives = inputs.iter().all(|p| is_archive(p) && !p.is_dir());
    match opt_str(opts, "action") {
        "zip" => Ok(false),
        "extract" if !all_archives => bail!("Not an archive."),
        "extract" => Ok(true),
        _ => Ok(inputs.iter().all(|p| is_archive(p))),
    }
}

/// One input: extract it if it's an archive, else zip it.
pub fn each(ctx: &Ctx, input: &Path, opts: &Opts) -> Result<PathBuf> {
    if wants_extract(std::slice::from_ref(&input.to_path_buf()), opts)? {
        extract(ctx, input)
    } else {
        zip_items(ctx, std::slice::from_ref(&input.to_path_buf()))
    }
}

/// All inputs at once: when every one is an archive each is extracted (several go into one new
/// "Extracted" folder, a subfolder each); otherwise they are zipped together.
pub fn combine(ctx: &Ctx, inputs: &[PathBuf], opts: &Opts) -> Result<PathBuf> {
    let Some(first) = inputs.first() else { bail!("Drop something to zip or extract.") };
    if !wants_extract(inputs, opts)? {
        return zip_items(ctx, inputs);
    }
    if inputs.len() == 1 {
        return extract(ctx, first);
    }
    let all = paths::folder_beside(&win::parent(first).join("Extracted.x"), "")?;
    let run = || -> Result<()> {
        let share = 1.0 / inputs.len() as f64;
        for (i, archive) in inputs.iter().enumerate() {
            ctx.check()?;
            let dest = paths::unique(&all.join(folder_name(archive)));
            std::fs::create_dir_all(&dest)?;
            extract_into(&ctx.slice(i as f64 * share, (i + 1) as f64 * share), archive, &dest)
                .map_err(|e| if e.cancelled { e } else { err!("{}: {}", paths::name(archive), e.message) })?;
        }
        Ok(())
    };
    let result = run().map(|_| all.clone());
    discard_on_error(result, &all)
}

// MARK: Zipping

struct Item {
    path: PathBuf,
    /// The name inside the zip, with `/` separators; folders end in `/`.
    name: String,
    folder: bool,
    size: u64,
    modified: Option<SystemTime>,
}

fn zip_time(time: Option<SystemTime>) -> Option<DateTime> {
    let (y, mo, d, h, mi, s) = win::local_time(time?)?;
    DateTime::from_date_and_time(y, mo, d, h, mi, s).ok()
}

fn gather(ctx: &Ctx, path: &Path, name: String, items: &mut Vec<Item>) -> Result<()> {
    ctx.check()?;
    let link = std::fs::symlink_metadata(path).map_err(|e| err!("Couldn't read {}: {e}", paths::name(path)))?;
    if win::is_link(&link) {
        // A link to a file is stored as the file it points to. A linked folder could lead
        // anywhere (even back here), so it is left out.
        match std::fs::metadata(path) {
            Ok(meta) if meta.is_file() => items.push(Item { path: path.to_path_buf(), name, folder: false, size: meta.len(), modified: meta.modified().ok() }),
            _ => {}
        }
        return Ok(());
    }
    if !link.is_dir() {
        items.push(Item { path: path.to_path_buf(), name, folder: false, size: link.len(), modified: link.modified().ok() });
        return Ok(());
    }
    items.push(Item { path: path.to_path_buf(), name: format!("{name}/"), folder: true, size: 0, modified: link.modified().ok() });
    let mut children: Vec<_> = std::fs::read_dir(path)
        .map_err(|e| err!("Couldn't read {}: {e}", paths::name(path)))?
        .collect::<std::io::Result<Vec<_>>>()?;
    children.sort_by_key(|c| c.file_name());
    for child in children {
        let file = child.file_name().to_string_lossy().into_owned();
        if file == ".DS_Store" {
            continue;
        }
        gather(ctx, &child.path(), format!("{name}/{file}"), items)?;
    }
    Ok(())
}

/// Files up to this size are compressed on all cores at once; bigger ones are streamed.
const PARALLEL_LIMIT: u64 = 32 << 20;
const WINDOW_BYTES: u64 = 256 << 20;

fn options(item: &Item) -> SimpleFileOptions {
    let mut options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    if let Some(time) = zip_time(item.modified) {
        options = options.last_modified_time(time);
    }
    options
}

/// Zips the items into one archive beside them: a single item keeps its own name; several must
/// share a folder and become "Archive.zip".
pub fn zip_items(ctx: &Ctx, inputs: &[PathBuf]) -> Result<PathBuf> {
    let Some(first) = inputs.first() else { bail!("Drop something to zip.") };
    let parent = win::parent(first);
    if inputs.len() > 1 {
        let same = |p: &PathBuf| win::parent(p).to_string_lossy().eq_ignore_ascii_case(&parent.to_string_lossy());
        if !inputs.iter().all(same) {
            bail!("To zip several items together, they need to be in the same folder.");
        }
    }
    let mut items = Vec::new();
    for input in inputs {
        let Some(name) = input.file_name().map(|n| n.to_string_lossy().into_owned()) else {
            bail!("A whole drive can't be zipped. Pick the folders inside it instead.");
        };
        gather(ctx, input, name, &mut items)?;
    }
    let name = match inputs {
        [only] if only.is_dir() => paths::name(only),
        [only] => only.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| paths::name(only)),
        _ => "Archive".to_string(),
    };
    let out = paths::named(&name, &parent, "zip");
    let file = File::options().write(true).create_new(true).open(&out).map_err(|e| err!("Couldn't create {}: {e}", paths::name(&out)))?;
    let result = write_zip(ctx, file, &items).map(|_| out.clone());
    discard_on_error(result, &out)
}

fn write_zip(ctx: &Ctx, file: File, items: &[Item]) -> Result<()> {
    let total: u64 = items.iter().map(|i| i.size).sum();
    let mut done = 0u64;
    let report = |done: u64| {
        if total > 0 {
            ctx.progress(done as f64 / total as f64);
        }
    };
    let mut zip = ZipWriter::new(BufWriter::with_capacity(1 << 20, file));
    let mut next = 0;
    while next < items.len() {
        ctx.check()?;
        let item = &items[next];
        if item.folder {
            zip.add_directory(item.name.trim_end_matches('/'), options(item))?;
            next += 1;
        } else if item.size > PARALLEL_LIMIT {
            let large = item.size >= u32::MAX as u64 - (1 << 24);
            zip.start_file(item.name.as_str(), options(item).large_file(large))?;
            let mut source = File::open(&item.path).map_err(|e| err!("Couldn't read {}: {e}", paths::name(&item.path)))?;
            let mut buffer = vec![0u8; 1 << 20];
            loop {
                ctx.check()?;
                let n = source.read(&mut buffer).map_err(|e| err!("Couldn't read {}: {e}", paths::name(&item.path)))?;
                if n == 0 {
                    break;
                }
                zip.write_all(&buffer[..n])?;
                done += n as u64;
                report(done);
            }
            next += 1;
        } else {
            // A run of small files, compressed together and written in order.
            let mut end = next;
            let mut bytes = 0;
            while end < items.len() && !items[end].folder && items[end].size <= PARALLEL_LIMIT && bytes < WINDOW_BYTES && end - next < 512 {
                bytes += items[end].size;
                end += 1;
            }
            let prepared = concurrent_map(&items[next..end], cores(), |item| -> Result<PreparedZipFile> {
                ctx.check()?;
                PreparedZipFile::from_path(item.name.as_str(), &item.path, options(item)).map_err(|e| err!("Couldn't read {}: {e}", paths::name(&item.path)))
            });
            for file in prepared {
                zip.add_prepared_file(file?)?;
            }
            done += bytes;
            report(done);
            next = end;
        }
    }
    zip.finish()?.flush()?;
    Ok(())
}

// MARK: Extracting

/// The folder name an archive extracts to: "notes.tar.gz" → "notes".
fn folder_name(archive: &Path) -> String {
    let mut stem = archive.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    if stem.to_ascii_lowercase().ends_with(".tar") {
        stem.truncate(stem.len() - 4);
    }
    let stem = stem.trim_matches(['.', ' ']).to_string();
    if stem.is_empty() {
        "Archive".into()
    } else {
        stem
    }
}

/// Extracts into a new folder beside the archive. A failed or cancelled run leaves nothing.
pub fn extract(ctx: &Ctx, archive: &Path) -> Result<PathBuf> {
    let placeholder = win::parent(archive).join(format!("{}.x", folder_name(archive)));
    let dest = paths::folder_beside(&placeholder, "")?;
    let result = extract_into(ctx, archive, &dest).map(|_| dest.clone());
    discard_on_error(result, &dest)
}

fn failed(e: impl std::fmt::Display) -> ToolError {
    err!("Couldn't extract (it may be encrypted or a newer RAR variant): {e}")
}

fn extract_into(ctx: &Ctx, archive: &Path, dest: &Path) -> Result<()> {
    let name = paths::name(archive).to_ascii_lowercase();
    let ext = paths::extension(archive);
    // The mark Windows puts on downloaded files travels to what comes out of them.
    let zone = std::fs::read(zone_stream(archive)).ok();
    let compressed_tar = [".tar.zst", ".tzst", ".tar.lzma"].iter().any(|s| name.ends_with(s));
    let result = match ext.as_str() {
        "zip" => extract_zip(ctx, archive, dest, zone.as_deref()),
        "7z" => extract_7z(ctx, archive, dest, zone.as_deref()),
        "tar" | "gz" | "tgz" | "bz2" | "tbz" | "tbz2" | "xz" | "txz" => extract_stream(ctx, archive, dest, zone.as_deref()),
        _ => extract_external(ctx, archive, dest, compressed_tar).and_then(|_| {
            if let Some(zone) = &zone {
                mark(dest, zone);
            }
            Ok(())
        }),
    };
    result.map_err(|e| if e.cancelled || e.message.starts_with("Couldn't extract") { e } else { failed(e.message) })
}

fn zone_stream(path: &Path) -> PathBuf {
    let mut text = path.as_os_str().to_os_string();
    text.push(":Zone.Identifier");
    PathBuf::from(text)
}

/// Marks every file under `dir` as downloaded, keeping its date.
fn mark(dir: &Path, zone: &[u8]) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let Ok(kind) = entry.file_type() else { continue };
        if kind.is_dir() {
            mark(&entry.path(), zone);
        } else if kind.is_file() {
            let modified = entry.metadata().and_then(|m| m.modified()).ok();
            if std::fs::write(zone_stream(&entry.path()), zone).is_ok() {
                set_modified(&entry.path(), modified);
            }
        }
    }
}

fn set_modified(path: &Path, time: Option<SystemTime>) {
    if let (Some(time), Ok(file)) = (time, OpenOptions::new().write(true).open(path)) {
        let _ = file.set_modified(time);
    }
}

/// An entry's path inside the destination. Anything that would climb out (`..`) is refused; drive
/// letters, stream separators and device names are made harmless.
pub fn safe_relative(name: &str) -> Result<Option<PathBuf>> {
    let mut out = PathBuf::new();
    for part in name.split(['/', '\\']) {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." {
            bail!("Couldn't extract: the archive has a file that tries to escape its folder.");
        }
        let mut clean: String = part.chars().map(|c| if matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*') || (c as u32) < 32 { '_' } else { c }).collect();
        while clean.ends_with(['.', ' ']) {
            clean.pop();
        }
        if clean.is_empty() {
            clean.push('_');
        }
        if crate::rename::invalid_reason(&clean).is_some_and(|r| r.contains("for itself")) {
            clean.insert(0, '_');
        }
        out.push(clean);
    }
    Ok((!out.as_os_str().is_empty()).then_some(out))
}

/// Writes one extracted file without replacing anything already there (two entries can differ
/// only in letter case, which Windows treats as one name).
fn write_entry(ctx: &Ctx, source: &mut dyn Read, target: &Path, zone: Option<&[u8]>, modified: Option<SystemTime>) -> Result<PathBuf> {
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let target = paths::unique(target);
    let mut file = File::options().write(true).create_new(true).open(&target)?;
    let mut buffer = vec![0u8; 256 * 1024];
    loop {
        ctx.check()?;
        let n = source.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        file.write_all(&buffer[..n])?;
    }
    drop(file);
    if let Some(zone) = zone {
        let _ = std::fs::write(zone_stream(&target), zone);
    }
    set_modified(&target, modified);
    Ok(target)
}

fn extract_zip(ctx: &Ctx, archive: &Path, dest: &Path, zone: Option<&[u8]>) -> Result<()> {
    let mut zip = ZipArchive::new(BufReader::new(File::open(archive)?)).map_err(failed)?;
    let count = zip.len();
    let mut folders = Vec::new();
    for i in 0..count {
        ctx.check()?;
        let mut entry = zip.by_index(i).map_err(failed)?;
        // Archives made on a Mac often store UTF-8 names without saying so.
        let name = match std::str::from_utf8(entry.name_raw()) {
            Ok(name) => name.to_string(),
            Err(_) => entry.name().map_err(failed)?.into_owned(),
        };
        let Some(relative) = safe_relative(&name)? else { continue };
        // Mac metadata that has no meaning here.
        if relative.starts_with("__MACOSX") {
            continue;
        }
        let modified = entry.last_modified().and_then(|t| win::from_local_time((t.year(), t.month(), t.day(), t.hour(), t.minute(), t.second())));
        let target = dest.join(&relative);
        if entry.is_dir() || name.ends_with('\\') {
            std::fs::create_dir_all(&target)?;
            folders.push((target, modified));
        } else if !entry.is_symlink() {
            write_entry(ctx, &mut entry, &target, zone, modified)?;
        }
        ctx.progress((i + 1) as f64 / count as f64);
    }
    Ok(())
}

fn extract_7z(ctx: &Ctx, archive: &Path, dest: &Path, zone: Option<&[u8]>) -> Result<()> {
    let mut reader = ArchiveReader::open(archive, Password::empty()).map_err(failed)?;
    let total: u64 = reader.archive().files.iter().map(|f| f.size()).sum();
    let mut done = 0u64;
    let mut problem: Option<ToolError> = None;
    let walked = reader.for_each_entries(|entry, data| {
        let mut step = || -> Result<()> {
            ctx.check()?;
            let Some(relative) = safe_relative(entry.name())? else { return Ok(()) };
            let target = dest.join(relative);
            if entry.is_directory() {
                std::fs::create_dir_all(&target)?;
            } else if !entry.is_anti_item() {
                let modified = entry.has_last_modified_date.then(|| SystemTime::from(entry.last_modified_date));
                write_entry(ctx, data, &target, zone, modified)?;
            }
            Ok(())
        };
        match step() {
            Ok(()) => {
                done += entry.size();
                if total > 0 {
                    ctx.progress(done as f64 / total as f64);
                }
                Ok(true)
            }
            Err(e) => {
                problem = Some(e);
                Ok(false)
            }
        }
    });
    if let Some(e) = problem {
        return Err(e);
    }
    walked.map_err(failed)
}

/// Counts what has been read of the archive, for the progress bar.
struct Counted<'a, R> {
    inner: R,
    read: u64,
    total: u64,
    ctx: &'a Ctx,
}

impl<R: Read> Read for Counted<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.ctx.is_cancelled() {
            return Err(std::io::Error::other("Cancelled"));
        }
        let n = self.inner.read(buf)?;
        self.read += n as u64;
        if self.total > 0 {
            self.ctx.progress(self.read as f64 / self.total as f64);
        }
        Ok(n)
    }
}

/// Whether a 512-byte block is the start of a tar file: the "ustar" mark, or a header checksum
/// that adds up (old tar files have no mark).
fn looks_like_tar(block: &[u8]) -> bool {
    if block.len() < 512 {
        return false;
    }
    if &block[257..262] == b"ustar" {
        return true;
    }
    let text = String::from_utf8_lossy(&block[148..156]);
    let Ok(stored) = u32::from_str_radix(text.trim_matches([' ', '\0']), 8) else { return false };
    let sum: u32 = block.iter().enumerate().map(|(i, &b)| if (148..156).contains(&i) { 32 } else { b as u32 }).sum();
    sum == stored
}

/// tar, and files compressed with gzip, bzip2 or xz (a tar inside, or one file).
fn extract_stream(ctx: &Ctx, archive: &Path, dest: &Path, zone: Option<&[u8]>) -> Result<()> {
    let total = std::fs::metadata(archive)?.len();
    let mut source = Counted { inner: File::open(archive)?, read: 0, total, ctx };
    let mut magic = [0u8; 6];
    let got = source.inner.read(&mut magic)?;
    source.inner.rewind()?;
    let source = BufReader::with_capacity(1 << 20, source);
    let decoder: Box<dyn Read + '_> = match &magic[..got] {
        [0x1f, 0x8b, ..] => Box::new(flate2::read::MultiGzDecoder::new(source)),
        [b'B', b'Z', b'h', ..] => Box::new(bzip2::read::MultiBzDecoder::new(source)),
        [0xfd, b'7', b'z', b'X', b'Z', 0] => Box::new(lzma_rust2::XzReader::new(source, true)),
        _ if paths::extension(archive) == "tar" => Box::new(source),
        _ => bail!("this isn't a {} file.", paths::extension(archive)),
    };
    let result = unpack(ctx, archive, decoder, dest, zone);
    ctx.check()?;
    result
}

fn unpack(ctx: &Ctx, archive: &Path, mut decoder: Box<dyn Read + '_>, dest: &Path, zone: Option<&[u8]>) -> Result<()> {
    let mut head = vec![0u8; 512];
    let mut filled = 0;
    while filled < head.len() {
        let n = decoder.read(&mut head[filled..])?;
        if n == 0 {
            break;
        }
        filled += n;
    }
    head.truncate(filled);
    let is_tar = looks_like_tar(&head) || (paths::extension(archive) == "tar" && filled == 512);
    let mut whole = std::io::Cursor::new(head).chain(decoder);
    if !is_tar {
        // One compressed file, such as "log.txt.gz".
        let stem = archive.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let name = safe_relative(&stem)?.unwrap_or_else(|| PathBuf::from("file"));
        let modified = std::fs::metadata(archive)?.modified().ok();
        write_entry(ctx, &mut whole, &dest.join(name), zone, modified)?;
        return Ok(());
    }
    let mut tar = tar::Archive::new(whole);
    for entry in tar.entries()? {
        ctx.check()?;
        let mut entry = entry?;
        let name = String::from_utf8_lossy(&entry.path_bytes()).into_owned();
        let Some(relative) = safe_relative(&name)? else { continue };
        let target = dest.join(&relative);
        let kind = entry.header().entry_type();
        let modified = entry.header().mtime().ok().map(|s| SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(s));
        if kind.is_dir() {
            std::fs::create_dir_all(&target)?;
        } else if kind.is_file() || kind.is_contiguous() || kind.is_gnu_sparse() {
            write_entry(ctx, &mut entry, &target, zone, modified)?;
        } else if kind.is_hard_link() {
            // The same file under a second name: copy what was already extracted.
            if let Some(link) = entry.link_name_bytes() {
                if let Some(original) = safe_relative(&String::from_utf8_lossy(&link))? {
                    let original = dest.join(original);
                    if original.is_file() && !target.exists() {
                        std::fs::copy(original, &target)?;
                    }
                }
            }
        }
        // Symbolic links, devices and pipes are left out: Windows needs special rights for links.
    }
    Ok(())
}

/// The `tar.exe` that is part of Windows (libarchive).
pub fn system_tar() -> PathBuf {
    let root = std::env::var_os("SystemRoot").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    root.join(r"System32\tar.exe")
}

pub fn with_tar(ctx: &Ctx, archive: &Path, dest: &Path) -> Result<()> {
    let (archive, dest) = (path_text(archive), path_text(dest));
    shell::run(ctx, system_tar(), &["-xf", &archive, "-C", &dest])?;
    Ok(())
}

pub fn with_seven_zip(ctx: &Ctx, program: &Path, archive: &Path, dest: &Path) -> Result<()> {
    let output = format!("-o{}", path_text(dest));
    let archive = path_text(archive);
    // `-p` with nothing after it stops it asking for a password.
    shell::run(ctx, program, &["x", "-y", "-bd", "-bso0", "-bsp0", "-p", &output, "--", &archive])?;
    Ok(())
}

fn extract_external(ctx: &Ctx, archive: &Path, dest: &Path, tar_first: bool) -> Result<()> {
    let seven = pkg::find("7zip");
    // Both programs refuse paths that climb out of the destination.
    match (&seven, tar_first) {
        (Some(program), false) => match with_seven_zip(ctx, program, archive, dest) {
            Ok(()) => Ok(()),
            Err(e) if e.cancelled => Err(e),
            Err(first) => {
                empty(dest)?;
                with_tar(ctx, archive, dest).map_err(|e| if e.cancelled { e } else { failed(first.message) })
            }
        },
        _ => with_tar(ctx, archive, dest).map_err(|e| {
            if e.cancelled {
                e
            } else if seven.is_none() && e.message.contains("unreadable filename") {
                failed(format!("Windows can't read some of the file names in it. Install 7-Zip ({}) and try again.", pkg::install_command("7zip")))
            } else if seven.is_none() {
                failed(format!("{} Installing 7-Zip ({}) adds more formats.", e.message, pkg::install_command("7zip")))
            } else {
                failed(e.message)
            }
        }),
    }
}

fn empty(dir: &Path) -> Result<()> {
    for entry in std::fs::read_dir(dir)?.flatten() {
        if entry.path().is_dir() {
            std::fs::remove_dir_all(entry.path())?;
        } else {
            std::fs::remove_file(entry.path())?;
        }
    }
    Ok(())
}

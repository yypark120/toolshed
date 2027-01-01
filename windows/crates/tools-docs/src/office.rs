//! Convert Documents and Word / PowerPoint / Excel to PDF, with LibreOffice running headless.
//!
//! Starting LibreOffice costs far more than converting a document, so the files of one run share
//! a process where that can't change how they look. Each result is handed over as soon as
//! LibreOffice has finished writing it.

use crate::process::Tree;
use std::collections::HashSet;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use toolshed_kit::{bail, err, opt_str, paths, pkg, shell, Ctx, Field, FilesUi, Opts, Result, Ui};

const WORD: &[&str] = &["docx", "doc", "rtf", "odt", "pages"];
const POWERPOINT: &[&str] = &["pptx", "ppt", "odp", "key"];
const EXCEL: &[&str] = &["xlsx", "xls", "csv", "ods", "numbers"];
const DOCUMENTS: &[&str] = &["docx", "doc", "odt", "rtf", "txt", "html", "htm", "pages", "md"];

fn pdf_ui(accepts: &[&str]) -> Ui {
    FilesUi::new(accepts, "Convert to PDF").requires("libreoffice").ui()
}

pub fn word_ui() -> Ui {
    pdf_ui(WORD)
}

pub fn powerpoint_ui() -> Ui {
    pdf_ui(POWERPOINT)
}

pub fn excel_ui() -> Ui {
    pdf_ui(EXCEL)
}

pub fn convert_ui() -> Ui {
    FilesUi::new(DOCUMENTS, "Convert")
        .requires("libreoffice")
        .options(vec![Field::select(
            "format",
            "Convert to",
            &[("docx", "Word (.docx)"), ("odt", "OpenDocument (.odt)"), ("rtf", "Rich Text (.rtf)"), ("txt", "Plain text (.txt)"), ("html", "Web page (.html)"), ("epub", "EPUB")],
            "docx",
        )])
        .ui()
}

pub fn pdf_each(ctx: &Ctx, input: &Path, _opts: &Opts) -> Result<PathBuf> {
    convert_in_run(ctx, input, "pdf", "pdf")
}

pub fn convert_each(ctx: &Ctx, input: &Path, opts: &Opts) -> Result<PathBuf> {
    let format = match opt_str(opts, "format") {
        "" => "docx",
        "docx" => "docx",
        "odt" => "odt",
        "rtf" => "rtf",
        "txt" => "txt",
        "html" => "html",
        "epub" => "epub",
        other => bail!("Convert Documents can't make {other} files."),
    };
    let filter = match format {
        "txt" => "txt:Text (encoded):UTF8",
        // Pictures stay inside the page instead of becoming loose files beside it.
        "html" => "html:HTML (StarWriter):EmbedImages",
        other => other,
    };
    convert_in_run(ctx, input, filter, format)
}

fn program() -> Result<PathBuf> {
    pkg::find("libreoffice").ok_or_else(|| err!("LibreOffice isn't installed: {}", pkg::install_command("libreoffice")))
}

/// `file:///C:/…` with everything that could confuse it percent-encoded.
pub fn file_url(path: &Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    let text = text.strip_prefix("//?/").unwrap_or(&text);
    let mut out = String::from(if text.starts_with("//") { "file:" } else { "file:///" });
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"/:._-~".contains(&byte) {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

fn is_html(path: &Path) -> bool {
    matches!(paths::extension(path).as_str(), "html" | "htm")
}

/// A private profile lets conversions run while LibreOffice itself is open. Conversions running at
/// the same moment each get their own, or the second would just hand its files to the first.
struct Profile(usize);

static SLOTS: [AtomicBool; 8] = [const { AtomicBool::new(false) }; 8];

impl Profile {
    fn take() -> Profile {
        let free = SLOTS.iter().position(|s| s.compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed).is_ok());
        Profile(free.unwrap_or(SLOTS.len()))
    }

    fn path(&self) -> PathBuf {
        let name = if self.0 == 0 { "toolshed-lo-profile".to_string() } else { format!("toolshed-lo-profile-{}", self.0 + 1) };
        std::env::temp_dir().join(name)
    }
}

impl Drop for Profile {
    fn drop(&mut self) {
        if let Some(slot) = SLOTS.get(self.0) {
            slot.store(false, Ordering::Release);
        }
    }
}

pub fn arguments(profile: &Path, inputs: &[PathBuf], format: &str, outdir: &Path) -> Vec<String> {
    let mut args = vec![
        format!("-env:UserInstallation={}", file_url(profile)),
        "--headless".into(),
        "--norestore".into(),
        "--convert-to".into(),
        format.into(),
        "--outdir".into(),
        outdir.to_string_lossy().into_owned(),
    ];
    // A web page otherwise opens in Writer/Web, which can't save Word, Rich Text or EPUB files.
    if format != "pdf" && inputs.first().is_some_and(|p| is_html(p)) {
        args.push("--infilter=HTML (StarWriter)".into());
    }
    args.extend(inputs.iter().map(|p| p.to_string_lossy().into_owned()));
    args
}

/// One LibreOffice process and the folder its results appear in.
struct Process {
    // Dropped first, so the program is gone before its folder is.
    tree: Option<Tree>,
    work: PathBuf,
    _profile: Profile,
}

impl Process {
    fn start(inputs: &[PathBuf], format: &str) -> Result<Process> {
        let program = program()?;
        let work = paths::temp_dir()?;
        let profile = Profile::take();
        let mut command = shell::command(&program);
        command.args(arguments(&profile.path(), inputs, format, &work));
        let tree = Tree::spawn(&mut command).map_err(|e| err!("Couldn't start LibreOffice: {e}"))?;
        Ok(Process { tree: Some(tree), work, _profile: profile })
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        self.tree = None;
        // Windows can hold a stopped program's files open for a moment longer.
        let started = std::time::Instant::now();
        while let Err(e) = std::fs::remove_dir_all(&self.work) {
            if e.kind() == std::io::ErrorKind::NotFound || started.elapsed() > Duration::from_secs(3) {
                break;
            }
            wait();
        }
    }
}

fn wait() {
    std::thread::sleep(Duration::from_millis(40));
}

/// Moves a finished result beside its input, never over another file.
fn keep(produced: &Path, input: &Path, ext: &str) -> Result<PathBuf> {
    let out = paths::beside(input, "", Some(ext));
    if std::fs::rename(produced, &out).is_err() {
        std::fs::copy(produced, &out)?;
        std::fs::remove_file(produced)?;
    }
    Ok(out)
}

/// Converts one file in its own process.
pub fn convert_one(ctx: &Ctx, input: &Path, format: &str, ext: &str) -> Result<PathBuf> {
    ctx.check()?;
    if !input.is_file() {
        bail!("{} isn't there any more.", paths::name(input));
    }
    let mut process = Process::start(std::slice::from_ref(&input.to_path_buf()), format)?;
    let success = loop {
        ctx.check()?;
        if let Some(done) = process.tree.as_mut().and_then(Tree::finished) {
            break done;
        }
        wait();
    };
    let expected = process.work.join(paths::name(&paths::beside(Path::new(&paths::name(input)), "", Some(ext))));
    let produced = std::fs::read_dir(&process.work)?
        .flatten()
        .map(|e| e.path())
        .filter(|p| paths::extension(p) == ext)
        .max_by_key(|p| p == &expected);
    match produced {
        Some(file) if success => keep(&file, input, ext),
        _ => {
            let tail = process.tree.take().map(Tree::error_tail).unwrap_or_default();
            if tail.is_empty() {
                bail!("LibreOffice couldn't convert this file.");
            }
            bail!("LibreOffice couldn't convert this file.\n{tail}")
        }
    }
}

/// Fonts embedded in one document stay loaded in LibreOffice and change how later ones render, so
/// a file only shares a process if it can be checked and has none. Legacy Office files, iWork
/// files and anything unreadable run alone.
pub fn can_share(input: &Path) -> bool {
    let ext = paths::extension(input);
    let Ok(data) = std::fs::read(input) else { return false };
    let mentions = |words: &[&str], data: &[u8]| words.iter().any(|w| data.windows(w.len()).any(|part| part == w.as_bytes()));
    if data.starts_with(b"PK") {
        if !["docx", "odt", "pptx", "odp", "xlsx", "ods"].contains(&ext.as_str()) {
            return false;
        }
        // The parts where Word, PowerPoint and OpenDocument declare embedded fonts.
        let Ok(mut archive) = zip::ZipArchive::new(std::io::Cursor::new(&data)) else { return false };
        let mut xml = Vec::new();
        for i in 0..archive.len() {
            let Ok(mut entry) = archive.by_index(i) else { return false };
            let name = entry.name().map(|n| n.into_owned()).unwrap_or_default();
            let declares = (name.contains("fontTable") && name.ends_with(".xml"))
                || ["presentation.xml", "content.xml", "styles.xml"].iter().any(|s| name.ends_with(s));
            if declares && entry.read_to_end(&mut xml).is_err() {
                return false;
            }
        }
        return !xml.is_empty() && !mentions(&["embedRegular", "embedBold", "embedItalic", "embeddedFont", "font-face-uri"], &xml);
    }
    ["txt", "md", "csv", "rtf", "html", "htm"].contains(&ext.as_str()) && !mentions(&["\\fontemb", "\\fontfile", "@font-face"], &data)
}

/// The files from `input` on that can share a process: their names must differ, because
/// LibreOffice names each result after its input and they share one output folder.
pub fn batch_from(inputs: &[PathBuf], input: &Path) -> Vec<PathBuf> {
    let Some(first) = inputs.iter().position(|p| p == input) else { return Vec::new() };
    let mut names = HashSet::new();
    let mut members = Vec::new();
    for candidate in inputs[first..].iter().take(50) {
        let stem = candidate.file_stem().map(|s| s.to_string_lossy().to_lowercase()).unwrap_or_default();
        // Web pages are opened differently, so they don't share with other documents.
        if !names.insert(stem) || !can_share(candidate) || is_html(candidate) != is_html(input) {
            break;
        }
        members.push(candidate.clone());
    }
    members
}

struct Batch {
    /// The run's cancel flag: it says which run this is, and when that run is over.
    run: Arc<AtomicBool>,
    members: Vec<PathBuf>,
    ext: String,
    format: String,
    process: Process,
    exited_cleanly: Option<bool>,
}

impl Batch {
    fn output(&self, input: &Path) -> PathBuf {
        let stem = input.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        self.process.work.join(format!("{stem}.{}", self.ext))
    }

    fn poll(&mut self) {
        if self.exited_cleanly.is_none() {
            self.exited_cleanly = self.process.tree.as_mut().and_then(Tree::finished);
        }
    }

    /// Waits for one member's result. `None` means it has to be converted by itself, and is only
    /// returned once the process has exited.
    fn result(&mut self, ctx: &Ctx, input: &Path) -> Result<Option<PathBuf>> {
        let output = self.output(input);
        // LibreOffice holds this lock file while it writes a result.
        let lock = self.process.work.join(format!(".~lock.{}#", paths::name(&output)));
        let later: Vec<PathBuf> = self.members.iter().skip_while(|m| *m != input).skip(1).map(|m| self.output(m)).collect();
        loop {
            ctx.check()?;
            // Written and unlocked, or a later result on disk: LibreOffice is done with this one.
            if output.exists() && (!lock.exists() || later.iter().any(|p| p.exists())) {
                return Ok(Some(output));
            }
            self.poll();
            if let Some(clean) = self.exited_cleanly {
                return Ok((clean && output.exists()).then_some(output));
            }
            wait();
        }
    }
}

fn batches() -> &'static Mutex<Vec<Batch>> {
    static BATCHES: OnceLock<Mutex<Vec<Batch>>> = OnceLock::new();
    BATCHES.get_or_init(Default::default)
}

fn drop_finished_runs(all: &mut Vec<Batch>) {
    all.retain(|b| Arc::strong_count(&b.run) > 1 && !b.run.load(Ordering::Relaxed));
}

/// A run that is cancelled between files never asks for the next one, so something else has to end
/// its LibreOffice.
fn reap_abandoned() {
    static WATCHING: AtomicBool = AtomicBool::new(false);
    if WATCHING.swap(true, Ordering::AcqRel) {
        return;
    }
    std::thread::spawn(|| loop {
        std::thread::sleep(Duration::from_millis(250));
        let mut all = batches().lock().unwrap_or_else(|e| e.into_inner());
        drop_finished_runs(&mut all);
        if all.is_empty() {
            WATCHING.store(false, Ordering::Release);
            break;
        }
    });
}

/// Converts one file of a run, sharing a process with its neighbours where possible.
fn convert_in_run(ctx: &Ctx, input: &Path, format: &str, ext: &str) -> Result<PathBuf> {
    if let Err(cancelled) = ctx.check() {
        drop_finished_runs(&mut batches().lock().unwrap_or_else(|e| e.into_inner()));
        return Err(cancelled);
    }
    // HTML can come with files beside it, so it stays one file per process.
    if ext == "html" || ctx.batch.len() < 2 {
        return convert_one(ctx, input, format, ext);
    }
    program()?;
    let run = ctx.cancel_flag();
    let taken = {
        let mut all = batches().lock().unwrap_or_else(|e| e.into_inner());
        // Drop what finished or cancelled runs left behind.
        drop_finished_runs(&mut all);
        let mine = all.iter().position(|b| Arc::ptr_eq(&b.run, &run) && b.format == format && b.members.iter().any(|m| m == input));
        mine.map(|i| all.remove(i))
    };
    let batch = match taken {
        Some(batch) => Some(batch),
        None => {
            let members = batch_from(&ctx.batch, input);
            if members.len() > 1 {
                let process = Process::start(&members, format)?;
                Some(Batch { run, members, ext: ext.into(), format: format.into(), process, exited_cleanly: None })
            } else {
                None
            }
        }
    };
    let Some(mut batch) = batch else { return convert_one(ctx, input, format, ext) };
    // A cancel drops the batch here, which ends LibreOffice and removes its folder.
    let produced = batch.result(ctx, input)?;
    let result = match produced {
        Some(file) => keep(&file, input, ext),
        // The batch didn't deliver it: convert it by itself, which also gets its own error.
        None => {
            drop(batch);
            return convert_one(ctx, input, format, ext);
        }
    };
    if batch.members.last().is_some_and(|last| last != input) {
        batches().lock().unwrap_or_else(|e| e.into_inner()).push(batch);
        reap_abandoned();
    }
    result
}

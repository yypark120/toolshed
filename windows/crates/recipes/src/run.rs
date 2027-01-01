//! Running a recipe's steps on temporary copies.

use crate::steps::{find, Runs, StepDef};
use crate::Recipe;
use serde::Serialize;
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use toolshed_kit::{paths, Ctx, Result, ToolError};
use toolshed_registry as registry;

#[derive(Debug, Clone, Default, Serialize)]
pub struct Outcome {
    pub saved: Vec<PathBuf>,
    /// One line per file that didn't make it, naming the step that stopped it.
    pub failures: Vec<String>,
    pub cancelled: bool,
}

/// One unit's own progress, 0…1.
type Report = Arc<dyn Fn(f64) + Send + Sync>;

/// Told the whole run's progress (0…1) and the step being worked on.
pub type Progress = Arc<dyn Fn(f64, &str) + Send + Sync>;

/// Deleted, with everything in it, when dropped: after success, failure, cancel or panic.
struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// How far each batch has got, in parts per million, so batches running at once add up.
struct Meter {
    parts: Vec<AtomicUsize>,
    report: Progress,
}

impl Meter {
    fn set(&self, batch: usize, fraction: f64, step: &str) {
        self.parts[batch].store((fraction.clamp(0.0, 1.0) * 1e6) as usize, Ordering::Relaxed);
        let sum: usize = self.parts.iter().map(|p| p.load(Ordering::Relaxed)).sum();
        (self.report)(sum as f64 / 1e6 / self.parts.len() as f64, step);
    }
}

fn cores() -> usize {
    std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4)
}

/// Whether the tool's files are independent and CPU-bound, so several may run at once.
fn parallel(def: &StepDef) -> bool {
    matches!(registry::find(def.tool).map(|t| (t.ui)()), Some(toolshed_kit::Ui::Files(ui)) if ui.parallel)
}

/// `run(0)…run(count-1)` on up to `workers` threads, results in order. Stops handing out work once
/// `stop` says so.
fn spread<T: Send>(count: usize, workers: usize, stop: &(dyn Fn() -> bool + Sync), run: &(dyn Fn(usize) -> T + Sync)) -> Vec<Option<T>> {
    let slots: Vec<Mutex<Option<T>>> = (0..count).map(|_| Mutex::new(None)).collect();
    let next = AtomicUsize::new(0);
    let work = || loop {
        let i = next.fetch_add(1, Ordering::Relaxed);
        if i >= count || stop() {
            break;
        }
        let value = run(i);
        *slots[i].lock().unwrap() = Some(value);
    };
    if workers <= 1 || count <= 1 {
        work();
    } else {
        std::thread::scope(|scope| {
            for _ in 0..workers.min(count) {
                scope.spawn(work);
            }
        });
    }
    slots.into_iter().map(|s| s.into_inner().unwrap()).collect()
}

/// Runs the files through every step. Results go in `into`, or beside each original. With a step
/// that combines, the files go through together; otherwise one at a time (several at once when
/// every step allows it), so one bad file doesn't stop the rest.
pub fn run(recipe: &Recipe, inputs: &[PathBuf], into: Option<&Path>, cancel: Arc<AtomicBool>, progress: Progress) -> Outcome {
    let mut outcome = Outcome::default();
    if let Some(problem) = recipe.problem() {
        outcome.failures.push(problem);
        return outcome;
    }
    let takes = recipe.takes().iter().map(|k| k.described()).collect::<Vec<_>>().join(" or ");
    let (fit, unfit): (Vec<PathBuf>, Vec<PathBuf>) = inputs.iter().cloned().partition(|p| recipe.accepts(p));
    outcome.failures = unfit.iter().map(|p| format!("{}: not {takes}", paths::name(p))).collect();
    if fit.is_empty() {
        return outcome;
    }
    let batches: Vec<Vec<PathBuf>> = if recipe.combines() { vec![fit] } else { fit.into_iter().map(|f| vec![f]).collect() };
    let at_once = if recipe.steps.iter().all(|s| find(&s.kind).is_some_and(parallel)) { cores().min(batches.len()) } else { 1 };
    let meter = Arc::new(Meter { parts: (0..batches.len()).map(|_| AtomicUsize::new(0)).collect(), report: progress });
    // Results are moved out one batch at a time, so two can't claim one name.
    let placing = Mutex::new(());
    let stopped = || cancel.load(Ordering::Relaxed);

    let results = spread(batches.len(), at_once, &stopped, &|b| {
        let batch = &batches[b];
        let folder = into.map(Path::to_path_buf).unwrap_or_else(|| batch[0].parent().map(Path::to_path_buf).unwrap_or_default());
        let workers = if at_once > 1 { 1 } else { cores() };
        run_batch(recipe, batch, &folder, workers, &cancel, &meter, b, &placing).map_err(|e| {
            if e.cancelled {
                e
            } else {
                let who = if batch.len() == 1 { paths::name(&batch[0]) } else { format!("{} files", batch.len()) };
                ToolError::msg(format!("{who}: {}", e.message))
            }
        })
    });
    for result in results {
        match result {
            Some(Ok(saved)) => outcome.saved.extend(saved),
            Some(Err(e)) if e.cancelled => outcome.cancelled = true,
            Some(Err(e)) => outcome.failures.push(e.message),
            // Never started: cancel was pressed first.
            None => outcome.cancelled = true,
        }
    }
    outcome
}

#[allow(clippy::too_many_arguments)]
fn run_batch(
    recipe: &Recipe,
    inputs: &[PathBuf],
    folder: &Path,
    workers: usize,
    cancel: &Arc<AtomicBool>,
    meter: &Arc<Meter>,
    batch: usize,
    placing: &Mutex<()>,
) -> Result<Vec<PathBuf>> {
    let check = || if cancel.load(Ordering::Relaxed) { Err(ToolError::cancelled()) } else { Ok(()) };
    check()?;
    let scratch = Scratch(paths::temp_dir()?);

    // Every file gets a folder of its own, so no two steps' outputs can collide.
    let mut current = Vec::with_capacity(inputs.len());
    for (i, input) in inputs.iter().enumerate() {
        check()?;
        let dir = scratch.0.join(format!("in {i}"));
        std::fs::create_dir_all(&dir)?;
        let name = input.file_name().ok_or_else(|| ToolError::msg("That file has no name."))?;
        let copy = dir.join(name);
        copy_writable(input, &copy).map_err(|e| ToolError::msg(format!("Couldn't read {}: {}", paths::name(input), e.message)))?;
        current.push(copy);
    }

    let total = recipe.steps.len();
    for (s, step) in recipe.steps.iter().enumerate() {
        check()?;
        let def = find(&step.kind).ok_or_else(|| ToolError::msg("A step is missing."))?;
        let title = def.title();
        let runs = def.runs().ok_or_else(|| ToolError::msg(format!("{title} isn’t available.")))?;
        meter.set(batch, s as f64 / total as f64, &title);

        // A step that made folders (split, unzip) passes on the files inside them.
        let mut files = Vec::new();
        for path in &current {
            contents(path, &mut files);
        }
        if files.is_empty() {
            return Err(ToolError::msg(format!("{title} got no files.")));
        }

        let opts = def.options(&step.options);
        let named = |e: ToolError| if e.cancelled { e } else { ToolError::msg(format!("{title}: {}", e.message)) };
        missing_setting(def, &opts).map_err(named)?;

        current = if def.combines {
            // Together in one folder, as the tools expect, without letting two share a name.
            let dir = scratch.0.join(format!("{s}"));
            std::fs::create_dir_all(&dir)?;
            let mut gathered = Vec::with_capacity(files.len());
            for file in &files {
                let to = paths::unique(&dir.join(file.file_name().unwrap_or_default()));
                std::fs::rename(file, &to)?;
                gathered.push(to);
            }
            let (meter, name) = (meter.clone(), title.clone());
            let report: Report = Arc::new(move |f| meter.set(batch, (s as f64 + f) / total as f64, &name));
            vec![unit(def, &runs, &gathered, &opts, cancel, &gathered, report).map_err(named)?]
        } else {
            let mut own = Vec::with_capacity(files.len());
            for (i, file) in files.iter().enumerate() {
                let dir = scratch.0.join(format!("{s} {i}"));
                std::fs::create_dir_all(&dir)?;
                let to = dir.join(file.file_name().unwrap_or_default());
                std::fs::rename(file, &to)?;
                own.push(to);
            }
            let parts: Arc<Vec<AtomicUsize>> = Arc::new((0..own.len()).map(|_| AtomicUsize::new(0)).collect());
            let failed = AtomicBool::new(false);
            let stop = || cancel.load(Ordering::Relaxed) || failed.load(Ordering::Relaxed);
            let made = spread(own.len(), if parallel(def) { workers } else { 1 }, &stop, &|i| {
                let (parts, meter, name) = (parts.clone(), meter.clone(), title.clone());
                let report: Report = Arc::new(move |f: f64| {
                    parts[i].store((f.clamp(0.0, 1.0) * 1000.0) as usize, Ordering::Relaxed);
                    let sum: usize = parts.iter().map(|p| p.load(Ordering::Relaxed)).sum();
                    meter.set(batch, (s as f64 + sum as f64 / 1000.0 / parts.len() as f64) / total as f64, &name);
                });
                let result = unit(def, &runs, std::slice::from_ref(&own[i]), &opts, cancel, &own, report.clone());
                report(1.0);
                if result.is_err() {
                    failed.store(true, Ordering::Relaxed);
                }
                result
            });
            check()?;
            // The first failure by file order; files never started come after one that failed.
            made.into_iter().flatten().collect::<Result<Vec<_>>>().map_err(named)?
        };
    }
    check()?;
    meter.set(batch, 1.0, "Saving");

    let _turn = placing.lock().unwrap();
    std::fs::create_dir_all(folder)?;
    let mut saved = Vec::with_capacity(current.len());
    for output in &current {
        saved.push(registry::move_into(output, folder)?);
    }
    Ok(saved)
}

/// One call of a step's tool: on one file, or on all of them for a step that combines.
fn unit(def: &StepDef, runs: &Runs, files: &[PathBuf], opts: &Value, cancel: &Arc<AtomicBool>, batch: &[PathBuf], report: Report) -> Result<PathBuf> {
    let tool = registry::find(def.tool).ok_or_else(|| ToolError::msg("That tool isn’t available."))?;
    let file = &files[0];
    let ctx = Ctx::new(move |f| report(f), |_, _| {}, cancel.clone(), batch.to_vec());
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match runs {
        Runs::Files if def.combines => (tool.combine.ok_or_else(|| ToolError::msg("That tool can’t combine files."))?)(&ctx, files, opts),
        Runs::Files => (tool.each.ok_or_else(|| ToolError::msg("That tool can’t process files."))?)(&ctx, file, opts),
        Runs::Report => {
            let inspect = tool.inspect.ok_or_else(|| ToolError::msg("That tool can’t read files."))?;
            write_text(&inspect(&ctx, file, opts)?.text, file)
        }
        Runs::Transcribe => {
            let call = tool.call.ok_or_else(|| ToolError::msg("That tool can’t transcribe."))?;
            let args = json!({ "path": file.to_string_lossy(), "engine": "auto", "model": "auto", "language": "", "download": true });
            let reply = call(&ctx, "transcribe", &args)?;
            write_text(reply["text"].as_str().unwrap_or(""), file)
        }
        Runs::FindReplace => find_replace(file, opts.as_object().unwrap_or(&Map::new())),
    }))
    .unwrap_or_else(|_| Err(ToolError::msg("That file couldn’t be processed.")));
    // A tool stopped by Cancel may report some other error for it.
    if result.is_err() && cancel.load(Ordering::Relaxed) {
        return Err(ToolError::cancelled());
    }
    result
}

/// Settings a step can't do without, which its tool would pass over in silence.
fn missing_setting(def: &StepDef, opts: &Value) -> Result<()> {
    let text = |key: &str| opts[key].as_str().unwrap_or("");
    match def.kind {
        "batch-rename" => {
            let added = format!("{}{}", text("prefix"), text("suffix"));
            if added.is_empty() {
                return Err(ToolError::msg("Type what to add to the name."));
            }
            if added.contains(['/', '\\']) {
                return Err(ToolError::msg("A name can’t contain a slash."));
            }
        }
        "watermark" | "watermark-pdf" if text("text").trim().is_empty() => return Err(ToolError::msg("Type the watermark text first.")),
        _ => {}
    }
    Ok(())
}

fn write_text(text: &str, beside: &Path) -> Result<PathBuf> {
    if text.trim().is_empty() {
        return Err(ToolError::msg("No text found."));
    }
    let out = paths::beside(beside, "", Some("txt"));
    std::fs::write(&out, text)?;
    Ok(out)
}

/// Changes the step's own copy, so the original file keeps its text.
fn find_replace(file: &Path, opts: &Map<String, Value>) -> Result<PathBuf> {
    let text_of = |key: &str| opts.get(key).and_then(Value::as_str).unwrap_or("");
    let (wanted, replacement) = (text_of("find"), text_of("replace"));
    if wanted.is_empty() {
        return Err(ToolError::msg("Type what to find."));
    }
    let old = String::from_utf8(std::fs::read(file)?).map_err(|_| ToolError::msg("That file isn’t UTF-8 text."))?;
    let pattern = regex::RegexBuilder::new(&regex::escape(wanted)).case_insensitive(true).build()?;
    let new = pattern.replace_all(&old, regex::NoExpand(replacement));
    std::fs::write(file, new.as_bytes())?;
    Ok(file.to_path_buf())
}

/// Copies a file or folder; the copy is never read-only, so later steps can change it.
fn copy_writable(from: &Path, to: &Path) -> Result<()> {
    if from.is_dir() {
        std::fs::create_dir_all(to)?;
        for entry in std::fs::read_dir(from)? {
            let entry = entry?;
            // A link to a folder could lead back here.
            if entry.file_type()?.is_symlink() && entry.path().is_dir() {
                continue;
            }
            copy_writable(&entry.path(), &to.join(entry.file_name()))?;
        }
        return Ok(());
    }
    std::fs::copy(from, to)?;
    let mut permissions = std::fs::metadata(to)?.permissions();
    if permissions.readonly() {
        #[allow(clippy::permissions_set_readonly_false)]
        permissions.set_readonly(false);
        std::fs::set_permissions(to, permissions)?;
    }
    Ok(())
}

pub(crate) fn is_hidden(path: &Path) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if std::fs::metadata(path).is_ok_and(|m| m.file_attributes() & 2 != 0) {
            return true;
        }
    }
    path.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.'))
}

/// A file as it is, or every file inside a folder, in the order File Explorer lists them.
fn contents(path: &Path, into: &mut Vec<PathBuf>) {
    if !path.is_dir() {
        into.push(path.to_path_buf());
        return;
    }
    let mut inside = Vec::new();
    let mut folders = vec![path.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
            let child = entry.path();
            if is_hidden(&child) {
                continue;
            }
            match entry.file_type() {
                Ok(t) if t.is_dir() => folders.push(child),
                Ok(t) if t.is_file() => inside.push(child),
                _ => {}
            }
        }
    }
    inside.sort_by_cached_key(|p| natural_key(&p.to_string_lossy()));
    into.extend(inside);
}

/// "page 2" before "page 10".
pub(crate) fn natural_key(text: &str) -> Vec<(u8, u128, String)> {
    let mut key = Vec::new();
    let mut chars = text.chars().peekable();
    while let Some(&c) = chars.peek() {
        if c.is_ascii_digit() {
            let mut n: u128 = 0;
            while let Some(d) = chars.peek().and_then(|c| c.to_digit(10)) {
                n = n.saturating_mul(10).saturating_add(d as u128);
                chars.next();
            }
            key.push((0, n, String::new()));
        } else {
            key.push((1, 0, c.to_lowercase().collect()));
            chars.next();
        }
    }
    key
}

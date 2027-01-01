//! Batch Rename: the inputs themselves get new names (find/replace, prefix, suffix, numbering,
//! case). The generic Files page runs it; `call("preview")` gives the page the old → new list the
//! Mac shows under the options.

use crate::util::{arg_paths, path_text};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use toolshed_kit::{bail, json, opt_bool, opt_i64, opt_str, paths, Ctx, Field, FilesUi, Opts, Result, Ui, Value};
use unicode_segmentation::UnicodeSegmentation;

pub fn ui() -> Ui {
    FilesUi::new(&["*", "folder"], "Rename")
        .moves_inputs()
        .own_view()
        .preview(toolshed_kit::Preview::None)
        .options(vec![
            Field::text("find", "Find", "", "text to find"),
            Field::text("replace", "Replace with", "", ""),
            Field::text("prefix", "Prefix", "", ""),
            Field::text("suffix", "Suffix", "", ""),
            Field::toggle("numbering", "Replace names with numbered names", false),
            Field::text("base_name", "Base name", "", "Base name, e.g. Trip").when_on("numbering"),
            Field::number("start", "Start at", 0.0, 100_000.0, 1.0, 1.0, "").when_on("numbering"),
            Field::number("digits", "Digits", 1.0, 6.0, 1.0, 2.0, "").when_on("numbering"),
            Field::segmented(
                "case_style",
                "Case",
                &[("keep", "Keep"), ("lower", "lowercase"), ("upper", "UPPERCASE"), ("title", "Title Case")],
                "keep",
            ),
        ])
        .ui()
}

/// The new name for the file at position `index` of the batch (its extension is kept).
pub fn new_name(path: &Path, index: usize, opts: &Opts) -> String {
    let ext = path.extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_default();
    let mut name = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    if opt_bool(opts, "numbering") {
        let digits = opt_i64(opts, "digits", 2).clamp(1, 6) as usize;
        let number = opt_i64(opts, "start", 1).clamp(0, 100_000) + index as i64;
        let number = format!("{number:0digits$}");
        let base = opt_str(opts, "base_name");
        name = if base.is_empty() { number } else { format!("{base} {number}") };
    }
    let find = opt_str(opts, "find");
    if !find.is_empty() {
        name = name.replace(find, opt_str(opts, "replace"));
    }
    name = match opt_str(opts, "case_style") {
        "lower" | "lowercase" => name.to_lowercase(),
        "upper" | "UPPERCASE" => name.to_uppercase(),
        "title" | "Title Case" => title_case(&name),
        _ => name,
    };
    name = format!("{}{name}{}", opt_str(opts, "prefix"), opt_str(opts, "suffix"));
    if !ext.is_empty() {
        name.push('.');
        name.push_str(&ext);
    }
    name
}

/// Each word's first character upper case and the rest lower, as the Mac's `capitalized` does
/// ("2nd" stays "2nd").
fn title_case(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for word in text.split_word_bounds() {
        let mut chars = word.chars();
        if let Some(first) = chars.next() {
            out.extend(first.to_uppercase());
            out.push_str(&chars.as_str().to_lowercase());
        }
    }
    out
}

/// Why Windows won't take `name` as a file name, or `None` if it will.
pub fn invalid_reason(name: &str) -> Option<String> {
    if name.trim().is_empty() || name.trim_matches('.').trim().is_empty() {
        return Some("The new name is empty.".into());
    }
    if name.chars().any(|c| matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || (c as u32) < 32) {
        return Some(format!("\u{201c}{name}\u{201d} won't work: a file name can't contain \\ / : * ? \" < > |"));
    }
    if name.ends_with(' ') || name.ends_with('.') {
        return Some(format!("\u{201c}{name}\u{201d} won't work: a file name can't end with a space or a dot."));
    }
    if name.chars().count() > 255 {
        return Some("The new name is too long (255 characters at most).".into());
    }
    // Windows keeps these names for devices, with any extension ("nul.txt" too).
    let base = name.split('.').next().unwrap_or("").trim_end().to_ascii_uppercase();
    let reserved = matches!(base.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (base.len() == 4 && (base.starts_with("COM") || base.starts_with("LPT")) && base.ends_with(|c: char| c.is_ascii_digit() && c != '0'));
    if reserved {
        return Some(format!("\u{201c}{name}\u{201d} won't work: Windows keeps the name {base} for itself."));
    }
    None
}

fn target(path: &Path, index: usize, opts: &Opts) -> PathBuf {
    crate::win::parent(path).join(new_name(path, index, opts))
}

/// Renames without overwriting. A change of case only ("Photo.JPG" → "photo.JPG") is a rename of
/// the file onto itself as far as Windows is concerned, and that is fine.
pub fn rename(from: &Path, to: &Path) -> Result<()> {
    let name = paths::name(to);
    if let Some(reason) = invalid_reason(&name) {
        bail!("{reason}");
    }
    match crate::win::move_no_replace(from, to) {
        Ok(()) => Ok(()),
        // ERROR_FILE_EXISTS, ERROR_ALREADY_EXISTS
        Err(e) if matches!(e.raw_os_error(), Some(80) | Some(183)) || e.kind() == std::io::ErrorKind::AlreadyExists => {
            bail!("{name} already exists.")
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => bail!("{} isn't there any more.", paths::name(from)),
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
            bail!("Couldn't rename {}: it's open in another program, or you don't have permission.", paths::name(from))
        }
        Err(e) => bail!("Couldn't rename {}: {e}", paths::name(from)),
    }
}

/// One file of a run. Its number comes from its place among all the run's inputs.
pub fn each(ctx: &Ctx, path: &Path, opts: &Opts) -> Result<PathBuf> {
    ctx.check()?;
    let index = ctx.batch.iter().position(|p| p == path).unwrap_or(0);
    let to = target(path, index, opts);
    if to == path {
        return Ok(path.to_path_buf());
    }
    rename(path, &to)?;
    Ok(to)
}

/// `preview` with `{ files: [paths], options: {…} }` → `{ rows: [{ from, to, path, changed, error }],
/// changes }`. `error` says why a row would fail (a name Windows refuses, or a name already taken).
pub fn call(_ctx: &Ctx, action: &str, args: &Value) -> Result<Value> {
    if action != "preview" {
        bail!("Batch Rename has no action called {action}.");
    }
    let files = arg_paths(args, "files");
    let defaults = ui().default_opts();
    let mut opts = defaults.clone();
    if let (Some(into), Some(given)) = (opts.as_object_mut(), args.get("options").and_then(Value::as_object)) {
        for (k, v) in given {
            into.insert(k.clone(), v.clone());
        }
    }
    let targets: Vec<PathBuf> = files.iter().enumerate().map(|(i, f)| target(f, i, &opts)).collect();
    // Windows compares names without regard to case.
    let key = |p: &Path| p.to_string_lossy().to_lowercase();
    let mut wanted: HashMap<String, usize> = HashMap::new();
    for t in &targets {
        *wanted.entry(key(t)).or_default() += 1;
    }
    let inputs: std::collections::HashSet<String> = files.iter().map(|f| key(f)).collect();
    let mut changes = 0;
    let rows: Vec<Value> = files
        .iter()
        .zip(&targets)
        .map(|(from, to)| {
            let changed = from != to;
            changes += changed as usize;
            let name = paths::name(to);
            let error = if !changed {
                None
            } else if let Some(reason) = invalid_reason(&name) {
                Some(reason)
            } else if wanted.get(&key(to)).copied().unwrap_or(0) > 1 {
                Some(format!("More than one file would be called {name}."))
            } else if key(from) != key(to) && !inputs.contains(&key(to)) && to.exists() {
                Some(format!("{name} already exists."))
            } else {
                None
            };
            json!({ "from": paths::name(from), "to": name, "path": path_text(to), "changed": changed, "error": error })
        })
        .collect();
    Ok(json!({ "rows": rows, "changes": changes }))
}

//! Every tool in one list, plus the pieces the app, the command line and the MCP server share when
//! they run a file tool: filling in option defaults, checking inputs, and putting results in the
//! save folder.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use toolshed_core::{uti, Catalog, IntentSearch};
use toolshed_kit::{paths, Ctx, Mode, Opts, Report, Result, ToolDef, ToolError, Ui, Value};

static TOOLS: OnceLock<Vec<ToolDef>> = OnceLock::new();
static CATALOG: OnceLock<Catalog> = OnceLock::new();
static ENGINE: OnceLock<IntentSearch> = OnceLock::new();

/// Every implemented tool.
pub fn all() -> &'static [ToolDef] {
    TOOLS.get_or_init(|| {
        #[allow(unused_mut)]
        let mut tools: Vec<ToolDef> = Vec::new();
        #[cfg(feature = "media")]
        tools.extend(toolshed_tools_media::tools());
        #[cfg(feature = "capture")]
        tools.extend(toolshed_tools_capture::tools());
        #[cfg(feature = "images")]
        tools.extend(toolshed_tools_images::tools());
        #[cfg(feature = "pdf")]
        tools.extend(toolshed_tools_pdf::tools());
        #[cfg(feature = "ocr")]
        tools.extend(toolshed_tools_ocr::tools());
        #[cfg(feature = "docs")]
        tools.extend(toolshed_tools_docs::tools());
        #[cfg(feature = "text")]
        tools.extend(toolshed_tools_text::tools());
        #[cfg(feature = "dev")]
        tools.extend(toolshed_tools_dev::tools());
        #[cfg(feature = "files")]
        tools.extend(toolshed_tools_files::tools());
        #[cfg(feature = "system")]
        tools.extend(toolshed_tools_system::tools());
        tools
    })
}

pub fn find(id: &str) -> Option<&'static ToolDef> {
    all().iter().find(|t| t.id == id)
}

pub fn catalog() -> &'static Catalog {
    CATALOG.get_or_init(Catalog::embedded)
}

pub fn engine() -> &'static IntentSearch {
    ENGINE.get_or_init(|| IntentSearch::new(catalog()))
}

/// Helpers that run for as long as the app does (clipboard history and the like).
pub fn start_background() {
    #[cfg(feature = "system")]
    toolshed_tools_system::background::start();
}

/// Called as the app quits: a recording still running is finished off, so its file can be played.
pub fn shutdown() {
    #[cfg(feature = "capture")]
    {
        let _ = toolshed_tools_capture::recording::stop();
        let _ = toolshed_tools_capture::voice::stop();
    }
    for (_, file) in PREVIEWS.lock().unwrap().drain(..) {
        discard_preview(&file);
    }
}

/// The newest in-window previews of pictures the window can't draw itself, as (source, copy).
static PREVIEWS: std::sync::Mutex<Vec<(String, PathBuf)>> = std::sync::Mutex::new(Vec::new());

fn discard_preview(file: &Path) {
    if let Some(folder) = file.parent() {
        let _ = std::fs::remove_dir_all(folder);
    }
}

/// A JPEG or PNG copy of a HEIC or TIFF picture for the page to show, at most 1600 pixels on its
/// longest side. The copies of the last few pictures are kept until the app quits.
pub fn preview_image(path: &Path) -> std::result::Result<PathBuf, String> {
    #[cfg(feature = "images")]
    {
        let modified = std::fs::metadata(path).and_then(|m| m.modified()).ok();
        let key = format!("{}|{modified:?}", path.display());
        if let Some((_, file)) = PREVIEWS.lock().unwrap().iter().find(|(k, file)| *k == key && file.exists()) {
            return Ok(file.clone());
        }
        let file = toolshed_tools_images::preview_image(path, 1600).map_err(|e| e.message)?;
        let mut kept = PREVIEWS.lock().unwrap();
        kept.push((key, file.clone()));
        while kept.len() > 24 {
            discard_preview(&kept.remove(0).1);
        }
        Ok(file)
    }
    #[cfg(not(feature = "images"))]
    {
        let _ = path;
        Err("The image tools aren't part of this build.".into())
    }
}

/// What the tray menu shares with the Clipboard History and Keep Awake tools. Without the `system`
/// feature these are empty, so the app shell builds on its own.
pub mod system {
    /// The newest clipboard entries as `(id, text)`, pinned ones first.
    pub fn clipboard_recent(limit: usize) -> Vec<(String, String)> {
        #[cfg(feature = "system")]
        {
            toolshed_tools_system::clipboard::recent(limit).into_iter().map(|c| (c.id, c.text)).collect()
        }
        #[cfg(not(feature = "system"))]
        {
            let _ = limit;
            Vec::new()
        }
    }

    /// Puts a history entry back on the clipboard.
    pub fn clipboard_copy(id: &str) -> bool {
        #[cfg(feature = "system")]
        {
            toolshed_tools_system::clipboard::copy(id)
        }
        #[cfg(not(feature = "system"))]
        {
            let _ = id;
            false
        }
    }

    /// Keeps the PC awake for `seconds`, or until stopped.
    pub fn keep_awake_start(seconds: Option<u64>) {
        #[cfg(feature = "system")]
        toolshed_tools_system::keep_awake::start(seconds);
        #[cfg(not(feature = "system"))]
        let _ = seconds;
    }

    pub fn keep_awake_stop() {
        #[cfg(feature = "system")]
        toolshed_tools_system::keep_awake::stop();
    }

    pub fn keep_awake_on() -> bool {
        #[cfg(feature = "system")]
        {
            toolshed_tools_system::keep_awake::is_on()
        }
        #[cfg(not(feature = "system"))]
        {
            false
        }
    }

    /// Seconds left on a timed keep-awake.
    pub fn keep_awake_remaining() -> Option<u64> {
        #[cfg(feature = "system")]
        {
            toolshed_tools_system::keep_awake::remaining()
        }
        #[cfg(not(feature = "system"))]
        {
            None
        }
    }
}

/// Whether the Zip / Extract tool would extract this file (an archive) or zip it (anything else).
pub fn is_archive(path: &Path) -> bool {
    #[cfg(feature = "files")]
    {
        toolshed_tools_files::archive::is_archive(path)
    }
    #[cfg(not(feature = "files"))]
    {
        let _ = path;
        false
    }
}

/// The options a run gets: the page's values over the tool's defaults, so a tool function always
/// finds every field.
pub fn fill_defaults(ui: &Ui, given: &Opts) -> Opts {
    let mut opts = ui.default_opts();
    if let (Some(map), Some(given)) = (opts.as_object_mut(), given.as_object()) {
        for (k, v) in given {
            map.insert(k.clone(), v.clone());
        }
    }
    opts
}

/// Whether a Files tool takes this file, by extension. `accepts` empty means anything, and so
/// does `"*"` (with `"folder"` beside it, any file or folder); `"folder"` lets folders in.
pub fn accepts(accepts: &[String], path: &Path) -> bool {
    if path.is_dir() {
        return accepts.iter().any(|a| a == "folder");
    }
    let files: Vec<&String> = accepts.iter().filter(|a| *a != "folder").collect();
    if files.is_empty() {
        // Only folders are wanted when "folder" is the one thing listed.
        return accepts.is_empty();
    }
    let ext = paths::extension(path);
    files.iter().any(|a| *a == "*" || **a == ext)
}

/// The types of each file, for search and "Send To".
pub fn types_of(files: &[PathBuf]) -> Vec<Vec<&'static str>> {
    files.iter().map(|f| uti::types_of(f)).collect()
}

/// Where results go.
#[derive(Debug, Clone, PartialEq)]
pub enum Destination {
    BesideOriginals,
    Folder(PathBuf),
}

fn same(a: &Path, b: &Path) -> bool {
    let norm = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    norm(a) == norm(b)
}

/// Moves a finished result from next to its original into the chosen folder. Results the tool put
/// anywhere else (or that are the original itself) stay where they are.
pub fn place(output: &Path, input: &Path, destination: &Destination) -> Result<PathBuf> {
    let Destination::Folder(folder) = destination else { return Ok(output.to_path_buf()) };
    let (Some(out_dir), Some(in_dir)) = (output.parent(), input.parent()) else { return Ok(output.to_path_buf()) };
    if output == input || !same(out_dir, in_dir) || same(folder, out_dir) {
        return Ok(output.to_path_buf());
    }
    move_into(output, folder)
}

/// Moves a file or folder into `folder` under a name that doesn't collide.
pub fn move_into(output: &Path, folder: &Path) -> Result<PathBuf> {
    if output.parent().is_some_and(|dir| same(dir, folder)) {
        return Ok(output.to_path_buf());
    }
    let name = output.file_name().ok_or_else(|| ToolError::msg("That result has no name."))?;
    let target = paths::unique(&folder.join(name));
    if std::fs::rename(output, &target).is_err() {
        // Another drive: copy, then remove the original.
        if output.is_dir() {
            copy_dir(output, &target)?;
            std::fs::remove_dir_all(output)?;
        } else {
            std::fs::copy(output, &target)?;
            std::fs::remove_file(output)?;
        }
    }
    Ok(target)
}

fn copy_dir(from: &Path, to: &Path) -> Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), &target)?;
        }
    }
    Ok(())
}

/// What happened to one input.
pub enum Outcome {
    Saved(PathBuf),
    Report(Report),
    Failed(ToolError),
}

/// Runs one unit of a Files tool: one input for `each`/`inspect`, or all of them for `combine`
/// (then `input` is the first). The result is moved to `destination`.
pub fn run_unit(def: &ToolDef, mode: Mode, ctx: &Ctx, input: &Path, all: &[PathBuf], opts: &Opts, destination: &Destination) -> Outcome {
    let result = match mode {
        Mode::Each => match def.each {
            Some(f) => f(ctx, input, opts),
            None => Err(ToolError::msg("This tool can't process files one at a time.")),
        },
        Mode::Combine => match def.combine {
            Some(f) => f(ctx, all, opts),
            None => Err(ToolError::msg("This tool can't combine files.")),
        },
        Mode::Inspect => {
            return match def.inspect {
                Some(f) => match f(ctx, input, opts) {
                    Ok(report) => Outcome::Report(report),
                    Err(e) => Outcome::Failed(e),
                },
                None => Outcome::Failed(ToolError::msg("This tool can't inspect files.")),
            }
        }
    };
    match result.and_then(|out| place(&out, input, destination)) {
        Ok(path) => Outcome::Saved(path),
        Err(e) => Outcome::Failed(e),
    }
}

/// "Saved C:\…\photo compressed.jpg (1.2 MB)", as the command line and MCP server report it.
pub fn saved_line(path: &Path) -> String {
    if path.is_dir() {
        format!("Saved {}", path.display())
    } else {
        let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
        format!("Saved {} ({})", path.display(), toolshed_kit::format_bytes(size))
    }
}

/// A catalog tool as JSON for the front end.
pub fn tool_json(tool: &toolshed_core::Tool) -> Value {
    serde_json::json!({
        "id": tool.id,
        "name": tool.name,
        "symbol": tool.symbol,
        "summary": tool.summary,
        "category": tool.category,
        "built": find(&tool.id).is_some(),
    })
}

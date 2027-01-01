//! What Toolshed can do without its window. The command line and the MCP server both run these.

use serde_json::{json, Map, Value};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use toolshed_kit::{pkg, Ctx, Field, FieldKind, Mode, Ui};
use toolshed_registry::{self as registry, Destination, Outcome};

/// One line of a report. `failed` marks a file that couldn't be done.
pub struct Line {
    pub text: String,
    pub failed: bool,
}

impl Line {
    fn ok(text: impl Into<String>) -> Line {
        Line { text: text.into(), failed: false }
    }
    fn failed(text: impl Into<String>) -> Line {
        Line { text: text.into(), failed: true }
    }
}

pub enum Kind {
    Text,
    Number,
    Choice(&'static [&'static str]),
}

pub struct Param {
    pub key: &'static str,
    pub kind: Kind,
    pub description: &'static str,
    pub required: bool,
}

pub type Args = Map<String, Value>;

pub struct Action {
    pub name: &'static str,
    pub description: &'static str,
    pub params: &'static [Param],
    /// Takes `paths`: the files to work on.
    pub paths: bool,
    pub run: fn(&Args) -> Result<Vec<Line>, String>,
}

impl Action {
    /// The JSON Schema an MCP client is given.
    pub fn schema(&self) -> Value {
        let mut properties = Map::new();
        let mut required = Vec::new();
        if self.paths {
            properties.insert("paths".into(), json!({ "type": "array", "items": { "type": "string" }, "description": "Absolute file paths" }));
            required.push("paths");
        }
        for param in self.params {
            let mut schema = match &param.kind {
                Kind::Number => json!({ "type": "number" }),
                Kind::Text => json!({ "type": "string" }),
                Kind::Choice(choices) => json!({ "type": "string", "enum": choices }),
            };
            schema["description"] = json!(param.description);
            properties.insert(param.key.into(), schema);
            if param.required {
                required.push(param.key);
            }
        }
        json!({ "type": "object", "properties": properties, "required": required })
    }
}

// MARK: Arguments

fn text<'a>(args: &'a Args, key: &str) -> Option<&'a str> {
    args.get(key).and_then(Value::as_str)
}

fn number(args: &Args, key: &str) -> Option<f64> {
    args.get(key).and_then(Value::as_f64)
}

fn required<'a>(args: &'a Args, key: &str) -> Result<&'a str, String> {
    text(args, key).filter(|value| !value.is_empty()).ok_or_else(|| format!("Missing “{key}”."))
}

/// The files in `paths`, all of which must exist.
pub fn files(args: &Args) -> Result<Vec<PathBuf>, String> {
    let paths: Vec<&str> = args.get("paths").and_then(Value::as_array).map(|list| list.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
    if paths.is_empty() {
        return Err("Missing “paths”.".into());
    }
    paths
        .into_iter()
        .map(|path| {
            let full = PathBuf::from(path);
            if full.is_absolute() && full.exists() {
                Ok(full)
            } else {
                Err(format!("No file at “{path}”.{}", if full.is_absolute() { "" } else { " Use an absolute path." }))
            }
        })
        .collect()
}

// MARK: Cancelling

thread_local! {
    static CANCEL: RefCell<Arc<AtomicBool>> = RefCell::new(Arc::new(AtomicBool::new(false)));
}

/// Runs `work` with `flag` as the switch that stops the tools it starts. The MCP server sets one
/// for each request, so `notifications/cancelled` reaches the tool that is running.
pub fn with_cancel<T>(flag: Arc<AtomicBool>, work: impl FnOnce() -> T) -> T {
    let before = CANCEL.with(|current| current.replace(flag));
    let result = work();
    CANCEL.with(|current| current.replace(before));
    result
}

/// Whether the running request has been cancelled.
#[cfg(test)]
pub fn cancelled() -> bool {
    CANCEL.with(|current| current.borrow().load(std::sync::atomic::Ordering::Relaxed))
}

fn context(inputs: &[PathBuf]) -> Ctx {
    Ctx::new(|_| {}, |_, _| {}, CANCEL.with(|current| current.borrow().clone()), inputs.to_vec())
}

// MARK: Running tools

/// Runs a file tool the way its page would, with `given` over the tool's default options.
/// `wrong_type` is the message for a file the tool doesn't take.
pub fn run_files(id: &str, given: Value, inputs: &[PathBuf], wrong_type: Option<&str>) -> Result<Vec<Line>, String> {
    let def = registry::find(id).ok_or_else(|| format!("“{id}” isn't part of this build of Toolshed."))?;
    let ui = (def.ui)();
    let Ui::Files(page) = &ui else { return Err(format!("“{id}” doesn't take files.")) };
    for program in &page.requires {
        if pkg::find(program).is_none() {
            let name = pkg::package(program).map(|p| p.name).unwrap_or(program.as_str());
            return Err(format!("This needs {name}, which isn't installed. Install it with: {}", pkg::install_command(program)));
        }
    }
    if let Some(missing) = inputs.iter().find(|f| !f.exists()) {
        return Err(format!("No file at “{}”.", missing.display()));
    }
    let opts = registry::fill_defaults(&ui, &given);
    let ctx = context(inputs);
    let beside = Destination::BesideOriginals;
    let refuse = |file: &Path| {
        let message = wrong_type.map(str::to_string).unwrap_or_else(|| match file.is_dir() {
            true => "This tool doesn't take folders.".to_string(),
            false => format!("This tool doesn't take .{} files.", toolshed_kit::paths::extension(file)),
        });
        Line::failed(format!("{}: {message}", file.display()))
    };
    let report = |outcome: Outcome, file: &Path| match outcome {
        Outcome::Saved(path) => vec![Line::ok(registry::saved_line(&path))],
        Outcome::Report(report) => {
            let mut lines = vec![Line::ok(format!("{}:", file.display()))];
            lines.extend(report.text.lines().map(Line::ok));
            lines.extend(report.rows.iter().map(|row| Line::ok(if row.value.is_empty() { format!("\n{}", row.label) } else { format!("{}: {}", row.label, row.value) })));
            lines
        }
        Outcome::Failed(e) => vec![Line::failed(format!("{}: {}", file.display(), e.message))],
    };
    if page.mode == Mode::Combine {
        if let Some(bad) = inputs.iter().find(|f| !registry::accepts(&page.accepts, f)) {
            return Ok(vec![refuse(bad)]);
        }
        return Ok(report(registry::run_unit(def, Mode::Combine, &ctx, &inputs[0], inputs, &opts, &beside), &inputs[0]));
    }
    let mut lines = Vec::new();
    for file in inputs {
        if ctx.is_cancelled() {
            break;
        }
        if !registry::accepts(&page.accepts, file) {
            lines.push(refuse(file));
            continue;
        }
        lines.extend(report(registry::run_unit(def, page.mode, &ctx, file, inputs, &opts, &beside), file));
    }
    Ok(lines)
}

pub fn run_text(id: &str, given: &Value, input: &str) -> Result<Vec<Line>, String> {
    let def = registry::find(id).ok_or_else(|| format!("“{id}” isn't part of this build of Toolshed."))?;
    let run = def.text.ok_or_else(|| format!("“{id}” doesn't take text."))?;
    let opts = registry::fill_defaults(&(def.ui)(), given);
    let out = std::panic::catch_unwind(|| run(input, &opts)).map_err(|_| "That input couldn't be processed.".to_string())?;
    if out.error {
        return Ok(vec![Line::failed(out.output)]);
    }
    let mut lines = Vec::new();
    if !out.output.is_empty() {
        lines.push(Line::ok(out.output));
    }
    lines.extend(out.rows.iter().map(|row| Line::ok(format!("{}: {}", row.label, row.value))));
    Ok(lines)
}

/// A typed option value for one of a page's fields.
pub fn field_value(field: &Field, value: &str) -> Result<Value, String> {
    let option = format!("--{}", field.id.replace('_', "-"));
    match &field.kind {
        FieldKind::Select { options, .. } => match options.iter().find(|o| o.value.eq_ignore_ascii_case(value)) {
            Some(choice) => Ok(json!(choice.value)),
            None => Err(format!("“{option}” must be one of: {}.", options.iter().map(|o| o.value.as_str()).collect::<Vec<_>>().join(", "))),
        },
        FieldKind::Slider { min, max, .. } | FieldKind::Number { min, max, .. } => match value.parse::<f64>() {
            Ok(n) if n.is_finite() && n >= *min && n <= *max => Ok(json!(n)),
            Ok(_) => Err(format!("“{option}” must be between {min} and {max}.")),
            Err(_) => Err(format!("“{option}” needs a number, not “{value}”.")),
        },
        FieldKind::Toggle { .. } => Ok(json!(!matches!(value, "false" | "off" | "no" | "0"))),
        FieldKind::File { .. } | FieldKind::Folder => Ok(json!(std::path::absolute(value).map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|_| value.to_string()))),
        FieldKind::Text { .. } | FieldKind::Color { .. } | FieldKind::Note => Ok(json!(value)),
    }
}

/// The same for a value that arrives as JSON (an MCP client's `options`).
fn field_json(field: &Field, value: &Value) -> Result<Value, String> {
    match value {
        Value::String(s) => field_value(field, s),
        Value::Bool(b) => field_value(field, if *b { "true" } else { "false" }),
        Value::Number(n) => field_value(field, &n.to_string()),
        _ => Err(format!("“{}” has a value of the wrong kind.", field.id)),
    }
}

/// A tool's usage and options, as `toolshed run <tool> --help` prints them.
pub fn describe_tool(id: &str, ui: &Ui) -> String {
    let tool = registry::catalog().tool(id);
    let mut out = format!("Usage: toolshed run {id} [--option value]{}\n", match ui {
        Ui::Files(_) => " files…",
        Ui::Text(t) if t.generator => "",
        Ui::Text(_) => " [--text <text>]   (or pipe the text in)",
        Ui::Custom(_) => "",
    });
    if let Some(tool) = tool {
        out += &format!("\n{}. {}\n", tool.name, tool.summary);
    }
    match ui {
        Ui::Files(page) => {
            if !page.accepts.is_empty() {
                out += &format!("Takes: {}\n", page.accepts.join(", "));
            }
            if !page.requires.is_empty() {
                out += &format!("Needs: {}\n", page.requires.join(", "));
            }
            if page.moves_inputs {
                out += "Changes the files themselves instead of writing new ones.\n";
            }
        }
        Ui::Custom(_) => out += &format!("This tool has its own page and runs in the app: toolshed open-tool --id {id}\n"),
        Ui::Text(_) => {}
    }
    let fields: Vec<&Field> = ui.options().iter().filter(|f| !f.id.is_empty()).collect();
    if !fields.is_empty() {
        out += "\nOptions:\n";
    }
    for field in fields {
        let (value, default) = match &field.kind {
            FieldKind::Select { options, default, .. } => (options.iter().map(|o| o.value.as_str()).collect::<Vec<_>>().join("|"), default.clone()),
            FieldKind::Slider { min, max, default, unit, .. } | FieldKind::Number { min, max, default, unit, .. } => (format!("{min}…{max}{}", if unit.is_empty() { String::new() } else { format!(" {unit}") }), default.to_string()),
            FieldKind::Toggle { default } => ("true|false".into(), default.to_string()),
            FieldKind::Text { default, .. } => ("text".into(), default.clone()),
            FieldKind::Color { default } => ("#rrggbb".into(), default.clone()),
            FieldKind::File { .. } => ("file".into(), String::new()),
            FieldKind::Folder => ("folder".into(), String::new()),
            FieldKind::Note => continue,
        };
        out += &format!("  --{} <{value}>  {}{}\n", field.id.replace('_', "-"), field.label, if default.is_empty() { String::new() } else { format!(" (default {default})") });
    }
    out.trim_end().to_string()
}

// MARK: The actions

const IMAGE_ONLY: Option<&str> = Some("Not an image file.");

fn search_tools(args: &Args) -> Result<Vec<Line>, String> {
    let found = registry::engine().search(required(args, "query")?, &[], 10);
    if found.is_empty() {
        return Ok(vec![Line::ok("No matching tool.")]);
    }
    Ok(found.iter().map(|r| Line::ok(format!("{}: {}. {}", r.tool.id, r.tool.name, r.tool.summary))).collect())
}

fn open_tool(args: &Args) -> Result<Vec<Line>, String> {
    let id = required(args, "id")?;
    let failed = || format!("Couldn't open “{id}”.");
    let tool = registry::catalog().tool(id).ok_or_else(failed)?;
    let link = format!("toolshed://tool/{}", tool.id);
    // Installed, this program is …\Toolshed\bin\toolshed.exe and the app is one folder up.
    let app = std::env::current_exe().ok().and_then(|exe| Some(exe.parent()?.parent()?.join("Toolshed.exe"))).filter(|app| app.is_file());
    let started = match app {
        Some(app) => std::process::Command::new(app).arg(&link).spawn().is_ok(),
        // Otherwise Windows knows who opens toolshed:// links, once the app has run.
        None => std::process::Command::new("cmd").args(["/C", "start", "", &link]).status().is_ok_and(|s| s.success()),
    };
    if !started {
        return Err(failed());
    }
    Ok(vec![Line::ok(format!("Opened {}.", tool.name))])
}

fn convert_image(args: &Args) -> Result<Vec<Line>, String> {
    run_files("convert-images", json!({ "format": required(args, "format")?.to_lowercase() }), &files(args)?, IMAGE_ONLY)
}

fn compress_image(args: &Args) -> Result<Vec<Line>, String> {
    let quality = number(args, "quality").unwrap_or(0.7).clamp(0.2, 0.95);
    let mut opts = json!({ "quality": (quality * 100.0).round(), "format": "jpeg" });
    if let Some(side) = number(args, "max_side") {
        opts["limit_size"] = json!(true);
        opts["max_side"] = json!(side.clamp(1.0, 30_000.0).round());
    }
    run_files("compress-images", opts, &files(args)?, IMAGE_ONLY)
}

fn resize_image(args: &Args) -> Result<Vec<Line>, String> {
    let side = number(args, "longest_side").filter(|s| (1.0..=30_000.0).contains(s)).ok_or("longest_side must be between 1 and 30000.")?;
    run_files("resize-images", json!({ "mode": "longest", "pixels": side.round() }), &files(args)?, IMAGE_ONLY)
}

fn remove_image_metadata(args: &Args) -> Result<Vec<Line>, String> {
    run_files("remove-metadata", json!({}), &files(args)?, IMAGE_ONLY)
}

fn remove_background(args: &Args) -> Result<Vec<Line>, String> {
    run_files("remove-background", json!({}), &files(args)?, IMAGE_ONLY)
}

fn merge_pdfs(args: &Args) -> Result<Vec<Line>, String> {
    run_files("merge-pdfs", json!({}), &files(args)?, None)
}

fn split_pdf(args: &Args) -> Result<Vec<Line>, String> {
    let every = number(args, "every").unwrap_or(1.0).clamp(1.0, 500.0).round();
    run_files("split-pdf", json!({ "every": every }), &files(args)?, None)
}

fn extract_pdf_pages(args: &Args) -> Result<Vec<Line>, String> {
    run_files("extract-pages", json!({ "pages": required(args, "pages")? }), &files(args)?, None)
}

fn compress_pdf(args: &Args) -> Result<Vec<Line>, String> {
    let level = match text(args, "level") {
        Some("smallest") => "strong",
        Some("light") => "light",
        _ => "balanced",
    };
    run_files("compress-pdf", json!({ "level": level }), &files(args)?, None)
}

fn make_pdf_searchable(args: &Args) -> Result<Vec<Line>, String> {
    run_files("ocr-pdf", json!({}), &files(args)?, None)
}

fn compress_video(args: &Args) -> Result<Vec<Line>, String> {
    let target = number(args, "target_mb").unwrap_or(25.0);
    run_files("compress-video", json!({ "mode": "size", "target_mb": target, "quality": "medium", "hevc": false }), &files(args)?, None)
}

fn extract_audio(args: &Args) -> Result<Vec<Line>, String> {
    run_files("extract-audio", json!({}), &files(args)?, None)
}

fn zip(args: &Args) -> Result<Vec<Line>, String> {
    // The page extracts when everything dropped is an archive; here the action is always to zip.
    run_files("zip-unzip", json!({ "action": "zip" }), &files(args)?, None)
}

fn unzip(args: &Args) -> Result<Vec<Line>, String> {
    let inputs = files(args)?;
    let def = registry::find("zip-unzip").ok_or("“unzip” isn't part of this build of Toolshed.")?;
    let each = def.each.ok_or("“unzip” isn't part of this build of Toolshed.")?;
    let ctx = context(&inputs);
    Ok(inputs
        .iter()
        .take_while(|_| !ctx.is_cancelled())
        .map(|file| {
            if !registry::is_archive(file) {
                return Line::failed(format!("{}: Not an archive.", file.display()));
            }
            match each(&ctx, file, &json!({ "action": "extract" })) {
                Ok(out) => Line::ok(registry::saved_line(&out)),
                Err(e) => Line::failed(format!("{}: {}", file.display(), e.message)),
            }
        })
        .collect())
}

fn describe(args: &Args) -> Result<Vec<Line>, String> {
    let id = required(args, "id")?;
    let def = registry::find(id).ok_or_else(|| format!("No tool “{id}” runs here. Use search_tools to find one."))?;
    // The command line's help, reworded for a client that sends JSON: options are named without dashes.
    let text = describe_tool(id, &(def.ui)());
    let mut lines: Vec<String> = text.lines().skip(1).map(|line| match line.strip_prefix("  --") {
        Some(option) => format!("  {}", option.replacen('-', "_", option.find(' ').map(|end| option[..end].matches('-').count()).unwrap_or(0))),
        None => line.replace("toolshed open-tool --id ", "open_tool with id "),
    }).collect();
    lines.insert(0, format!("Call run_tool with id \"{id}\"{}.", match (def.ui)() {
        Ui::Files(_) => ", paths, and options as an object of name: value",
        Ui::Text(_) => ", text, and options as an object of name: value",
        Ui::Custom(_) => " is not possible",
    }));
    Ok(vec![Line::ok(lines.join("\n"))])
}

/// Any file or text tool, with the options its page has. Tools that rename or change the files
/// themselves are left to the person, in the app.
fn run_tool(args: &Args) -> Result<Vec<Line>, String> {
    let id = required(args, "id")?;
    let def = registry::find(id).ok_or_else(|| format!("No tool “{id}” runs here. Use search_tools to find one."))?;
    let ui = (def.ui)();
    let mut opts = Map::new();
    if let Some(given) = args.get("options").and_then(Value::as_object) {
        for (key, value) in given {
            let key = key.replace('-', "_");
            let field = ui.options().iter().find(|f| f.id == key).ok_or_else(|| format!("“{id}” has no option “{key}”. Use describe_tool to list its options."))?;
            opts.insert(key, field_json(field, value)?);
        }
    }
    match &ui {
        Ui::Files(page) if page.moves_inputs => Err(format!("“{id}” changes the files themselves, so it only runs in the app. Use open_tool.")),
        Ui::Files(_) => run_files(id, Value::Object(opts), &files(args)?, None),
        Ui::Text(_) => run_text(id, &Value::Object(opts), text(args, "text").unwrap_or("")),
        Ui::Custom(_) => Err(format!("“{id}” has its own page and runs in the app. Use open_tool.")),
    }
}

const fn param(key: &'static str, kind: Kind, description: &'static str, required: bool) -> Param {
    Param { key, kind, description, required }
}

/// The Mac app's actions, under the same names and options.
pub const ACTIONS: &[Action] = &[
    Action { name: "search_tools", description: "Find Toolshed tools for a task described in plain words. Use open_tool for ones that have no direct action here.", params: &[param("query", Kind::Text, "e.g. “blur faces in a photo”", true)], paths: false, run: search_tools },
    Action { name: "open_tool", description: "Open a tool in the Toolshed app for the person to use.", params: &[param("id", Kind::Text, "Tool id from search_tools", true)], paths: false, run: open_tool },
    Action { name: "convert_image", description: "Convert images to JPEG, PNG, HEIC, TIFF or WebP.", params: &[param("format", Kind::Choice(&["jpeg", "png", "heic", "tiff", "webp"]), "Output format", true)], paths: true, run: convert_image },
    Action { name: "compress_image", description: "Make smaller JPEG copies of images.", params: &[param("quality", Kind::Number, "0.2 to 0.95, default 0.7", false), param("max_side", Kind::Number, "Optional limit on the longest side, in pixels", false)], paths: true, run: compress_image },
    Action { name: "resize_image", description: "Resize images so the longest side is the given length, keeping the aspect ratio.", params: &[param("longest_side", Kind::Number, "Pixels, 1 to 30000", true)], paths: true, run: resize_image },
    Action { name: "remove_image_metadata", description: "Save copies of images without location, camera or date metadata.", params: &[], paths: true, run: remove_image_metadata },
    Action { name: "remove_background", description: "Cut the subject out of photos, saved as transparent PNG.", params: &[], paths: true, run: remove_background },
    Action { name: "merge_pdfs", description: "Merge PDFs into one, in the order given.", params: &[], paths: true, run: merge_pdfs },
    Action { name: "split_pdf", description: "Split each PDF into files of a set number of pages, in a new folder.", params: &[param("every", Kind::Number, "Pages per file, default 1", false)], paths: true, run: split_pdf },
    Action { name: "extract_pdf_pages", description: "Save a copy of a PDF with only the chosen pages.", params: &[param("pages", Kind::Text, "e.g. “1-3, 5”", true)], paths: true, run: extract_pdf_pages },
    Action { name: "compress_pdf", description: "Make smaller copies of PDFs.", params: &[param("level", Kind::Choice(&["smallest", "balanced", "light"]), "Default balanced", false)], paths: true, run: compress_pdf },
    Action { name: "make_pdf_searchable", description: "Add a text layer to scanned PDFs (OCR).", params: &[], paths: true, run: make_pdf_searchable },
    Action { name: "compress_video", description: "Compress videos to about a target size, as MP4. Needs FFmpeg.", params: &[param("target_mb", Kind::Number, "Target size in MB, default 25", false)], paths: true, run: compress_video },
    Action { name: "extract_audio", description: "Save a video's soundtrack as M4A.", params: &[], paths: true, run: extract_audio },
    Action { name: "zip", description: "Zip files or folders. Several items must be in the same folder.", params: &[], paths: true, run: zip },
    Action { name: "unzip", description: "Extract archives (zip, rar, 7z, tar.gz, iso and more) into new folders.", params: &[], paths: true, run: unzip },
];

/// Two more for agents, beyond the Mac's list: every other file or text tool, by id.
pub const GENERIC: &[Action] = &[
    Action { name: "describe_tool", description: "List the options of any Toolshed tool found with search_tools, before running it with run_tool.", params: &[param("id", Kind::Text, "Tool id from search_tools", true)], paths: false, run: describe },
    Action { name: "run_tool", description: "Run any Toolshed file or text tool by id. File tools take `paths` and write new files next to the originals; text tools take `text`. `options` is an object of option values from describe_tool.", params: &[param("id", Kind::Text, "Tool id from search_tools", true), param("text", Kind::Text, "Input for a text tool", false)], paths: false, run: run_tool },
];

#[cfg(test)]
mod tests {
    use super::*;

    /// Every option an action sets must exist on the tool's page, under that name.
    #[test]
    fn actions_name_real_options() {
        let uses: &[(&str, &[&str])] = &[
            ("convert-images", &["format"]),
            ("compress-images", &["quality", "format", "limit_size", "max_side"]),
            ("resize-images", &["mode", "pixels"]),
            ("split-pdf", &["every"]),
            ("extract-pages", &["pages"]),
            ("compress-pdf", &["level"]),
            ("compress-video", &["mode", "target_mb", "quality", "hevc"]),
        ];
        for (id, options) in uses {
            // A build with only some tool groups has nothing to check for the others.
            let Some(def) = registry::find(id) else { continue };
            let ui = (def.ui)();
            for option in *options {
                assert!(ui.options().iter().any(|f| f.id == *option), "{id} has no option {option}");
            }
        }
        for id in ["remove-metadata", "remove-background", "merge-pdfs", "ocr-pdf", "extract-audio", "zip-unzip"] {
            if registry::find(id).is_some() {
                assert!(matches!((registry::find(id).unwrap().ui)(), Ui::Files(_)), "{id} is not a file tool");
            }
        }
    }
}

//! Redact PDF: draw boxes or mark every match of words and patterns, then remove what's under them.

use super::viewer;
use crate::engine::{Choice, Engine};
use crate::paddle;
use crate::redact::{self, Mark, Preset};
use crate::render::Renderer;
use toolshed_kit::{bail, json, CustomUi, Ctx, Result, ToolDef, Ui, Value};

pub fn def() -> ToolDef {
    ToolDef::new("redact-pdf", ui).call(call)
}

fn ui() -> Ui {
    CustomUi::new("redact-pdf").accepts(&["pdf"]).ui()
}

/// `terms` as an array, or one string separated by commas.
fn terms(args: &Value) -> Vec<String> {
    match args.get("terms") {
        Some(Value::String(s)) => s.split(',').map(str::trim).filter(|t| !t.is_empty()).map(String::from).collect(),
        Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).map(str::trim).filter(|t| !t.is_empty()).map(String::from).collect(),
        _ => Vec::new(),
    }
}

fn flag(args: &Value, key: &str, default: bool) -> bool {
    args.get(key).and_then(Value::as_bool).unwrap_or(default)
}

/// The recognition choice, falling back to Windows' engine if the accurate one can't be fetched.
fn recognition(ctx: &Ctx, args: &Value) -> Result<Choice> {
    let mut choice = Choice::from_opts(args);
    if let Err(e) = choice.prepare(ctx) {
        if e.cancelled {
            return Err(e);
        }
        choice.engine = Engine::Windows;
    }
    Ok(choice)
}

fn call(ctx: &Ctx, action: &str, args: &Value) -> Result<Value> {
    let path = viewer::input(args)?;
    match action {
        "open" => {
            crate::pdf::open(&path)?;
            Ok(json!({ "pages": viewer::pages(&path)? }))
        }
        "render_page" => viewer::render(&Renderer::open(&path)?, args),
        // Whether finding or saving will have to read pictures, and what that would download first.
        "status" => {
            let scanned = redact::scanned_pages(&crate::pdf::open(&path)?).len();
            let download = match Choice::from_opts(args).engine {
                Engine::Accurate(script) => paddle::download_bytes(script),
                Engine::Windows => 0,
            };
            Ok(json!({ "scanned_pages": scanned, "download_bytes": download }))
        }
        "find" => {
            let presets: Vec<Preset> =
                args.get("presets").and_then(Value::as_array).map(|a| a.iter().filter_map(|v| v.as_str().and_then(Preset::from_id)).collect()).unwrap_or_default();
            // Only a document with scanned pages needs the engine (and its download) to be searched.
            let choice = match flag(args, "ocr", true) {
                false => None,
                true if redact::scanned_pages(&crate::pdf::open(&path)?).is_empty() => Some(Choice::from_opts(args)),
                true => Some(recognition(ctx, args)?),
            };
            let found = redact::find(ctx, &path, &terms(args), &presets, choice.as_ref())?;
            Ok(json!({ "marks": found.marks, "recognized_pages": found.recognized, "unsearched_pages": found.unsearched }))
        }
        "save" => {
            let marks: Vec<Mark> = match args.get("marks").map(|m| serde_json::from_value(m.clone())) {
                Some(Ok(marks)) => marks,
                _ => bail!("Draw a box or mark some matches first."),
            };
            let choice = if flag(args, "keep_searchable", true) { Some(recognition(ctx, args)?) } else { None };
            let out = redact::redact(ctx, &path, &marks, choice.as_ref())?;
            Ok(json!({ "path": out.to_string_lossy() }))
        }
        other => bail!("Unknown action “{other}”."),
    }
}

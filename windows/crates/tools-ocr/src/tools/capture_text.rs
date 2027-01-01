//! Capture Text: the words in a region of the screen. The app's screen picker supplies the region
//! as a PNG; this reads it.

use crate::engine::{Choice, Engine};
use crate::{models, ocr, paddle};
use std::path::PathBuf;
use toolshed_kit::{bail, json, opt_path, CustomUi, Ctx, Result, ToolDef, Ui, Value};

pub fn def() -> ToolDef {
    ToolDef::new("capture-text", ui).call(call)
}

fn ui() -> Ui {
    CustomUi::new("capture-text").ui()
}

fn call(ctx: &Ctx, action: &str, args: &Value) -> Result<Value> {
    match action {
        // What the page can offer, and whether the accurate engine still needs its download.
        "status" => {
            let download = match Choice::from_opts(args).engine {
                Engine::Accurate(script) => paddle::download_bytes(script),
                Engine::Windows => 0,
            };
            Ok(json!({
                "accurate_ready": download == 0,
                "download_bytes": download,
                "models_folder": models::dir().to_string_lossy(),
                "windows_languages": ocr::languages().into_iter().map(|(tag, name)| json!({ "tag": tag, "name": name })).collect::<Vec<_>>(),
            }))
        }
        // Downloads the models ahead of the first capture. Progress and "download" events.
        "prepare" => {
            Choice::from_opts(args).prepare(ctx)?;
            Ok(json!({ "ok": true }))
        }
        "read" => {
            let Some(path): Option<PathBuf> = opt_path(args, "path") else { bail!("No picture of the screen was given.") };
            let mut choice = Choice::from_opts(args);
            let mut note = String::new();
            if let Err(e) = choice.prepare(ctx) {
                if e.cancelled {
                    return Err(e);
                }
                // Offline before the first download: still read the screen.
                choice.engine = Engine::Windows;
                note = "The accurate engine couldn't be downloaded, so Windows' built-in one was used.".into();
            }
            let read = choice.read_file(ctx, &path);
            // The app's picture of the screen is a temporary file, and shouldn't outlive its use.
            if args.get("delete").and_then(Value::as_bool) == Some(true) && path.starts_with(std::env::temp_dir()) {
                let _ = std::fs::remove_file(&path);
            }
            let text = read?.text();
            Ok(json!({
                "text": text,
                "found": !text.trim().is_empty(),
                "engine": if choice.engine == Engine::Windows { "windows" } else { "accurate" },
                "note": note,
            }))
        }
        other => bail!("Unknown action “{other}”."),
    }
}

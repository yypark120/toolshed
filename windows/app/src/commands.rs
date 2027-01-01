//! Everything the page can ask the app to do.

use crate::state::AppState;
use crate::{jobs, picker, undo, winsys};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager, State};
use toolshed_kit::{pkg, Ctx, Ui};
use toolshed_registry as registry;

/// The tools the home screen offers before you've used any (`HomeView.essentials`).
const ESSENTIALS: &[&str] =
    &["compress-video", "remove-background", "convert-images", "merge-pdfs", "download-video", "blur-faces", "extract-audio", "transcribe"];

/// What the page needs to draw itself, handed over before it loads so the first paint needs no
/// round trip.
pub fn boot_json(state: &AppState) -> Value {
    let catalog = registry::catalog();
    json!({
        "version": env!("CARGO_PKG_VERSION"),
        "categories": toolshed_core::CATEGORIES,
        "tools": catalog.tools.iter().map(registry::tool_json).collect::<Vec<_>>(),
        "essentials": ESSENTIALS,
        "settings": state.all_settings(),
        "accent": winsys::accent_colors(),
    })
}

#[tauri::command]
pub fn startup_mark(stage: String) {
    crate::mark(&stage);
}

/// The page is listening: hand over whatever was asked for while it loaded.
#[tauri::command]
pub fn take_launch_requests(state: State<AppState>) -> Vec<Value> {
    state.page_ready.store(true, Ordering::Relaxed);
    std::mem::take(&mut *state.pending.lock().unwrap())
}

fn to_paths(files: &[String]) -> Vec<PathBuf> {
    files.iter().map(PathBuf::from).collect()
}

#[tauri::command]
pub fn search(query: String, files: Vec<String>, limit: usize) -> Vec<Value> {
    let paths = to_paths(&files);
    let types = registry::types_of(&paths);
    registry::engine().search(&query, &types, limit).into_iter().map(|r| json!({ "id": r.tool.id, "score": r.score })).collect()
}

/// Tools that take all of these files ("Send To").
#[tauri::command]
pub fn send_targets(files: Vec<String>) -> Vec<String> {
    let paths = to_paths(&files);
    let types = registry::types_of(&paths);
    registry::catalog().tools_accepting(&types).into_iter().filter(|t| registry::find(&t.id).is_some()).map(|t| t.id.clone()).collect()
}

fn missing(requires: &[String]) -> Vec<Value> {
    requires
        .iter()
        .filter(|id| !pkg::is_installed(id))
        .map(|id| {
            json!({
                "id": id, "name": pkg::package(id).map(|p| p.name).unwrap_or(id.as_str()),
                "command": pkg::install_command(id), "downloadBytes": toolshed_kit::get::download_size(id),
            })
        })
        .collect()
}

/// A tool's page description and the programs it still needs.
#[tauri::command(async)]
pub fn tool_ui(id: String) -> Result<Value, String> {
    let def = registry::find(&id).ok_or("This tool isn't available on Windows yet.")?;
    let ui = (def.ui)();
    let requires: &[String] = match &ui {
        Ui::Files(f) => &f.requires,
        Ui::Custom(c) => &c.requires,
        Ui::Text(_) => &[],
    };
    let missing = missing(requires);
    let mut ui = serde_json::to_value(&ui).map_err(|e| e.to_string())?;
    sentence_case_labels(&mut ui);
    Ok(json!({ "ui": ui, "missing": missing }))
}

/// Tools write their labels in title case, as on the Mac. Windows shows them in sentence case.
fn sentence_case_labels(value: &mut Value) {
    match value {
        Value::Object(map) => {
            for (key, item) in map.iter_mut() {
                match item {
                    Value::String(text) if matches!(key.as_str(), "label" | "action" | "inputLabel" | "outputLabel") => {
                        *text = toolshed_core::sentence_case(text);
                    }
                    _ => sentence_case_labels(item),
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(sentence_case_labels),
        _ => {}
    }
}

#[tauri::command(async)]
pub fn tool_text(id: String, input: String, opts: Value) -> Result<Value, String> {
    let def = registry::find(&id).ok_or("This tool isn't available.")?;
    let run = def.text.ok_or("This tool doesn't take text.")?;
    let opts = registry::fill_defaults(&(def.ui)(), &opts);
    // A tool should never panic, but one that does must not take the page's request with it.
    let out = std::panic::catch_unwind(|| run(&input, &opts)).unwrap_or_else(|_| toolshed_kit::TextOut::error("That input couldn't be processed."));
    serde_json::to_value(out).map_err(|e| e.to_string())
}

/// A custom view's request. Progress comes back as `call` events and the tool's own events as
/// `tool` events; `cancel(call)` stops it.
#[tauri::command]
pub async fn tool_call(app: AppHandle, id: String, action: String, args: Value, call: String) -> Result<Value, Value> {
    let fail = |message: &str| json!({ "message": message, "cancelled": false });
    let def = registry::find(&id).ok_or_else(|| fail("This tool isn't available."))?;
    let run = def.call.ok_or_else(|| fail("This tool has no actions."))?;
    let state = app.state::<AppState>();
    let cancel = state.register_cancel(&call);
    let (progress_app, progress_call) = (app.clone(), call.clone());
    let (event_app, event_tool, event_call) = (app.clone(), id.clone(), call.clone());
    let last = Mutex::new((Instant::now() - Duration::from_secs(1), -1i64));
    let ctx = Ctx::new(
        move |f| {
            let permille = (f * 1000.0) as i64;
            let mut last = last.lock().unwrap();
            if permille != last.1 && (last.0.elapsed() >= Duration::from_millis(40) || permille >= 1000) {
                *last = (Instant::now(), permille);
                let _ = progress_app.emit("call", json!({ "call": progress_call, "fraction": f }));
            }
        },
        move |name, payload| {
            let _ = event_app.emit("tool", json!({ "tool": event_tool, "name": name, "payload": payload, "call": event_call }));
        },
        cancel,
        Vec::new(),
    );
    let result = tauri::async_runtime::spawn_blocking(move || {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(&ctx, &action, &args)))
            .unwrap_or_else(|_| Err(toolshed_kit::ToolError::msg("Something went wrong inside this tool.")))
    })
    .await;
    app.state::<AppState>().finish(&call);
    match result {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(e)) => Err(json!({ "message": e.message, "cancelled": e.cancelled })),
        Err(e) => Err(fail(&e.to_string())),
    }
}

#[tauri::command]
pub fn cancel(state: State<AppState>, id: String) {
    state.cancel(&id);
}

#[tauri::command]
pub fn run_files(app: AppHandle, job: String, id: String, files: Vec<String>, opts: Value) {
    let tool_name = registry::catalog().tool(&id).map(|t| t.name.clone()).unwrap_or_else(|| id.clone());
    jobs::start(app, jobs::JobRequest { job_id: job, tool_id: id, tool_name, files: to_paths(&files), opts });
}

#[tauri::command(async)]
pub fn file_info(paths: Vec<String>) -> Vec<Value> {
    winsys::file_info(&paths)
}

/// Dropped folders opened up into the files inside them that a tool takes (one level of nesting
/// per folder, like dropping the folder's contents). Tools that take folders get them as they are.
#[tauri::command(async)]
pub fn expand_files(paths: Vec<String>, accepts: Vec<String>) -> Vec<String> {
    let mut out = Vec::new();
    let takes_folders = accepts.iter().any(|a| a == "folder");
    for path in to_paths(&paths) {
        if path.is_dir() && !takes_folders {
            let mut inside: Vec<PathBuf> = std::fs::read_dir(&path).map(|d| d.flatten().map(|e| e.path()).filter(|p| p.is_file()).collect()).unwrap_or_default();
            inside.sort();
            out.extend(inside.into_iter().filter(|p| registry::accepts(&accepts, p)));
        } else if registry::accepts(&accepts, &path) {
            out.push(path);
        }
    }
    out.iter().map(|p| p.to_string_lossy().into_owned()).collect()
}

#[tauri::command]
pub fn reveal(path: String) {
    winsys::reveal(Path::new(&path));
}

#[tauri::command]
pub fn open_path(path: String) -> bool {
    winsys::shell_open(&path)
}

#[tauri::command]
pub fn open_url(url: String) -> bool {
    let allowed = ["https://", "http://", "mailto:", "ms-settings:", "ms-screenclip:", "ms-windows-store:"];
    allowed.iter().any(|scheme| url.starts_with(scheme)) && winsys::shell_open(&url)
}

#[tauri::command(async)]
pub fn trash(paths: Vec<String>) -> Vec<String> {
    undo::trash_files(&to_paths(&paths)).iter().map(|p| p.to_string_lossy().into_owned()).collect()
}

#[tauri::command(async)]
pub fn restore(paths: Vec<String>) -> Vec<String> {
    undo::restore_files(&to_paths(&paths)).iter().map(|p| p.to_string_lossy().into_owned()).collect()
}

/// "Move To…": moves results into a folder and keeps Ctrl+Z pointing at them.
#[tauri::command(async)]
pub fn move_results(state: State<AppState>, paths: Vec<String>, folder: String) -> Result<Vec<String>, String> {
    let folder = PathBuf::from(folder);
    let mut moved = Vec::new();
    for path in to_paths(&paths) {
        let new = registry::move_into(&path, &folder).map_err(|e| e.message)?;
        state.undo.lock().unwrap().moved(&path, &new);
        moved.push(new.to_string_lossy().into_owned());
    }
    Ok(moved)
}

#[tauri::command]
pub fn set_setting(state: State<AppState>, key: String, value: Value) {
    state.set(&key, value);
}

/// Ctrl+Z: the last save goes to the Recycle Bin.
#[tauri::command(async)]
pub fn undo_last_save(state: State<AppState>) -> Value {
    match state.undo.lock().unwrap().undo() {
        Some((trashed, kept)) => json!({ "trashed": trashed.iter().map(|p| p.to_string_lossy()).collect::<Vec<_>>(), "kept": kept }),
        None => Value::Null,
    }
}

/// A custom view saved files of its own; `replaced` means the save can't be undone.
/// Off the window's thread: an unzipped folder can hold hundreds of thousands of files to stamp.
#[tauri::command(async)]
pub fn record_save(state: State<AppState>, paths: Vec<String>, replaced: bool) {
    let mut undo = state.undo.lock().unwrap();
    if replaced {
        undo.forget();
    } else {
        undo.record(&to_paths(&paths), None);
    }
}

/// Puts a custom view's result where results go (the save folder, if one is set).
#[tauri::command(async)]
pub fn place_result(state: State<AppState>, path: String) -> Result<String, String> {
    let path = PathBuf::from(path);
    match state.save_folder() {
        Some(folder) => registry::move_into(&path, &folder).map(|p| p.to_string_lossy().into_owned()).map_err(|e| e.message),
        None => Ok(path.to_string_lossy().into_owned()),
    }
}

#[tauri::command(async)]
pub fn packages() -> Vec<Value> {
    pkg::PACKAGES
        .iter()
        .map(|p| {
            let found = pkg::find(p.id);
            // The copy that ships with Toolshed sits beside the app.
            let home = std::env::current_exe().ok().and_then(|exe| exe.parent().map(|dir| dir.to_path_buf()));
            let included = p.bundled && matches!((&found, &home), (Some(found), Some(home)) if found.starts_with(home));
            json!({
                "id": p.id, "name": p.name, "winget": p.winget, "usedBy": p.used_by,
                "installed": found.is_some(), "included": included,
                "path": found.map(|f| f.to_string_lossy().into_owned()),
                "command": pkg::install_command(p.id),
                "page": pkg::download_page(p.id),
                // Toolshed fetches this one itself (FFmpeg); the others go through winget.
                "downloadBytes": toolshed_kit::get::download_size(p.id),
            })
        })
        .collect()
}

/// Downloads a package Toolshed fetches itself (FFmpeg) into `%APPDATA%\Toolshed\bin`. Progress
/// arrives as `call` events under `call`, and `cancel` with the same id stops it.
#[tauri::command]
pub async fn download_package(app: AppHandle, id: String, call: String) -> Result<(), Value> {
    let state = app.state::<AppState>();
    let cancel = state.register_cancel(&call);
    let (progress_app, progress_call) = (app.clone(), call.clone());
    let last = Mutex::new((Instant::now() - Duration::from_secs(1), -1i64));
    let ctx = Ctx::new(
        move |f| {
            let permille = (f * 1000.0) as i64;
            let mut last = last.lock().unwrap();
            if permille != last.1 && (last.0.elapsed() >= Duration::from_millis(40) || permille >= 1000) {
                *last = (Instant::now(), permille);
                let _ = progress_app.emit("call", json!({ "call": progress_call, "fraction": f }));
            }
        },
        |_, _| {},
        cancel,
        Vec::new(),
    );
    let result = tauri::async_runtime::spawn_blocking(move || toolshed_kit::get::download(&ctx, &id)).await;
    app.state::<AppState>().finish(&call);
    match result {
        Ok(Ok(_)) => Ok(()),
        Ok(Err(e)) => Err(json!({ "message": e.message, "cancelled": e.cancelled })),
        Err(e) => Err(json!({ "message": e.to_string(), "cancelled": false })),
    }
}

/// Runs winget in a console window of its own, so you see what it does and can answer its prompts.
#[tauri::command]
pub fn install_package(id: String) -> Result<(), String> {
    let package = pkg::package(&id).ok_or("Unknown package.")?;
    if package.winget.is_empty() {
        return Err(format!("winget doesn't have {}.", package.name));
    }
    let command = format!(
        "winget install --id {} -e; Write-Host ''; Write-Host 'Done. You can close this window and press Check Again in Toolshed.'",
        package.winget
    );
    std::process::Command::new("powershell.exe")
        .args(["-NoProfile", "-NoExit", "-Command", &command])
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("Couldn't start winget: {e}"))
}

#[tauri::command]
pub fn integration_status() -> Value {
    json!({ "autostart": winsys::autostart_enabled(), "explorerMenu": winsys::explorer_menu_enabled() })
}

#[tauri::command]
pub fn set_autostart(on: bool) -> Result<(), String> {
    winsys::set_autostart(on)
}

#[tauri::command(async)]
pub fn set_explorer_menu(on: bool) -> Result<(), String> {
    winsys::set_explorer_menu(on)
}

#[tauri::command]
pub fn set_hotkey(app: AppHandle, state: State<AppState>, on: bool) -> Result<(), String> {
    state.set("hotkey", json!(on));
    crate::apply_hotkey(&app, on)
}

/// What Setup's "Command line and AI agents" section shows: whether `toolshed` is on the PATH, and
/// the lines that connect an agent to this copy's MCP server.
#[tauri::command(async)]
pub fn automation_status() -> Value {
    let mut status = winsys::command_line_status();
    let program = status["program"].as_str().unwrap_or_default().to_string();
    let config = json!({ "mcpServers": { "toolshed": { "command": program, "args": ["--mcp"] } } });
    status["claude"] = json!(format!("claude mcp add --scope user toolshed -- \"{program}\" --mcp"));
    status["codex"] = json!(format!("codex mcp add toolshed -- \"{program}\" --mcp"));
    status["config"] = json!(serde_json::to_string_pretty(&config).unwrap_or_default());
    status
}

#[tauri::command(async)]
pub fn set_command_line(on: bool) -> Result<(), String> {
    winsys::set_command_line(on)
}

/// The icon File Explorer shows for a file, folder or program, as a `data:` URL for an `<img>`.
#[tauri::command(async)]
pub fn file_icon(path: String, folders: Option<bool>) -> Option<String> {
    // A list of apps would rather keep its own glyph than show a folder for an app.
    if folders == Some(false) && Path::new(&path).is_dir() {
        return None;
    }
    winsys::file_icon_png(&path).map(|png| format!("data:image/png;base64,{}", toolshed_kit::shell::base64(&png)))
}

/// A copy of a HEIC or TIFF picture that the window can show (WebView2 draws neither).
#[tauri::command(async)]
pub fn preview_image(path: String) -> Result<String, String> {
    registry::preview_image(Path::new(&path)).map(|p| p.to_string_lossy().into_owned())
}

/// Text files dropped onto a text tool. Refuses anything that is too big to be text someone typed.
#[tauri::command(async)]
pub fn read_text_file(path: String) -> Result<String, String> {
    let size = std::fs::metadata(&path).map_err(|e| e.to_string())?.len();
    if size > 20 * 1024 * 1024 {
        return Err("That file is larger than 20 MB.".into());
    }
    let bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
    // UTF-8 with or without a mark, or UTF-16 as Notepad used to save it.
    if bytes.starts_with(&[0xFF, 0xFE]) || bytes.starts_with(&[0xFE, 0xFF]) {
        let little = bytes[0] == 0xFF;
        let units: Vec<u16> = bytes[2..].chunks_exact(2).map(|c| if little { u16::from_le_bytes([c[0], c[1]]) } else { u16::from_be_bytes([c[0], c[1]]) }).collect();
        return Ok(String::from_utf16_lossy(&units));
    }
    let body = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&bytes);
    Ok(String::from_utf8_lossy(body).into_owned())
}

#[tauri::command(async)]
pub fn write_text_file(state: State<AppState>, path: String, text: String) -> Result<(), String> {
    let existed = Path::new(&path).exists();
    std::fs::write(&path, text).map_err(|e| e.to_string())?;
    let mut undo = state.undo.lock().unwrap();
    if existed {
        undo.forget();
    } else {
        undo.record(&[PathBuf::from(path)], None);
    }
    Ok(())
}

#[tauri::command]
pub fn copy_text(text: String, secret: bool) -> Result<(), String> {
    winsys::copy_text(&text, secret)
}

#[tauri::command]
pub fn read_clipboard() -> String {
    winsys::read_clipboard_text()
}

/// Appends to `search-log.jsonl`: searches that found nothing, or where the pick wasn't the top
/// result. It stays on this PC; it's there to improve the catalog's phrases.
#[tauri::command(async)]
pub fn log_search(entry: Value) {
    use std::io::Write;
    let path = toolshed_kit::paths::app_data().join("search-log.jsonl");
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(file, "{entry}");
    }
}

/// Opens the list of open-source software and licences that the installer puts beside the app.
#[tauri::command]
pub fn open_notices() -> Result<(), String> {
    let beside = std::env::current_exe().ok().and_then(|exe| exe.parent().map(|dir| dir.join("THIRD-PARTY-NOTICES.txt")));
    match beside.filter(|path| path.is_file()) {
        Some(path) => winsys::shell_open(&path.to_string_lossy()).then_some(()).ok_or_else(|| "Couldn't open the file.".to_string()),
        None => Err("The licences file comes with the installed app. In a development build it is windows\\THIRD-PARTY-NOTICES.txt.".into()),
    }
}

#[tauri::command]
pub fn reveal_search_log() {
    let path = toolshed_kit::paths::app_data().join("search-log.jsonl");
    if !path.exists() {
        let _ = std::fs::write(&path, "");
    }
    winsys::reveal(&path);
}

#[tauri::command]
pub async fn pick_screen(app: AppHandle, mode: String) -> Result<Option<Value>, String> {
    tauri::async_runtime::spawn_blocking(move || picker::pick(&app, &mode)).await.map_err(|e| e.to_string())?
}

/// The tray's clipboard and keep-awake rows changed something the page may be showing.
#[tauri::command]
pub fn refresh_tray(app: AppHandle) {
    crate::tray::rebuild(&app);
}

#[tauri::command]
pub fn quit(app: AppHandle, state: State<AppState>) {
    state.quitting.store(true, Ordering::Relaxed);
    app.exit(0);
}

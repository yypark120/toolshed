//! Toolshed for Windows: the window, the tray icon, and the glue between the page and the tools.
//!
//! Start-up is ordered for speed: the window is created first with everything the page needs
//! already inside it, and the tray icon, registry entries, search index and background helpers
//! wait until the first paint is on screen.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod commands;
mod install;
mod jobs;
mod picker;
mod recipes;
mod state;
mod tray;
mod undo;
mod update;
mod winsys;
mod workspace;

use serde_json::{json, Value};
use state::{launch_request, AppState};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;
use tauri::window::{Effect, EffectsBuilder};
use tauri::{AppHandle, Emitter, Manager, WindowEvent};
use toolshed_registry as registry;

static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
static PAINTED: AtomicBool = AtomicBool::new(false);

/// Ctrl+Shift+Space from anywhere, when switched on in Setup: the stand-in for Spotlight.
const HOTKEY: &str = "ctrl+shift+space";

/// Start-up timing, written only when `TOOLSHED_STARTUP_LOG` names a file (see `bench-startup.ps1`).
pub fn mark(stage: &str) {
    if stage == "painted" {
        PAINTED.store(true, Ordering::Relaxed);
    }
    if let Ok(path) = std::env::var("TOOLSHED_STARTUP_LOG") {
        use std::io::Write;
        let since_main = START.get().map(|s| s.elapsed().as_secs_f64() * 1000.0).unwrap_or(0.0);
        if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
            let _ = writeln!(file, "{stage}\t{:.0}\t{since_main:.0}", winsys::process_age_ms());
        }
        if stage == "painted" && std::env::var("TOOLSHED_BENCH_EXIT").is_ok() {
            std::process::exit(0);
        }
    }
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = |b: u8| (b as char).to_digit(16);
            if let (Some(high), Some(low)) = (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                out.push((high * 16 + low) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// `toolshed://tool/<id>`, `toolshed://search?q=<text>`, `toolshed://category/<name>`.
fn parse_link(link: &str) -> Option<Value> {
    let rest = link.get(..11).filter(|p| p.eq_ignore_ascii_case("toolshed://")).map(|_| &link[11..])?;
    let (path, query) = rest.split_once('?').unwrap_or((rest, ""));
    let mut parts = path.trim_matches('/').splitn(2, '/');
    let target = parts.next().unwrap_or("").to_ascii_lowercase();
    let arg = percent_decode(parts.next().unwrap_or("").trim_matches('/'));
    match target.as_str() {
        "tool" if !arg.is_empty() => Some(launch_request("tool", &arg, &[])),
        "search" => {
            let q = query.split('&').find_map(|pair| pair.strip_prefix("q=")).map(percent_decode).unwrap_or_default();
            Some(launch_request("search", &q, &[]))
        }
        // The Mac app's "mac" category is "windows" here; take either name.
        "category" if !arg.is_empty() => Some(launch_request("category", if arg.eq_ignore_ascii_case("mac") { "windows" } else { &arg }, &[])),
        "setup" => Some(launch_request("setup", "", &[])),
        _ => Some(launch_request("open", "", &[])),
    }
}

/// What a launch asked for: a link, or files opened with Toolshed (Explorer menu, Send to, drag
/// onto the icon). Relative paths are read against the folder the launch came from.
fn parse_args(args: &[String], cwd: Option<&str>) -> Option<Value> {
    let mut files = Vec::new();
    let mut link = None;
    for arg in args.iter().skip(1) {
        if arg.starts_with("--") {
            continue;
        }
        if arg.get(..11).is_some_and(|p| p.eq_ignore_ascii_case("toolshed://")) {
            link = link.or_else(|| parse_link(arg));
            continue;
        }
        let mut path = PathBuf::from(arg);
        if path.is_relative() {
            if let Some(dir) = cwd {
                path = PathBuf::from(dir).join(path);
            }
        }
        if path.exists() {
            files.push(path);
        }
    }
    match link {
        // `toolshed://tool/<id>` followed by files opens that tool with them loaded.
        Some(mut request) => {
            if !files.is_empty() && request["kind"] == "tool" {
                request["files"] = json!(files);
            }
            Some(request)
        }
        None => (!files.is_empty()).then(|| launch_request("files", "", &files)),
    }
}

pub fn show_main(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

/// Opens the window on what was asked for. Requests that arrive before the page is listening wait
/// in `pending` and are collected by `take_launch_requests`.
pub fn launch(app: &AppHandle, request: Value) {
    let state = app.state::<AppState>();
    if state.page_ready.load(Ordering::Relaxed) {
        let _ = app.emit_to("main", "launch", request);
    } else {
        state.pending.lock().unwrap().push(request);
    }
    show_main(app);
}

pub fn apply_hotkey(app: &AppHandle, on: bool) -> Result<(), String> {
    use tauri_plugin_global_shortcut::GlobalShortcutExt;
    let shortcuts = app.global_shortcut();
    let registered = shortcuts.is_registered(HOTKEY);
    match (on, registered) {
        (true, false) => shortcuts.register(HOTKEY).map_err(|_| "Ctrl+Shift+Space is already taken by another app.".to_string()),
        (false, true) => shortcuts.unregister(HOTKEY).map_err(|e| e.to_string()),
        _ => Ok(()),
    }
}

/// Everything that can wait until the window is on screen.
fn after_first_paint(app: AppHandle) {
    std::thread::spawn(move || {
        let waited = Instant::now();
        while !PAINTED.load(Ordering::Relaxed) && waited.elapsed().as_millis() < 3000 {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let handle = app.clone();
        let _ = app.run_on_main_thread(move || {
            if let Err(e) = tray::create(&handle) {
                eprintln!("tray: {e}");
            }
            if handle.state::<AppState>().get_bool("hotkey", false) {
                let _ = apply_hotkey(&handle, true);
            }
        });
        registry::engine(); // build the search index before the first keystroke needs it
        // A development run (its own data folder) must not take over the installed app's links.
        if std::env::var_os("TOOLSHED_DATA").is_none() {
            winsys::register_protocol();
        }
        registry::start_background();
        recipes::start(app.clone());
        workspace::sweep(); // temporary copies a crash left behind
        mark("ready");
        update::check_in_background(app.clone());
        // Development harness (support\shot.ps1 -Script): run a script in the page so a flow can
        // be driven and screenshotted without clicking through by hand. Debug builds only.
        #[cfg(debug_assertions)]
        if let Some(script) = std::env::var_os("TOOLSHED_DEV_SCRIPT").and_then(|path| std::fs::read_to_string(path).ok()) {
            std::thread::sleep(std::time::Duration::from_millis(400));
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.eval(&script);
            }
        }
    });
}

// The caption buttons in the page's title bar.

#[tauri::command]
fn win_minimize(window: tauri::WebviewWindow) {
    let _ = window.minimize();
}

#[tauri::command]
fn win_toggle_maximize(window: tauri::WebviewWindow) {
    let _ = if window.is_maximized().unwrap_or(false) { window.unmaximize() } else { window.maximize() };
}

/// Goes through `CloseRequested`, so the close-to-tray rule is the same as for Alt+F4.
#[tauri::command]
fn win_close(window: tauri::WebviewWindow) {
    let _ = window.close();
}

fn main() {
    START.set(Instant::now()).ok();
    let args: Vec<String> = std::env::args().collect();
    // `Toolshed.exe --cli …` and `--mcp` belong to the console program next door.
    if args.iter().skip(1).any(|a| a == "--cli" || a == "--mcp") {
        let cli = std::env::current_exe().ok().and_then(|exe| exe.parent().map(|dir| dir.join("bin").join("toolshed.exe")));
        let code = cli
            .and_then(|path| std::process::Command::new(path).args(args.iter().skip(1).filter(|a| *a != "--cli")).status().ok())
            .and_then(|status| status.code())
            .unwrap_or(1);
        std::process::exit(code);
    }
    // The uninstaller's first step (see installer\hooks.nsh).
    if args.iter().skip(1).any(|a| a == "--unregister") {
        install::unregister();
        return;
    }
    let hidden = args.iter().any(|a| a == "--hidden");
    let first_request = parse_args(&args, None);

    // A development run (its own data folder) stands alone, so it never hands its launch to an
    // installed Toolshed or to another development run.
    let mut builder = tauri::Builder::default();
    if std::env::var_os("TOOLSHED_DATA").is_none() {
        builder = builder.plugin(tauri_plugin_single_instance::init(|app, argv, cwd| {
            // A second launch: hand its link or files to the window that's already open.
            match parse_args(&argv, Some(&cwd)) {
                Some(request) => launch(app, request),
                None => show_main(app),
            }
        }));
    }
    // support\shot.ps1 -Quiet: the window opens behind everything and never takes the keyboard.
    let quiet = cfg!(debug_assertions) && std::env::var_os("TOOLSHED_DEV_QUIET").is_some();
    builder
        // Without this the keyboard and mouse hooks (Clean keyboard, Mouse fixes) see nothing while
        // Toolshed's own window has the focus.
        .device_event_filter(tauri::DeviceEventFilter::Always)
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_drag::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, _shortcut, event| {
                    if event.state() == tauri_plugin_global_shortcut::ShortcutState::Pressed {
                        launch(app, launch_request("find", "", &[]));
                    }
                })
                .build(),
        )
        .invoke_handler(tauri::generate_handler![
            commands::startup_mark,
            recipes::recipes_state,
            recipes::recipe_steps,
            recipes::recipe_check,
            recipes::recipe_save,
            recipes::recipe_delete,
            recipes::recipe_run,
            recipes::recipe_cancel,
            commands::take_launch_requests,
            commands::search,
            commands::send_targets,
            commands::tool_ui,
            commands::tool_text,
            commands::tool_call,
            commands::cancel,
            commands::run_files,
            commands::file_info,
            commands::file_icon,
            commands::expand_files,
            commands::reveal,
            commands::open_path,
            commands::open_url,
            commands::trash,
            commands::restore,
            commands::move_results,
            commands::set_setting,
            commands::undo_last_save,
            commands::record_save,
            commands::place_result,
            commands::packages,
            commands::install_package,
            commands::download_package,
            update::check_update,
            update::install_update,
            commands::integration_status,
            commands::set_autostart,
            commands::set_explorer_menu,
            commands::set_hotkey,
            commands::automation_status,
            commands::set_command_line,
            commands::read_text_file,
            commands::preview_image,
            commands::write_text_file,
            commands::copy_text,
            commands::read_clipboard,
            commands::log_search,
            commands::reveal_search_log,
            commands::open_notices,
            commands::pick_screen,
            commands::refresh_tray,
            commands::quit,
            workspace::workspace_state,
            workspace::workspace_open,
            workspace::workspace_close,
            workspace::workspace_step,
            workspace::workspace_save,
            workspace::workspace_take,
            workspace::workspace_run,
            workspace::workspace_quit,
            win_minimize,
            win_toggle_maximize,
            win_close,
            picker::picker_image,
            picker::picker_ready,
            picker::picker_done,
        ])
        .setup(move |app| {
            mark("setup");
            let state = AppState::load();
            if let Some(request) = first_request.clone() {
                state.pending.lock().unwrap().push(request);
            }
            let boot = format!("window.__BOOT__ = {};", commands::boot_json(&state));
            let size = state.get("window").and_then(|w| Some((w.get("width")?.as_f64()?, w.get("height")?.as_f64()?)));
            let maximized = state.get("window").and_then(|w| w.get("maximized")?.as_bool()).unwrap_or(false);
            app.manage(state);
            let (width, height) = size.filter(|(w, h)| *w >= 500.0 && *h >= 400.0).unwrap_or((1180.0, 780.0));
            let mut window = tauri::WebviewWindowBuilder::new(app, "main", tauri::WebviewUrl::App("index.html".into()))
                .title("Toolshed")
                .inner_size(width, height)
                // Small enough to snap beside another window: the page goes narrow below 800.
                .min_inner_size(500.0, 400.0)
                .center()
                // The page draws its own title bar, as Windows Settings does. The shadow keeps
                // the rounded corners, the border and the resize edges.
                .decorations(false)
                .shadow(true)
                .transparent(true)
                // Black with no alpha is what DWM replaces with the backdrop; without it the
                // client area is never erased and shows white.
                .background_color(tauri::window::Color(0, 0, 0, 0))
                .effects(EffectsBuilder::new().effect(Effect::Mica).build())
                .initialization_script(&boot)
                .visible(!hidden)
                .maximized(maximized && !hidden);
            // A run with its own data folder (tests, the benchmark) gets its own browser profile
            // too. WebView2 refuses a second app on one profile when their switches differ, which
            // is what a test window and the installed app would be.
            if let Some(data) = std::env::var_os("TOOLSHED_DATA") {
                window = window.data_directory(std::path::PathBuf::from(data).join("webview"));
            }
            if quiet {
                // Tauri's own three, plus: keep drawing while covered by other windows.
                window = window.focused(false).always_on_bottom(true).additional_browser_args(
                    "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection,CalculateNativeWinOcclusion",
                );
            }
            // support\shot.ps1 -Theme light|dark: look at a page in the theme Windows isn't using.
            #[cfg(debug_assertions)]
            match std::env::var("TOOLSHED_DEV_THEME").as_deref() {
                Ok("light") => window = window.theme(Some(tauri::Theme::Light)),
                Ok("dark") => window = window.theme(Some(tauri::Theme::Dark)),
                _ => {}
            }
            window.build()?;
            mark("window");
            after_first_paint(app.handle().clone());
            Ok(())
        })
        .on_window_event(|window, event| match (window.label(), event) {
            ("main", WindowEvent::CloseRequested { api, .. }) => {
                let app = window.app_handle();
                let state = app.state::<AppState>();
                if let (Ok(size), Ok(factor)) = (window.inner_size(), window.scale_factor()) {
                    let maximized = window.is_maximized().unwrap_or(false);
                    let mut saved = state.get("window").unwrap_or_else(|| json!({}));
                    if !maximized && !window.is_minimized().unwrap_or(false) {
                        saved["width"] = json!((size.width as f64 / factor).round());
                        saved["height"] = json!((size.height as f64 / factor).round());
                    }
                    saved["maximized"] = json!(maximized);
                    state.set("window", saved);
                }
                // Like the Mac app, closing the window leaves Toolshed in the notification area
                // (clipboard history, keep-awake and running jobs carry on). Quit is in the tray menu.
                let busy = *state.running_jobs.lock().unwrap() > 0;
                if !state.quitting.load(Ordering::Relaxed) && (busy || state.get_bool("closeToTray", true)) {
                    api.prevent_close();
                    let _ = window.hide();
                } else if !workspace::may_quit(app) {
                    api.prevent_close(); // unsaved workspace edits: the page asks first
                } else {
                    app.exit(0);
                }
            }
            ("main", WindowEvent::Resized(_)) => {
                let _ = window.emit("win", json!({ "maximized": window.is_maximized().unwrap_or(false) }));
            }
            ("main", WindowEvent::Focused(focused)) => {
                let _ = window.emit("win", json!({ "focused": focused }));
            }
            ("picker", WindowEvent::Destroyed) => picker::cancel_with(None),
            _ => {}
        })
        .build(tauri::generate_context!())
        .expect("error while running Toolshed")
        .run(|_app, event| {
            if let tauri::RunEvent::Exit = event {
                workspace::shutdown();
                registry::shutdown();
            }
        });
}

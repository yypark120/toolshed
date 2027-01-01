//! The notification-area icon: the Windows home of what the Mac app keeps in the menu bar.
//! Left click opens Toolshed; right click shows the menu.

use crate::state::AppState;
use crate::winsys;
use std::sync::atomic::Ordering;
use tauri::menu::{CheckMenuItemBuilder, Menu, MenuBuilder, MenuItemBuilder, SubmenuBuilder};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, Wry};
use toolshed_registry::{self as registry, system};

const TRAY_ID: &str = "toolshed";

/// A clipboard entry as one menu row: its first line, cut to fit (`MenuBar.preview`).
fn preview(text: &str) -> String {
    let body = text.trim_start();
    let line: String = body.lines().next().unwrap_or("").trim_end().chars().collect();
    let cut: String = line.chars().take(47).collect();
    let more = line.chars().count() > 47 || body.lines().nth(1).is_some();
    let shown = if more { format!("{cut}…") } else { cut };
    // An ampersand would become a keyboard mnemonic.
    if shown.is_empty() { "(blank)".into() } else { shown.replace('&', "&&") }
}

fn tool_name(id: &str) -> Option<String> {
    let tool = registry::catalog().tool(id)?;
    registry::find(id).map(|_| tool.name.replace('&', "&&"))
}

fn build_menu(app: &AppHandle) -> tauri::Result<Menu<Wry>> {
    let state = app.state::<AppState>();
    let mut menu = MenuBuilder::new(app).text("open", "Open Toolshed").text("find", "Find a tool…").separator();

    let pinned: Vec<(String, String)> = state.get_ids("pinned").into_iter().filter_map(|id| tool_name(&id).map(|n| (id, n))).collect();
    if !pinned.is_empty() {
        menu = menu.item(&MenuItemBuilder::with_id("pinned-title", "Pinned").enabled(false).build(app)?);
        for (id, name) in &pinned {
            menu = menu.text(format!("tool:{id}"), name);
        }
        menu = menu.separator();
    }

    if registry::find("clipboard-history").is_some() {
        let mut clips = SubmenuBuilder::new(app, "Clipboard history");
        let recent = system::clipboard_recent(12);
        if recent.is_empty() {
            clips = clips.item(&MenuItemBuilder::with_id("clip-none", "Nothing copied yet").enabled(false).build(app)?);
        }
        for (id, text) in &recent {
            clips = clips.text(format!("clip:{id}"), preview(text));
        }
        clips = clips.separator().text("tool:clipboard-history", "Show all…");
        menu = menu.item(&clips.build()?);
    }

    if registry::find("keep-awake").is_some() {
        let on = system::keep_awake_on();
        let title = match (on, system::keep_awake_remaining()) {
            (true, Some(left)) if left >= 60 => format!("Keep awake: on ({} min left)", left.div_ceil(60)),
            (true, _) => "Keep awake: on".to_string(),
            _ => "Keep awake".to_string(),
        };
        let mut awake = SubmenuBuilder::new(app, title);
        if on {
            awake = awake.text("awake:off", "Turn off").separator();
        }
        awake = awake.text("awake:900", "15 minutes").text("awake:3600", "1 hour").text("awake:7200", "2 hours").text("awake:forever", "Until I turn it off");
        menu = menu.item(&awake.build()?);
    }

    let recent: Vec<(String, String)> = state.get_ids("recents").into_iter().filter_map(|id| tool_name(&id).map(|n| (id, n))).collect();
    if !recent.is_empty() {
        let mut tools = SubmenuBuilder::new(app, "Recent tools");
        for (id, name) in &recent {
            tools = tools.text(format!("tool:{id}"), name);
        }
        menu = menu.item(&tools.build()?);
    }

    menu.separator()
        .item(&CheckMenuItemBuilder::with_id("autostart", "Launch at sign-in").checked(winsys::autostart_enabled()).build(app)?)
        .text("setup", "Setup…")
        .separator()
        .text("quit", "Quit Toolshed")
        .build()
}

fn handle(app: &AppHandle, id: &str) {
    match id {
        "open" => crate::show_main(app),
        "find" => crate::launch(app, crate::state::launch_request("find", "", &[])),
        "setup" => crate::launch(app, crate::state::launch_request("setup", "", &[])),
        "autostart" => {
            let _ = winsys::set_autostart(!winsys::autostart_enabled());
        }
        // Unsaved workspace edits: the page asks first, and quits itself.
        "quit" if crate::workspace::may_quit(app) => {
            app.state::<AppState>().quitting.store(true, Ordering::Relaxed);
            app.exit(0);
        }
        "awake:off" => system::keep_awake_stop(),
        "awake:forever" => system::keep_awake_start(None),
        other => {
            if let Some(tool) = other.strip_prefix("tool:") {
                crate::launch(app, crate::state::launch_request("tool", tool, &[]));
            } else if let Some(clip) = other.strip_prefix("clip:") {
                system::clipboard_copy(clip);
            } else if let Some(seconds) = other.strip_prefix("awake:").and_then(|s| s.parse::<u64>().ok()) {
                system::keep_awake_start(Some(seconds));
            }
        }
    }
    rebuild(app);
}

/// Brings the menu up to date (pins, recents, clipboard, keep-awake). Cheap; called whenever the
/// pointer reaches the icon, so the menu is current by the time it opens.
pub fn rebuild(app: &AppHandle) {
    if let (Some(tray), Ok(menu)) = (app.tray_by_id(TRAY_ID), build_menu(app)) {
        let _ = tray.set_menu(Some(menu));
        let tip = if system::keep_awake_on() { "Toolshed (keeping this PC awake)" } else { "Toolshed" };
        let _ = tray.set_tooltip(Some(tip));
    }
}

pub fn create(app: &AppHandle) -> tauri::Result<()> {
    let icon = tauri::image::Image::from_bytes(include_bytes!("../icons/tray.png"))?;
    TrayIconBuilder::with_id(TRAY_ID)
        .icon(icon)
        .tooltip("Toolshed")
        .menu(&build_menu(app)?)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| handle(app, event.id().as_ref()))
        .on_tray_icon_event(|tray, event| match event {
            TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } => crate::show_main(tray.app_handle()),
            TrayIconEvent::Enter { .. } => rebuild(tray.app_handle()),
            _ => {}
        })
        .build(app)?;
    Ok(())
}

//! Updates: asks GitHub whether a newer Toolshed for Windows is out, and installs it.
//!
//! An update is the same installer people download by hand. Each one is signed with the updater
//! key when it is built (`support\package.ps1`), and a download whose signature doesn't match the
//! public key in `tauri.conf.json` is refused.

use crate::state::AppState;
use serde_json::{json, Value};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_updater::UpdaterExt;

/// How long an automatic check waits after the one before it.
const EVERY: Duration = Duration::from_secs(20 * 60 * 60);

/// A copy the installer put in place has its uninstaller beside it. A copy made by `build.ps1`
/// or run from `target\` doesn't, and an installer can't update it.
fn installed() -> bool {
    std::env::current_exe().ok().and_then(|exe| exe.parent().map(|dir| dir.join("uninstall.exe").is_file())).unwrap_or(false)
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

async fn find(app: &AppHandle) -> Result<Option<tauri_plugin_updater::Update>, String> {
    let updater = app.updater_builder().on_before_exit(toolshed_registry::shutdown).build().map_err(|e| e.to_string())?;
    let found = updater.check().await.map_err(|e| format!("Couldn't check for updates: {e}"))?;
    app.state::<AppState>().set("updateChecked", json!(now()));
    Ok(found)
}

fn describe(update: &tauri_plugin_updater::Update) -> Value {
    json!({ "version": update.version, "current": update.current_version, "notes": update.body, "canInstall": installed() })
}

/// The newer version, or null when this is the newest.
#[tauri::command]
pub async fn check_update(app: AppHandle) -> Result<Option<Value>, String> {
    Ok(find(&app).await?.as_ref().map(describe))
}

/// Downloads the newer version and runs its installer, which closes Toolshed and starts it
/// again. Progress arrives as `call` events under `call`.
#[tauri::command]
pub async fn install_update(app: AppHandle, call: String) -> Result<(), String> {
    if !installed() {
        return Err("This copy of Toolshed wasn't put here by the installer, so it can't update itself. Download the new installer instead.".into());
    }
    let update = find(&app).await?.ok_or("Toolshed is up to date.")?;
    let mut received = 0u64;
    let progress = app.clone();
    update
        .download_and_install(
            move |chunk, total| {
                received += chunk as u64;
                if let Some(total) = total.filter(|t| *t > 0) {
                    let _ = progress.emit("call", json!({ "call": call, "fraction": (received as f64 / total as f64).min(1.0) }));
                }
            },
            || {},
        )
        .await
        .map_err(|e| format!("The update couldn't be installed: {e}"))
}

/// Once a day, after the window is up: look for a newer version and tell the page about it.
/// Off with the "Check for updates automatically" switch in Setup.
pub fn check_in_background(app: AppHandle) {
    let state = app.state::<AppState>();
    // For testing the whole path without a click: install whatever the check finds.
    let unattended = std::env::var_os("TOOLSHED_UPDATE_AUTO").is_some();
    if !installed() || (!unattended && !state.get_bool("autoUpdateCheck", true)) {
        return;
    }
    let last = state.get("updateChecked").and_then(|v| v.as_u64()).unwrap_or(0);
    if !unattended && now().saturating_sub(last) < EVERY.as_secs() {
        return;
    }
    tauri::async_runtime::spawn(async move {
        let Ok(Some(update)) = find(&app).await else { return };
        if unattended {
            let _ = update.download_and_install(|_, _| {}, || {}).await;
        } else {
            let _ = app.emit("update", describe(&update));
        }
    });
}

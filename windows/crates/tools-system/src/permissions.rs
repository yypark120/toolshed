//! Reset Permissions: Windows keeps each app's answer for the camera, microphone, location and so
//! on under `CapabilityAccessManager\ConsentStore`. Resetting removes the app's entry, so it is
//! asked again (Store apps) or follows the switch for desktop apps again.

use crate::reg::{self, Hive};
use crate::system;
use crate::util::{arg_str, filetime_to_unix_ms, open_uri, version_string};
use std::collections::BTreeMap;
use std::path::Path;
use toolshed_kit::{bail, json, Ctx, CustomUi, Result, Ui, Value};

const STORE: &str = r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore";
const NON_PACKAGED: &str = "NonPackaged";

/// (registry name, label, Settings page)
pub const CAPABILITIES: &[(&str, &str, &str)] = &[
    ("webcam", "Camera", "ms-settings:privacy-webcam"),
    ("microphone", "Microphone", "ms-settings:privacy-microphone"),
    ("location", "Location", "ms-settings:privacy-location"),
    ("graphicsCaptureProgrammatic", "Screen capture", "ms-settings:privacy-graphicscaptureprogrammatic"),
    ("graphicsCaptureWithoutBorder", "Screen capture without border", "ms-settings:privacy-graphicscapturewithoutborder"),
    ("broadFileSystemAccess", "File system", "ms-settings:privacy-broadfilesystemaccess"),
    ("documentsLibrary", "Documents", "ms-settings:privacy-documents"),
    ("picturesLibrary", "Pictures", "ms-settings:privacy-pictures"),
    ("videosLibrary", "Videos", "ms-settings:privacy-videos"),
    ("musicLibrary", "Music", "ms-settings:privacy-musiclibrary"),
    ("contacts", "Contacts", "ms-settings:privacy-contacts"),
    ("appointments", "Calendar", "ms-settings:privacy-calendar"),
    ("email", "Email", "ms-settings:privacy-email"),
    ("chat", "Messaging", "ms-settings:privacy-messaging"),
    ("phoneCall", "Phone calls", "ms-settings:privacy-phonecalls"),
    ("phoneCallHistory", "Call history", "ms-settings:privacy-callhistory"),
    ("userDataTasks", "Tasks", "ms-settings:privacy-tasks"),
    ("userAccountInformation", "Account info", "ms-settings:privacy-accountinfo"),
    ("userNotificationListener", "Notifications", "ms-settings:privacy-notifications"),
    ("radios", "Radios", "ms-settings:privacy-radios"),
    ("appDiagnostics", "App diagnostics", "ms-settings:privacy-appdiagnostics"),
    ("systemAIModels", "On-device AI models", "ms-settings:privacy-systemaimodels"),
];

/// Desktop apps are filed under their path with `#` for `\`.
pub fn desktop_key(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "#")
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct Grant {
    pub capability: &'static str,
    pub label: &'static str,
    /// "Allow", "Deny", "Ask" or "Follows the desktop apps switch".
    pub state: String,
    /// Milliseconds since 1970.
    pub last_used: Option<u64>,
    pub in_use: bool,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct AppPermissions {
    /// The registry key: a package family name, or a desktop app's `#` path.
    pub key: String,
    pub packaged: bool,
    pub name: String,
    pub path: Option<String>,
    pub grants: Vec<Grant>,
}

fn value_state(hive: Hive, path: &str) -> Option<String> {
    reg::get_string(hive, path, "Value")
}

fn grant(capability: &'static str, label: &'static str, path: &str, desktop: bool) -> Grant {
    let state = match value_state(Hive::User, path).as_deref() {
        Some("Allow") => "Allow".to_string(),
        Some("Deny") => "Deny".to_string(),
        Some(_) => "Ask".to_string(),
        None if desktop => "Follows the desktop apps switch".to_string(),
        None => "Ask".to_string(),
    };
    let start = reg::get::<u64>(Hive::User, path, "LastUsedTimeStart").unwrap_or(0);
    let stop = reg::get::<u64>(Hive::User, path, "LastUsedTimeStop").unwrap_or(0);
    Grant { capability, label, state, last_used: filetime_to_unix_ms(start.max(stop)), in_use: start > 0 && stop == 0 }
}

/// Every app that has asked for something, by name. `names` maps package families to app names.
pub fn apps(names: &BTreeMap<String, String>) -> Vec<AppPermissions> {
    let mut found: BTreeMap<(bool, String), AppPermissions> = BTreeMap::new();
    for &(capability, label, _) in CAPABILITIES {
        let root = format!(r"{STORE}\{capability}");
        for key in reg::subkeys(Hive::User, &root) {
            if key == NON_PACKAGED {
                let desktop = format!(r"{root}\{NON_PACKAGED}");
                for app in reg::subkeys(Hive::User, &desktop) {
                    let path = app.replace('#', "\\");
                    let entry = found.entry((false, app.to_lowercase())).or_insert_with(|| {
                        let file = Path::new(&path);
                        let name = version_string(file, "FileDescription").unwrap_or_else(|| file.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| path.clone()));
                        AppPermissions { key: app.clone(), packaged: false, name, path: Some(path.clone()), grants: Vec::new() }
                    });
                    entry.grants.push(grant(capability, label, &format!(r"{desktop}\{app}"), true));
                }
                continue;
            }
            // Package family names look like "Publisher.App_8wekyb3d8bbwe".
            if !key.contains('_') {
                continue;
            }
            let entry = found.entry((true, key.to_lowercase())).or_insert_with(|| {
                let name = names.get(&key.to_lowercase()).cloned().unwrap_or_else(|| key.split('_').next().unwrap_or(&key).to_string());
                AppPermissions { key: key.clone(), packaged: true, name, path: None, grants: Vec::new() }
            });
            entry.grants.push(grant(capability, label, &format!(r"{root}\{key}"), false));
        }
    }
    let mut all: Vec<AppPermissions> = found.into_values().collect();
    all.sort_by_key(|a| a.name.to_lowercase());
    all
}

/// Each permission's switches: for all apps, for desktop apps, and for the whole PC.
pub fn switches() -> Vec<Value> {
    CAPABILITIES
        .iter()
        .map(|&(capability, label, page)| {
            let root = format!(r"{STORE}\{capability}");
            json!({
                "capability": capability,
                "label": label,
                "settings": page,
                "apps": value_state(Hive::User, &root),
                "desktop_apps": value_state(Hive::User, &format!(r"{root}\{NON_PACKAGED}")),
                "this_pc": value_state(Hive::Machine, &root),
            })
        })
        .collect()
}

/// Forgets an app's answer for one permission, or for all of them. Returns how many were removed.
pub fn reset(key: &str, packaged: bool, capability: &str) -> Result<usize> {
    // The key names one registry entry; anything that could reach further is refused.
    if key.is_empty() || key.contains('\\') || key == NON_PACKAGED {
        bail!("Pick an app first.");
    }
    let chosen: Vec<&str> = CAPABILITIES.iter().map(|c| c.0).filter(|c| capability == "all" || *c == capability).collect();
    if chosen.is_empty() {
        bail!("Unknown permission: {capability}.");
    }
    let mut removed = 0;
    for capability in chosen {
        let path = if packaged { format!(r"{STORE}\{capability}\{key}") } else { format!(r"{STORE}\{capability}\{NON_PACKAGED}\{key}") };
        if reg::exists(Hive::User, &path) {
            reg::delete_tree(Hive::User, &path)?;
            removed += 1;
        }
    }
    Ok(removed)
}

fn package_names() -> BTreeMap<String, String> {
    system::packaged_apps().into_iter().map(|a| (a.family.to_lowercase(), a.name)).collect()
}

pub(crate) fn ui() -> Ui {
    CustomUi::new("reset-permissions").accepts(&["exe", "lnk"]).ui()
}

pub(crate) fn call(_ctx: &Ctx, action: &str, args: &Value) -> Result<Value> {
    system::init_com();
    match action {
        // { file? } → apps and their permissions, and which one a dropped program is.
        "list" => {
            let all = apps(&package_names());
            let file = arg_str(args, "file");
            let matched = (!file.is_empty()).then(|| {
                let path = Path::new(file);
                let target = if toolshed_kit::paths::extension(path) == "lnk" { system::shortcut_target(path).map(|(t, _)| t).unwrap_or_else(|| path.to_path_buf()) } else { path.to_path_buf() };
                let wanted = desktop_key(&target).to_lowercase();
                all.iter().find(|a| !a.packaged && a.key.to_lowercase() == wanted).map(|a| a.key.clone())
            });
            let missing = matched.as_ref().is_some_and(Option::is_none);
            Ok(json!({
                "apps": all,
                "capabilities": switches(),
                "matched": matched.flatten(),
                "note": missing.then_some("That program hasn't asked for any permission yet, so there's nothing to reset."),
            }))
        }
        // { app, packaged, capability: id or "all" }
        "reset" => {
            let capability = match arg_str(args, "capability") {
                "" => "all",
                c => c,
            };
            let removed = reset(arg_str(args, "app"), crate::util::arg_bool(args, "packaged", false), capability)?;
            let message = if removed == 0 { "There was nothing to reset.".to_string() } else { "Reset. Quit and reopen the app.".to_string() };
            Ok(json!({ "removed": removed, "message": message }))
        }
        "open_settings" => {
            let capability = arg_str(args, "capability");
            let page = CAPABILITIES.iter().find(|c| c.0 == capability).map_or("ms-settings:privacy", |c| c.2);
            open_uri(page)?;
            Ok(json!({ "ok": true }))
        }
        _ => bail!("Reset Permissions has no action called {action}."),
    }
}

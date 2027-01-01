//! Uninstall App: the programs Windows lists (registry and Store packages), each one's own
//! uninstaller, then the folders, shortcuts and settings it left behind, which go to the Recycle
//! Bin only after you tick them.

use crate::reg::{self, Hive};
use crate::system::{self, PackagedApp};
use crate::util::{arg_bool, arg_str, expand_env, pcwstr, split_command, wide};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use toolshed_kit::{bail, json, shell, Ctx, CustomUi, Result, Ui, Value};

const UNINSTALL: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall";
const UNINSTALL32: &str = r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall";

#[derive(Debug, Clone, Default)]
pub struct App {
    /// "user|Key", "machine|Key", "machine32|Key" or "package|FullName".
    pub id: String,
    pub name: String,
    pub publisher: String,
    pub version: String,
    pub location: Option<PathBuf>,
    pub icon: Option<PathBuf>,
    /// Bytes, as the installer estimated it.
    pub size: u64,
    pub command: String,
    pub quiet_command: String,
    /// The MSI product code.
    pub msi: Option<String>,
    pub package: Option<PackagedApp>,
}

fn is_guid(s: &str) -> bool {
    s.len() == 38 && s.starts_with('{') && s.ends_with('}') && s[1..37].chars().all(|c| c.is_ascii_hexdigit() || c == '-')
}

/// "C:\App\app.exe,0" → the file.
fn icon_path(text: &str) -> Option<PathBuf> {
    let text = expand_env(text.trim().trim_matches('"'));
    let path = match text.rsplit_once(',') {
        Some((head, index)) if index.trim().parse::<i32>().is_ok() => head.trim_matches('"').to_string(),
        _ => text,
    };
    (!path.is_empty()).then(|| PathBuf::from(path))
}

fn folder_value(text: Option<String>) -> Option<PathBuf> {
    let text = expand_env(text?.trim().trim_matches('"'));
    let trimmed = text.trim_end_matches('\\');
    // "C:" alone or nothing is no install folder.
    (trimmed.len() > 3).then(|| PathBuf::from(trimmed))
}

fn registry_apps() -> Vec<App> {
    let mut apps = Vec::new();
    for (hive, root, tag) in [(Hive::User, UNINSTALL, "user"), (Hive::Machine, UNINSTALL, "machine"), (Hive::Machine, UNINSTALL32, "machine32")] {
        for key in reg::subkeys(hive, root) {
            let path = format!(r"{root}\{key}");
            let text = |name: &str| reg::get_string(hive, &path, name).unwrap_or_default().trim().to_string();
            let name = text("DisplayName");
            // The same things Settings leaves out: components, updates and children of other entries.
            if name.is_empty()
                || reg::get_dword(hive, &path, "SystemComponent") == Some(1)
                || !text("ParentKeyName").is_empty()
                || matches!(text("ReleaseType").as_str(), "Security Update" | "Update Rollup" | "Hotfix")
            {
                continue;
            }
            let command = text("UninstallString");
            let msi = (reg::get_dword(hive, &path, "WindowsInstaller") == Some(1) && is_guid(&key)).then(|| key.clone());
            if command.is_empty() && msi.is_none() {
                continue;
            }
            apps.push(App {
                id: format!("{tag}|{key}"),
                name,
                publisher: text("Publisher"),
                version: text("DisplayVersion"),
                location: folder_value(reg::get_string(hive, &path, "InstallLocation")),
                icon: icon_path(&text("DisplayIcon")),
                size: reg::get_dword(hive, &path, "EstimatedSize").unwrap_or(0) as u64 * 1024,
                command,
                quiet_command: text("QuietUninstallString"),
                msi,
                package: None,
            });
        }
    }
    apps
}

/// Every program that can be uninstalled, sorted by name.
pub fn list(include_packages: bool) -> Vec<App> {
    let mut apps = registry_apps();
    if include_packages {
        apps.extend(system::packaged_apps().into_iter().map(|p| App {
            id: format!("package|{}", p.full_name),
            name: p.name.clone(),
            publisher: p.publisher.clone(),
            version: p.version.clone(),
            location: p.folder.clone(),
            package: Some(p),
            ..Default::default()
        }));
    }
    apps.sort_by_key(|a| a.name.to_lowercase());
    apps
}

/// The folder a program lives in, from whatever the entry says.
fn home_folder(app: &App) -> Option<PathBuf> {
    if let Some(location) = &app.location {
        return Some(location.clone());
    }
    let from_icon = app.icon.as_ref().and_then(|i| i.parent().map(Path::to_path_buf));
    let from_command = || {
        let (program, _) = split_command(&app.command);
        let program = PathBuf::from(program);
        program.is_absolute().then(|| program.parent().map(Path::to_path_buf)).flatten()
    };
    from_icon.or_else(from_command).filter(|dir| !shared_folder(dir))
}

/// Folders that hold many programs' files, never one program's own.
fn shared_folder(dir: &Path) -> bool {
    let lower = dir.to_string_lossy().trim_end_matches('\\').to_lowercase();
    if lower.len() <= 3 || crate::storage::is_protected(dir) {
        return true;
    }
    let name = dir.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    matches!(
        name.as_str(),
        "program files" | "program files (x86)" | "programdata" | "common files" | "installshield installation information" | "package cache" | "system32" | "syswow64"
            | "windows" | "downloads" | "desktop" | "documents" | "temp" | "programs" | "start menu" | "appdata" | "roaming" | "local" | "locallow" | "users" | "installer"
    )
}

/// The installed program a file belongs to (a dropped `.exe` or shortcut).
pub fn matching_app(apps: &[App], file: &Path) -> Option<usize> {
    let target = if toolshed_kit::paths::extension(file) == "lnk" { system::shortcut_target(file).map(|(t, _)| t).unwrap_or_else(|| file.to_path_buf()) } else { file.to_path_buf() };
    let lower = target.to_string_lossy().to_lowercase();
    // The deepest install folder that holds the file wins.
    let by_folder = apps
        .iter()
        .enumerate()
        .filter_map(|(i, app)| {
            let dir = home_folder(app).filter(|d| !shared_folder(d))?;
            let prefix = format!("{}\\", dir.to_string_lossy().to_lowercase().trim_end_matches('\\'));
            lower.starts_with(&prefix).then_some((prefix.len(), i))
        })
        .max_by_key(|(len, _)| *len)
        .map(|(_, i)| i);
    by_folder.or_else(|| {
        let stem = normalized(&file.file_stem()?.to_string_lossy());
        apps.iter().position(|a| normalized(&a.name) == stem)
    })
}

/// A name for comparing: lowercase words without versions, architectures or punctuation.
pub fn normalized(name: &str) -> String {
    let mut text = String::new();
    let mut depth = 0;
    for c in name.chars() {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth = (depth - 1i32).max(0),
            _ if depth == 0 => text.push(if c.is_alphanumeric() || c == '.' { c.to_ascii_lowercase() } else { ' ' }),
            _ => {}
        }
    }
    text.split_whitespace()
        .filter(|w| {
            let version = w.trim_start_matches('v');
            let is_version = version.chars().next().is_some_and(|c| c.is_ascii_digit()) && version.contains('.') && version.chars().all(|c| c.is_ascii_digit() || c == '.');
            !is_version && !matches!(*w, "x64" | "x86" | "64" | "32" | "bit" | "64bit" | "32bit" | "version")
        })
        .collect::<Vec<_>>()
        .join(" ")
        .trim_matches('.')
        .to_string()
}

const GENERIC_NAMES: &[&str] = &[
    "microsoft", "windows", "common files", "temp", "packages", "programs", "data", "app", "application", "tools", "update", "updater", "setup", "cache", "logs", "google",
    "adobe", "intel", "amd", "nvidia", "crash reports", "drivers", "games", "software", "company", "inc",
];

/// Where leftovers are looked for. Tests point this at temp folders.
#[derive(Debug, Clone, Default)]
pub struct Roots {
    /// AppData (Roaming, Local, LocalLow), ProgramData, Program Files…
    pub folders: Vec<PathBuf>,
    /// Start Menu and Desktop folders, searched for shortcuts.
    pub shortcuts: Vec<PathBuf>,
    /// Look under `HKCU\Software` and `HKLM\SOFTWARE` too.
    pub registry: bool,
}

impl Roots {
    pub fn system() -> Roots {
        let env = |name: &str| std::env::var_os(name).map(PathBuf::from);
        let mut folders = Vec::new();
        let local = env("LOCALAPPDATA");
        folders.extend(env("APPDATA"));
        folders.extend(local.clone());
        if let Some(local) = &local {
            folders.push(local.join("Programs"));
            if let Some(parent) = local.parent() {
                folders.push(parent.join("LocalLow"));
            }
        }
        folders.extend(env("ProgramData"));
        folders.extend(env("ProgramFiles"));
        folders.extend(env("ProgramFiles(x86)"));
        let mut shortcuts = Vec::new();
        for (var, tail) in [
            ("APPDATA", r"Microsoft\Windows\Start Menu\Programs"),
            ("ProgramData", r"Microsoft\Windows\Start Menu\Programs"),
            ("USERPROFILE", "Desktop"),
            ("PUBLIC", "Desktop"),
        ] {
            shortcuts.extend(env(var).map(|base| base.join(tail)));
        }
        Roots { folders, shortcuts, registry: true }
    }
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct Leftover {
    /// A file or folder, or `HKCU\Software\…` for a settings key.
    pub path: String,
    /// "folder", "shortcut" or "registry".
    pub kind: &'static str,
    pub size: u64,
    /// Ticked to begin with: certainly this program's.
    pub selected: bool,
}

/// `Some(true)` it's the program's, `Some(false)` it might be, `None` it isn't.
fn name_match(found: &str, app: &str, others: &[String]) -> Option<bool> {
    let found = normalized(found);
    if app.len() < 3 || GENERIC_NAMES.contains(&app) || found.is_empty() {
        return None;
    }
    if found == app || found.replace(' ', "") == app.replace(' ', "") {
        return Some(true);
    }
    // "App Beta" may be another program that's still installed.
    let longer = found.strip_prefix(app).is_some_and(|rest| rest.starts_with([' ', '.']));
    if longer && !others.iter().any(|o| *o == found || (o.len() > app.len() && found.starts_with(o.as_str()))) {
        return Some(false);
    }
    None
}

fn measure(path: &Path) -> u64 {
    if path.is_dir() {
        crate::storage::folder_size(path)
    } else {
        std::fs::metadata(path).map(|m| m.len()).unwrap_or(0)
    }
}

fn collect_shortcuts(dir: &Path, depth: u32, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if depth > 0 {
                collect_shortcuts(&path, depth - 1, out);
            }
        } else if toolshed_kit::paths::extension(&path) == "lnk" {
            out.push(path);
        }
    }
}

/// What a program left behind. `others` are the other installed programs' names.
pub fn find_leftovers(app: &App, roots: &Roots, others: &[App]) -> Vec<Leftover> {
    // Windows' own pieces are never offered.
    let home = home_folder(app);
    let system_root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into()).to_lowercase();
    if home.as_ref().is_some_and(|h| h.to_string_lossy().to_lowercase().starts_with(&system_root)) {
        return Vec::new();
    }
    let name = normalized(&app.name);
    let publisher = normalized(&app.publisher);
    let others: Vec<String> = others.iter().filter(|o| o.id != app.id).map(|o| normalized(&o.name)).filter(|n| *n != name).collect();
    let mut found: Vec<Leftover> = Vec::new();
    let mut seen: HashMap<String, usize> = HashMap::new();
    let mut add = |found: &mut Vec<Leftover>, path: String, kind: &'static str, size: u64, selected: bool| {
        let key = path.to_lowercase();
        match seen.get(&key) {
            Some(&i) => found[i].selected |= selected,
            None => {
                seen.insert(key, found.len());
                found.push(Leftover { path, kind, size, selected });
            }
        }
    };

    if let Some(dir) = home.as_ref().filter(|d| d.is_dir() && !shared_folder(d)) {
        add(&mut found, dir.to_string_lossy().into_owned(), "folder", measure(dir), true);
    }

    for root in &roots.folders {
        let Ok(entries) = std::fs::read_dir(root) else { continue };
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let folder = entry.file_name().to_string_lossy().into_owned();
            if let Some(selected) = name_match(&folder, &name, &others) {
                if !shared_folder(&path) {
                    add(&mut found, path.to_string_lossy().into_owned(), "folder", measure(&path), selected);
                }
                continue;
            }
            // Publisher\Program
            let folder = normalized(&folder);
            if !folder.is_empty() && !publisher.is_empty() && (publisher == folder || publisher.starts_with(&format!("{folder} "))) {
                for inner in std::fs::read_dir(&path).into_iter().flatten().flatten() {
                    let inner_path = inner.path();
                    let inner_name = inner.file_name().to_string_lossy().into_owned();
                    let short = name.strip_prefix(&format!("{folder} ")).unwrap_or(&name);
                    if inner_path.is_dir() {
                        if let Some(selected) = name_match(&inner_name, short, &others) {
                            add(&mut found, inner_path.to_string_lossy().into_owned(), "folder", measure(&inner_path), selected);
                        }
                    }
                }
            }
        }
    }

    let home_prefix = home.as_ref().filter(|d| !shared_folder(d)).map(|d| format!("{}\\", d.to_string_lossy().to_lowercase().trim_end_matches('\\')));
    let mut links = Vec::new();
    for root in &roots.shortcuts {
        collect_shortcuts(root, 2, &mut links);
    }
    for link in links {
        let stem = link.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let target = system::shortcut_target(&link).map(|(t, _)| t);
        let points_inside = match (&target, &home_prefix) {
            (Some(t), Some(prefix)) => t.to_string_lossy().to_lowercase().starts_with(prefix),
            _ => false,
        };
        // A shortcut with the program's name is certain only if it leads nowhere now.
        let named = !name.is_empty() && normalized(&stem) == name;
        if points_inside || named {
            let dead = target.as_ref().is_none_or(|t| !t.exists());
            add(&mut found, link.to_string_lossy().into_owned(), "shortcut", measure(&link), points_inside || dead);
        }
    }

    if roots.registry {
        for (hive, label, root) in [(Hive::User, "HKCU", "Software"), (Hive::Machine, "HKLM", "SOFTWARE")] {
            for key in reg::subkeys(hive, root) {
                let folder = normalized(&key);
                if name_match(&key, &name, &others) == Some(true) {
                    // Settings under HKLM need administrator rights, so they start unticked.
                    add(&mut found, format!(r"{label}\{root}\{key}"), "registry", 0, hive == Hive::User);
                } else if !folder.is_empty() && !publisher.is_empty() && (publisher == folder || publisher.starts_with(&format!("{folder} "))) {
                    let short = name.strip_prefix(&format!("{folder} ")).unwrap_or(&name);
                    for inner in reg::subkeys(hive, &format!(r"{root}\{key}")) {
                        if name_match(&inner, short, &others) == Some(true) {
                            add(&mut found, format!(r"{label}\{root}\{key}\{inner}"), "registry", 0, hive == Hive::User);
                        }
                    }
                }
            }
        }
    }
    found
}

/// Whether a leftover listed earlier hasn't been removed since.
fn still_there(leftover: &Leftover) -> bool {
    if leftover.kind != "registry" {
        return Path::new(&leftover.path).exists();
    }
    match leftover.path.split_once('\\') {
        Some(("HKCU", rest)) => reg::exists(Hive::User, rest),
        Some(("HKLM", rest)) => reg::exists(Hive::Machine, rest),
        _ => false,
    }
}

/// Saves a settings key to a `.reg` file (double-click it to restore), then deletes it.
fn remove_registry(ctx: &Ctx, path: &str, backups: &Path) -> Result<PathBuf> {
    let (hive, rest) = match path.split_once('\\') {
        Some(("HKCU", rest)) => (Hive::User, rest),
        Some(("HKLM", rest)) => (Hive::Machine, rest),
        _ => bail!("{path} isn't a settings key."),
    };
    // Only a program's own key: at least Software\Name, never Software itself or Microsoft's.
    let parts: Vec<&str> = rest.split('\\').filter(|p| !p.is_empty()).collect();
    if parts.len() < 2 || !parts[0].eq_ignore_ascii_case("software") || ["microsoft", "classes", "policies", "wow6432node"].contains(&parts[1].to_lowercase().as_str()) {
        bail!("Toolshed won't delete {path}.");
    }
    std::fs::create_dir_all(backups)?;
    let file = toolshed_kit::paths::unique(&backups.join(format!("{}.reg", parts[1..].join(" - ").replace(['/', ':', '*', '?', '"', '<', '>', '|'], "_"))));
    let (real_hive, real) = reg::resolve(hive, rest);
    let full = format!("{}\\{real}", if real_hive == Hive::User { "HKCU" } else { "HKLM" });
    shell::run(ctx, "reg.exe", &["export", &full, &file.to_string_lossy(), "/y"])?;
    reg::delete_tree(hive, rest)?;
    Ok(file)
}

/// Moves ticked leftovers away. Returns (removed, failures).
pub fn remove(ctx: &Ctx, paths: &[String], backups: &Path) -> (Vec<String>, Vec<String>) {
    let (mut removed, mut failed) = (Vec::new(), Vec::new());
    for path in paths {
        if path.starts_with("HKCU\\") || path.starts_with("HKLM\\") {
            match remove_registry(ctx, path, backups) {
                Ok(_) => removed.push(path.clone()),
                Err(e) => failed.push(format!("{path}: {}", e.message)),
            }
            continue;
        }
        let file = Path::new(path);
        if std::fs::symlink_metadata(file).is_err() {
            removed.push(path.clone()); // already gone
        } else if crate::storage::is_protected(file) {
            failed.push(format!("{path}: part of Windows or your account"));
        } else {
            match crate::util::recycle(file) {
                Ok(()) => removed.push(path.clone()),
                Err(e) => failed.push(format!("{path}: {e}")),
            }
        }
    }
    (removed, failed)
}

/// The program and arguments that uninstall an entry.
pub fn uninstall_command(app: &App, quiet: bool) -> Result<(String, String)> {
    if quiet && !app.quiet_command.is_empty() {
        return Ok(split_command(&app.quiet_command));
    }
    if let Some(code) = &app.msi {
        // MSI's own UninstallString often says /I (change), so ask for removal outright.
        let args = if quiet { format!("/x {code} /passive /norestart") } else { format!("/x {code}") };
        return Ok(("msiexec.exe".into(), args));
    }
    if app.command.is_empty() {
        bail!("{} didn't register an uninstaller.", app.name);
    }
    Ok(split_command(&app.command))
}

/// Starts a program the way Explorer would (so Windows can ask for administrator rights) and waits.
fn launch_and_wait(ctx: &Ctx, program: &str, arguments: &str) -> Result<()> {
    use windows::Win32::Foundation::{CloseHandle, ERROR_CANCELLED, WAIT_TIMEOUT};
    use windows::Win32::System::Threading::WaitForSingleObject;
    use windows::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW};
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    system::init_com();
    let (file, params) = (wide(program), wide(arguments));
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
        lpFile: pcwstr(&file),
        lpParameters: pcwstr(&params),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    if let Err(e) = unsafe { ShellExecuteExW(&mut info) } {
        if e.code() == ERROR_CANCELLED.to_hresult() {
            bail!("That needs administrator rights, and the request was declined.");
        }
        bail!("Couldn't start the uninstaller: {e}");
    }
    if info.hProcess.is_invalid() {
        return Ok(());
    }
    // Cancel stops waiting; the uninstaller is left to finish on its own.
    while unsafe { WaitForSingleObject(info.hProcess, 200) } == WAIT_TIMEOUT {
        if ctx.is_cancelled() {
            break;
        }
    }
    unsafe {
        let _ = CloseHandle(info.hProcess);
    }
    ctx.check()
}

fn still_installed(id: &str) -> bool {
    list(id.starts_with("package|")).iter().any(|a| a.id == id)
}

/// Runs the program's uninstaller and reports whether Windows still lists it.
fn uninstall(ctx: &Ctx, app: &App, quiet: bool) -> Result<bool> {
    if let Some(dir) = home_folder(app).filter(|d| !shared_folder(d)) {
        let prefix = format!("{}\\", dir.to_string_lossy().to_lowercase().trim_end_matches('\\'));
        if system::running_programs().iter().any(|p| p.starts_with(&prefix)) {
            bail!("Quit {} first.", app.name);
        }
    }
    if let Some(package) = &app.package {
        system::remove_package(&package.full_name)?;
        return Ok(true);
    }
    let (program, arguments) = uninstall_command(app, quiet)?;
    launch_and_wait(ctx, &program, &arguments)?;
    // Many uninstallers copy themselves elsewhere and exit at once, so watch the list for a while.
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(90) {
        if !still_installed(&app.id) {
            return Ok(true);
        }
        ctx.check()?;
        std::thread::sleep(Duration::from_millis(1000));
    }
    Ok(!still_installed(&app.id))
}

/// The last list shown, and the leftovers found for each program (found before uninstalling,
/// since the entry that says where it lived disappears with it).
static LAST: Mutex<Option<(Vec<App>, HashMap<String, Vec<Leftover>>)>> = Mutex::new(None);

fn remember() -> std::sync::MutexGuard<'static, Option<(Vec<App>, HashMap<String, Vec<Leftover>>)>> {
    LAST.lock().unwrap_or_else(|e| e.into_inner())
}

fn find_app(id: &str) -> Result<App> {
    let known = remember().as_ref().and_then(|(apps, _)| apps.iter().find(|a| a.id == id).cloned());
    match known.or_else(|| list(id.starts_with("package|")).into_iter().find(|a| a.id == id)) {
        Some(app) => Ok(app),
        None => bail!("That program is no longer installed."),
    }
}

fn app_json(app: &App) -> Value {
    json!({
        "id": app.id,
        "name": app.name,
        "publisher": app.publisher,
        "version": app.version,
        "location": app.location,
        "icon": app.icon,
        "size": app.size,
        "store": app.package.is_some(),
        "can_quiet": !app.quiet_command.is_empty() || app.msi.is_some(),
    })
}

pub(crate) fn ui() -> Ui {
    CustomUi::new("uninstall-app").accepts(&["exe", "lnk"]).ui()
}

pub(crate) fn call(ctx: &Ctx, action: &str, args: &Value) -> Result<Value> {
    system::init_com();
    let id = arg_str(args, "id");
    match action {
        // { file? } → programs, and which one a dropped file belongs to.
        "list" => {
            let apps = list(true);
            let file = arg_str(args, "file");
            let matched = (!file.is_empty()).then(|| matching_app(&apps, Path::new(file)).map(|i| apps[i].id.clone())).flatten();
            let out = json!({ "apps": apps.iter().map(app_json).collect::<Vec<_>>(), "matched": matched });
            let mut last = remember();
            let found = last.take().map(|(_, found)| found).unwrap_or_default();
            *last = Some((apps, found));
            Ok(out)
        }
        // { id } → what would be left behind. Call before (and again after) uninstalling.
        "leftovers" => {
            // Ask Windows again: the remembered list still holds a program that was just uninstalled.
            let app = list(id.starts_with("package|")).into_iter().find(|a| a.id == id);
            let apps = remember().as_ref().map(|(apps, _)| apps.clone()).unwrap_or_default();
            let found = match &app {
                Some(app) => find_leftovers(app, &Roots::system(), &apps),
                // Already uninstalled: what was found earlier, minus what has gone.
                None => remember()
                    .as_ref()
                    .and_then(|(_, found)| found.get(id).cloned())
                    .unwrap_or_default()
                    .into_iter()
                    .filter(still_there)
                    .collect(),
            };
            let installed = app.is_some();
            let mut last = remember();
            last.get_or_insert_with(Default::default).1.insert(id.to_string(), found.clone());
            Ok(json!({ "leftovers": found, "installed": installed }))
        }
        // { id, quiet? } → { removed }.
        "uninstall" => {
            let app = find_app(id)?;
            // Note what belongs to it while its entry still says where it lived.
            let apps = remember().as_ref().map(|(apps, _)| apps.clone()).unwrap_or_default();
            if app.package.is_none() {
                let found = find_leftovers(&app, &Roots::system(), &apps);
                remember().get_or_insert_with(Default::default).1.insert(id.to_string(), found);
            }
            let removed = uninstall(ctx, &app, arg_bool(args, "quiet", false))?;
            Ok(json!({ "removed": removed, "name": app.name }))
        }
        // { id, paths } → ticked leftovers go to the Recycle Bin. Only ones "leftovers" listed.
        "remove_leftovers" => {
            let listed: Vec<String> = remember().as_ref().and_then(|(_, found)| found.get(id)).map(|l| l.iter().map(|l| l.path.clone()).collect()).unwrap_or_default();
            let wanted: Vec<String> = args.get("paths").and_then(Value::as_array).map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect()).unwrap_or_default();
            if wanted.iter().any(|p| !listed.contains(p)) {
                bail!("List the leftovers again before removing them.");
            }
            let backups = crate::util::data_dir().join("uninstall backups");
            let (removed, failed) = remove(ctx, &wanted, &backups);
            let message = if failed.is_empty() { "Done. Everything is in the Recycle Bin.".to_string() } else { format!("{} items couldn't be moved (they may need admin rights).", failed.len()) };
            Ok(json!({ "removed": removed, "failed": failed, "message": message, "backups": backups }))
        }
        "open_settings" => {
            crate::util::open_uri("ms-settings:appsfeatures")?;
            Ok(json!({ "ok": true }))
        }
        _ => bail!("Uninstall App has no action called {action}."),
    }
}

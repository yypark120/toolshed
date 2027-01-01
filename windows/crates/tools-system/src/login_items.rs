//! Startup Apps: everything that starts with Windows. Registry Run keys and Startup folders are
//! switched the way Task Manager does it (`StartupApproved`), so both always agree; Store apps,
//! sign-in scheduled tasks and third-party services are listed too (the Mac's agents and daemons).

use crate::reg::{self, Data, Hive};
use crate::system;
use crate::util::{arg_bool, arg_str, data_dir, expand_env, now_filetime, split_command, version_string, write_atomic};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use toolshed_kit::{bail, json, Ctx, CustomUi, Result, Ui, Value};

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_ONCE: &str = r"Software\Microsoft\Windows\CurrentVersion\RunOnce";
const RUN32: &str = r"Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Run";
const RUN_ONCE32: &str = r"Software\WOW6432Node\Microsoft\Windows\CurrentVersion\RunOnce";
const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved";
const APP_DATA: &str = r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\SystemAppData";

pub const USER: &str = "Your account";
pub const ALL: &str = "All users";
pub const SYSTEM: &str = "System (needs admin)";

#[derive(Debug, Clone, serde::Serialize)]
pub struct Item {
    pub id: String,
    pub name: String,
    pub command: String,
    pub publisher: String,
    /// The program file, when it can be told.
    pub path: Option<PathBuf>,
    pub scope: &'static str,
    /// "run", "runonce", "folder", "app", "task" or "service".
    pub source: &'static str,
    /// "runs at sign-in", "starts with Windows"…
    pub detail: String,
    pub enabled: bool,
    pub running: bool,
    pub needs_admin: bool,
    pub can_toggle: bool,
    pub can_remove: bool,
    #[serde(skip)]
    target: Target,
}

#[derive(Debug, Clone)]
enum Target {
    /// `approved` is (hive, StartupApproved subkey).
    Run { hive: Hive, key: &'static str, value: String, approved: Option<(Hive, &'static str)> },
    Shortcut { file: PathBuf, approved: (Hive, &'static str) },
    App { key: String },
    Task { path: String },
    Service { name: String },
}

/// Task Manager's rule: an odd first byte means switched off; no entry means on.
pub fn approved_enabled(bytes: Option<&[u8]>) -> bool {
    bytes.and_then(|b| b.first()).is_none_or(|first| first & 1 == 0)
}

/// The 12 bytes Task Manager writes: a flag, then when it was switched off.
pub fn approved_value(enabled: bool, now: u64) -> Vec<u8> {
    let mut out = vec![if enabled { 2 } else { 3 }, 0, 0, 0];
    out.extend_from_slice(&if enabled { 0u64 } else { now }.to_le_bytes());
    out
}

fn approved_state(hive: Hive, sub: &str, name: &str) -> bool {
    let bytes = reg::open(hive, &format!(r"{APPROVED}\{sub}")).and_then(|k| k.get_raw_value(name).ok()).map(|v| v.bytes.into_owned());
    approved_enabled(bytes.as_deref())
}

/// A program's publisher, and a friendlier name than its file's.
fn describe(program: &Path) -> (String, String) {
    (version_string(program, "CompanyName").unwrap_or_default(), version_string(program, "FileDescription").unwrap_or_default())
}

/// The program a command starts. `rundll32 x.dll,Entry` is about the DLL.
fn program_of(command: &str) -> Option<PathBuf> {
    let (program, arguments) = split_command(command);
    let file = Path::new(&program).file_name()?.to_string_lossy().to_lowercase();
    if matches!(file.as_str(), "rundll32.exe" | "rundll32") {
        let dll = arguments.trim().trim_start_matches('"').split(['"', ',']).next().unwrap_or("").to_string();
        if !dll.is_empty() {
            return Some(PathBuf::from(expand_env(&dll)));
        }
    }
    let path = PathBuf::from(&program);
    if path.is_absolute() {
        Some(path)
    } else {
        // "OneDrive.exe" on its own is found the way Windows would find it.
        toolshed_kit::pkg::on_path(&program).or(Some(path))
    }
}

fn run_items(items: &mut Vec<Item>) {
    let sources: [(Hive, &'static str, Option<(Hive, &'static str)>); 6] = [
        (Hive::User, RUN, Some((Hive::User, "Run"))),
        (Hive::User, RUN_ONCE, None),
        (Hive::Machine, RUN, Some((Hive::Machine, "Run"))),
        (Hive::Machine, RUN32, Some((Hive::Machine, "Run32"))),
        (Hive::Machine, RUN_ONCE, None),
        (Hive::Machine, RUN_ONCE32, None),
    ];
    for (hive, key, approved) in sources {
        for (value, _) in reg::values(hive, key) {
            let Some(command) = reg::get_string(hive, key, &value).filter(|c| !c.trim().is_empty()) else { continue };
            if value.is_empty() {
                continue;
            }
            let once = approved.is_none();
            let path = program_of(&command);
            let (publisher, _) = path.as_deref().map(describe).unwrap_or_default();
            let machine = hive == Hive::Machine;
            items.push(Item {
                id: format!("run|{}|{key}|{value}", if machine { "machine" } else { "user" }),
                name: value.clone(),
                command,
                publisher,
                path,
                scope: if machine { ALL } else { USER },
                source: if once { "runonce" } else { "run" },
                detail: if once { "runs once at the next sign-in" } else { "runs at sign-in" }.into(),
                enabled: approved.is_none_or(|(h, sub)| approved_state(h, sub, &value)),
                running: false,
                needs_admin: machine,
                can_toggle: !once,
                can_remove: true,
                target: Target::Run { hive, key, value, approved },
            });
        }
    }
}

/// The two Startup folders. `TOOLSHED_STARTUP_DIRS` (user;common) redirects them in tests.
fn startup_folders() -> [(Option<PathBuf>, Hive); 2] {
    if let Ok(dirs) = std::env::var("TOOLSHED_STARTUP_DIRS") {
        let mut parts = dirs.split(';').map(PathBuf::from);
        return [(parts.next(), Hive::User), (parts.next(), Hive::Machine)];
    }
    let tail = r"Microsoft\Windows\Start Menu\Programs\Startup";
    [
        (std::env::var_os("APPDATA").map(|v| PathBuf::from(v).join(tail)), Hive::User),
        (std::env::var_os("ProgramData").map(|v| PathBuf::from(v).join(tail)), Hive::Machine),
    ]
}

fn folder_items(items: &mut Vec<Item>) {
    for (folder, hive) in startup_folders() {
        let Some(folder) = folder else { continue };
        for entry in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
            let file = entry.path();
            let file_name = entry.file_name().to_string_lossy().into_owned();
            if file.is_dir() || file_name.eq_ignore_ascii_case("desktop.ini") {
                continue;
            }
            let (target, arguments) = if toolshed_kit::paths::extension(&file) == "lnk" { system::shortcut_target(&file).unwrap_or((file.clone(), String::new())) } else { (file.clone(), String::new()) };
            let (publisher, _) = describe(&target);
            let machine = hive == Hive::Machine;
            items.push(Item {
                id: format!("folder|{}|{file_name}", if machine { "machine" } else { "user" }),
                name: file.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| file_name.clone()),
                command: format!("{} {arguments}", target.display()).trim().to_string(),
                publisher,
                path: Some(target),
                scope: if machine { ALL } else { USER },
                source: "folder",
                detail: "in the Startup folder".into(),
                enabled: approved_state(hive, "StartupFolder", &file_name),
                running: false,
                needs_admin: machine,
                can_toggle: true,
                can_remove: true,
                target: Target::Shortcut { file, approved: (hive, "StartupFolder") },
            });
        }
    }
}

/// Store apps that asked to start at sign-in. State: 0 and 1 off, 2 on, 3 and 4 set by policy.
fn app_items(items: &mut Vec<Item>, names: &HashMap<String, system::PackagedApp>) {
    for family in reg::subkeys(Hive::User, APP_DATA) {
        let family_path = format!(r"{APP_DATA}\{family}");
        for task in reg::subkeys(Hive::User, &family_path) {
            let key = format!(r"{family_path}\{task}");
            let Some(state) = reg::get_dword(Hive::User, &key, "State") else { continue };
            let Some(app) = names.get(&family.to_lowercase()) else { continue };
            items.push(Item {
                id: format!("app|{family}|{task}"),
                name: app.name.clone(),
                command: task.clone(),
                publisher: app.publisher.clone(),
                path: app.folder.clone(),
                scope: USER,
                source: "app",
                detail: "Store app that starts at sign-in".into(),
                enabled: matches!(state, 2 | 4),
                running: false,
                needs_admin: false,
                can_toggle: state <= 2,
                can_remove: false,
                target: Target::App { key },
            });
        }
    }
}

mod tasks {
    use windows::core::{Interface, BSTR};
    use windows::Win32::Foundation::VARIANT_BOOL;
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
    use windows::Win32::System::TaskScheduler::{IExecAction, ITaskFolder, ITaskService, TaskScheduler, TASK_TRIGGER_BOOT, TASK_TRIGGER_LOGON, TASK_TRIGGER_TYPE2};
    use windows::Win32::System::Variant::VARIANT;

    pub struct Task {
        pub path: String,
        pub name: String,
        pub enabled: bool,
        pub at_boot: bool,
        pub program: String,
        pub arguments: String,
        pub author: String,
    }

    fn service() -> windows::core::Result<ITaskService> {
        crate::system::init_com();
        unsafe {
            let service: ITaskService = CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER)?;
            let none = VARIANT::default();
            service.Connect(&none, &none, &none, &none)?;
            Ok(service)
        }
    }

    unsafe fn walk(folder: &ITaskFolder, out: &mut Vec<Task>, depth: u32) {
        // 1 = include hidden tasks.
        if let Ok(tasks) = folder.GetTasks(1) {
            for i in 1..=tasks.Count().unwrap_or(0) {
                let one = || -> windows::core::Result<Option<Task>> {
                    let task = tasks.get_Item(&VARIANT::from(i))?;
                    let definition = task.Definition()?;
                    let triggers = definition.Triggers()?;
                    let mut count = 0;
                    triggers.Count(&mut count)?;
                    let (mut at_logon, mut at_boot) = (false, false);
                    for t in 1..=count {
                        let mut kind = TASK_TRIGGER_TYPE2::default();
                        triggers.get_Item(t)?.Type(&mut kind)?;
                        at_logon |= kind == TASK_TRIGGER_LOGON;
                        at_boot |= kind == TASK_TRIGGER_BOOT;
                    }
                    if !at_logon && !at_boot {
                        return Ok(None);
                    }
                    let actions = definition.Actions()?;
                    let mut action_count = 0;
                    actions.Count(&mut action_count)?;
                    let (mut program, mut arguments) = (BSTR::new(), BSTR::new());
                    for a in 1..=action_count {
                        if let Ok(exec) = actions.get_Item(a)?.cast::<IExecAction>() {
                            exec.Path(&mut program)?;
                            exec.Arguments(&mut arguments)?;
                            break;
                        }
                    }
                    let mut author = BSTR::new();
                    let _ = definition.RegistrationInfo().and_then(|r| r.Author(&mut author));
                    Ok(Some(Task {
                        path: task.Path()?.to_string(),
                        name: task.Name()?.to_string(),
                        enabled: task.Enabled()? != VARIANT_BOOL(0),
                        at_boot: !at_logon,
                        program: program.to_string(),
                        arguments: arguments.to_string(),
                        author: author.to_string(),
                    }))
                };
                if let Ok(Some(task)) = one() {
                    out.push(task);
                }
            }
        }
        if depth == 0 {
            return;
        }
        if let Ok(folders) = folder.GetFolders(0) {
            for i in 1..=folders.Count().unwrap_or(0) {
                if let Ok(inner) = folders.get_Item(&VARIANT::from(i)) {
                    // Windows' own tasks are left alone, as the Mac leaves com.apple.
                    if !inner.Path().is_ok_and(|p| p.to_string().eq_ignore_ascii_case(r"\Microsoft")) {
                        walk(&inner, out, depth - 1);
                    }
                }
            }
        }
    }

    pub fn list() -> Vec<Task> {
        let mut out = Vec::new();
        if let Ok(service) = service() {
            unsafe {
                if let Ok(root) = service.GetFolder(&BSTR::from("\\")) {
                    walk(&root, &mut out, 4);
                }
            }
        }
        out
    }

    pub fn set_enabled(path: &str, enabled: bool) -> windows::core::Result<()> {
        let service = service()?;
        unsafe {
            let (folder, name) = path.rsplit_once('\\').unwrap_or(("", path));
            let folder = service.GetFolder(&BSTR::from(if folder.is_empty() { "\\" } else { folder }))?;
            let tasks = folder.GetTasks(1)?;
            for i in 1..=tasks.Count()? {
                let task = tasks.get_Item(&VARIANT::from(i))?;
                if task.Name()?.to_string() == name {
                    return task.SetEnabled(VARIANT_BOOL(if enabled { -1 } else { 0 }));
                }
            }
            Err(windows::core::Error::from_hresult(windows::core::HRESULT(0x8007_0002_u32 as i32)))
        }
    }
}

fn task_items(items: &mut Vec<Item>) {
    for task in tasks::list() {
        let program = expand_env(task.program.trim().trim_matches('"'));
        let path = (!program.is_empty()).then(|| PathBuf::from(&program));
        let (publisher, _) = path.as_deref().map(describe).unwrap_or_default();
        items.push(Item {
            id: format!("task|{}", task.path),
            name: task.name,
            command: format!("{program} {}", task.arguments).trim().to_string(),
            publisher: if publisher.is_empty() && !task.author.starts_with('$') { task.author } else { publisher },
            path,
            scope: if task.at_boot { SYSTEM } else { ALL },
            source: "task",
            detail: if task.at_boot { "scheduled task, starts with Windows" } else { "scheduled task, runs at sign-in" }.into(),
            enabled: task.enabled,
            running: false,
            needs_admin: false, // tried first; asked for only if Windows refuses
            can_toggle: true,
            can_remove: false,
            target: Target::Task { path: task.path },
        });
    }
}

mod services {
    use crate::util::{pcwstr, wide};
    use windows::core::{PCWSTR, PWSTR};
    use windows::Win32::System::Services::{
        CloseServiceHandle, EnumServicesStatusExW, OpenSCManagerW, OpenServiceW, QueryServiceConfig2W, QueryServiceConfigW, ENUM_SERVICE_STATUS_PROCESSW, QUERY_SERVICE_CONFIGW,
        SC_ENUM_PROCESS_INFO, SC_HANDLE, SC_MANAGER_CONNECT, SC_MANAGER_ENUMERATE_SERVICE, SERVICE_CONFIG_DELAYED_AUTO_START_INFO, SERVICE_DELAYED_AUTO_START_INFO,
        SERVICE_QUERY_CONFIG, SERVICE_RUNNING, SERVICE_STATE_ALL, SERVICE_WIN32,
    };

    pub const AUTO: u32 = 2;
    pub const DISABLED: u32 = 4;

    pub struct Service {
        pub name: String,
        pub display: String,
        pub binary: String,
        pub start: u32,
        pub delayed: bool,
        pub running: bool,
    }

    struct Handle(SC_HANDLE);
    impl Drop for Handle {
        fn drop(&mut self) {
            unsafe {
                let _ = CloseServiceHandle(self.0);
            }
        }
    }

    pub fn list() -> Vec<Service> {
        let mut out = Vec::new();
        unsafe {
            let Ok(manager) = OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), SC_MANAGER_CONNECT | SC_MANAGER_ENUMERATE_SERVICE) else { return out };
            let manager = Handle(manager);
            let (mut needed, mut count, mut resume) = (0u32, 0u32, 0u32);
            let mut buffer = vec![0u64; 32 * 1024];
            loop {
                let bytes = std::slice::from_raw_parts_mut(buffer.as_mut_ptr().cast::<u8>(), buffer.len() * 8);
                let result = EnumServicesStatusExW(manager.0, SC_ENUM_PROCESS_INFO, SERVICE_WIN32, SERVICE_STATE_ALL, Some(bytes), &mut needed, &mut count, Some(&mut resume), PCWSTR::null());
                let entries = std::slice::from_raw_parts(buffer.as_ptr().cast::<ENUM_SERVICE_STATUS_PROCESSW>(), count as usize);
                for entry in entries {
                    let name = text(entry.lpServiceName);
                    let Some((binary, start, delayed)) = config(manager.0, &name) else { continue };
                    out.push(Service {
                        display: text(entry.lpDisplayName),
                        running: entry.ServiceStatusProcess.dwCurrentState == SERVICE_RUNNING,
                        name,
                        binary,
                        start,
                        delayed,
                    });
                }
                // Ok means that was the last page.
                if result.is_ok() || resume == 0 {
                    break;
                }
            }
        }
        out
    }

    unsafe fn text(value: PWSTR) -> String {
        if value.is_null() {
            return String::new();
        }
        value.to_string().unwrap_or_default()
    }

    unsafe fn config(manager: SC_HANDLE, name: &str) -> Option<(String, u32, bool)> {
        let wide_name = wide(name);
        let service = Handle(OpenServiceW(manager, pcwstr(&wide_name), SERVICE_QUERY_CONFIG).ok()?);
        let mut buffer = vec![0u64; 1024];
        let mut needed = 0u32;
        QueryServiceConfigW(service.0, Some(buffer.as_mut_ptr().cast::<QUERY_SERVICE_CONFIGW>()), 8192, &mut needed).ok()?;
        let info = &*buffer.as_ptr().cast::<QUERY_SERVICE_CONFIGW>();
        let binary = if info.lpBinaryPathName.is_null() { String::new() } else { info.lpBinaryPathName.to_string().unwrap_or_default() };
        let mut delayed = SERVICE_DELAYED_AUTO_START_INFO::default();
        let bytes = std::slice::from_raw_parts_mut((&mut delayed as *mut SERVICE_DELAYED_AUTO_START_INFO).cast::<u8>(), std::mem::size_of::<SERVICE_DELAYED_AUTO_START_INFO>());
        let _ = QueryServiceConfig2W(service.0, SERVICE_CONFIG_DELAYED_AUTO_START_INFO, Some(bytes), &mut needed);
        Some((binary, info.dwStartType.0, delayed.fDelayedAutostart.as_bool()))
    }
}

/// The start types of services switched off here, so "on" puts them back as they were.
fn saved_services() -> HashMap<String, String> {
    std::fs::read(data_dir().join("services.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn save_services(all: &HashMap<String, String>) -> Result<()> {
    write_atomic(&data_dir().join("services.json"), &serde_json::to_vec_pretty(all)?)
}

fn service_items(items: &mut Vec<Item>) {
    let saved = saved_services();
    let windows = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into()).to_lowercase();
    for service in services::list() {
        // Starts by itself, or was switched off from here.
        let ours = service.start == services::DISABLED && saved.contains_key(&service.name);
        if service.start != services::AUTO && !ours {
            continue;
        }
        let path = program_of(&service.binary);
        let (publisher, _) = path.as_deref().map(describe).unwrap_or_default();
        let lower = path.as_ref().map(|p| p.to_string_lossy().to_lowercase()).unwrap_or_default();
        // Windows' own services stay out, like the Mac's com.apple ones.
        if publisher.to_lowercase().starts_with("microsoft") && (lower.starts_with(&windows) || publisher.contains("Windows")) {
            continue;
        }
        if publisher.is_empty() && lower.starts_with(&windows) {
            continue;
        }
        items.push(Item {
            id: format!("service|{}", service.name),
            name: if service.display.is_empty() { service.name.clone() } else { service.display },
            command: service.binary,
            publisher,
            path,
            scope: SYSTEM,
            source: "service",
            detail: if service.delayed { "service, starts shortly after Windows" } else { "service, starts with Windows" }.into(),
            enabled: service.start == services::AUTO,
            running: service.running,
            needs_admin: true,
            can_toggle: true,
            can_remove: false,
            target: Target::Service { name: service.name },
        });
    }
}

/// Everything that starts with Windows, by name.
pub fn scan() -> Vec<Item> {
    system::init_com();
    let packaged: HashMap<String, system::PackagedApp> = system::packaged_apps().into_iter().map(|a| (a.family.to_lowercase(), a)).collect();
    let mut items = Vec::new();
    run_items(&mut items);
    folder_items(&mut items);
    app_items(&mut items, &packaged);
    if !reg::sandboxed() {
        task_items(&mut items);
        service_items(&mut items);
    }
    let running: HashSet<String> = system::running_programs().into_iter().collect();
    for item in &mut items {
        if item.source != "service" {
            item.running = item.path.as_ref().is_some_and(|p| running.contains(&p.to_string_lossy().to_lowercase()));
        }
    }
    items.sort_by_key(|i| i.name.to_lowercase());
    items
}

fn service_on_script(name: &str, delayed: bool) -> String {
    let quoted = reg::ps_quote(name);
    let start = if delayed { "delayed-auto" } else { "auto" };
    format!("& sc.exe config {quoted} start= {start} | Out-Null; if ($LASTEXITCODE) {{ throw 'sc' }}; Start-Service -Name {quoted} -ErrorAction SilentlyContinue")
}

fn service_off_script(name: &str) -> String {
    let quoted = reg::ps_quote(name);
    format!("Set-Service -Name {quoted} -StartupType Disabled; Stop-Service -Name {quoted} -Force -ErrorAction SilentlyContinue")
}

fn task_script(path: &str, enabled: bool) -> String {
    let (folder, name) = path.rsplit_once('\\').unwrap_or(("", path));
    let verb = if enabled { "Enable-ScheduledTask" } else { "Disable-ScheduledTask" };
    format!("{verb} -TaskPath {} -TaskName {} | Out-Null", reg::ps_quote(&format!(r"{folder}\")), reg::ps_quote(name))
}

fn set_service(ctx: &Ctx, name: &str, enabled: bool) -> Result<()> {
    let mut saved = saved_services();
    if enabled {
        let previous = saved.get(name).cloned().unwrap_or_else(|| "auto".into());
        reg::powershell_as_admin(ctx, &service_on_script(name, previous == "delayed"))?;
        saved.remove(name);
    } else {
        let delayed = services::list().iter().any(|s| s.name == name && s.delayed);
        reg::powershell_as_admin(ctx, &service_off_script(name))?;
        saved.insert(name.to_string(), if delayed { "delayed" } else { "auto" }.into());
    }
    save_services(&saved)
}

/// Switches one item on or off.
pub fn set_enabled(ctx: &Ctx, id: &str, enabled: bool) -> Result<()> {
    let Some(item) = scan().into_iter().find(|i| i.id == id) else { bail!("That item is no longer there.") };
    if !item.can_toggle {
        bail!("{} can't be switched off; it can only be removed.", item.name);
    }
    match &item.target {
        Target::Run { value, approved: Some((hive, sub)), .. } => reg::set(ctx, *hive, &format!(r"{APPROVED}\{sub}"), value, Data::Bytes(approved_value(enabled, now_filetime()))),
        Target::Run { .. } => bail!("{} runs once and can't be switched off.", item.name),
        Target::Shortcut { file, approved: (hive, sub) } => {
            let name = toolshed_kit::paths::name(file);
            reg::set(ctx, *hive, &format!(r"{APPROVED}\{sub}"), &name, Data::Bytes(approved_value(enabled, now_filetime())))
        }
        Target::App { key } => reg::set(ctx, Hive::User, key, "State", Data::Dword(if enabled { 2 } else { 1 })),
        Target::Task { path } => match tasks::set_enabled(path, enabled) {
            Ok(()) => Ok(()),
            // E_ACCESSDENIED
            Err(e) if e.code().0 as u32 == 0x8007_0005 => reg::powershell_as_admin(ctx, &task_script(path, enabled)),
            Err(e) => bail!("Couldn't change {}: {e}", item.name),
        },
        Target::Service { name } => set_service(ctx, name, enabled),
    }
}

/// Deletes a Run entry (noted in a backup file first) or moves a Startup shortcut to the Recycle Bin.
pub fn remove(ctx: &Ctx, id: &str) -> Result<()> {
    let Some(item) = scan().into_iter().find(|i| i.id == id) else { bail!("That item is no longer there.") };
    match &item.target {
        Target::Run { hive, key, value, approved } => {
            let backup = data_dir().join("removed startup items.json");
            let mut all: Vec<Value> = std::fs::read(&backup).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
            all.push(json!({ "hive": if *hive == Hive::User { "HKCU" } else { "HKLM" }, "key": key, "name": value, "command": item.command, "removed": crate::util::now_ms() }));
            write_atomic(&backup, &serde_json::to_vec_pretty(&all)?)?;
            reg::delete_value(ctx, *hive, key, value)?;
            if let Some((hive, sub)) = approved {
                // Leftover on/off state; harmless if it stays.
                if *hive == Hive::User {
                    let _ = reg::delete_value(ctx, *hive, &format!(r"{APPROVED}\{sub}"), value);
                }
            }
            Ok(())
        }
        Target::Shortcut { file, .. } => crate::util::recycle(file).map_err(|e| toolshed_kit::err!("Couldn't move {} to the Recycle Bin (it may need administrator rights): {e}", item.name)),
        _ => bail!("{} can only be switched off, not removed.", item.name),
    }
}

pub(crate) fn ui() -> Ui {
    CustomUi::new("login-items").ui()
}

pub(crate) fn call(ctx: &Ctx, action: &str, args: &Value) -> Result<Value> {
    let id = arg_str(args, "id");
    match action {
        "list" => {}
        // { id, enabled }
        "set" => set_enabled(ctx, id, arg_bool(args, "enabled", true))?,
        "remove" => remove(ctx, id)?,
        "open_settings" => {
            crate::util::open_uri("ms-settings:startupapps")?;
            return Ok(json!({ "ok": true }));
        }
        _ => bail!("Startup Apps has no action called {action}."),
    }
    Ok(json!({ "items": scan(), "groups": [USER, ALL, SYSTEM] }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn service_scripts() {
        assert_eq!(service_on_script("a b", true), "& sc.exe config 'a b' start= delayed-auto | Out-Null; if ($LASTEXITCODE) { throw 'sc' }; Start-Service -Name 'a b' -ErrorAction SilentlyContinue");
        assert_eq!(service_off_script("o'x"), "Set-Service -Name 'o''x' -StartupType Disabled; Stop-Service -Name 'o''x' -Force -ErrorAction SilentlyContinue");
        // A service that doesn't exist: nothing changes, and the failure shows in the exit code.
        let none = format!("ToolshedNoSuchService{}", std::process::id());
        assert!(!reg::run_unelevated(&service_on_script(&none, false)));
        assert!(!reg::run_unelevated(&service_off_script(&none)));
    }

    /// `TOOLSHED_TEST_TASK` names a scheduled task made for this test.
    #[test]
    #[ignore = "switches a real scheduled task"]
    fn task_scripts() {
        let path = std::env::var("TOOLSHED_TEST_TASK").expect("TOOLSHED_TEST_TASK");
        let enabled = || tasks::list().into_iter().find(|t| t.path == path).expect("the task").enabled;
        system::init_com();
        assert!(reg::run_unelevated(&task_script(&path, true)));
        assert!(enabled());
        assert!(reg::run_unelevated(&task_script(&path, false)));
        assert!(!enabled());
    }
}

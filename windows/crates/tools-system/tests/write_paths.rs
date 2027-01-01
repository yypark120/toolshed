//! Everything that writes the registry, against a scratch key that stands in for HKCU and HKLM.

mod common;
use common::{call, ok, scratch, Sandbox};
use toolshed_kit::{json, Value};
use toolshed_tools_system::testing;
use winreg::types::FromRegValue;

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved";
const ADVANCED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced";
const STORE: &str = r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore";
const UNINSTALL: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall";

fn item<'a>(list: &'a Value, name: &str) -> &'a Value {
    list["items"].as_array().unwrap().iter().find(|i| i["name"] == json!(name)).unwrap_or_else(|| panic!("no {name}"))
}

/// One test, because the sandbox is shared by the whole process.
#[test]
fn registry_writes_stay_in_the_sandbox_and_do_what_windows_expects() {
    let data = scratch("write-data");
    let startup = scratch("write-startup");
    std::fs::create_dir_all(startup.join("user")).unwrap();
    std::fs::create_dir_all(startup.join("common")).unwrap();
    std::env::set_var("TOOLSHED_DATA_DIR", &data);
    std::env::set_var("TOOLSHED_STARTUP_DIRS", format!("{};{}", startup.join("user").display(), startup.join("common").display()));
    let sandbox = Sandbox::new("write");

    startup_items(&sandbox, &startup);
    hidden_settings(&sandbox);
    permissions(&sandbox);
    uninstall(&sandbox);
}

fn startup_items(sandbox: &Sandbox, startup: &std::path::Path) {
    sandbox.key("HKCU", RUN).set_value("Acme Helper", &r#""C:\Program Files\Acme\helper.exe" --hidden"#).unwrap();
    sandbox.key("HKLM", RUN).set_value("Acme Updater", &r"C:\Acme\update.exe /silent").unwrap();
    sandbox.key("HKCU", r"Software\Microsoft\Windows\CurrentVersion\RunOnce").set_value("Finish setup", &"setup.exe").unwrap();
    std::fs::write(startup.join("user").join("notes.cmd"), "@echo off").unwrap();
    // Task Manager's format: an odd first byte is "off".
    let off = winreg::RegValue { bytes: vec![3, 0, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8].into(), vtype: winreg::enums::RegType::REG_BINARY };
    sandbox.key("HKLM", &format!(r"{APPROVED}\Run")).set_raw_value("Acme Updater", &off).unwrap();

    let list = ok("login-items", "list", json!({}));
    assert_eq!(list["items"].as_array().unwrap().len(), 4, "{list}");
    assert_eq!(item(&list, "Acme Helper")["enabled"], json!(true));
    assert_eq!(item(&list, "Acme Updater")["enabled"], json!(false));
    assert_eq!(item(&list, "Finish setup")["can_toggle"], json!(false));
    assert_eq!(item(&list, "notes")["source"], json!("folder"));

    let approved = |name: &str, sub: &str| sandbox.key("HKCU", &format!(r"{APPROVED}\{sub}")).get_raw_value(name).unwrap().bytes.into_owned();
    let list = ok("login-items", "set", json!({ "id": item(&list, "Acme Helper")["id"], "enabled": false }));
    assert_eq!(item(&list, "Acme Helper")["enabled"], json!(false));
    let bytes = approved("Acme Helper", "Run");
    assert_eq!((bytes.len(), bytes[0]), (12, 3));
    assert!(bytes[4..].iter().any(|b| *b != 0), "the time it was switched off");
    let list = ok("login-items", "set", json!({ "id": item(&list, "Acme Helper")["id"], "enabled": true }));
    assert_eq!(item(&list, "Acme Helper")["enabled"], json!(true));
    assert_eq!(approved("Acme Helper", "Run"), vec![2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    let list = ok("login-items", "set", json!({ "id": item(&list, "notes")["id"], "enabled": false }));
    assert_eq!(item(&list, "notes")["enabled"], json!(false));
    assert_eq!(approved("notes.cmd", "StartupFolder")[0], 3);
    assert!(call("login-items", "set", json!({ "id": item(&list, "Finish setup")["id"], "enabled": false })).is_err());

    // Removing notes the command down first, so it can be put back.
    let list = ok("login-items", "remove", json!({ "id": item(&list, "Acme Helper")["id"] }));
    assert_eq!(list["items"].as_array().unwrap().len(), 3);
    assert!(sandbox.key("HKCU", RUN).get_value::<String, _>("Acme Helper").is_err());
    let backup = std::fs::read_to_string(std::path::Path::new(&std::env::var("TOOLSHED_DATA_DIR").unwrap()).join("removed startup items.json")).unwrap();
    assert!(backup.contains("Acme Helper") && backup.contains("--hidden"));

    assert!(testing::approved_enabled(None) && testing::approved_enabled(Some(&[2])) && testing::approved_enabled(Some(&[6])));
    assert!(!testing::approved_enabled(Some(&[1])) && !testing::approved_enabled(Some(&[3])));
    assert_eq!(testing::approved_value(true, 99)[..4], [2, 0, 0, 0]);
}

fn hidden_settings(sandbox: &Sandbox) {
    let list = ok("hidden-settings", "list", json!({}));
    let settings = list["settings"].as_array().unwrap();
    // An empty registry is Windows' defaults.
    for s in settings {
        assert_eq!(s["on"], json!(s["id"] == json!("print_screen")), "{s}");
    }
    // Every switch can be turned on and back off, and reads back as set.
    for s in settings {
        let id = s["id"].as_str().unwrap();
        for on in [true, false, true, false] {
            let out = ok("hidden-settings", "set", json!({ "id": id, "on": on }));
            let now = out["settings"].as_array().unwrap().iter().find(|x| x["id"] == s["id"]).unwrap();
            assert_eq!(now["on"], json!(on), "{id} -> {on}");
        }
    }
    let advanced = sandbox.key("HKCU", ADVANCED);
    assert_eq!(advanced.get_value::<u32, _>("Hidden").unwrap(), 2);
    assert_eq!(advanced.get_value::<u32, _>("HideFileExt").unwrap(), 1);
    assert!(advanced.get_value::<u32, _>("LaunchTo").is_err(), "off removes the value");
    assert!(sandbox.key("HKLM", r"SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System").get_value::<u32, _>("VerboseStatus").is_err());

    let clsid = r"Software\Classes\CLSID\{86ca1aa0-34aa-4e8b-a509-50c905bae2a2}";
    let out = ok("hidden-settings", "set", json!({ "id": "classic_menu", "on": true }));
    assert_eq!(out["needs"], json!("explorer"));
    let default = sandbox.key("HKCU", &format!(r"{clsid}\InprocServer32")).get_raw_value("").unwrap();
    assert_eq!(String::from_reg_value(&default).unwrap(), "");
    ok("hidden-settings", "set", json!({ "id": "classic_menu", "on": false }));
    assert!(!sandbox.exists("HKCU", clsid));
    assert!(call("hidden-settings", "set", json!({ "id": "nope", "on": true })).is_err());
}

fn permissions(sandbox: &Sandbox) {
    let package = "Acme.Camera_8wekyb3d8bbwe";
    let desktop = r"C:#Acme#cam.exe";
    for capability in ["webcam", "microphone"] {
        let key = sandbox.key("HKCU", &format!(r"{STORE}\{capability}\{package}"));
        key.set_value("Value", &"Deny").unwrap();
        let key = sandbox.key("HKCU", &format!(r"{STORE}\{capability}\NonPackaged\{desktop}"));
        key.set_value("LastUsedTimeStart", &133_000_000_000_000_000u64).unwrap();
        key.set_value("LastUsedTimeStop", &133_000_000_100_000_000u64).unwrap();
    }
    let list = ok("reset-permissions", "list", json!({ "file": r"C:\Acme\cam.exe" }));
    let apps = list["apps"].as_array().unwrap();
    assert_eq!(apps.len(), 2, "{list}");
    assert_eq!(list["matched"], json!(desktop));
    let store = apps.iter().find(|a| a["packaged"] == json!(true)).unwrap();
    assert_eq!(store["grants"][0]["state"], json!("Deny"));
    let program = apps.iter().find(|a| a["packaged"] == json!(false)).unwrap();
    assert_eq!(program["path"], json!(r"C:\Acme\cam.exe"));
    assert!(program["grants"][0]["last_used"].as_u64().unwrap() > 1_600_000_000_000);

    assert_eq!(ok("reset-permissions", "reset", json!({ "app": desktop, "capability": "webcam" }))["removed"], json!(1));
    assert!(!sandbox.exists("HKCU", &format!(r"{STORE}\webcam\NonPackaged\{desktop}")));
    assert!(sandbox.exists("HKCU", &format!(r"{STORE}\microphone\NonPackaged\{desktop}")));
    assert_eq!(ok("reset-permissions", "reset", json!({ "app": package, "packaged": true }))["removed"], json!(2));
    assert!(!sandbox.exists("HKCU", &format!(r"{STORE}\webcam\{package}")));
    assert!(sandbox.exists("HKCU", &format!(r"{STORE}\webcam")), "the permission itself stays");
    assert!(call("reset-permissions", "reset", json!({ "app": "NonPackaged" })).is_err());
    assert!(call("reset-permissions", "reset", json!({ "app": package, "capability": "nope" })).is_err());
}

fn uninstall(sandbox: &Sandbox) {
    let files = scratch("write-uninstall");
    let install = files.join("Program Files").join("Acme Studio");
    let roaming = files.join("Roaming");
    let local = files.join("Local");
    let menu = files.join("Start Menu");
    for dir in [&install, &roaming.join("Acme Studio"), &roaming.join("Acme Studio Beta"), &local.join("Acme").join("Studio"), &local.join("Acme Studios"), &roaming.join("Acme Studio Player"), &menu] {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join("data.bin"), [0u8; 5000]).unwrap();
    }
    std::fs::write(menu.join("Acme Studio.lnk"), b"not a real shortcut").unwrap();

    let entry = |key: &str, name: &str, command: &str| {
        let k = sandbox.key("HKLM", &format!(r"{UNINSTALL}\{key}"));
        k.set_value("DisplayName", &name).unwrap();
        k.set_value("Publisher", &"Acme").unwrap();
        k.set_value("UninstallString", &command).unwrap();
        k
    };
    let studio = entry("AcmeStudio", "Acme Studio 4.2 (x64)", r#""C:\Acme\unins.exe" /all"#);
    studio.set_value("InstallLocation", &install.to_string_lossy().as_ref()).unwrap();
    studio.set_value("EstimatedSize", &2048u32).unwrap();
    entry("AcmePlayer", "Acme Studio Player", "player-uninstall.exe");
    entry("{11111111-2222-3333-4444-555555555555}", "Acme Runtime", "MsiExec.exe /I{11111111-2222-3333-4444-555555555555}").set_value("WindowsInstaller", &1u32).unwrap();
    entry("Hidden", "A component", "x.exe").set_value("SystemComponent", &1u32).unwrap();
    sandbox.key("HKCU", r"Software\Acme\Studio").set_value("theme", &"dark").unwrap();

    let list = ok("uninstall-app", "list", json!({ "file": install.join("studio.exe") }));
    let apps: Vec<&Value> = list["apps"].as_array().unwrap().iter().filter(|a| a["store"] == json!(false)).collect();
    assert_eq!(apps.len(), 3, "{apps:?}");
    assert_eq!(list["matched"], json!("machine|AcmeStudio"));
    assert_eq!(apps.iter().find(|a| a["id"] == json!("machine|AcmeStudio")).unwrap()["size"], json!(2048 * 1024));

    // The same matching, against temp folders instead of the real AppData.
    let msi = testing::App { id: "m".into(), name: "Acme Runtime".into(), msi: Some("{11111111-2222-3333-4444-555555555555}".into()), ..Default::default() };
    assert_eq!(testing::uninstall_command(&msi, false).unwrap(), ("msiexec.exe".to_string(), "/x {11111111-2222-3333-4444-555555555555}".to_string()));
    let studio = testing::App { id: "machine|AcmeStudio".into(), name: "Acme Studio 4.2 (x64)".into(), publisher: "Acme".into(), location: Some(install.clone()), command: r#""C:\Acme\unins.exe" /all"#.into(), ..Default::default() };
    assert_eq!(testing::uninstall_command(&studio, false).unwrap(), (r"C:\Acme\unins.exe".to_string(), "/all".to_string()));
    let player = testing::App { id: "p".into(), name: "Acme Studio Player".into(), ..Default::default() };
    let roots = testing::Roots { folders: vec![roaming.clone(), local.clone()], shortcuts: vec![menu.clone()], registry: true };
    let found = testing::find_leftovers(&studio, &roots, &[studio.clone(), player]);
    let names: Vec<(String, bool)> = found.iter().map(|l| (l.path.replace(&files.to_string_lossy().to_string(), "."), l.selected)).collect();
    println!("{names:#?}");
    let selected = |tail: &str| found.iter().find(|l| l.path.ends_with(tail)).map(|l| l.selected);
    assert_eq!(selected(r"Program Files\Acme Studio"), Some(true));
    assert_eq!(selected(r"Roaming\Acme Studio"), Some(true));
    assert_eq!(selected(r"Acme\Studio"), Some(true));
    assert_eq!(selected(r"Acme Studio Beta"), Some(false), "a longer name is listed but not ticked");
    assert_eq!(selected(r"Acme Studio Player"), None, "another installed program's data");
    assert_eq!(selected(r"Acme Studios"), None);
    assert_eq!(selected(r"Acme Studio.lnk"), Some(true));
    assert_eq!(selected(r"HKCU\Software\Acme\Studio"), Some(true));
    assert!(found.iter().find(|l| l.path.ends_with(r"Roaming\Acme Studio")).unwrap().size >= 5000);

    // Names too general to match anything by.
    let generic = testing::App { id: "g".into(), name: "Update".into(), ..Default::default() };
    assert!(testing::find_leftovers(&generic, &roots, &[]).is_empty());
    assert_eq!(testing::normalized("7-Zip 24.09 (x64 edition)"), "7 zip");
    assert_eq!(testing::normalized("Node.js"), "node.js");
    assert_eq!(testing::matching_app(&[studio], &install.join("bin").join("x.exe")), Some(0));
}

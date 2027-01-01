#![allow(dead_code)]
use std::path::PathBuf;
use toolshed_kit::{Ctx, ToolDef, Value};

pub fn tool(id: &str) -> ToolDef {
    toolshed_tools_system::tools().into_iter().find(|t| t.id == id).unwrap_or_else(|| panic!("no tool {id}"))
}

pub fn call(id: &str, action: &str, args: Value) -> toolshed_kit::Result<Value> {
    (tool(id).call.expect("call handler"))(&Ctx::silent(), action, &args)
}

pub fn ok(id: &str, action: &str, args: Value) -> Value {
    call(id, action, args).unwrap_or_else(|e| panic!("{id} {action}: {}", e.message))
}

/// A new empty folder under the system temp folder.
pub fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join("toolshed-system-tests").join(format!("{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Points both registry hives at a scratch key under HKCU, removed when dropped.
pub struct Sandbox(pub String);

impl Sandbox {
    pub fn new(name: &str) -> Sandbox {
        let path = format!(r"Software\ToolshedTest\{name}-{}", std::process::id());
        toolshed_tools_system::testing::set_sandbox(Some(&path));
        Sandbox(path)
    }

    /// The real key behind `HKCU\…` or `HKLM\…` inside the sandbox.
    pub fn key(&self, hive: &str, path: &str) -> winreg::RegKey {
        let root = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER);
        root.create_subkey(format!(r"{}\{hive}\{path}", self.0)).unwrap().0
    }

    pub fn exists(&self, hive: &str, path: &str) -> bool {
        let root = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER);
        root.open_subkey(format!(r"{}\{hive}\{path}", self.0)).is_ok()
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        toolshed_tools_system::testing::set_sandbox(None);
        let root = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER);
        let _ = root.delete_subkey_all(&self.0);
        // Only if nothing else is using it.
        let _ = root.delete_subkey(r"Software\ToolshedTest");
    }
}

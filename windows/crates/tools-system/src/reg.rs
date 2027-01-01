//! Registry access for the tools that read or change Windows settings, with one seam: a test can
//! point the whole of HKCU and HKLM at a scratch key, so writes are exercised without touching the
//! real settings.

use crate::util::{base64, is_elevated};
use std::io;
use std::sync::RwLock;
use toolshed_kit::{bail, shell, Ctx, Result, ToolError};
use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WRITE};
use winreg::types::FromRegValue;
use winreg::{RegKey, RegValue};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hive {
    /// HKEY_CURRENT_USER.
    User,
    /// HKEY_LOCAL_MACHINE (writing needs administrator rights).
    Machine,
}

static SANDBOX: RwLock<Option<String>> = RwLock::new(None);

/// Redirects both hives under `HKCU\<path>` (tests). `None` restores the real registry.
pub fn set_sandbox(path: Option<&str>) {
    *SANDBOX.write().unwrap_or_else(|e| e.into_inner()) = path.map(str::to_string);
}

pub fn sandboxed() -> bool {
    SANDBOX.read().unwrap_or_else(|e| e.into_inner()).is_some()
}

/// Where a key really lives.
pub fn resolve(hive: Hive, path: &str) -> (Hive, String) {
    match SANDBOX.read().unwrap_or_else(|e| e.into_inner()).as_ref() {
        Some(root) => (Hive::User, format!(r"{root}\{}\{path}", if hive == Hive::User { "HKCU" } else { "HKLM" })),
        None => (hive, path.to_string()),
    }
}

fn predef(hive: Hive) -> RegKey {
    RegKey::predef(if hive == Hive::User { HKEY_CURRENT_USER } else { HKEY_LOCAL_MACHINE })
}

/// Opens a key for reading; `None` if it isn't there.
pub fn open(hive: Hive, path: &str) -> Option<RegKey> {
    let (hive, path) = resolve(hive, path);
    predef(hive).open_subkey_with_flags(path, KEY_READ).ok()
}

pub fn exists(hive: Hive, path: &str) -> bool {
    open(hive, path).is_some()
}

pub fn subkeys(hive: Hive, path: &str) -> Vec<String> {
    open(hive, path).map(|k| k.enum_keys().flatten().collect()).unwrap_or_default()
}

pub fn values(hive: Hive, path: &str) -> Vec<(String, RegValue<'static>)> {
    open(hive, path).map(|k| k.enum_values().flatten().collect()).unwrap_or_default()
}

pub fn get<T: FromRegValue>(hive: Hive, path: &str, name: &str) -> Option<T> {
    open(hive, path)?.get_value(name).ok()
}

pub fn get_dword(hive: Hive, path: &str, name: &str) -> Option<u32> {
    get::<u32>(hive, path, name)
}

pub fn get_string(hive: Hive, path: &str, name: &str) -> Option<String> {
    get::<String>(hive, path, name)
}

/// A value to write.
#[derive(Debug, Clone)]
pub enum Data {
    Dword(u32),
    Text(String),
    Bytes(Vec<u8>),
}

impl Data {
    fn powershell(&self) -> (String, &'static str) {
        match self {
            Data::Dword(v) => (format!("([int]{})", *v as i32), "DWord"),
            Data::Text(s) => (ps_quote(s), "String"),
            Data::Bytes(b) => (format!("([byte[]]({}))", b.iter().map(u8::to_string).collect::<Vec<_>>().join(",")), "Binary"),
        }
    }
}

/// A single-quoted PowerShell literal.
pub fn ps_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

/// Runs a PowerShell script with administrator rights (Windows shows its UAC prompt). The script
/// goes base64-encoded, so no argument holds a space or a quote.
pub fn powershell_as_admin(ctx: &Ctx, script: &str) -> Result<()> {
    let arguments = admin_arguments(script);
    shell::run_as_admin(ctx, "powershell.exe", &arguments.each_ref().map(String::as_str))
}

/// What PowerShell is started with. The exit code says whether the script worked.
pub(crate) fn admin_arguments(script: &str) -> [String; 4] {
    let script = format!("$ErrorActionPreference='Stop'\ntry {{\n{script}\n}} catch {{ exit 1 }}\nexit 0");
    let utf16: Vec<u8> = script.encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
    ["-NoProfile".into(), "-NonInteractive".into(), "-EncodedCommand".into(), base64(&utf16)]
}

fn denied(e: &io::Error) -> bool {
    e.kind() == io::ErrorKind::PermissionDenied
}

fn write_direct(hive: Hive, path: &str, name: &str, data: &Data) -> io::Result<()> {
    let (hive, path) = resolve(hive, path);
    let (key, _) = predef(hive).create_subkey_with_flags(path, KEY_READ | KEY_WRITE)?;
    match data {
        Data::Dword(v) => key.set_value(name, v),
        Data::Text(s) => key.set_value(name, s),
        Data::Bytes(b) => key.set_raw_value(name, &RegValue { bytes: b.as_slice().into(), vtype: winreg::enums::RegType::REG_BINARY }),
    }
}

/// Writes a value, creating the key. Asks for administrator rights when Windows says no.
pub fn set(ctx: &Ctx, hive: Hive, path: &str, name: &str, data: Data) -> Result<()> {
    let direct = write_direct(hive, path, name, &data);
    or_elevate(direct, is_elevated(), "Couldn't write the setting", || powershell_as_admin(ctx, &set_script(hive, path, name, &data)))
}

/// What follows a direct write: when Windows said no, ask for administrator rights once.
fn or_elevate(direct: io::Result<()>, elevated: bool, failed: &str, elevate: impl FnOnce() -> Result<()>) -> Result<()> {
    match direct {
        Ok(()) => Ok(()),
        Err(e) if denied(&e) && !elevated => elevate(),
        Err(e) => bail!("{failed}: {e}"),
    }
}

/// Whether this user can write under a key without administrator rights. Nothing is changed: the
/// key, or the nearest one above it that exists, is only opened for writing. The Policies keys are
/// read-only for ordinary users on most PCs.
pub fn writable(hive: Hive, path: &str) -> bool {
    let (hive, path) = resolve(hive, path);
    let mut key = path.as_str();
    loop {
        match predef(hive).open_subkey_with_flags(key, KEY_WRITE) {
            Ok(_) => return true,
            Err(e) if e.kind() == io::ErrorKind::NotFound => match key.rsplit_once('\\') {
                Some((parent, _)) => key = parent,
                None => return true,
            },
            Err(_) => return false,
        }
    }
}

fn set_script(hive: Hive, path: &str, name: &str, data: &Data) -> String {
    let (value, kind) = data.powershell();
    let full = full_name(hive, path);
    format!("[Microsoft.Win32.Registry]::SetValue({}, {}, {value}, [Microsoft.Win32.RegistryValueKind]::{kind})", ps_quote(&full), ps_quote(name))
}

fn delete_script(hive: Hive, path: &str, name: &str) -> String {
    let full = full_name(hive, path);
    let (root, sub) = full.split_once('\\').unwrap_or((&full, ""));
    let root = match root {
        "HKEY_LOCAL_MACHINE" => "LocalMachine",
        "HKEY_USERS" => "Users",
        _ => "CurrentUser",
    };
    format!("$k = [Microsoft.Win32.Registry]::{root}.OpenSubKey({}, $true); if ($k) {{ $k.DeleteValue({}, $false) }}", ps_quote(sub), ps_quote(name))
}

fn full_name(hive: Hive, path: &str) -> String {
    match hive {
        // An elevated prompt can run as another account, so name this user's hive explicitly.
        Hive::User => match current_user_sid() {
            Some(sid) => format!(r"HKEY_USERS\{sid}\{path}"),
            None => format!(r"HKEY_CURRENT_USER\{path}"),
        },
        Hive::Machine => format!(r"HKEY_LOCAL_MACHINE\{path}"),
    }
}

fn current_user_sid() -> Option<String> {
    use windows::core::PWSTR;
    use windows::Win32::Foundation::{CloseHandle, LocalFree, HANDLE, HLOCAL};
    use windows::Win32::Security::Authorization::ConvertSidToStringSidW;
    use windows::Win32::Security::{GetTokenInformation, TokenUser, TOKEN_QUERY, TOKEN_USER};
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).ok()?;
        let mut buffer = vec![0u64; 64];
        let mut len = 0u32;
        let got = GetTokenInformation(token, TokenUser, Some(buffer.as_mut_ptr().cast()), 512, &mut len);
        let _ = CloseHandle(token);
        got.ok()?;
        let user = &*(buffer.as_ptr() as *const TOKEN_USER);
        let mut text = PWSTR::null();
        ConvertSidToStringSidW(user.User.Sid, &mut text).ok()?;
        let sid = text.to_string().ok();
        let _ = LocalFree(Some(HLOCAL(text.0.cast())));
        sid
    }
}

/// Removes a value; fine if it wasn't there.
pub fn delete_value(ctx: &Ctx, hive: Hive, path: &str, name: &str) -> Result<()> {
    let (real_hive, real_path) = resolve(hive, path);
    let direct = predef(real_hive).open_subkey_with_flags(&real_path, KEY_READ | KEY_WRITE).and_then(|k| k.delete_value(name));
    match direct {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        direct => or_elevate(direct, is_elevated(), "Couldn't remove the setting", || powershell_as_admin(ctx, &delete_script(hive, path, name))),
    }
}

/// Removes a key and everything under it; fine if it wasn't there. No elevation.
pub fn delete_tree(hive: Hive, path: &str) -> Result<()> {
    if path.trim_matches('\\').is_empty() {
        bail!("Refusing to delete a whole hive.");
    }
    let (hive, path) = resolve(hive, path);
    match predef(hive).delete_subkey_all(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => bail!("Couldn't remove the registry entry: {e}"),
    }
}

/// Creates a key (empty default value included when `default` is given).
pub fn create_with_default(hive: Hive, path: &str, default: &str) -> Result<()> {
    write_direct(hive, path, "", &Data::Text(default.to_string())).map_err(|e| ToolError::msg(format!("Couldn't write the setting: {e}")))
}

/// The scripts that would run with administrator rights, run here without them against values of
/// the test's own, so nothing asks for elevation.
#[cfg(test)]
pub(crate) fn run_unelevated(script: &str) -> bool {
    toolshed_kit::shell::command("powershell.exe").args(admin_arguments(script)).output().is_ok_and(|o| o.status.success())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn access_denied_asks_for_an_administrator_and_passes_a_refusal_on() {
        let denied = || Err(io::Error::from(io::ErrorKind::PermissionDenied));
        let mut asked = 0;
        let refused = or_elevate(denied(), false, "Couldn't write the setting", || {
            asked += 1;
            bail!("declined")
        });
        assert_eq!((asked, refused.unwrap_err().message.as_str()), (1, "declined"));
        assert!(or_elevate(denied(), false, "x", || Ok(())).is_ok());
        // Already an administrator, or another kind of failure: no prompt, and the error is said.
        let stuck = or_elevate(denied(), true, "Couldn't write the setting", || panic!("asked"));
        assert!(stuck.unwrap_err().message.starts_with("Couldn't write the setting: "));
        assert!(or_elevate(Err(io::Error::other("disk")), false, "x", || panic!("asked")).is_err());
        // Read-only checks of the real registry.
        assert!(writable(Hive::User, r"Software\ToolshedTest\not there"));
        assert_eq!(writable(Hive::Machine, r"SOFTWARE\Microsoft"), is_elevated());
    }

    #[test]
    fn the_elevated_registry_scripts_write_and_remove_a_value() {
        let path = format!(r"Software\ToolshedTest\admin script {}", std::process::id());
        let name = "it's a test";
        assert!(run_unelevated(&set_script(Hive::User, &path, name, &Data::Dword(u32::MAX))));
        assert_eq!(get_dword(Hive::User, &path, name), Some(u32::MAX));
        assert!(run_unelevated(&set_script(Hive::User, &path, name, &Data::Text("a 'b' $c".into()))));
        assert_eq!(get_string(Hive::User, &path, name).as_deref(), Some("a 'b' $c"));
        assert!(run_unelevated(&set_script(Hive::User, &path, name, &Data::Bytes(vec![3, 0, 255]))));
        assert_eq!(open(Hive::User, &path).unwrap().get_raw_value(name).unwrap().bytes.into_owned(), [3, 0, 255]);
        assert!(run_unelevated(&delete_script(Hive::User, &path, name)));
        assert!(open(Hive::User, &path).unwrap().get_raw_value(name).is_err());
        delete_tree(Hive::User, &path).unwrap();
        let _ = predef(Hive::User).delete_subkey(r"Software\ToolshedTest");
        assert!(set_script(Hive::Machine, r"SOFTWARE\X", "v", &Data::Dword(1)).contains(r"'HKEY_LOCAL_MACHINE\SOFTWARE\X'"));
        assert!(!run_unelevated("throw 'no'"), "a failure must show in the exit code");
    }
}

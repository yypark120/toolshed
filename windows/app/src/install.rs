//! `Toolshed.exe --unregister`: takes back what the app put outside its own folder. The
//! uninstaller runs it before it removes the files, so nothing is left pointing at a program
//! that is gone: the `toolshed://` link handler, the File Explorer menu and Send to entries,
//! launch at sign-in, and the `bin` folder on your PATH.

use crate::winsys;
use winreg::enums::HKEY_CURRENT_USER;
use winreg::RegKey;

pub fn unregister() {
    let _ = winsys::set_autostart(false);
    let _ = winsys::set_explorer_menu(false);
    let _ = winsys::set_command_line(false);
    // Only a link handler that points at this copy: another copy's registration stays.
    let classes = RegKey::predef(HKEY_CURRENT_USER).open_subkey(r"Software\Classes");
    let ours = std::env::current_exe().ok().map(|exe| exe.display().to_string().to_lowercase());
    if let (Ok(classes), Some(ours)) = (classes, ours) {
        let command: String = classes.open_subkey(r"toolshed\shell\open\command").and_then(|k| k.get_value("")).unwrap_or_default();
        if command.to_lowercase().contains(&ours) {
            if let Ok(writable) = RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags(r"Software\Classes", winreg::enums::KEY_WRITE) {
                let _ = writable.delete_subkey_all("toolshed");
            }
        }
    }
}

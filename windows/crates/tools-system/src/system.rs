//! Things several tools ask Windows about: running programs, shortcuts, packaged (Store) apps.

use crate::util::{from_wide, pcwstr, wide};
use std::path::{Path, PathBuf};
use windows::core::{Interface, PWSTR};
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, IPersistFile, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, STGM_READ};
use windows::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS};
use windows::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION};
use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};

/// COM on this thread, for tool calls (worker threads). Fine to call again.
pub fn init_com() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
}

/// The program file of a process, when Windows lets us ask.
pub fn process_path(pid: u32) -> Option<PathBuf> {
    unsafe {
        let handle: HANDLE = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buffer = [0u16; 1024];
        let mut len = buffer.len() as u32;
        let ok = QueryFullProcessImageNameW(handle, PROCESS_NAME_WIN32, PWSTR(buffer.as_mut_ptr()), &mut len).is_ok();
        let _ = CloseHandle(handle);
        ok.then(|| PathBuf::from(from_wide(&buffer[..len as usize])))
    }
}

/// Every running program we can see, as lowercase full paths.
pub fn running_programs() -> Vec<String> {
    let mut paths = Vec::new();
    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return paths };
        let mut entry = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(snapshot, &mut entry).is_ok();
        while more {
            if let Some(path) = process_path(entry.th32ProcessID) {
                paths.push(path.to_string_lossy().to_lowercase());
            }
            more = Process32NextW(snapshot, &mut entry).is_ok();
        }
        let _ = CloseHandle(snapshot);
    }
    paths
}

/// Where a `.lnk` shortcut points, with its arguments.
pub fn shortcut_target(link: &Path) -> Option<(PathBuf, String)> {
    init_com();
    unsafe {
        let shell: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        let file: IPersistFile = shell.cast().ok()?;
        let name = wide(link);
        file.Load(pcwstr(&name), STGM_READ).ok()?;
        let mut target = [0u16; 1024];
        shell.GetPath(&mut target, std::ptr::null_mut(), 0).ok()?;
        let mut arguments = [0u16; 2048];
        let _ = shell.GetArguments(&mut arguments);
        let target = from_wide(&target);
        (!target.is_empty()).then(|| (PathBuf::from(target), from_wide(&arguments)))
    }
}

/// An app installed as a package (from the Store, or an MSIX installer).
#[derive(Debug, Clone)]
pub struct PackagedApp {
    pub name: String,
    pub publisher: String,
    pub full_name: String,
    pub family: String,
    pub version: String,
    pub folder: Option<PathBuf>,
}

/// The current user's apps, leaving out frameworks and Windows' own system pieces.
pub fn packaged_apps() -> Vec<PackagedApp> {
    use windows::ApplicationModel::PackageSignatureKind;
    use windows::Management::Deployment::PackageManager;
    init_com();
    let list = || -> windows::core::Result<Vec<PackagedApp>> {
        let manager = PackageManager::new()?;
        let mut apps = Vec::new();
        for package in manager.FindPackagesByUserSecurityId(&windows::core::HSTRING::new())? {
            // One broken package mustn't hide the rest.
            let one = || -> windows::core::Result<Option<PackagedApp>> {
                if package.IsFramework()? || package.IsResourcePackage()? || package.IsBundle()? || package.SignatureKind()? == PackageSignatureKind::System {
                    return Ok(None);
                }
                let id = package.Id()?;
                let version = id.Version()?;
                let short = id.Name()?.to_string();
                let display = package.DisplayName().map(|s| s.to_string()).unwrap_or_default();
                Ok(Some(PackagedApp {
                    name: if display.is_empty() || display.starts_with("ms-resource:") { short } else { display },
                    publisher: package.PublisherDisplayName().map(|s| s.to_string()).unwrap_or_default(),
                    full_name: id.FullName()?.to_string(),
                    family: id.FamilyName()?.to_string(),
                    version: format!("{}.{}.{}.{}", version.Major, version.Minor, version.Build, version.Revision),
                    folder: package.InstalledPath().ok().map(|p| PathBuf::from(p.to_string())),
                }))
            };
            if let Ok(Some(app)) = one() {
                apps.push(app);
            }
        }
        Ok(apps)
    };
    list().unwrap_or_default()
}

/// Removes a packaged app for the current user (what Settings → Uninstall does).
pub fn remove_package(full_name: &str) -> toolshed_kit::Result<()> {
    use windows::Management::Deployment::PackageManager;
    init_com();
    let manager = PackageManager::new()?;
    let result = manager.RemovePackageAsync(&windows::core::HSTRING::from(full_name))?.get()?;
    let error = result.ErrorText()?.to_string();
    if error.is_empty() {
        Ok(())
    } else {
        Err(toolshed_kit::ToolError::msg(error))
    }
}

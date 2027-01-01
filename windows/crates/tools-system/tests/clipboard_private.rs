//! The clipboard listener, tested on a clipboard of its own: the test runs itself again on a new
//! window station (which has a separate clipboard), so nothing the person has copied is touched.
//! Alone in this file because it briefly changes the process's window station.

mod common;
use common::{ok, scratch};
use std::time::Duration;
use toolshed_kit::json;
use toolshed_tools_system::{clipboard, testing};
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, GENERIC_ALL, HANDLE, WAIT_OBJECT_0};
use windows::Win32::System::StationsAndDesktops::{
    CloseDesktop, CloseWindowStation, CreateDesktopW, CreateWindowStationW, GetProcessWindowStation, GetUserObjectInformationW, SetProcessWindowStation,
    DESKTOP_CONTROL_FLAGS, UOI_NAME,
};
use windows::Win32::System::Threading::{CreateProcessW, GetExitCodeProcess, TerminateProcess, WaitForSingleObject, PROCESS_CREATION_FLAGS, PROCESS_INFORMATION, STARTUPINFOW};

const CHILD: &str = "TOOLSHED_TEST_PRIVATE_CLIPBOARD";
const NAME: &str = "the_listener_records_copies_on_a_private_clipboard";

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

fn wait_for(what: impl Fn() -> bool) -> bool {
    (0..50).any(|_| {
        std::thread::sleep(Duration::from_millis(40));
        what()
    })
}

#[test]
fn the_listener_records_copies_on_a_private_clipboard() {
    if std::env::var_os(CHILD).is_some() {
        return child();
    }
    match run_on_private_station() {
        Ok(code) => assert_eq!(code, 0, "the run on the private window station failed"),
        Err(why) => println!("SKIP private clipboard: {why}"),
    }
}

fn child() {
    let data = scratch("clipboard-private");
    std::env::set_var("TOOLSHED_DATA_DIR", &data);
    clipboard::start();
    std::thread::sleep(Duration::from_millis(400));

    testing::write_clipboard("toolshed watcher check", false).unwrap();
    assert!(wait_for(|| clipboard::recent(50).iter().any(|c| c.text == "toolshed watcher check")), "the listener didn't record a copy");
    let first = clipboard::recent(1)[0].id.clone();

    // Marked the way password managers mark theirs.
    testing::write_clipboard("toolshed secret check", true).unwrap();
    assert_eq!(testing::read_clipboard(), None);
    std::thread::sleep(Duration::from_millis(500));
    assert!(clipboard::recent(50).iter().all(|c| c.text != "toolshed secret check"));

    assert!(clipboard::copy(&first));
    // The listener opens the clipboard when it sees the change, so a read straight after can find it busy.
    assert!(wait_for(|| testing::read_clipboard().as_deref() == Some("toolshed watcher check")), "the entry didn't come back on the clipboard");
    assert_eq!(ok("clipboard-history", "list", json!({}))["watching"], json!(true));
    println!("private clipboard: listener, secret skip and copy back all passed");
    let _ = std::fs::remove_dir_all(data);
}

/// Runs this test again with its own window station and desktop. Returns the child's exit code.
fn run_on_private_station() -> Result<u32, String> {
    unsafe {
        let original = GetProcessWindowStation().map_err(|e| e.to_string())?;
        // No name: Windows picks one (only administrators may choose).
        let station = CreateWindowStationW(PCWSTR::null(), 0, GENERIC_ALL.0, None).map_err(|e| format!("no window station: {e}"))?;
        let mut name = [0u16; 128];
        let named = GetUserObjectInformationW(HANDLE(station.0), UOI_NAME, Some(name.as_mut_ptr().cast()), 256, None);
        SetProcessWindowStation(station).map_err(|e| format!("couldn't switch to it: {e}"))?;
        let desktop_name = wide("toolshed-test");
        let desktop = CreateDesktopW(PCWSTR(desktop_name.as_ptr()), PCWSTR::null(), None, DESKTOP_CONTROL_FLAGS(0), GENERIC_ALL.0, None);
        SetProcessWindowStation(original).map_err(|e| e.to_string())?;
        named.map_err(|e| e.to_string())?;
        let desktop = desktop.map_err(|e| format!("no desktop: {e}"))?;

        let station_name = String::from_utf16_lossy(&name[..name.iter().position(|c| *c == 0).unwrap_or(0)]);
        let mut place = wide(&format!("{station_name}\\toolshed-test"));
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let mut command = wide(&format!("\"{}\" {NAME} --exact --nocapture", exe.display()));
        std::env::set_var(CHILD, "1");
        let startup = STARTUPINFOW { cb: std::mem::size_of::<STARTUPINFOW>() as u32, lpDesktop: PWSTR(place.as_mut_ptr()), ..Default::default() };
        let mut process = PROCESS_INFORMATION::default();
        let started = CreateProcessW(PCWSTR::null(), Some(PWSTR(command.as_mut_ptr())), None, None, true, PROCESS_CREATION_FLAGS(0), None, PCWSTR::null(), &startup, &mut process);
        std::env::remove_var(CHILD);
        let result = started.map_err(|e| format!("couldn't start the run: {e}")).map(|()| {
            let mut code = 1;
            if WaitForSingleObject(process.hProcess, 30_000) == WAIT_OBJECT_0 {
                let _ = GetExitCodeProcess(process.hProcess, &mut code);
            } else {
                let _ = TerminateProcess(process.hProcess, 1);
            }
            let _ = CloseHandle(process.hThread);
            let _ = CloseHandle(process.hProcess);
            code
        });
        let _ = CloseDesktop(desktop);
        let _ = CloseWindowStation(station);
        result
    }
}

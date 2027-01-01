//! The Windows category: the Mac app's "Mac" tools, rebuilt on Windows APIs.
//!
//! Besides [`tools`], the app's tray menu and startup use [`background`], [`clipboard`] and
//! [`keep_awake`].

mod battery;
pub mod clipboard;
mod disk_speed;
mod displays;
mod eject;
mod input;
pub mod keep_awake;
mod login_items;
mod permissions;
mod reg;
mod speed_test;
mod storage;
mod system;
mod tweaks;
mod unblock;
mod uninstall;
mod util;
mod wifi;

use toolshed_kit::ToolDef;

/// What runs for as long as Toolshed does.
pub mod background {
    /// Starts clipboard watching and any helper the user left switched on (reverse scrolling).
    /// Returns at once: the work happens on its own threads. Call it once at launch.
    pub fn start() {
        crate::clipboard::start();
        crate::input::restore_reversing();
    }
}

/// The pieces the integration tests drive directly. Not for the app.
#[doc(hidden)]
pub mod testing {
    pub use crate::battery::{describe as describe_battery, health as battery_health, Battery};
    pub use crate::disk_speed::{drives, measure as measure_disk};
    pub use crate::input::{from_touchpad, lock as lock_input, locked_for, mouse_parameters, reverse_running, set_mouse_parameters, unlock as unlock_input};
    pub use crate::login_items::{approved_enabled, approved_value};
    pub use crate::reg::set_sandbox;
    pub use crate::system::remove_package;
    pub use crate::speed_test::{run as run_speed_test, Measurement, SERVER as SPEED_SERVER};
    pub use crate::unblock::is_blocked;
    pub use crate::uninstall::{find_leftovers, matching_app, normalized, uninstall_command, App, Leftover, Roots};
    pub use crate::wifi::{escape as wifi_escape, parse_profile, qr_png, qr_text, Profile};

    /// Records a clip as if it had just been copied.
    pub fn record_clip(text: &str) -> bool {
        crate::clipboard::record(text)
    }
    /// The clipboard's text as the watcher sees it (`None` for copies marked private).
    pub fn read_clipboard() -> Option<String> {
        crate::clipboard::read_clipboard_text()
    }
    pub fn write_clipboard(text: &str, secret: bool) -> toolshed_kit::Result<()> {
        crate::clipboard::set_clipboard_text(text, secret)
    }
    pub fn power_state() -> u32 {
        crate::keep_awake::system_execution_state()
    }
}

/// Every tool this crate implements, by catalog id.
pub fn tools() -> Vec<ToolDef> {
    vec![
        ToolDef::new("speed-test", speed_test::ui).call(speed_test::call),
        ToolDef::new("clipboard-history", clipboard::ui).call(clipboard::call),
        ToolDef::new("storage-explorer", storage::ui).call(storage::call),
        ToolDef::new("wifi-password", wifi::ui).call(wifi::call),
        ToolDef::new("disk-speed", disk_speed::ui).call(disk_speed::call),
        ToolDef::new("battery-health", battery::ui).call(battery::call),
        ToolDef::new("keep-awake", keep_awake::ui).call(keep_awake::call),
        ToolDef::new("uninstall-app", uninstall::ui).call(uninstall::call),
        ToolDef::new("clean-keyboard", input::keyboard_ui).call(input::keyboard_call),
        ToolDef::new("eject-disks", eject::ui).call(eject::call),
        ToolDef::new("fix-damaged-app", unblock::ui).each(unblock::each),
        ToolDef::new("reset-permissions", permissions::ui).call(permissions::call),
        ToolDef::new("hidden-settings", tweaks::ui).call(tweaks::call),
        ToolDef::new("display-control", displays::ui).call(displays::call),
        ToolDef::new("mouse-fixes", input::mouse_ui).call(input::mouse_call),
        ToolDef::new("login-items", login_items::ui).call(login_items::call),
    ]
}

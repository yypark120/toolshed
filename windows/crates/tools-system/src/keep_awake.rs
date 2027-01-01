//! Keep Awake: a Windows power request (what `powercfg /requests` lists), the counterpart of the
//! Mac's IOPMAssertion. The request belongs to the process, so it ends when Toolshed quits.

use crate::util::{arg_bool, arg_u64, now_ms, wide};
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};
use toolshed_kit::{bail, json, Ctx, CustomUi, Result, Ui, Value};
use windows::core::PWSTR;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Power::{PowerClearRequest, PowerCreateRequest, PowerRequestDisplayRequired, PowerRequestSystemRequired, PowerSetRequest};
use windows::Win32::System::Threading::{POWER_REQUEST_CONTEXT_SIMPLE_STRING, REASON_CONTEXT, REASON_CONTEXT_0};

/// The Mac's choices: 15 min, 1 hour, 2 hours, 8 hours, until stopped.
pub const DURATIONS: [(&str, Option<u64>); 5] =
    [("15 min", Some(900)), ("1 hour", Some(3600)), ("2 hours", Some(7200)), ("8 hours", Some(28800)), ("Until I stop it", None)];

struct State {
    /// The power request handle while on.
    request: Option<isize>,
    display: bool,
    deadline: Option<Instant>,
    /// Wall-clock end, for "Until 3:40 PM".
    until_ms: Option<u64>,
    /// Changes on every start and stop, so an old timer can tell it has been replaced.
    generation: u64,
}

static STATE: Mutex<State> = Mutex::new(State { request: None, display: true, deadline: None, until_ms: None, generation: 0 });
static CHANGED: Condvar = Condvar::new();

fn lock() -> std::sync::MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Keeps the PC and the display awake, for `seconds` or until [`stop`].
pub fn start(seconds: Option<u64>) {
    let _ = start_with(seconds, true);
}

/// `display: false` lets the screen turn off while the PC itself stays awake.
pub fn start_with(seconds: Option<u64>, display: bool) -> Result<()> {
    let mut state = lock();
    release(&mut state);

    let mut reason = wide("Toolshed Keep Awake");
    let context = REASON_CONTEXT {
        Version: 0, // POWER_REQUEST_CONTEXT_VERSION
        Flags: POWER_REQUEST_CONTEXT_SIMPLE_STRING,
        Reason: REASON_CONTEXT_0 { SimpleReasonString: PWSTR(reason.as_mut_ptr()) },
    };
    let handle = unsafe { PowerCreateRequest(&context) }.map_err(|e| toolshed_kit::err!("Windows refused the keep-awake request: {e}"))?;
    let ok = unsafe {
        let system = PowerSetRequest(handle, PowerRequestSystemRequired).is_ok();
        let screen = !display || PowerSetRequest(handle, PowerRequestDisplayRequired).is_ok();
        system && screen
    };
    if !ok {
        unsafe {
            let _ = CloseHandle(handle);
        }
        bail!("Windows refused the keep-awake request.");
    }

    state.request = Some(handle.0 as isize);
    state.display = display;
    state.generation += 1;
    state.deadline = seconds.map(|s| Instant::now() + Duration::from_secs(s));
    state.until_ms = seconds.map(|s| now_ms() + s * 1000);
    CHANGED.notify_all();

    if let Some(deadline) = state.deadline {
        let generation = state.generation;
        drop(state);
        let spawned = std::thread::Builder::new().name("toolshed-keep-awake".into()).spawn(move || {
            let mut state = lock();
            loop {
                if state.generation != generation {
                    return; // stopped or restarted
                }
                let now = Instant::now();
                if now >= deadline {
                    release(&mut state);
                    CHANGED.notify_all();
                    return;
                }
                state = CHANGED.wait_timeout(state, deadline - now).unwrap_or_else(|e| e.into_inner()).0;
            }
        });
        if spawned.is_err() {
            // Without its timer it would stay on forever; better not on at all.
            stop();
            bail!("Couldn't start the keep-awake timer.");
        }
    }
    Ok(())
}

pub fn stop() {
    let mut state = lock();
    release(&mut state);
    CHANGED.notify_all();
}

fn release(state: &mut State) {
    if let Some(raw) = state.request.take() {
        let handle = HANDLE(raw as *mut _);
        unsafe {
            let _ = PowerClearRequest(handle, PowerRequestSystemRequired);
            if state.display {
                let _ = PowerClearRequest(handle, PowerRequestDisplayRequired);
            }
            let _ = CloseHandle(handle);
        }
    }
    state.deadline = None;
    state.until_ms = None;
    state.generation += 1;
}

pub fn is_on() -> bool {
    lock().request.is_some()
}

/// Seconds left; `None` when off or on with no end time.
pub fn remaining() -> Option<u64> {
    let state = lock();
    state.request?;
    state.deadline.map(|d| d.saturating_duration_since(Instant::now()).as_secs())
}

/// What Windows as a whole is being asked to keep on right now: bit 0 the system, bit 1 the display.
/// Other programs' requests show up here too.
pub fn system_execution_state() -> u32 {
    use windows::Win32::System::Power::{CallNtPowerInformation, SystemExecutionState};
    let mut flags = 0u32;
    unsafe {
        let _ = CallNtPowerInformation(SystemExecutionState, None, 0, Some((&mut flags as *mut u32).cast()), 4);
    }
    flags
}

fn status() -> Value {
    let state = lock();
    let on = state.request.is_some();
    json!({
        "on": on,
        "display": state.display,
        "remaining": if on { state.deadline.map(|d| d.saturating_duration_since(Instant::now()).as_secs()) } else { None },
        "until": if on { state.until_ms } else { None },
        "durations": DURATIONS.iter().map(|(label, seconds)| json!({ "label": label, "seconds": seconds })).collect::<Vec<_>>(),
    })
}

pub(crate) fn ui() -> Ui {
    CustomUi::new("keep-awake").ui()
}

pub(crate) fn call(_ctx: &Ctx, action: &str, args: &Value) -> Result<Value> {
    match action {
        "status" => {}
        "start" => {
            // A missing or zero `seconds` means until stopped.
            let seconds = arg_u64(args, "seconds").filter(|s| *s > 0).map(|s| s.min(7 * 24 * 3600));
            start_with(seconds, arg_bool(args, "display", true))?;
        }
        "stop" => stop(),
        _ => bail!("Keep Awake has no action called {action}."),
    }
    Ok(status())
}

//! Clean Keyboard and Mouse Fixes: Windows low-level input hooks, each on its own thread with its
//! own message loop. Windows removes a hook when its process ends, so a crash can't leave the
//! keyboard locked; the lock also carries its own deadline on the hook thread, so it opens even if
//! the rest of the app hangs.

use crate::util::{arg_bool, arg_u64, setting_bool, set_setting_bool};
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, AtomicU64, Ordering};
use std::sync::{mpsc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use toolshed_kit::{bail, json, Ctx, CustomUi, Result, Ui, Value};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_HWHEEL, MOUSEEVENTF_WHEEL, MOUSEINPUT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetCursorPos, GetMessageW, GetWindowThreadProcessId, KillTimer, PeekMessageW,
    PostThreadMessageW, RegisterClassW, SetTimer, SetWindowsHookExW, TranslateMessage, UnhookWindowsHookEx, WindowFromPoint, HC_ACTION, HHOOK, HWND_MESSAGE,
    KBDLLHOOKSTRUCT, MSG, MSLLHOOKSTRUCT, PM_NOREMOVE, WH_KEYBOARD_LL, WH_MOUSE_LL, WINDOW_EX_STYLE, WINDOW_STYLE, WM_INPUT, WM_KEYUP, WM_MOUSEHWHEEL, WM_MOUSEWHEEL,
    WM_QUIT, WM_SYSKEYUP, WM_TIMER, WNDCLASSW,
};

// MARK: Hook threads

struct HookThread {
    thread_id: u32,
    handle: std::thread::JoinHandle<()>,
}

impl HookThread {
    /// Starts a thread that runs `setup`, then a message loop until told to stop or `length` runs
    /// out. `setup` returns what to undo.
    fn start<S, T>(name: &str, length: Option<Duration>, setup: S, finished: impl FnOnce() + Send + 'static) -> Result<HookThread>
    where
        S: FnOnce() -> std::result::Result<T, String> + Send + 'static,
        T: 'static,
    {
        let (ready, started) = mpsc::channel::<std::result::Result<u32, String>>();
        let handle = std::thread::Builder::new().name(name.into()).spawn(move || {
            let mut msg = MSG::default();
            // Make the message queue exist before anyone can post to it.
            unsafe {
                let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
            }
            let installed = match setup() {
                Ok(installed) => installed,
                Err(e) => {
                    let _ = ready.send(Err(e));
                    return;
                }
            };
            let deadline = length.map(|l| Instant::now() + l);
            // Only a lock needs waking to check its deadline.
            let timer = if length.is_some() { unsafe { SetTimer(None, 0, 200, None) } } else { 0 };
            let _ = ready.send(Ok(unsafe { GetCurrentThreadId() }));
            // GetMessageW also runs the hook callbacks: they're delivered while it waits.
            while unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 > 0 {
                if msg.message == WM_TIMER && deadline.is_some_and(|d| Instant::now() >= d) {
                    break;
                }
                unsafe {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
            unsafe {
                if timer != 0 {
                    let _ = KillTimer(None, timer);
                }
            }
            drop(installed);
            finished();
        })?;
        match started.recv_timeout(Duration::from_secs(5)) {
            Ok(Ok(thread_id)) => Ok(HookThread { thread_id, handle }),
            Ok(Err(e)) => bail!("{e}"),
            Err(_) => bail!("Windows didn't start the input hook."),
        }
    }

    fn stop(self) {
        // A thread that has already ended may have passed its id to another.
        if !self.handle.is_finished() {
            unsafe {
                let _ = PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0));
            }
        }
        let _ = self.handle.join();
    }
}

/// An installed hook, removed when dropped.
struct Hook(HHOOK);

impl Drop for Hook {
    fn drop(&mut self) {
        unsafe {
            let _ = UnhookWindowsHookEx(self.0);
        }
    }
}

fn module() -> Option<HINSTANCE> {
    unsafe { GetModuleHandleW(None) }.ok().map(Into::into)
}

// MARK: Clean Keyboard

/// Keys already held when the lock began: their release must get through, or Windows thinks they
/// are still down afterwards.
static HELD: [AtomicU64; 4] = [AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0)];

/// Whether a key event passes the lock. Only the release of a key that was already down does.
pub(crate) fn passes(held: &[AtomicU64; 4], vk: u32, is_release: bool) -> bool {
    let (word, bit) = ((vk as usize / 64) & 3, 1u64 << (vk % 64));
    is_release && held[word].fetch_and(!bit, Ordering::Relaxed) & bit != 0
}

unsafe extern "system" fn block_keys(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let event = &*(lparam.0 as *const KBDLLHOOKSTRUCT);
        let release = matches!(wparam.0 as u32, WM_KEYUP | WM_SYSKEYUP);
        if !passes(&HELD, event.vkCode, release) {
            return LRESULT(1); // swallow
        }
    }
    CallNextHookEx(None, code, wparam, lparam)
}

unsafe extern "system" fn block_mouse(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        return LRESULT(1);
    }
    CallNextHookEx(None, code, wparam, lparam)
}

struct Lock {
    thread: Option<HookThread>,
    until: Option<Instant>,
    pointer: bool,
    generation: u64,
}

static LOCK: Mutex<Lock> = Mutex::new(Lock { thread: None, until: None, pointer: false, generation: 0 });

fn lock_state() -> MutexGuard<'static, Lock> {
    LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

/// Blocks the keyboard (and the pointer) for `seconds`. `install: false` runs the timer without
/// hooks, for tests.
pub fn lock(seconds: u64, pointer: bool, install: bool) -> Result<()> {
    unlock();
    let seconds = seconds.clamp(1, 600);
    let length = Duration::from_secs(seconds);
    if install {
        for word in &HELD {
            word.store(0, Ordering::Relaxed);
        }
        for vk in 8..=255u32 {
            if unsafe { GetAsyncKeyState(vk as i32) } < 0 {
                HELD[vk as usize / 64].fetch_or(1 << (vk % 64), Ordering::Relaxed);
            }
        }
    }
    let mut state = lock_state();
    state.generation += 1;
    let generation = state.generation;
    let thread = HookThread::start(
        "toolshed-input-lock",
        Some(length),
        move || {
            if !install {
                return Ok(Vec::new());
            }
            let failed = |_| "Windows wouldn't lock the keyboard.".to_string();
            let mut hooks = vec![Hook(unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(block_keys), module(), 0) }.map_err(failed)?)];
            if pointer {
                hooks.push(Hook(unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(block_mouse), module(), 0) }.map_err(failed)?));
            }
            Ok(hooks)
        },
        move || {
            // Timed out: clear the state, unless a newer lock has replaced this one.
            if let Ok(mut state) = LOCK.try_lock() {
                if state.generation == generation {
                    state.until = None;
                }
            }
        },
    )?;
    state.thread = Some(thread);
    state.until = Some(Instant::now() + length);
    state.pointer = pointer;
    Ok(())
}

pub fn unlock() {
    let thread = {
        let mut state = lock_state();
        state.generation += 1;
        state.until = None;
        state.thread.take()
    };
    if let Some(thread) = thread {
        thread.stop();
    }
}

/// Seconds left while locked.
pub fn locked_for() -> Option<u64> {
    let state = lock_state();
    let until = state.until?;
    let left = until.checked_duration_since(Instant::now())?;
    Some(left.as_secs_f64().ceil() as u64)
}

fn lock_status() -> Value {
    let left = locked_for();
    let pointer = lock_state().pointer;
    json!({ "locked": left.is_some(), "remaining": left, "pointer": left.is_some() && pointer, "durations": [15, 30, 60, 120], "default_seconds": 30 })
}

pub(crate) fn keyboard_ui() -> Ui {
    CustomUi::new("clean-keyboard").ui()
}

pub(crate) fn keyboard_call(ctx: &Ctx, action: &str, args: &Value) -> Result<Value> {
    match action {
        "status" => {}
        // { seconds?, pointer? }. Streams "tick" until it unlocks.
        "lock" => {
            lock(arg_u64(args, "seconds").unwrap_or(30), arg_bool(args, "pointer", false), true)?;
            while let Some(left) = locked_for() {
                ctx.emit("tick", json!({ "remaining": left }));
                if ctx.is_cancelled() {
                    unlock();
                    break;
                }
                std::thread::sleep(Duration::from_millis(200));
            }
            unlock();
        }
        "unlock" => unlock(),
        _ => bail!("Clean Keyboard has no action called {action}."),
    }
    Ok(lock_status())
}

// MARK: Reverse mouse wheel

/// Marks the events we send, so we never reverse our own.
const OURS: usize = 0x746F_6F6C;
const LLMHF_INJECTED: u32 = 1;
/// Wheel events closer together than this are one scroll, from one device.
const BURST_MS: u64 = 150;
/// How recently a touchpad must have been touched for a new scroll to count as its gesture.
const TOUCH_MS: u64 = 250;

static LAST_TOUCH: AtomicU64 = AtomicU64::new(0);
static LAST_WHEEL: AtomicU64 = AtomicU64::new(0);
static BURST_IS_TOUCHPAD: AtomicBool = AtomicBool::new(false);
static ELEVATED_PID: AtomicU32 = AtomicU32::new(0);
static ELEVATED: AtomicIsize = AtomicIsize::new(-1);

fn ticks() -> u64 {
    unsafe { windows::Win32::System::SystemInformation::GetTickCount64() }
}

/// Whether a wheel event at `now` belongs to a touchpad gesture. A scroll keeps its source until
/// there is a pause, which covers the coasting after fingers lift.
pub fn from_touchpad(now: u64, last_wheel: u64, last_touch: u64, burst_was_touchpad: bool) -> bool {
    if now.saturating_sub(last_wheel) < BURST_MS {
        burst_was_touchpad
    } else {
        last_touch != 0 && now.saturating_sub(last_touch) < TOUCH_MS
    }
}

/// Input sent to a program running as administrator is silently dropped, so its scrolling must
/// be left as it is.
unsafe fn target_is_elevated() -> bool {
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY};
    use windows::Win32::System::Threading::{OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION};
    let mut point = Default::default();
    if GetCursorPos(&mut point).is_err() {
        return false;
    }
    let mut pid = 0u32;
    GetWindowThreadProcessId(WindowFromPoint(point), Some(&mut pid));
    if pid == 0 {
        return false;
    }
    if ELEVATED_PID.load(Ordering::Relaxed) == pid {
        return ELEVATED.load(Ordering::Relaxed) == 1;
    }
    let mut elevated = (|| {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut token = HANDLE::default();
        let opened = OpenProcessToken(process, TOKEN_QUERY, &mut token);
        let _ = CloseHandle(process);
        // Not even allowed to look: it outranks us.
        if opened.is_err() {
            return Some(true);
        }
        let mut elevation = TOKEN_ELEVATION::default();
        let mut len = 0u32;
        let got = GetTokenInformation(token, TokenElevation, Some((&mut elevation as *mut TOKEN_ELEVATION).cast()), std::mem::size_of::<TOKEN_ELEVATION>() as u32, &mut len);
        let _ = CloseHandle(token);
        got.ok()?;
        Some(elevation.TokenIsElevated != 0)
    })()
    .unwrap_or(false);
    // If we run as administrator too, nothing is out of reach.
    elevated &= !crate::util::is_elevated();
    ELEVATED_PID.store(pid, Ordering::Relaxed);
    ELEVATED.store(elevated as isize, Ordering::Relaxed);
    elevated
}

unsafe extern "system" fn reverse_wheel(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let message = wparam.0 as u32;
    if code == HC_ACTION as i32 && (message == WM_MOUSEWHEEL || message == WM_MOUSEHWHEEL) {
        let event = &*(lparam.0 as *const MSLLHOOKSTRUCT);
        if event.flags & LLMHF_INJECTED == 0 && event.dwExtraInfo != OURS {
            let now = ticks();
            let touchpad = from_touchpad(now, LAST_WHEEL.load(Ordering::Relaxed), LAST_TOUCH.load(Ordering::Relaxed), BURST_IS_TOUCHPAD.load(Ordering::Relaxed));
            LAST_WHEEL.store(now, Ordering::Relaxed);
            BURST_IS_TOUCHPAD.store(touchpad, Ordering::Relaxed);
            if !touchpad && !target_is_elevated() {
                let delta = (event.mouseData >> 16) as i16 as i32;
                let flags = if message == WM_MOUSEWHEEL { MOUSEEVENTF_WHEEL } else { MOUSEEVENTF_HWHEEL };
                let input = INPUT {
                    r#type: INPUT_MOUSE,
                    Anonymous: INPUT_0 { mi: MOUSEINPUT { dx: 0, dy: 0, mouseData: (-delta) as u32, dwFlags: flags, time: 0, dwExtraInfo: OURS } },
                };
                if SendInput(&[input], std::mem::size_of::<INPUT>() as i32) == 1 {
                    return LRESULT(1); // the reversed copy replaces it
                }
            }
        }
    }
    CallNextHookEx(None, code, wparam, lparam)
}

/// Receives touchpad contact reports (HID digitizer, touch pad), only to note when it was touched.
unsafe extern "system" fn touch_window(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if message == WM_INPUT {
        LAST_TOUCH.store(ticks(), Ordering::Relaxed);
    }
    DefWindowProcW(hwnd, message, wparam, lparam)
}

struct TouchWatch(HWND);

impl Drop for TouchWatch {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.0);
        }
    }
}

unsafe fn watch_touchpad() -> Option<TouchWatch> {
    use windows::Win32::UI::Input::{RegisterRawInputDevices, RAWINPUTDEVICE, RIDEV_INPUTSINK};
    let class = crate::util::wide("ToolshedTouchpadWatcher");
    let module = module()?;
    let wc = WNDCLASSW { lpfnWndProc: Some(touch_window), hInstance: module, lpszClassName: crate::util::pcwstr(&class), ..Default::default() };
    RegisterClassW(&wc);
    let hwnd = CreateWindowExW(WINDOW_EX_STYLE(0), crate::util::pcwstr(&class), crate::util::pcwstr(&class), WINDOW_STYLE(0), 0, 0, 0, 0, Some(HWND_MESSAGE), None, Some(module), None).ok()?;
    let device = RAWINPUTDEVICE { usUsagePage: 0x0D, usUsage: 0x05, dwFlags: RIDEV_INPUTSINK, hwndTarget: hwnd };
    let _ = RegisterRawInputDevices(&[device], std::mem::size_of::<RAWINPUTDEVICE>() as u32);
    Some(TouchWatch(hwnd))
}

static REVERSER: Mutex<Option<HookThread>> = Mutex::new(None);
const REVERSE_KEY: &str = "reverse_mouse_scroll";

pub fn reverse_running() -> bool {
    REVERSER.lock().unwrap_or_else(|e| e.into_inner()).is_some()
}

/// Starts or stops reversing the wheel for as long as Toolshed runs.
pub fn set_reversing(on: bool) -> Result<()> {
    let mut reverser = REVERSER.lock().unwrap_or_else(|e| e.into_inner());
    match (on, reverser.is_some()) {
        (true, false) => {
            *reverser = Some(HookThread::start(
                "toolshed-scroll",
                None,
                || {
                    let touch = unsafe { watch_touchpad() };
                    let hook = unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(reverse_wheel), module(), 0) }.map_err(|e| format!("Windows wouldn't watch the mouse wheel: {e}"))?;
                    Ok((Hook(hook), touch))
                },
                || {},
            )?);
        }
        (false, true) => {
            if let Some(thread) = reverser.take() {
                thread.stop();
            }
        }
        _ => {}
    }
    Ok(())
}

/// At launch: back on if it was left on.
pub(crate) fn restore_reversing() {
    let _ = std::thread::Builder::new().name("toolshed-scroll-start".into()).spawn(|| {
        if setting_bool(REVERSE_KEY) {
            let _ = set_reversing(true);
        }
    });
}

// MARK: Pointer acceleration ("Enhance pointer precision")

/// [threshold1, threshold2, acceleration].
pub fn mouse_parameters() -> Result<[i32; 3]> {
    use windows::Win32::UI::WindowsAndMessaging::{SystemParametersInfoW, SPI_GETMOUSE, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS};
    let mut values = [0i32; 3];
    unsafe { SystemParametersInfoW(SPI_GETMOUSE, 0, Some(values.as_mut_ptr().cast()), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) }?;
    Ok(values)
}

/// Applies at once and stays after restarts.
pub fn set_mouse_parameters(mut values: [i32; 3]) -> Result<()> {
    use windows::Win32::UI::WindowsAndMessaging::{SystemParametersInfoW, SPIF_SENDCHANGE, SPIF_UPDATEINIFILE, SPI_SETMOUSE};
    unsafe { SystemParametersInfoW(SPI_SETMOUSE, 0, Some(values.as_mut_ptr().cast()), SPIF_UPDATEINIFILE | SPIF_SENDCHANGE) }?;
    Ok(())
}

/// Windows' own default when "Enhance pointer precision" is ticked.
const ACCELERATION_ON: [i32; 3] = [6, 10, 1];

fn mouse_status() -> Result<Value> {
    Ok(json!({
        "reverse": setting_bool(REVERSE_KEY),
        "reversing": reverse_running(),
        "acceleration_off": mouse_parameters()?[2] == 0,
        "note": "Reversing works while Toolshed is running (it can stay in the background).",
    }))
}

pub(crate) fn mouse_ui() -> Ui {
    CustomUi::new("mouse-fixes").ui()
}

pub(crate) fn mouse_call(_ctx: &Ctx, action: &str, args: &Value) -> Result<Value> {
    match action {
        "status" => {}
        "set_reverse" => {
            let on = arg_bool(args, "on", false);
            set_reversing(on)?;
            set_setting_bool(REVERSE_KEY, on)?;
        }
        "set_acceleration_off" => set_mouse_parameters(if arg_bool(args, "off", false) { [0, 0, 0] } else { ACCELERATION_ON })?,
        "open_settings" => crate::util::open_uri("ms-settings:mousetouchpad")?,
        _ => bail!("Mouse Fixes has no action called {action}."),
    }
    mouse_status()
}

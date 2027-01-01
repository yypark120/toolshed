//! Record Screen: a whole display or one window, with optional system audio and microphone, to an
//! H.264/AAC .mp4. Port of `ScreenRecorderModel` in `CreativeTools.swift`, which uses
//! ScreenCaptureKit; here it is Windows.Graphics.Capture, WASAPI and Media Foundation.
//!
//! The app's tray menu can use [`is_active`], [`elapsed`] and [`stop`] directly.

use crate::mf::{self, Writer};
use crate::screens;
use crate::wasapi::{self, Kind, Mixer, Stream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use toolshed_kit::{bail, json, opt_bool, opt_f64, opt_path, opt_str, paths, Ctx, Result, ToolError, Value};
use windows::core::Interface;
use windows::Foundation::TypedEventHandler;
use windows::Graphics::Capture::{Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Graphics::SizeInt32;
use windows::Win32::Foundation::{HMODULE, HWND};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::Graphics::Gdi::HMONITOR;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::WinRT::Direct3D11::{CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::Win32::UI::WindowsAndMessaging::{GetWindowDisplayAffinity, IsWindow, SetWindowDisplayAffinity, WDA_EXCLUDEFROMCAPTURE, WINDOW_DISPLAY_AFFINITY};

const FPS: u32 = 60;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Source {
    /// A display id from the list; 0 is the main display.
    Display(u64),
    /// A window id from the list.
    Window(u64),
}

#[derive(Debug, Clone)]
pub struct Settings {
    pub source: Source,
    pub system_audio: bool,
    pub microphone: bool,
    pub show_cursor: bool,
    pub folder: PathBuf,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { source: Source::Display(0), system_audio: true, microphone: false, show_cursor: true, folder: default_folder() }
    }
}

/// The Videos folder (the Mac records into Movies).
pub fn default_folder() -> PathBuf {
    paths::user_folder("Videos")
}

#[derive(Default)]
struct Shared {
    stop: AtomicBool,
    finished: AtomicBool,
    error: Mutex<Option<String>>,
}

struct Session {
    shared: Arc<Shared>,
    path: PathBuf,
    started: Instant,
    thread: Option<JoinHandle<()>>,
}

static SESSION: Mutex<Option<Session>> = Mutex::new(None);

fn session() -> std::sync::MutexGuard<'static, Option<Session>> {
    SESSION.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn is_active() -> bool {
    session().as_ref().is_some_and(|s| !s.shared.finished.load(Ordering::Relaxed))
}

/// Seconds since the recording began, while one is running.
pub fn elapsed() -> Option<f64> {
    session().as_ref().filter(|s| !s.shared.finished.load(Ordering::Relaxed)).map(|s| s.started.elapsed().as_secs_f64())
}

pub fn start(settings: Settings) -> Result<PathBuf> {
    let mut current = session();
    if current.as_ref().is_some_and(|s| !s.shared.finished.load(Ordering::Relaxed)) {
        bail!("Already recording.");
    }
    std::fs::create_dir_all(&settings.folder)?;
    let path = paths::named(&format!("Screen Recording {}", crate::timestamp()), &settings.folder, "mp4");
    let shared = Arc::new(Shared::default());
    let (ready, started) = mpsc::channel::<Result<()>>();
    let thread = {
        let (shared, path) = (shared.clone(), path.clone());
        std::thread::spawn(move || run(&shared, &settings, &path, ready))
    };
    match started.recv() {
        Ok(Ok(())) => {}
        Ok(Err(e)) => return Err(e),
        Err(_) => bail!("Couldn't start recording."),
    }
    *current = Some(Session { shared, path: path.clone(), started: Instant::now(), thread: Some(thread) });
    Ok(path)
}

/// Stops and saves. `None` if nothing was being recorded.
pub fn stop() -> Result<Option<PathBuf>> {
    let mut current = session();
    let Some(mut s) = current.take() else { return Ok(None) };
    s.shared.stop.store(true, Ordering::Relaxed);
    if let Some(thread) = s.thread.take() {
        thread.join().map_err(|_| ToolError::msg("The recording couldn't be saved."))?;
    }
    if !s.path.is_file() {
        let why = s.shared.error.lock().ok().and_then(|e| e.clone());
        bail!("{}", why.unwrap_or_else(|| "Nothing was recorded.".into()));
    }
    Ok(Some(s.path))
}

/// Toolshed's own windows are left out of recordings while one runs.
struct Hidden(Vec<(usize, u32)>);

impl Hidden {
    fn own_windows() -> Hidden {
        let hidden = screens::own_windows()
            .into_iter()
            .filter_map(|window| {
                let mut before = 0u32;
                // SAFETY: a window of this process.
                unsafe {
                    GetWindowDisplayAffinity(window, &mut before).ok()?;
                    SetWindowDisplayAffinity(window, WDA_EXCLUDEFROMCAPTURE).ok()?;
                }
                Some((window.0 as usize, before))
            })
            .collect();
        Hidden(hidden)
    }
}

impl Drop for Hidden {
    fn drop(&mut self) {
        for &(window, before) in &self.0 {
            // SAFETY: restoring what was there; a closed window just fails.
            unsafe {
                let _ = SetWindowDisplayAffinity(HWND(window as *mut _), WINDOW_DISPLAY_AFFINITY(before));
            }
        }
    }
}

struct Capture {
    context: ID3D11DeviceContext,
    device: ID3D11Device,
    winrt_device: IDirect3DDevice,
    manager: IMFDXGIDeviceManager,
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    allocator: IMFVideoSampleAllocatorEx,
    /// The size of the video, fixed when recording starts (H.264 needs even numbers).
    width: u32,
    height: u32,
    /// The size frames currently arrive in.
    size: SizeInt32,
    closed: Arc<AtomicBool>,
    /// The window being recorded, if it is one.
    window: Option<HWND>,
}

fn capture_error(e: windows::core::Error) -> ToolError {
    ToolError::msg(format!("Screen capture couldn't start: {}", e.message()))
}

impl Capture {
    fn open(source: Source, show_cursor: bool) -> Result<Capture> {
        if !GraphicsCaptureSession::IsSupported().unwrap_or(false) {
            bail!("This version of Windows can't record the screen.");
        }
        let id = match source {
            Source::Display(0) => screens::displays().first().map(|d| d.id).unwrap_or(0),
            Source::Display(id) => {
                if !screens::displays().iter().any(|d| d.id == id) {
                    bail!("That display isn't connected any more. Choose a display, then start again.");
                }
                id
            }
            Source::Window(0) => bail!("Choose a window to record."),
            Source::Window(id) => id,
        };
        // SAFETY: Direct3D and WinRT setup with objects owned here.
        unsafe {
            let interop = windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>().map_err(capture_error)?;
            let item: GraphicsCaptureItem = match source {
                Source::Display(_) => interop.CreateForMonitor(HMONITOR(id as usize as *mut _)).map_err(capture_error)?,
                Source::Window(_) => interop
                    .CreateForWindow(HWND(id as usize as *mut _))
                    .map_err(|_| ToolError::msg("That window can't be recorded any more. Choose a window, then start again."))?,
            };
            let mut capture = Capture::build(item, show_cursor).map_err(capture_error)?;
            if let Source::Window(_) = source {
                capture.window = Some(HWND(id as usize as *mut _));
            }
            Ok(capture)
        }
    }

    unsafe fn build(item: GraphicsCaptureItem, show_cursor: bool) -> windows::core::Result<Capture> {
        let mut device = None;
        let mut context = None;
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut context),
        )?;
        let device: ID3D11Device = device.ok_or_else(windows::core::Error::empty)?;
        let context: ID3D11DeviceContext = context.ok_or_else(windows::core::Error::empty)?;
        // The encoder uses the device from its own threads.
        let _ = context.cast::<ID3D11Multithread>()?.SetMultithreadProtected(true);
        let winrt_device: IDirect3DDevice = CreateDirect3D11DeviceFromDXGIDevice(&device.cast::<IDXGIDevice>()?)?.cast()?;
        let mut token = 0;
        let mut manager = None;
        MFCreateDXGIDeviceManager(&mut token, &mut manager)?;
        let manager: IMFDXGIDeviceManager = manager.ok_or_else(windows::core::Error::empty)?;
        manager.ResetDevice(&device, token)?;

        let size = item.Size()?;
        let width = (size.Width.max(2) as u32 + 1) & !1;
        let height = (size.Height.max(2) as u32 + 1) & !1;

        let mut allocator: Option<IMFVideoSampleAllocatorEx> = None;
        MFCreateVideoSampleAllocatorEx(&IMFVideoSampleAllocatorEx::IID, &mut allocator as *mut _ as *mut _)?;
        let allocator = allocator.ok_or_else(windows::core::Error::empty)?;
        allocator.SetDirectXManager(&manager)?;
        let mut attributes = None;
        MFCreateAttributes(&mut attributes, 2)?;
        let attributes = attributes.ok_or_else(windows::core::Error::empty)?;
        attributes.SetUINT32(&MF_SA_D3D11_BINDFLAGS, D3D11_BIND_RENDER_TARGET.0 as u32)?;
        attributes.SetUINT32(&MF_SA_D3D11_USAGE, D3D11_USAGE_DEFAULT.0 as u32)?;
        let kind = mf::video_frame_type(&MFVideoFormat_ARGB32, width, height, FPS)?;
        allocator.InitializeSampleAllocatorEx(4, 60, &attributes, &kind)?;

        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(&winrt_device, DirectXPixelFormat::B8G8R8A8UIntNormalized, 2, size)?;
        let session = pool.CreateCaptureSession(&item)?;
        // Both need a recent Windows 11; the recording is fine without them.
        let _ = session.SetIsCursorCaptureEnabled(show_cursor);
        let _ = session.SetIsBorderRequired(false);
        let closed = Arc::new(AtomicBool::new(false));
        let flag = closed.clone();
        item.Closed(&TypedEventHandler::new(move |_, _| {
            flag.store(true, Ordering::Relaxed);
            Ok(())
        }))?;
        session.StartCapture()?;
        Ok(Capture { context, device, winrt_device, manager, pool, session, allocator, width, height, size, closed, window: None })
    }

    /// The closed event needs a UI thread to arrive on, so a window is also looked for.
    fn gone(&self) -> bool {
        // SAFETY: asks about a handle; any value is allowed.
        self.closed.load(Ordering::Relaxed) || self.window.is_some_and(|w| !unsafe { IsWindow(Some(w)) }.as_bool())
    }

    /// The newest frame, if the picture has changed, with its time on the capture clock.
    fn frame(&mut self) -> Result<Option<(IMFSample, i64)>> {
        let mut newest = None;
        while let Ok(frame) = self.pool.TryGetNextFrame() {
            newest = Some(frame);
        }
        let Some(frame) = newest else { return Ok(None) };
        let time = frame.SystemRelativeTime()?.Duration;
        let content = frame.ContentSize()?;
        // SAFETY: copies between textures of the same format, clipped to both.
        let sample = unsafe {
            let surface: ID3D11Texture2D = frame.Surface()?.cast::<IDirect3DDxgiInterfaceAccess>()?.GetInterface()?;
            // No free buffer means the encoder is behind: this frame is skipped.
            let Ok(sample) = self.allocator.AllocateSample() else { return Ok(None) };
            let buffer = sample.GetBufferByIndex(0)?;
            let dxgi: IMFDXGIBuffer = buffer.cast()?;
            let mut texture: Option<ID3D11Texture2D> = None;
            dxgi.GetResource(&ID3D11Texture2D::IID, &mut texture as *mut _ as *mut _)?;
            let texture = texture.ok_or_else(|| ToolError::msg("Screen capture failed."))?;
            let slice = dxgi.GetSubresourceIndex()?;

            let mut desc = D3D11_TEXTURE2D_DESC::default();
            surface.GetDesc(&mut desc);
            let copy_w = (content.Width.max(0) as u32).min(desc.Width).min(self.width);
            let copy_h = (content.Height.max(0) as u32).min(desc.Height).min(self.height);
            // A window made smaller leaves black where it used to be.
            if copy_w < self.width || copy_h < self.height {
                let mut view = None;
                if self.device.CreateRenderTargetView(&texture, None, Some(&mut view)).is_ok() {
                    if let Some(view) = view {
                        self.context.ClearRenderTargetView(&view, &[0.0, 0.0, 0.0, 1.0]);
                    }
                }
            }
            let area = D3D11_BOX { left: 0, top: 0, front: 0, right: copy_w, bottom: copy_h, back: 1 };
            self.context.CopySubresourceRegion(&texture, slice, 0, 0, 0, &surface, 0, Some(&area));
            let length = buffer.cast::<IMF2DBuffer>()?.GetContiguousLength()?;
            buffer.SetCurrentLength(length)?;
            sample
        };
        // The window was resized: get buffers of the new size for the frames to come.
        if (content.Width != self.size.Width || content.Height != self.size.Height) && content.Width > 0 && content.Height > 0 {
            self.size = content;
            self.pool.Recreate(&self.winrt_device, DirectXPixelFormat::B8G8R8A8UIntNormalized, 2, content)?;
        }
        Ok(Some((sample, time)))
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}

struct Sound {
    streams: Vec<Stream>,
}

impl Sound {
    fn open(settings: &Settings) -> Result<Sound> {
        let mut streams = Vec::new();
        if settings.system_audio {
            streams.push(Stream::open(Kind::SystemSound, None, 2)?);
        }
        if settings.microphone {
            streams.push(Stream::open(Kind::Microphone, None, 2)?);
        }
        Ok(Sound { streams })
    }

    fn pump(&mut self, mixer: &mut Mixer) -> Result<()> {
        for (index, stream) in self.streams.iter_mut().enumerate() {
            stream.read(|packet| mixer.add(index, &packet))?;
        }
        Ok(())
    }
}

/// How far behind the present sound is written, to let late packets arrive. System audio sends
/// nothing at all while nothing plays, which is filled with silence once this has passed.
const LATENCY: i64 = 2_500_000;

/// The recording thread: everything is opened, used and closed here.
fn run(shared: &Shared, settings: &Settings, path: &Path, ready: mpsc::Sender<Result<()>>) {
    let opened = (|| {
        mf::init()?;
        let sound = Sound::open(settings)?;
        let hidden = matches!(settings.source, Source::Display(_)).then(Hidden::own_windows);
        let mut capture = Capture::open(settings.source, settings.show_cursor)?;
        // The first frame comes at once, even from a still screen.
        let waiting = Instant::now();
        let first = loop {
            if let Some((sample, _)) = capture.frame()? {
                break sample;
            }
            if waiting.elapsed() > Duration::from_secs(5) {
                bail!("The screen couldn't be captured. Check that the window isn't minimized.");
            }
            std::thread::sleep(Duration::from_millis(5));
        };
        let bitrate = (capture.width as u64 * capture.height as u64 * FPS as u64 / 10).clamp(4_000_000, 50_000_000) as u32;
        let writer = Writer::create(
            path,
            Some(&mf::Video { width: capture.width, height: capture.height, fps: FPS, bitrate, device: Some(capture.manager.clone()) }),
            (!sound.streams.is_empty()).then_some(mf::Audio { channels: 2, bytes_per_second: 24_000 }).as_ref(),
        )?;
        Ok((sound, hidden, capture, writer, first))
    })();
    let (mut sound, hidden, mut capture, mut writer, first) = match opened {
        Ok(all) => {
            let _ = ready.send(Ok(()));
            all
        }
        Err(e) => {
            shared.finished.store(true, Ordering::Relaxed);
            let _ = ready.send(Err(e));
            return;
        }
    };

    let start = wasapi::clock();
    let mut mixer = Mixer::new(2, start, sound.streams.len());
    // A frame is written once the next one is known, which gives its duration.
    let mut pending: (IMFSample, i64) = (first, 0);
    let frame_time = 10_000_000 / FPS as i64;
    let outcome: Result<Option<&str>> = loop {
        if shared.stop.load(Ordering::Relaxed) {
            break Ok(None);
        }
        if capture.gone() {
            break Ok(Some("the window or display was closed."));
        }
        let step = (|| -> Result<()> {
            sound.pump(&mut mixer)?;
            match capture.frame()? {
                Some((sample, time)) => {
                    let time = time - start;
                    // Faster than the file's frame rate: keep the newest picture for the next slot.
                    if time < pending.1 + frame_time * 9 / 10 {
                        pending.0 = sample;
                    } else {
                        writer.video(&pending.0, pending.1, time - pending.1)?;
                        pending = (sample, time);
                    }
                }
                None => {
                    // A still screen sends nothing; repeat the picture so the file keeps going.
                    let now = wasapi::clock() - start;
                    if now - pending.1 >= 5_000_000 {
                        writer.video(&pending.0, pending.1, now - pending.1)?;
                        pending.0 = copy_of(&pending.0)?;
                        pending.1 = now;
                    }
                }
            }
            if !sound.streams.is_empty() {
                let (at, samples) = mixer.take(wasapi::clock() - LATENCY);
                writer.audio(at, &samples)?;
            }
            Ok(())
        })();
        if let Err(e) = step {
            break Err(e);
        }
        std::thread::sleep(Duration::from_millis(3));
    };

    // The last picture lasts until now, and the sound is written to the same moment.
    let end = wasapi::clock();
    let flushed = (|| -> Result<()> {
        writer.video(&pending.0, pending.1, (end - start - pending.1).max(frame_time))?;
        if !sound.streams.is_empty() {
            let _ = sound.pump(&mut mixer);
            let (at, samples) = mixer.take(end);
            writer.audio(at, &samples)?;
        }
        Ok(())
    })();
    drop(sound);
    drop(capture);
    drop(hidden);
    let saved = writer.finish();
    let problem = match outcome {
        Ok(why) => why.map(str::to_string),
        Err(e) => Some(e.message),
    }
    .or(flushed.err().map(|e| e.message))
    .or(saved.err().map(|e| e.message));
    if let Some(why) = problem {
        if let Ok(mut slot) = shared.error.lock() {
            *slot = Some(format!("Recording stopped: {why}"));
        }
    }
    shared.finished.store(true, Ordering::Relaxed);
}

/// A second sample over the same picture, so it can be written again with a later time.
fn copy_of(sample: &IMFSample) -> Result<IMFSample> {
    // SAFETY: the new sample shares the buffer, which is not written to again.
    unsafe {
        let copy = MFCreateSample()?;
        copy.AddBuffer(&sample.GetBufferByIndex(0)?)?;
        Ok(copy)
    }
}

fn status() -> Value {
    let current = session();
    match current.as_ref() {
        Some(s) => {
            let recording = !s.shared.finished.load(Ordering::Relaxed);
            json!({
                "recording": recording,
                "elapsed": if recording { s.started.elapsed().as_secs_f64() } else { 0.0 },
                "file": s.path.to_string_lossy(),
                "error": s.shared.error.lock().ok().and_then(|e| e.clone()),
            })
        }
        None => json!({ "recording": false, "elapsed": 0.0, "file": null, "error": null }),
    }
}

fn list() -> Value {
    let displays: Vec<Value> = screens::displays()
        .iter()
        .enumerate()
        .map(|(i, d)| {
            let main = if d.primary { " (main)" } else { "" };
            json!({ "id": d.id, "label": format!("Display {} · {}×{}{main}", i + 1, d.width, d.height), "width": d.width, "height": d.height, "primary": d.primary })
        })
        .collect();
    let windows: Vec<Value> = screens::windows()
        .iter()
        .map(|w| json!({ "id": w.id, "app": w.app, "title": w.title, "label": format!("{} — {}", w.app, w.title) }))
        .collect();
    json!({
        "displays": displays,
        "windows": windows,
        "folder": default_folder().to_string_lossy(),
        "microphones": wasapi::microphones().len(),
    })
}

fn settings_from(args: &Value) -> Settings {
    let number = |key: &str| opt_f64(args, key, 0.0).max(0.0) as u64;
    let flag = |key: &str, default: bool| if args.get(key).is_some() { opt_bool(args, key) } else { default };
    Settings {
        source: if opt_str(args, "source") == "window" { Source::Window(number("window")) } else { Source::Display(number("display")) },
        system_audio: flag("systemAudio", true),
        microphone: flag("microphone", false),
        show_cursor: flag("showCursor", true),
        folder: opt_path(args, "folder").unwrap_or_else(default_folder),
    }
}

pub fn call(ctx: &Ctx, action: &str, args: &Value) -> Result<Value> {
    match action {
        "list" => Ok(list()),
        "status" => Ok(status()),
        "start" => {
            let path = start(settings_from(args))?;
            Ok(json!({ "file": path.to_string_lossy() }))
        }
        // Sends `record-state` until the recording ends. Cancelling it leaves the recording running.
        "watch" => {
            while !ctx.is_cancelled() && is_active() {
                ctx.emit("record-state", json!({ "recording": true, "elapsed": elapsed().unwrap_or(0.0) }));
                std::thread::sleep(Duration::from_millis(200));
            }
            Ok(status())
        }
        "stop" => {
            // One that already ended by itself still has its file and its reason.
            let why = status()["error"].clone();
            Ok(json!({ "file": stop()?.map(|p| p.to_string_lossy().into_owned()), "error": why }))
        }
        _ => bail!("Record Screen can't do “{action}”."),
    }
}

//! Record Audio: the microphone to a 48 kHz mono AAC .m4a at 128 kbps, with a level meter. Port of
//! `AudioRecorderModel` in `CreativeTools.swift`.

use crate::mf::{self, Writer, SAMPLE_RATE};
use crate::wasapi::{self, Kind, Stream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;
use toolshed_kit::{bail, json, opt_path, opt_str, paths, Ctx, Result, ToolError, Value};

#[derive(Default)]
struct Meter {
    level: AtomicU32,
    frames: AtomicU64,
    stop: AtomicBool,
    finished: AtomicBool,
    error: Mutex<Option<String>>,
}

impl Meter {
    fn level(&self) -> f32 {
        f32::from_bits(self.level.load(Ordering::Relaxed))
    }
    fn elapsed(&self) -> f64 {
        self.frames.load(Ordering::Relaxed) as f64 / SAMPLE_RATE as f64
    }
    fn error(&self) -> Option<String> {
        self.error.lock().ok().and_then(|e| e.clone())
    }
}

struct Session {
    meter: Arc<Meter>,
    path: PathBuf,
    thread: Option<JoinHandle<()>>,
}

static SESSION: Mutex<Option<Session>> = Mutex::new(None);

fn session() -> std::sync::MutexGuard<'static, Option<Session>> {
    SESSION.lock().unwrap_or_else(|e| e.into_inner())
}

/// `Music\Toolshed Recordings`.
pub fn default_folder() -> PathBuf {
    paths::user_folder("Music").join("Toolshed Recordings")
}

pub fn is_active() -> bool {
    session().as_ref().is_some_and(|s| !s.meter.finished.load(Ordering::Relaxed))
}

/// Starts recording into `folder` from the given microphone (`None`: the default one).
pub fn start(folder: &Path, device: Option<&str>) -> Result<PathBuf> {
    let mut current = session();
    if current.as_ref().is_some_and(|s| !s.meter.finished.load(Ordering::Relaxed)) {
        bail!("Already recording.");
    }
    std::fs::create_dir_all(folder)?;
    let path = paths::named(&format!("Recording {}", crate::timestamp()), folder, "m4a");
    let meter = Arc::new(Meter::default());
    let (ready, started) = mpsc::channel::<Result<()>>();
    let thread = {
        let (meter, path, device) = (meter.clone(), path.clone(), device.map(str::to_string));
        std::thread::spawn(move || record(&meter, &path, device.as_deref(), ready))
    };
    match started.recv() {
        Ok(Ok(())) => {}
        Ok(Err(e)) => return Err(e),
        Err(_) => bail!("Couldn't start recording."),
    }
    *current = Some(Session { meter, path: path.clone(), thread: Some(thread) });
    Ok(path)
}

/// The recording thread. Audio devices and the file are opened and closed here.
fn record(meter: &Meter, path: &Path, device: Option<&str>, ready: mpsc::Sender<Result<()>>) {
    let opened = (|| {
        mf::init()?;
        let stream = Stream::open(Kind::Microphone, device, 1)?;
        let writer = Writer::create(path, None, Some(&mf::Audio { channels: 1, bytes_per_second: 16_000 }))?;
        Ok((stream, writer))
    })();
    let (mut stream, mut writer) = match opened {
        Ok(pair) => {
            let _ = ready.send(Ok(()));
            pair
        }
        Err(e) => {
            meter.finished.store(true, Ordering::Relaxed);
            let _ = ready.send(Err(e));
            return;
        }
    };
    let mut frames = 0u64;
    let mut recent: Vec<f32> = Vec::new();
    let result = loop {
        let stopping = meter.stop.load(Ordering::Relaxed);
        let mut chunk = Vec::new();
        let read = stream.read(|packet| chunk.extend(packet.samples));
        recent.extend_from_slice(&chunk);
        // About 50 ms for the meter.
        if recent.len() >= SAMPLE_RATE as usize / 20 {
            meter.level.store(wasapi::level(&recent).to_bits(), Ordering::Relaxed);
            recent.clear();
        }
        let pcm: Vec<i16> = chunk.iter().map(|&s| wasapi::to_i16(s)).collect();
        if let Err(e) = writer.audio(frames, &pcm) {
            break Err(e);
        }
        frames += pcm.len() as u64;
        meter.frames.store(frames, Ordering::Relaxed);
        if read.is_err() || stopping {
            break read;
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    drop(stream);
    // An encoder can't close a file it was given nothing for.
    if frames == 0 {
        let _ = writer.audio(0, &[0; SAMPLE_RATE as usize / 10]);
    }
    let saved = writer.finish();
    if let Some(e) = result.err().or(saved.err()) {
        if let Ok(mut slot) = meter.error.lock() {
            *slot = Some(format!("Recording stopped: {}", e.message));
        }
    }
    meter.level.store(0, Ordering::Relaxed);
    meter.finished.store(true, Ordering::Relaxed);
}

/// Stops and saves. `None` if nothing was being recorded.
pub fn stop() -> Result<Option<PathBuf>> {
    let mut current = session();
    let Some(mut s) = current.take() else { return Ok(None) };
    s.meter.stop.store(true, Ordering::Relaxed);
    if let Some(thread) = s.thread.take() {
        thread.join().map_err(|_| ToolError::msg("The recording couldn't be saved."))?;
    }
    if !s.path.is_file() {
        bail!("{}", s.meter.error().unwrap_or_else(|| "Nothing was recorded.".into()));
    }
    Ok(Some(s.path))
}

fn status() -> Value {
    let current = session();
    match current.as_ref() {
        Some(s) => {
            let recording = !s.meter.finished.load(Ordering::Relaxed);
            json!({
                "recording": recording,
                "elapsed": s.meter.elapsed(),
                "level": s.meter.level(),
                "file": s.path.to_string_lossy(),
                "error": s.meter.error(),
            })
        }
        None => json!({ "recording": false, "elapsed": 0.0, "level": 0.0, "file": null, "error": null }),
    }
}

/// Sends `record-level` every 50 ms until the recording ends (or the call is cancelled, which
/// leaves the recording running).
fn watch(ctx: &Ctx) -> Value {
    while !ctx.is_cancelled() && is_active() {
        if let Some(s) = session().as_ref() {
            ctx.emit("record-level", json!({ "level": s.meter.level(), "elapsed": s.meter.elapsed() }));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    status()
}

pub fn call(ctx: &Ctx, action: &str, args: &Value) -> Result<Value> {
    match action {
        "status" => {
            let mut v = status();
            v["devices"] = wasapi::microphones().into_iter().map(|(id, name, default)| json!({ "id": id, "name": name, "default": default })).collect();
            v["folder"] = json!(default_folder().to_string_lossy());
            Ok(v)
        }
        "start" => {
            let folder = opt_path(args, "folder").unwrap_or_else(default_folder);
            let device = opt_str(args, "device");
            let path = start(&folder, (!device.is_empty()).then_some(device))?;
            Ok(json!({ "file": path.to_string_lossy() }))
        }
        "watch" => Ok(watch(ctx)),
        "stop" => Ok(json!({ "file": stop()?.map(|p| p.to_string_lossy().into_owned()) })),
        _ => bail!("Record Audio can't do “{action}”."),
    }
}

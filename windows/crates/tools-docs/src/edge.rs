//! Printing a page to PDF with the Microsoft Edge that is part of Windows, run headless and driven
//! over its DevTools protocol through a private pipe (no network port is opened).

use crate::process::Tree;
use std::fs::File;
use std::io::{BufRead, BufReader, Write};
use std::os::windows::io::{FromRawHandle, OwnedHandle};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};
use toolshed_kit::{bail, err, json, paths, shell, Ctx, Result, Value};
use windows::core::w;
use windows::Win32::Foundation::{SetHandleInformation, HANDLE, HANDLE_FLAGS, HANDLE_FLAG_INHERIT};
use windows::Win32::System::Pipes::CreatePipe;
use windows::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ};

pub fn find() -> Option<PathBuf> {
    for variable in ["ProgramFiles(x86)", "ProgramFiles", "LOCALAPPDATA"] {
        if let Some(root) = std::env::var_os(variable) {
            let path = PathBuf::from(root).join(r"Microsoft\Edge\Application\msedge.exe");
            if path.is_file() {
                return Some(path);
            }
        }
    }
    let mut buffer = [0u16; 520];
    let mut size = (buffer.len() * 2) as u32;
    let found = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            w!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\msedge.exe"),
            None,
            RRF_RT_REG_SZ,
            None,
            Some(buffer.as_mut_ptr() as *mut core::ffi::c_void),
            Some(&mut size),
        )
    };
    let length = buffer.iter().position(|&c| c == 0).unwrap_or(0);
    let path = PathBuf::from(String::from_utf16_lossy(&buffer[..length]).trim_matches('"'));
    (found.is_ok() && path.is_file()).then_some(path)
}

/// A pipe whose `child` end the program started next will inherit.
fn pipe(child_reads: bool) -> std::io::Result<(File, OwnedHandle, usize)> {
    unsafe {
        let mut read = HANDLE::default();
        let mut write = HANDLE::default();
        CreatePipe(&mut read, &mut write, None, 1 << 20)?;
        let (ours, theirs) = if child_reads { (write, read) } else { (read, write) };
        SetHandleInformation(theirs, HANDLE_FLAG_INHERIT.0, HANDLE_FLAGS(HANDLE_FLAG_INHERIT.0))?;
        Ok((File::from_raw_handle(ours.0), OwnedHandle::from_raw_handle(theirs.0), theirs.0 as usize))
    }
}

struct Browser {
    // Dropped first, so Edge has let go of its profile folder.
    tree: Option<Tree>,
    profile: PathBuf,
    send: File,
    messages: Receiver<Value>,
    events: Vec<Value>,
    next_id: u64,
    session: Option<String>,
}

impl Drop for Browser {
    fn drop(&mut self) {
        self.tree = None;
        for _ in 0..20 {
            if std::fs::remove_dir_all(&self.profile).is_ok() || !self.profile.exists() {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

impl Browser {
    fn start() -> Result<Browser> {
        let program = find().ok_or_else(|| err!("Microsoft Edge couldn't be found, and it does the PDF printing."))?;
        let profile = paths::temp_dir()?;
        let (send, their_read, read_number) = pipe(true)?;
        let (receive, their_write, write_number) = pipe(false)?;
        let mut command = shell::command(&program);
        command
            .args([
                "--headless=new",
                "--no-first-run",
                "--no-default-browser-check",
                "--disable-extensions",
                "--disable-sync",
                "--disable-background-networking",
                "--disable-component-update",
                "--hide-scrollbars",
                "--mute-audio",
                "--remote-debugging-pipe",
            ])
            .arg(format!("--remote-debugging-io-pipes={read_number},{write_number}"))
            .arg(format!("--user-data-dir={}", profile.display()))
            .arg("about:blank");
        let tree = Tree::spawn(&mut command).map_err(|e| err!("Couldn't start Microsoft Edge: {e}"))?;
        // Keeping our copies of Edge's ends open would hide it closing them.
        drop((their_read, their_write));

        let (forward, messages) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut reader = BufReader::with_capacity(1 << 16, receive);
            let mut buffer = Vec::new();
            loop {
                buffer.clear();
                match reader.read_until(0, &mut buffer) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {
                        if buffer.last() == Some(&0) {
                            buffer.pop();
                        }
                        let Ok(message) = serde_json::from_slice::<Value>(&buffer) else { continue };
                        if forward.send(message).is_err() {
                            break;
                        }
                    }
                }
            }
        });
        Ok(Browser { tree: Some(tree), profile, send, messages, events: Vec::new(), next_id: 0, session: None })
    }

    /// The next message from Edge, watching for Cancel and the time limit.
    fn receive(&mut self, ctx: &Ctx, deadline: Instant) -> Result<Value> {
        loop {
            ctx.check()?;
            match self.messages.recv_timeout(Duration::from_millis(50)) {
                Ok(message) => return Ok(message),
                Err(RecvTimeoutError::Disconnected) => bail!("Microsoft Edge closed before the PDF was made."),
                Err(RecvTimeoutError::Timeout) if Instant::now() >= deadline => bail!("The page took too long to load."),
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
    }

    fn call_by(&mut self, ctx: &Ctx, method: &str, params: Value, deadline: Instant) -> Result<Value> {
        self.next_id += 1;
        let id = self.next_id;
        let mut message = json!({ "id": id, "method": method, "params": params });
        if let Some(session) = &self.session {
            message["sessionId"] = json!(session);
        }
        let mut bytes = serde_json::to_vec(&message)?;
        bytes.push(0);
        self.send.write_all(&bytes).map_err(|_| err!("Microsoft Edge closed before the PDF was made."))?;
        loop {
            let mut reply = self.receive(ctx, deadline)?;
            if reply["id"].as_u64() == Some(id) {
                if let Some(problem) = reply["error"]["message"].as_str() {
                    bail!("Microsoft Edge couldn't make the PDF: {problem}");
                }
                return Ok(reply["result"].take());
            }
            if reply["method"].is_string() {
                self.events.push(reply);
            }
        }
    }

    fn call(&mut self, ctx: &Ctx, method: &str, params: Value) -> Result<Value> {
        self.call_by(ctx, method, params, Instant::now() + Duration::from_secs(120))
    }

    fn wait_for(&mut self, ctx: &Ctx, event: &str, deadline: Instant) -> Result<()> {
        loop {
            if self.events.iter().any(|e| e["method"] == event) {
                return Ok(());
            }
            let message = self.receive(ctx, deadline)?;
            if message["method"].is_string() {
                self.events.push(message);
            }
        }
    }

    /// Runs a script in the page; `null` if it failed or didn't finish in time.
    fn evaluate(&mut self, ctx: &Ctx, script: &str) -> Result<Value> {
        let reply = self.call(ctx, "Runtime.evaluate", json!({ "expression": script, "awaitPromise": true, "returnByValue": true, "timeout": 10_000 }));
        match reply {
            Ok(mut v) => Ok(v["result"]["value"].take()),
            Err(e) if e.cancelled => Err(e),
            Err(_) => Ok(Value::Null),
        }
    }
}

pub struct Print {
    pub url: String,
    /// US Letter pages; otherwise one page as tall as the content.
    pub paginate: bool,
    /// Off for our own HTML, which needs no scripts.
    pub scripts: bool,
    /// The page's own `@page` rules set the size and margins.
    pub styled_for_print: bool,
    /// How long late images and fonts get after the page has loaded.
    pub settle: Duration,
}

pub struct Printed {
    pub pdf: Vec<u8>,
    pub title: String,
}

/// The tallest page a PDF reader accepts, in inches.
const MAX_INCHES: f64 = 200.0;

/// Scrolls through once so pictures that load on demand do, then waits briefly for them.
const LOAD_EVERYTHING: &str = "(async () => {
  const pause = ms => new Promise(r => setTimeout(r, ms));
  for (const img of document.images) img.loading = 'eager';
  for (let y = 0, i = 0; y < document.documentElement.scrollHeight && i < 60; y += innerHeight, i++) { scrollTo(0, y); await pause(30); }
  scrollTo(0, 0);
  await Promise.race([Promise.all([...document.images].filter(i => !i.complete).map(i => new Promise(r => { i.onload = i.onerror = r; }))), pause(4000)]);
  await Promise.race([document.fonts.ready, pause(2000)]);
})()";

/// Headers that stick to the window would otherwise be printed on every page.
const UNSTICK: &str = "for (const e of document.querySelectorAll('body *')) {
  const p = getComputedStyle(e).position;
  if (p === 'fixed') e.style.setProperty('position', 'absolute', 'important');
  else if (p === 'sticky') e.style.setProperty('position', 'static', 'important');
}";

pub fn print(ctx: &Ctx, job: &Print) -> Result<Printed> {
    ctx.check()?;
    let mut browser = Browser::start()?;
    let started = Instant::now() + Duration::from_secs(30);
    let target = browser.call_by(ctx, "Target.createTarget", json!({ "url": "about:blank" }), started)?;
    let attached = browser.call_by(ctx, "Target.attachToTarget", json!({ "targetId": target["targetId"], "flatten": true }), started)?;
    browser.session = attached["sessionId"].as_str().map(str::to_string);
    ctx.progress(0.2);

    browser.call(ctx, "Page.enable", json!({}))?;
    // The Mac renders in a window 816 by 1056: Letter width at 96 dots per inch.
    browser.call(ctx, "Emulation.setDeviceMetricsOverride", json!({ "width": 816, "height": 1056, "deviceScaleFactor": 1, "mobile": false }))?;
    browser.call(ctx, "Emulation.setEmulatedMedia", json!({ "media": "screen" }))?;
    if !job.scripts {
        browser.call(ctx, "Emulation.setScriptExecutionDisabled", json!({ "value": true }))?;
    }

    // Give up if the page never finishes loading.
    let deadline = Instant::now() + Duration::from_secs(45);
    let navigation = browser.call_by(ctx, "Page.navigate", json!({ "url": job.url }), deadline)?;
    if let Some(problem) = navigation["errorText"].as_str().filter(|t| !t.is_empty()) {
        bail!("{}", load_error(problem));
    }
    browser.wait_for(ctx, "Page.loadEventFired", deadline)?;
    ctx.progress(0.5);
    let until = Instant::now() + job.settle;
    while Instant::now() < until {
        ctx.check()?;
        std::thread::sleep(Duration::from_millis(25));
    }
    if job.scripts {
        browser.evaluate(ctx, LOAD_EVERYTHING)?;
    }
    let title = browser.evaluate(ctx, "document.title")?.as_str().unwrap_or("").to_string();
    ctx.progress(0.7);

    let mut options = json!({
        "printBackground": true,
        "marginTop": 0, "marginBottom": 0, "marginLeft": 0, "marginRight": 0,
        "paperWidth": 8.5, "paperHeight": 11,
        "preferCSSPageSize": false,
        "generateDocumentOutline": true,
        "generateTaggedPDF": true,
    });
    if job.styled_for_print {
        options["preferCSSPageSize"] = json!(true);
        // Without this the protocol's zero margins would win over the page's own.
        if let Some(map) = options.as_object_mut() {
            for margin in ["marginTop", "marginBottom", "marginLeft", "marginRight"] {
                map.remove(margin);
            }
        }
    } else if job.paginate {
        if job.scripts {
            browser.evaluate(ctx, UNSTICK)?;
        }
        options["marginTop"] = json!(0.4);
        options["marginBottom"] = json!(0.4);
    } else {
        let metrics = browser.call(ctx, "Page.getLayoutMetrics", json!({}))?;
        let pixels = metrics["cssContentSize"]["height"].as_f64().unwrap_or(1056.0);
        // A hair taller than the content, so rounding can't spill onto a second page.
        options["paperHeight"] = json!(((pixels + 4.0) / 96.0).clamp(1.0, MAX_INCHES));
    }
    let reply = browser.call(ctx, "Page.printToPDF", options)?;
    let pdf = reply["data"].as_str().and_then(decode_base64).ok_or_else(|| err!("Microsoft Edge didn't return a PDF."))?;
    ctx.progress(0.95);
    Ok(Printed { pdf, title })
}

fn load_error(code: &str) -> String {
    let reason = match code {
        c if c.contains("NAME_NOT_RESOLVED") => "a server with that name couldn't be found",
        c if c.contains("INTERNET_DISCONNECTED") => "this PC isn't connected to the internet",
        c if c.contains("CONNECTION_REFUSED") => "the server refused the connection",
        c if c.contains("TIMED_OUT") => "the server took too long to answer",
        c if c.contains("CERT") || c.contains("SSL") => "a secure connection couldn't be made",
        c if c.contains("FILE_NOT_FOUND") => "there's no file at that address",
        _ => code,
    };
    format!("Couldn't load the page: {reason}.")
}

fn decode_base64(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let (mut bits, mut count) = (0u32, 0);
    for byte in text.bytes() {
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => break,
            b'\r' | b'\n' => continue,
            _ => return None,
        };
        bits = bits << 6 | value as u32;
        count += 6;
        if count >= 8 {
            count -= 8;
            out.push((bits >> count) as u8);
        }
    }
    Some(out)
}

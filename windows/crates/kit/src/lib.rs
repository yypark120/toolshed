//! What every tool crate shares. A tool is a [`ToolDef`]: a description of its page ([`Ui`]) plus
//! plain functions that do the work. Tool code never touches the window, so the app, the command
//! line and the MCP server all run the same functions, and `cargo test` can check them headlessly.
//!
//! Three page shapes cover almost every tool:
//!
//! * [`Ui::Files`]: drop files, set options, run. Set `each` (one output per input), `combine`
//!   (all inputs into one output) or `inspect` (read a file and show a report, saving nothing).
//! * [`Ui::Text`]: text in, text out, live. Set `text`.
//! * [`Ui::Custom`]: its own view in `app/ui/tools/<view>.js`, talking to `call`.

mod error;
pub mod ffmpeg;
pub mod get;
pub mod paths;
pub mod pkg;
pub mod shell;
mod spec;

pub use error::{Result, ToolError};
pub use serde_json::{json, Value};
pub use spec::*;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// The option values for one run: a JSON object keyed by [`Field::id`]. Every field is present
/// (the page and the command line both fill in defaults), but the helpers below still fall back.
pub type Opts = Value;

/// What a running tool can see of its surroundings.
#[derive(Clone)]
pub struct Ctx {
    progress: Arc<dyn Fn(f64) + Send + Sync>,
    emit: Arc<dyn Fn(&str, Value) + Send + Sync>,
    cancel: Arc<AtomicBool>,
    /// Every input of this run, for tools that share work between files (a batch rename numbering
    /// its files). Empty outside a Files run.
    pub batch: Arc<Vec<PathBuf>>,
}

impl Ctx {
    pub fn new(
        progress: impl Fn(f64) + Send + Sync + 'static,
        emit: impl Fn(&str, Value) + Send + Sync + 'static,
        cancel: Arc<AtomicBool>,
        batch: Vec<PathBuf>,
    ) -> Self {
        Ctx { progress: Arc::new(progress), emit: Arc::new(emit), cancel, batch: Arc::new(batch) }
    }

    /// A context that reports nowhere and is never cancelled (tests, simple calls).
    pub fn silent() -> Self {
        Ctx::new(|_| {}, |_, _| {}, Arc::new(AtomicBool::new(false)), Vec::new())
    }

    /// Progress of the current unit of work, 0…1. Until the first call the page shows an
    /// indeterminate bar.
    pub fn progress(&self, fraction: f64) {
        (self.progress)(fraction.clamp(0.0, 1.0));
    }

    /// Sends an event to the tool's own view (custom pages listen with `api.on(name, …)`).
    pub fn emit(&self, name: &str, payload: Value) {
        (self.emit)(name, payload);
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    /// Returns the cancellation error once the user has pressed Cancel. Call it between steps of
    /// long work; `shell::run` checks it for you while a program runs.
    pub fn check(&self) -> Result<()> {
        if self.is_cancelled() {
            Err(ToolError::cancelled())
        } else {
            Ok(())
        }
    }

    pub fn cancel_flag(&self) -> Arc<AtomicBool> {
        self.cancel.clone()
    }

    /// The same context with progress mapped into `from…to` of the parent's bar, for work with
    /// several stages.
    pub fn slice(&self, from: f64, to: f64) -> Ctx {
        let parent = self.progress.clone();
        Ctx {
            progress: Arc::new(move |f| parent(from + (to - from) * f)),
            emit: self.emit.clone(),
            cancel: self.cancel.clone(),
            batch: self.batch.clone(),
        }
    }
}

/// What a text tool shows for the current input.
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct TextOut {
    /// The main output box. Plain text.
    pub output: String,
    /// The output is an error message: shown in red, Copy disabled.
    pub error: bool,
    /// Labelled values under the output, each with its own Copy button (hashes, conversions…).
    pub rows: Vec<Row>,
    /// Optional rich output shown instead of `output`. Must already be safe HTML: escape anything
    /// that came from the user with [`escape_html`]. Classes `hl`, `add`, `del`, `dim` are styled.
    pub html: Option<String>,
}

#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct Row {
    pub label: String,
    pub value: String,
    /// Copied without going into clipboard histories.
    pub secret: bool,
}

impl TextOut {
    pub fn text(output: impl Into<String>) -> Self {
        TextOut { output: output.into(), ..Default::default() }
    }
    pub fn error(message: impl Into<String>) -> Self {
        TextOut { output: message.into(), error: true, ..Default::default() }
    }
    pub fn rows(rows: Vec<(&str, String)>) -> Self {
        TextOut { rows: rows.into_iter().map(|(l, v)| Row { label: l.into(), value: v, secret: false }).collect(), ..Default::default() }
    }
    pub fn with_row(mut self, label: &str, value: impl Into<String>) -> Self {
        self.rows.push(Row { label: label.into(), value: value.into(), secret: false });
        self
    }
    pub fn with_html(mut self, html: impl Into<String>) -> Self {
        self.html = Some(html.into());
        self
    }
}

/// What an `inspect` tool shows for one file: a block of text, labelled rows, or both.
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct Report {
    pub text: String,
    pub rows: Vec<Row>,
}

impl Report {
    pub fn text(text: impl Into<String>) -> Self {
        Report { text: text.into(), rows: Vec::new() }
    }
    pub fn rows(rows: Vec<(&str, String)>) -> Self {
        Report { text: String::new(), rows: rows.into_iter().map(|(l, v)| Row { label: l.into(), value: v, secret: false }).collect() }
    }
}

pub type EachFn = fn(&Ctx, &Path, &Opts) -> Result<PathBuf>;
pub type CombineFn = fn(&Ctx, &[PathBuf], &Opts) -> Result<PathBuf>;
pub type InspectFn = fn(&Ctx, &Path, &Opts) -> Result<Report>;
pub type TextFn = fn(&str, &Opts) -> TextOut;
pub type CallFn = fn(&Ctx, &str, &Value) -> Result<Value>;

/// One tool's implementation, registered under its catalog id.
#[derive(Clone, Copy)]
pub struct ToolDef {
    pub id: &'static str,
    /// Describes the page. Called whenever the page opens, so it may look at what's installed.
    pub ui: fn() -> Ui,
    /// Files, one at a time: write a new file (see [`paths::beside`]) and return where it is.
    /// Never overwrite the input. Returning a folder is fine (Split PDF, Extract Frames).
    pub each: Option<EachFn>,
    /// Files, all at once into one result (Merge PDFs).
    pub combine: Option<CombineFn>,
    /// Files, read-only: the report is shown on the page (Media Info).
    pub inspect: Option<InspectFn>,
    /// Text in, text out. Called on every keystroke, so keep it quick and never panic.
    pub text: Option<TextFn>,
    /// Anything else a custom view needs: `call(ctx, action, args)`. Runs off the UI thread and may
    /// take as long as it likes; check `ctx` for cancellation.
    pub call: Option<CallFn>,
}

impl ToolDef {
    pub const fn new(id: &'static str, ui: fn() -> Ui) -> Self {
        ToolDef { id, ui, each: None, combine: None, inspect: None, text: None, call: None }
    }
    pub const fn each(mut self, f: EachFn) -> Self {
        self.each = Some(f);
        self
    }
    pub const fn combine(mut self, f: CombineFn) -> Self {
        self.combine = Some(f);
        self
    }
    pub const fn inspect(mut self, f: InspectFn) -> Self {
        self.inspect = Some(f);
        self
    }
    pub const fn text(mut self, f: TextFn) -> Self {
        self.text = Some(f);
        self
    }
    pub const fn call(mut self, f: CallFn) -> Self {
        self.call = Some(f);
        self
    }
}

// MARK: Reading options

pub fn opt_str<'a>(opts: &'a Opts, key: &str) -> &'a str {
    opts.get(key).and_then(Value::as_str).unwrap_or("")
}

pub fn opt_f64(opts: &Opts, key: &str, default: f64) -> f64 {
    match opts.get(key) {
        Some(Value::Number(n)) => n.as_f64().unwrap_or(default),
        Some(Value::String(s)) => s.trim().parse().unwrap_or(default),
        _ => default,
    }
}

pub fn opt_i64(opts: &Opts, key: &str, default: i64) -> i64 {
    opt_f64(opts, key, default as f64).round() as i64
}

pub fn opt_bool(opts: &Opts, key: &str) -> bool {
    match opts.get(key) {
        Some(Value::Bool(b)) => *b,
        Some(Value::String(s)) => matches!(s.as_str(), "true" | "1" | "yes" | "on"),
        Some(Value::Number(n)) => n.as_f64().unwrap_or(0.0) != 0.0,
        _ => false,
    }
}

/// A file or folder option; `None` when it was left empty.
pub fn opt_path(opts: &Opts, key: &str) -> Option<PathBuf> {
    let s = opt_str(opts, key).trim();
    (!s.is_empty()).then(|| PathBuf::from(s))
}

/// Escapes text for [`TextOut::html`].
pub fn escape_html(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(c),
        }
    }
    out
}

/// "1:23", "83", "1:02:03.5" → seconds, and back.
pub mod timecode {
    pub fn parse(s: &str) -> Option<f64> {
        let t = s.trim();
        if t.is_empty() {
            return None;
        }
        let mut total = 0.0;
        for part in t.split(':') {
            let v: f64 = part.trim().parse().ok()?;
            if !v.is_finite() || v < 0.0 {
                return None;
            }
            total = total * 60.0 + v;
        }
        // Anything past ~100 days isn't a real media time; treat it as invalid.
        (total <= 10_000_000.0).then_some(total)
    }

    pub fn format(s: f64) -> String {
        if !s.is_finite() || !(0.0..1e9).contains(&s) {
            return "0:00".into();
        }
        let whole = s as u64;
        let frac = s - whole as f64;
        let base = if whole >= 3600 {
            format!("{}:{:02}:{:02}", whole / 3600, whole / 60 % 60, whole % 60)
        } else {
            format!("{}:{:02}", whole / 60, whole % 60)
        };
        if frac >= 0.05 {
            format!("{base}.{}", (frac * 10.0) as u64)
        } else {
            base
        }
    }
}

/// "1.2 MB"-style sizes, the way File Explorer writes them.
pub fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["bytes", "KB", "MB", "GB", "TB"];
    if bytes < 1024 {
        return format!("{bytes} bytes");
    }
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if value >= 100.0 {
        format!("{value:.0} {}", UNITS[unit])
    } else if value >= 10.0 {
        format!("{value:.1} {}", UNITS[unit])
    } else {
        format!("{value:.2} {}", UNITS[unit])
    }
}

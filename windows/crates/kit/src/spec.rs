//! The description of a tool's page. The app turns it into Fluent controls; the command line and
//! the MCP server turn the same fields into flags and JSON properties.

use serde::Serialize;
use serde_json::{json, Value};

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Ui {
    Files(FilesUi),
    Text(TextUi),
    Custom(CustomUi),
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum Mode {
    /// Each input becomes one output (`ToolDef::each`).
    Each,
    /// All inputs become one output (`ToolDef::combine`); the list can be reordered.
    Combine,
    /// Each input is read and reported on (`ToolDef::inspect`); nothing is saved.
    Inspect,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum Preview {
    /// Before and after, side by side.
    Full,
    /// Only the result (the tool shows its own input, or the input has no preview).
    ResultOnly,
    None,
}

/// Drop files → set options → run.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FilesUi {
    /// Lowercase extensions without the dot. Empty means any file. `"folder"` allows folders.
    pub accepts: Vec<String>,
    pub mode: Mode,
    /// The main button ("Compress", "Merge PDFs").
    pub action: String,
    pub multiple: bool,
    pub preview: Preview,
    /// The results are the inputs themselves under new names (Batch Rename).
    pub moves_inputs: bool,
    pub options: Vec<Field>,
    /// Command-line programs the tool needs; the page shows how to install a missing one.
    pub requires: Vec<String>,
    /// A line of plain text under the options.
    pub note: String,
    /// The files are independent and the work is CPU-bound, so the app may run several at once,
    /// one per core. Leave off for tools that start their own multi-threaded program (FFmpeg) or
    /// that read `ctx.batch` to share work between files.
    pub parallel: bool,
    /// The page is `app/ui/tools/<tool id>.js`, which builds on the standard page (to add a
    /// player, a live preview, a line about the file).
    pub view: bool,
}

impl FilesUi {
    pub fn new(accepts: &[&str], action: &str) -> Self {
        FilesUi {
            accepts: accepts.iter().map(|s| s.to_string()).collect(),
            mode: Mode::Each,
            action: action.into(),
            multiple: true,
            preview: Preview::Full,
            moves_inputs: false,
            options: Vec::new(),
            requires: Vec::new(),
            note: String::new(),
            parallel: false,
            view: false,
        }
    }
    pub fn parallel(mut self) -> Self {
        self.parallel = true;
        self
    }
    /// The tool has its own page module, `app/ui/tools/<tool id>.js`, built on the standard one.
    pub fn own_view(mut self) -> Self {
        self.view = true;
        self
    }
    pub fn combine(mut self) -> Self {
        self.mode = Mode::Combine;
        self
    }
    pub fn inspect(mut self) -> Self {
        self.mode = Mode::Inspect;
        self.preview = Preview::None;
        self
    }
    pub fn single(mut self) -> Self {
        self.multiple = false;
        self
    }
    pub fn preview(mut self, p: Preview) -> Self {
        self.preview = p;
        self
    }
    pub fn moves_inputs(mut self) -> Self {
        self.moves_inputs = true;
        self
    }
    pub fn options(mut self, fields: Vec<Field>) -> Self {
        self.options = fields;
        self
    }
    pub fn requires(mut self, program: &str) -> Self {
        self.requires.push(program.into());
        self
    }
    pub fn note(mut self, text: &str) -> Self {
        self.note = text.into();
        self
    }
    pub fn ui(self) -> Ui {
        Ui::Files(self)
    }
}

/// Input text on top, live output below.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TextUi {
    pub input_label: String,
    pub output_label: String,
    pub placeholder: String,
    /// No input box: the tool generates its output from the options alone (UUIDs, passwords).
    /// The page adds a Generate button; each press passes a new number in `opts["_nonce"]`.
    pub generator: bool,
    /// Extensions whose text can be dropped onto the input box.
    pub accepts: Vec<String>,
    pub options: Vec<Field>,
    /// Text the input starts with.
    pub sample: String,
    /// The page is `app/ui/tools/<tool id>.js`, which builds on the standard page (to add a
    /// button or a control of its own).
    pub view: bool,
}

impl TextUi {
    pub fn new() -> Self {
        TextUi {
            input_label: "Input".into(),
            output_label: "Output".into(),
            placeholder: String::new(),
            generator: false,
            accepts: Vec::new(),
            options: Vec::new(),
            sample: String::new(),
            view: false,
        }
    }
    pub fn labels(mut self, input: &str, output: &str) -> Self {
        self.input_label = input.into();
        self.output_label = output.into();
        self
    }
    pub fn placeholder(mut self, text: &str) -> Self {
        self.placeholder = text.into();
        self
    }
    pub fn generator(mut self) -> Self {
        self.generator = true;
        self
    }
    /// The tool has its own page module, `app/ui/tools/<tool id>.js`, built on the standard one.
    pub fn own_view(mut self) -> Self {
        self.view = true;
        self
    }
    pub fn accepts(mut self, exts: &[&str]) -> Self {
        self.accepts = exts.iter().map(|s| s.to_string()).collect();
        self
    }
    pub fn options(mut self, fields: Vec<Field>) -> Self {
        self.options = fields;
        self
    }
    pub fn sample(mut self, text: &str) -> Self {
        self.sample = text.into();
        self
    }
    pub fn ui(self) -> Ui {
        Ui::Text(self)
    }
}

impl Default for TextUi {
    fn default() -> Self {
        Self::new()
    }
}

/// A page with its own view: `app/ui/tools/<view>.js`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomUi {
    pub view: String,
    pub requires: Vec<String>,
    /// Extensions of files the view takes (so files sent from search or another tool reach it).
    pub accepts: Vec<String>,
}

impl CustomUi {
    pub fn new(view: &str) -> Self {
        CustomUi { view: view.into(), requires: Vec::new(), accepts: Vec::new() }
    }
    pub fn requires(mut self, program: &str) -> Self {
        self.requires.push(program.into());
        self
    }
    pub fn accepts(mut self, exts: &[&str]) -> Self {
        self.accepts = exts.iter().map(|s| s.to_string()).collect();
        self
    }
    pub fn ui(self) -> Ui {
        Ui::Custom(self)
    }
}

/// One option on a tool's page.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Field {
    /// The key in [`Opts`](crate::Opts). snake_case; the command line shows it as `--kebab-case`.
    pub id: String,
    pub label: String,
    #[serde(flatten)]
    pub kind: FieldKind,
    /// A caption under the control.
    pub help: String,
    /// Show the field only while another field has one of these values.
    pub show_if: Option<Condition>,
    /// One-click values beside a number or slider ("10 MB", "2×").
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub presets: Vec<Preset>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Preset {
    pub label: String,
    pub value: f64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Condition {
    pub field: String,
    pub any_of: Vec<Value>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum FieldKind {
    /// A drop-down; with `segmented`, a row of buttons (use for up to about four short choices).
    Select { options: Vec<Choice>, default: String, segmented: bool },
    Slider { min: f64, max: f64, step: f64, default: f64, unit: String },
    Number { min: f64, max: f64, step: f64, default: f64, unit: String },
    Toggle { default: bool },
    Text { default: String, placeholder: String, multiline: bool, secret: bool },
    Color { default: String },
    /// Another file the tool needs (a logo, an .srt). The value is its path, or "".
    File { accepts: Vec<String> },
    Folder,
    /// A line of explanation among the options; has no value.
    Note,
}

#[derive(Debug, Clone, Serialize)]
pub struct Choice {
    pub value: String,
    pub label: String,
}

impl Field {
    fn make(id: &str, label: &str, kind: FieldKind) -> Field {
        Field { id: id.into(), label: label.into(), kind, help: String::new(), show_if: None, presets: Vec::new() }
    }

    /// `choices` are `(value, label)` pairs.
    pub fn select(id: &str, label: &str, choices: &[(&str, &str)], default: &str) -> Field {
        let options = choices.iter().map(|(v, l)| Choice { value: v.to_string(), label: l.to_string() }).collect();
        Field::make(id, label, FieldKind::Select { options, default: default.into(), segmented: false })
    }
    pub fn segmented(id: &str, label: &str, choices: &[(&str, &str)], default: &str) -> Field {
        let options = choices.iter().map(|(v, l)| Choice { value: v.to_string(), label: l.to_string() }).collect();
        Field::make(id, label, FieldKind::Select { options, default: default.into(), segmented: true })
    }
    pub fn slider(id: &str, label: &str, min: f64, max: f64, step: f64, default: f64, unit: &str) -> Field {
        Field::make(id, label, FieldKind::Slider { min, max, step, default, unit: unit.into() })
    }
    pub fn number(id: &str, label: &str, min: f64, max: f64, step: f64, default: f64, unit: &str) -> Field {
        Field::make(id, label, FieldKind::Number { min, max, step, default, unit: unit.into() })
    }
    pub fn toggle(id: &str, label: &str, default: bool) -> Field {
        Field::make(id, label, FieldKind::Toggle { default })
    }
    pub fn text(id: &str, label: &str, default: &str, placeholder: &str) -> Field {
        Field::make(id, label, FieldKind::Text { default: default.into(), placeholder: placeholder.into(), multiline: false, secret: false })
    }
    pub fn multiline(id: &str, label: &str, default: &str, placeholder: &str) -> Field {
        Field::make(id, label, FieldKind::Text { default: default.into(), placeholder: placeholder.into(), multiline: true, secret: false })
    }
    pub fn password(id: &str, label: &str) -> Field {
        Field::make(id, label, FieldKind::Text { default: String::new(), placeholder: String::new(), multiline: false, secret: true })
    }
    /// `default` is "#rrggbb".
    pub fn color(id: &str, label: &str, default: &str) -> Field {
        Field::make(id, label, FieldKind::Color { default: default.into() })
    }
    pub fn file(id: &str, label: &str, accepts: &[&str]) -> Field {
        Field::make(id, label, FieldKind::File { accepts: accepts.iter().map(|s| s.to_string()).collect() })
    }
    pub fn folder(id: &str, label: &str) -> Field {
        Field::make(id, label, FieldKind::Folder)
    }
    pub fn note(text: &str) -> Field {
        Field::make("", text, FieldKind::Note)
    }

    pub fn help(mut self, text: &str) -> Field {
        self.help = text.into();
        self
    }
    /// One-click values for a number or slider: `(label, value)` pairs, shown as small buttons.
    pub fn presets(mut self, presets: &[(&str, f64)]) -> Field {
        self.presets = presets.iter().map(|(label, value)| Preset { label: label.to_string(), value: *value }).collect();
        self
    }
    /// Show only while `field` is one of `values`.
    pub fn when(mut self, field: &str, values: &[&str]) -> Field {
        self.show_if = Some(Condition { field: field.into(), any_of: values.iter().map(|v| json!(v)).collect() });
        self
    }
    /// Show only while the toggle `field` is on.
    pub fn when_on(mut self, field: &str) -> Field {
        self.show_if = Some(Condition { field: field.into(), any_of: vec![json!(true)] });
        self
    }
    pub fn when_off(mut self, field: &str) -> Field {
        self.show_if = Some(Condition { field: field.into(), any_of: vec![json!(false)] });
        self
    }

    /// The value the field starts with; `None` for notes.
    pub fn default_value(&self) -> Option<Value> {
        Some(match &self.kind {
            FieldKind::Select { default, .. } => json!(default),
            FieldKind::Slider { default, .. } | FieldKind::Number { default, .. } => json!(default),
            FieldKind::Toggle { default } => json!(default),
            FieldKind::Text { default, .. } => json!(default),
            FieldKind::Color { default } => json!(default),
            FieldKind::File { .. } | FieldKind::Folder => json!(""),
            FieldKind::Note => return None,
        })
    }
}

impl Ui {
    pub fn options(&self) -> &[Field] {
        match self {
            Ui::Files(f) => &f.options,
            Ui::Text(t) => &t.options,
            Ui::Custom(_) => &[],
        }
    }

    /// Every option at its default, as the page would send it.
    pub fn default_opts(&self) -> Value {
        let mut map = serde_json::Map::new();
        for f in self.options() {
            if let Some(v) = f.default_value() {
                map.insert(f.id.clone(), v);
            }
        }
        Value::Object(map)
    }
}

/// Common extension lists for `FilesUi::new`.
pub mod ext {
    pub const VIDEO: &[&str] = &["mp4", "mov", "m4v", "mkv", "webm", "avi", "wmv", "flv", "mpg", "mpeg", "ts", "mts", "m2ts", "3gp", "ogv"];
    pub const AUDIO: &[&str] = &["mp3", "m4a", "wav", "flac", "aac", "ogg", "opus", "aiff", "aif", "wma", "caf", "m4b", "oga"];
    pub const IMAGE: &[&str] = &["jpg", "jpeg", "png", "heic", "heif", "tif", "tiff", "webp", "gif", "bmp", "avif", "ico"];
    pub const PDF: &[&str] = &["pdf"];
    pub const ANY: &[&str] = &[];

    /// Joins lists: `ext::join(&[ext::VIDEO, ext::AUDIO])`.
    pub fn join(lists: &[&[&'static str]]) -> Vec<&'static str> {
        lists.iter().flat_map(|l| l.iter().copied()).collect()
    }
}

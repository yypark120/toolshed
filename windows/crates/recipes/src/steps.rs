//! Which tools can be a step, what each takes and makes, and which of its options a step shows.
//! The settings come from the tool's own option fields, so a step looks and validates like the
//! tool's page; options a step doesn't show stay at the tool's defaults. Ported from
//! `Components/RecipeSteps.swift`.

use std::path::Path;
use toolshed_kit::{ext, paths, Field, FieldKind, Ui, Value};
use toolshed_registry as registry;

/// What a step takes and makes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Image,
    Pdf,
    Video,
    Audio,
    Document,
    Text,
    Archive,
    Other,
    Any,
}

const DOCUMENTS: &[&str] = &[
    "docx", "doc", "rtf", "odt", "pages", "pptx", "ppt", "odp", "key", "xlsx", "xls", "csv", "ods", "numbers", "txt", "html", "md",
];

impl Kind {
    pub fn accepts(self, path: &Path) -> bool {
        let ext = paths::extension(path);
        let has = |list: &[&str]| list.contains(&ext.as_str());
        match self {
            Kind::Image => has(ext::IMAGE) || ext == "svg",
            Kind::Pdf => has(ext::PDF),
            Kind::Video => has(ext::VIDEO),
            Kind::Audio => has(ext::AUDIO),
            Kind::Document => has(DOCUMENTS),
            Kind::Text => ext == "markdown" || ext == "md" || toolshed_core::uti::types_of_extension(&ext).contains(&"public.plain-text"),
            Kind::Archive => registry::is_archive(path),
            Kind::Other => false,
            Kind::Any => true,
        }
    }

    /// "an image", "a PDF": for saying why a file was refused.
    pub fn described(self) -> &'static str {
        match self {
            Kind::Image => "an image",
            Kind::Pdf => "a PDF",
            Kind::Video => "a video",
            Kind::Audio => "an audio file",
            Kind::Document => "a document",
            Kind::Text => "a text file",
            Kind::Archive => "an archive",
            Kind::Other | Kind::Any => "a file",
        }
    }

    /// The plural, for "Drop images here".
    pub fn noun(self) -> &'static str {
        match self {
            Kind::Image => "images",
            Kind::Pdf => "PDFs",
            Kind::Video => "videos",
            Kind::Audio => "audio files",
            Kind::Document => "documents",
            Kind::Text => "text files",
            Kind::Archive => "archives",
            Kind::Other | Kind::Any => "files",
        }
    }

    /// Extensions for the file picker. Empty leaves the picker open to any file.
    pub fn extensions(self) -> Vec<&'static str> {
        match self {
            Kind::Image => ext::IMAGE.to_vec(),
            Kind::Pdf => ext::PDF.to_vec(),
            Kind::Video => ext::VIDEO.to_vec(),
            Kind::Audio => ext::AUDIO.to_vec(),
            Kind::Text => vec!["txt", "text", "md", "markdown", "log"],
            Kind::Document | Kind::Archive | Kind::Other | Kind::Any => Vec::new(),
        }
    }
}

pub struct StepDef {
    /// What a saved recipe calls this step. The tool's id, except for the two halves of Zip & Unzip.
    pub kind: &'static str,
    pub tool: &'static str,
    /// Overrides the catalog name.
    pub title: &'static str,
    pub inputs: &'static [Kind],
    /// `None` keeps the files the kind they were.
    pub output: Option<Kind>,
    /// Turns all the files into one.
    pub combines: bool,
    /// Ids of the tool's option fields that the step offers.
    shows: &'static [&'static str],
    /// Starting values that differ from the tool's own, as JSON (the Mac's step defaults).
    starts: &'static str,
    /// Values the step always runs with, as JSON.
    fixed: &'static str,
    /// `(field, label)` where the tool's label only makes sense beside options the step hides.
    labels: &'static [(&'static str, &'static str)],
}

const fn step(kind: &'static str, inputs: &'static [Kind], output: Option<Kind>) -> StepDef {
    StepDef { kind, tool: kind, title: "", inputs, output, combines: false, shows: &[], starts: "", fixed: "", labels: &[] }
}

impl StepDef {
    const fn shows(mut self, fields: &'static [&'static str]) -> Self {
        self.shows = fields;
        self
    }
    const fn starts(mut self, json: &'static str) -> Self {
        self.starts = json;
        self
    }
    const fn fixed(mut self, json: &'static str) -> Self {
        self.fixed = json;
        self
    }
    const fn labels(mut self, labels: &'static [(&'static str, &'static str)]) -> Self {
        self.labels = labels;
        self
    }
    const fn combines(mut self) -> Self {
        self.combines = true;
        self
    }
    const fn of(mut self, tool: &'static str, title: &'static str) -> Self {
        self.tool = tool;
        self.title = title;
        self
    }
}

use Kind::{Any, Archive, Audio, Document, Image, Other, Pdf, Text, Video};

const IMAGES: &[Kind] = &[Image];
const PDFS: &[Kind] = &[Pdf];
const VIDEOS: &[Kind] = &[Video];
const SOUNDS: &[Kind] = &[Audio, Video];
const I: Option<Kind> = Some(Image);
const P: Option<Kind> = Some(Pdf);
const V: Option<Kind> = Some(Video);
const A: Option<Kind> = Some(Audio);

/// In the Mac's order, which is the order the editor lists them.
pub static STEPS: &[StepDef] = &[
    step("convert-images", IMAGES, I).shows(&["format"]),
    step("resize-images", IMAGES, I).shows(&["pixels"]).starts(r#"{"pixels":2000}"#).fixed(r#"{"mode":"longest"}"#).labels(&[("pixels", "Longest side")]),
    step("compress-images", IMAGES, I).shows(&["quality"]).fixed(r#"{"format":"jpeg","limit_size":false}"#),
    step("rotate-images", IMAGES, I).shows(&["turn"]),
    step("crop-images", IMAGES, I).shows(&["mode", "ratio"]),
    step("upscale-image", IMAGES, I).shows(&["factor"]),
    step("remove-metadata", IMAGES, I),
    step("remove-background", IMAGES, I),
    step("blur-faces", IMAGES, I).shows(&["style"]),
    step("watermark", &[Image, Pdf], None)
        .shows(&["text"])
        .fixed(r#"{"kind":"text","color":"dark","position":"diagonal","size":50,"opacity":25}"#),
    step("beautify-screenshot", IMAGES, I).shows(&["background"]),
    step("app-icon", IMAGES, Some(Any)).shows(&["rounded"]).labels(&[("rounded", "Rounded corners")]),
    step("stitch-images", IMAGES, I).shows(&["layout"]).combines(),
    step("images-to-pdf", IMAGES, P).combines(),
    step("merge-pdfs", PDFS, P).combines(),
    step("split-pdf", PDFS, P).shows(&["every"]),
    step("delete-pages", PDFS, P).shows(&["pages"]).starts(r#"{"pages":"1"}"#),
    step("extract-pages", PDFS, P).shows(&["pages"]).starts(r#"{"pages":"1"}"#),
    step("crop-pdf", PDFS, P).shows(&["padding"]).fixed(r#"{"mode":"auto"}"#),
    step("page-numbers", PDFS, P),
    step("watermark-pdf", PDFS, P)
        .shows(&["text"])
        .starts(r#"{"text":"CONFIDENTIAL"}"#)
        .fixed(r#"{"color":"dark","position":"diagonal","size":50,"opacity":20}"#),
    step("ocr-pdf", PDFS, P),
    step("compress-pdf", PDFS, P).shows(&["level"]),
    step("pdf-to-images", PDFS, I).shows(&["format"]),
    step("pdf-to-csv", PDFS, Some(Document)),
    step("convert-documents", &[Document, Text], Some(Document)).shows(&["format"]),
    step("word-to-pdf", &[Document], P),
    step("powerpoint-to-pdf", &[Document], P),
    step("excel-to-pdf", &[Document], P),
    step("markdown-to-pdf", &[Text], P).shows(&["style"]),
    step("extract-text", &[Image, Pdf], Some(Text)),
    step("compress-video", VIDEOS, V).shows(&["target_mb"]).fixed(r#"{"mode":"size","hevc":false}"#).labels(&[("target_mb", "Target size")]),
    step("convert-video", VIDEOS, V).shows(&["target"]),
    step("resize-video", VIDEOS, V).shows(&["height"]),
    step("crop-rotate-video", VIDEOS, V).shows(&["rotate", "crop"]),
    step("trim-video", VIDEOS, V).shows(&["start", "end"]).starts(r#"{"start":"0:00","end":"0:30"}"#).fixed(r#"{"mode":"keep","fast":false}"#),
    step("change-speed", VIDEOS, V).shows(&["speed"]),
    step("reverse-video", VIDEOS, V).shows(&["audio", "boomerang"]),
    step("stabilize-video", VIDEOS, V).shows(&["strength"]),
    step("mute-video", VIDEOS, V),
    step("add-subtitles", VIDEOS, V).shows(&["style"]).fixed(r#"{"source":"speech","size":"medium"}"#),
    step("extract-frames", VIDEOS, I).shows(&["seconds"]).fixed(r#"{"mode":"interval","jpeg":false}"#),
    step("video-to-gif", VIDEOS, Some(Other)).shows(&["width"]).fixed(r#"{"fps":15,"start":"","length":""}"#),
    step("merge-videos", VIDEOS, V).combines(),
    step("extract-audio", VIDEOS, A),
    step("convert-audio", SOUNDS, A).shows(&["format"]),
    step("clean-audio", SOUNDS, None).shows(&["strength"]),
    step("even-loudness", SOUNDS, None).shows(&["target"]),
    step("tempo-pitch", &[Audio], A).shows(&["percent", "semitones", "format"]),
    step("trim-audio", &[Audio], A).shows(&["start", "end"]).starts(r#"{"start":"0:00","end":"0:30"}"#).fixed(r#"{"mode":"keep","fast":false}"#),
    step("split-media", SOUNDS, None).shows(&["parts"]).fixed(r#"{"mode":"parts"}"#),
    step("merge-audio", &[Audio], A).combines(),
    step("bpm-finder", &[Audio], A).of("bpm-finder", "Tag BPM and key"),
    step("transcribe", SOUNDS, Some(Text)),
    step("batch-rename", &[Any], None).shows(&["prefix", "suffix"]),
    step("find-replace-files", &[Text], Some(Text)).shows(&["find", "replace"]),
    step("zip", &[Any], Some(Archive)).of("zip-unzip", "Zip").combines().fixed(r#"{"action":"zip"}"#),
    step("unzip", &[Archive], Some(Any)).of("zip-unzip", "Unzip").fixed(r#"{"action":"extract"}"#),
];

pub fn find(kind: &str) -> Option<&'static StepDef> {
    STEPS.iter().find(|s| s.kind == kind)
}

/// How the engine carries a step out.
#[derive(PartialEq, Debug)]
pub(crate) enum Runs {
    /// The tool's own `each` or `combine` function.
    Files,
    /// The tool only reports what it read; the step saves that as a text file.
    Report,
    Transcribe,
    FindReplace,
}

impl StepDef {
    /// How this step can be run in this build, or `None` if its tool isn't built yet.
    pub(crate) fn runs(&self) -> Option<Runs> {
        let def = registry::find(self.tool)?;
        match self.kind {
            "transcribe" => def.call.map(|_| Runs::Transcribe),
            // Done here: the tool's own page works on a preview it keeps, which a step mustn't touch.
            "find-replace-files" => Some(Runs::FindReplace),
            "extract-text" => def.inspect.map(|_| Runs::Report),
            _ if self.combines => def.combine.map(|_| Runs::Files),
            _ => def.each.map(|_| Runs::Files),
        }
    }

    pub fn available(&self) -> bool {
        self.runs().is_some()
    }

    pub fn title(&self) -> String {
        if !self.title.is_empty() {
            return self.title.to_string();
        }
        registry::catalog().tool(self.tool).map(|t| toolshed_core::sentence_case(&t.name)).unwrap_or_else(|| self.kind.to_string())
    }

    /// The tool's options that the step shows, with the step's starting values as their defaults.
    pub fn fields(&self) -> Vec<Field> {
        let mut fields: Vec<Field> = match self.kind {
            "find-replace-files" => vec![Field::text("find", "Find", "", ""), Field::text("replace", "Replace with", "", "")],
            "batch-rename" => vec![Field::text("prefix", "Add before name", "", ""), Field::text("suffix", "Add after name", "", "")],
            _ => {
                let Some(def) = registry::find(self.tool) else { return Vec::new() };
                let ui = (def.ui)();
                self.shows.iter().filter_map(|id| ui.options().iter().find(|f| f.id == *id).cloned()).collect()
            }
        };
        let starts = json_object(self.starts);
        for field in &mut fields {
            if let Some((_, label)) = self.labels.iter().find(|(id, _)| *id == field.id) {
                field.label = label.to_string();
            }
            if let Some(value) = starts.get(&field.id) {
                set_default(&mut field.kind, value);
            }
            // A condition on a field the step doesn't show is settled by the fixed value.
            if field.show_if.as_ref().is_some_and(|c| !self.shows.contains(&c.field.as_str())) {
                field.show_if = None;
            }
        }
        fields
    }

    /// The options a run gets: the tool's defaults, the step's own starting values, what was
    /// chosen for this step (numbers kept inside what the tool allows), then the fixed ones.
    pub fn options(&self, chosen: &serde_json::Map<String, Value>) -> Value {
        let ui: Option<Ui> = registry::find(self.tool).map(|d| (d.ui)());
        let mut map = ui.as_ref().map(|u| u.default_opts()).and_then(|v| v.as_object().cloned()).unwrap_or_default();
        for field in self.fields() {
            let value = match (chosen.get(&field.id), &field.kind) {
                (Some(v), FieldKind::Number { min, max, default, .. } | FieldKind::Slider { min, max, default, .. }) => {
                    serde_json::json!(v.as_f64().unwrap_or(*default).clamp(*min, *max))
                }
                (Some(v), FieldKind::Select { options, default, .. }) => {
                    let known = options.iter().any(|o| v.as_str() == Some(o.value.as_str()));
                    if known { v.clone() } else { Value::String(default.clone()) }
                }
                (Some(v), _) => v.clone(),
                (None, _) => match field.default_value() {
                    Some(v) => v,
                    None => continue,
                },
            };
            map.insert(field.id.clone(), value);
        }
        map.extend(json_object(self.fixed));
        Value::Object(map)
    }

    /// What files of these kinds become, or `None` if the step can't take any of them. `chosen` is
    /// the step's settings, where one changes what comes out.
    pub fn output_after(&self, made: &[Kind], chosen: &serde_json::Map<String, Value>) -> Option<Vec<Kind>> {
        let taken: Vec<Kind> = if self.inputs.contains(&Any) {
            made.to_vec()
        } else if made.contains(&Any) {
            self.inputs.to_vec()
        } else {
            made.iter().copied().filter(|k| self.inputs.contains(k)).collect()
        };
        if taken.is_empty() {
            return None;
        }
        if self.kind == "add-subtitles" && chosen.get("style").and_then(Value::as_str) == Some("srt") {
            return Some(vec![Other]);
        }
        Some(self.output.map(|k| vec![k]).unwrap_or(taken))
    }
}

fn json_object(text: &str) -> serde_json::Map<String, Value> {
    if text.is_empty() {
        return Default::default();
    }
    serde_json::from_str::<Value>(text).ok().and_then(|v| v.as_object().cloned()).unwrap_or_default()
}

fn set_default(kind: &mut FieldKind, value: &Value) {
    match kind {
        FieldKind::Number { default, .. } | FieldKind::Slider { default, .. } => *default = value.as_f64().unwrap_or(*default),
        FieldKind::Select { default, .. } | FieldKind::Text { default, .. } | FieldKind::Color { default } => {
            if let Some(v) = value.as_str() {
                *default = v.to_string();
            }
        }
        FieldKind::Toggle { default } => *default = value.as_bool().unwrap_or(*default),
        _ => {}
    }
}

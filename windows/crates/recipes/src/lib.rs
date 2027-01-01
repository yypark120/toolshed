//! A recipe is a chain of file tools run in order: each step works on what the one before it made.
//! Intermediate files live in a temporary folder, so only the final results reach the person's
//! folders, and originals are never touched. Ported from `Components/Recipes.swift`.

mod run;
mod steps;
mod store;
mod watch;

pub use run::{run, Outcome, Progress};
pub use steps::{find as find_step, Kind, StepDef, STEPS};
pub use store::{example, Store};
pub use watch::{Ready, Watcher, PROCESSED};

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::path::Path;

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Step {
    pub id: String,
    /// A [`StepDef::kind`].
    pub kind: String,
    /// The settings chosen for this step; what's missing takes the step's default.
    #[serde(default)]
    pub options: Map<String, Value>,
}

impl Step {
    pub fn new(kind: &str, options: Value) -> Self {
        Step { id: new_id(), kind: kind.into(), options: options.as_object().cloned().unwrap_or_default() }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Recipe {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub steps: Vec<Step>,
    /// Your description, shown on the card and the recipe's page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// Files that appear in this folder are run through the recipe while Toolshed is open.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub watch: Option<String>,
}

pub fn new_id() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    format!("{nanos:x}-{:x}{:x}", std::process::id(), COUNTER.fetch_add(1, Ordering::Relaxed))
}

fn described(kinds: &[Kind]) -> String {
    kinds.iter().map(|k| k.described()).collect::<Vec<_>>().join(" or ")
}

impl Recipe {
    fn defs(&self) -> impl Iterator<Item = (&Step, Option<&'static StepDef>)> {
        self.steps.iter().map(|s| (s, steps::find(&s.kind)))
    }

    /// What the first step takes.
    pub fn takes(&self) -> &'static [Kind] {
        self.steps.first().and_then(|s| steps::find(&s.kind)).map(|d| d.inputs).unwrap_or(&[Kind::Any])
    }

    /// What the files are after each step, starting from `made`. Fails at the first step that
    /// can't take them.
    fn flow(&self, mut made: Vec<Kind>) -> (Vec<Kind>, Option<&'static StepDef>) {
        for (step, def) in self.defs() {
            let Some(def) = def else { continue };
            match def.output_after(&made, &step.options) {
                Some(next) => made = next,
                None => return (made, Some(def)),
            }
        }
        (made, None)
    }

    /// Why the steps can't run, or `None` if they can.
    pub fn problem(&self) -> Option<String> {
        if self.steps.is_empty() {
            return Some("Add a step.".into());
        }
        for (step, def) in self.defs() {
            match def {
                None => return Some(format!("This version of Toolshed has no “{}” step.", step.kind)),
                Some(d) if !d.available() => return Some(format!("{} isn’t available on Windows yet.", d.title())),
                Some(_) => {}
            }
        }
        let refused = self.flow(self.takes().to_vec()).1?;
        Some(format!("{} needs {}.", refused.title(), described(refused.inputs)))
    }

    /// Whether the first step, and every one after it, can take this file.
    pub fn accepts(&self, path: &Path) -> bool {
        if self.steps.is_empty() {
            return false;
        }
        let kinds: Vec<Kind> = self.takes().iter().copied().filter(|k| k.accepts(path)).collect();
        !kinds.is_empty() && self.flow(kinds).1.is_none()
    }

    /// Whether a step turns all the files into one.
    pub fn combines(&self) -> bool {
        self.defs().any(|(_, d)| d.is_some_and(|d| d.combines))
    }

    /// The steps that can follow the last one.
    pub fn fits(&self) -> Vec<&'static str> {
        let made = (!self.steps.is_empty()).then(|| self.flow(self.takes().to_vec()).0);
        let none = Map::new();
        STEPS
            .iter()
            .filter(|d| d.available() && made.as_ref().is_none_or(|m| d.output_after(m, &none).is_some()))
            .map(|d| d.kind)
            .collect()
    }

    /// A few likely next steps, given what the recipe makes so far.
    pub fn suggested(&self) -> Vec<&'static str> {
        let made = if self.steps.is_empty() { Vec::new() } else { self.flow(self.takes().to_vec()).0 };
        let has = |k| made.contains(&k);
        let likely: &[&str] = if self.steps.is_empty() {
            &["resize-images", "compress-video", "merge-pdfs"]
        } else if has(Kind::Any) {
            &["resize-images", "merge-pdfs", "zip"]
        } else if has(Kind::Image) {
            &["resize-images", "compress-images", "convert-images", "remove-metadata", "zip"]
        } else if has(Kind::Pdf) {
            &["ocr-pdf", "page-numbers", "compress-pdf", "zip"]
        } else if has(Kind::Video) {
            &["compress-video", "extract-audio", "zip"]
        } else if has(Kind::Audio) {
            &["even-loudness", "convert-audio", "zip"]
        } else if has(Kind::Text) {
            &["markdown-to-pdf", "zip"]
        } else {
            &["zip"]
        };
        let fits = self.fits();
        likely.iter().copied().filter(|k| !self.steps.iter().any(|s| s.kind == *k) && fits.contains(k)).take(3).collect()
    }

    /// Everything a page needs to know about a recipe's steps.
    pub fn check(&self) -> Value {
        let takes = self.takes();
        // Documents and archives have too many types to list, so those leave the picker open.
        let lists: Vec<Vec<&str>> = takes.iter().map(|k| k.extensions()).collect();
        let accepts: Vec<&str> = if lists.iter().any(Vec::is_empty) { Vec::new() } else { lists.concat() };
        json!({
            "problem": self.problem(),
            "fits": self.fits(),
            "suggested": self.suggested(),
            "accepts": accepts,
            "noun": if takes.len() == 1 { takes[0].noun() } else { "files" },
        })
    }
}

/// The steps this build can run, for the editor: names, icons, search words and option fields.
pub fn step_catalog() -> Vec<Value> {
    STEPS
        .iter()
        .filter(|d| d.available())
        .map(|d| {
            let tool = toolshed_registry::catalog().tool(d.tool);
            let mut fields = serde_json::to_value(d.fields()).unwrap_or_else(|_| json!([]));
            sentence_case_labels(&mut fields);
            let requires = match toolshed_registry::find(d.tool).map(|t| (t.ui)()) {
                Some(toolshed_kit::Ui::Files(f)) => f.requires,
                Some(toolshed_kit::Ui::Custom(c)) => c.requires,
                _ => Vec::new(),
            };
            json!({
                "kind": d.kind,
                "tool": d.tool,
                "title": d.title(),
                "symbol": tool.map(|t| t.symbol.clone()),
                "summary": tool.map(|t| t.summary.clone()),
                "keywords": tool.map(|t| t.keywords.clone()).unwrap_or_default(),
                "fields": fields,
                "requires": requires,
            })
        })
        .collect()
}

fn sentence_case_labels(value: &mut Value) {
    match value {
        Value::Object(map) => {
            for (key, item) in map.iter_mut() {
                match item {
                    Value::String(text) if key == "label" => *text = toolshed_core::sentence_case(text),
                    _ => sentence_case_labels(item),
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(sentence_case_labels),
        _ => {}
    }
}

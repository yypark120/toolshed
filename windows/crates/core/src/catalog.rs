use crate::uti;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// A sidebar category. The Mac app's "Mac" category is "Windows" here, with its own tool list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
pub struct Category {
    pub id: &'static str,
    pub title: &'static str,
    pub symbol: &'static str,
}

pub const CATEGORIES: &[Category] = &[
    Category { id: "video", title: "Video", symbol: "film" },
    Category { id: "audio", title: "Audio", symbol: "waveform" },
    Category { id: "images", title: "Images", symbol: "photo" },
    Category { id: "docs", title: "Docs", symbol: "doc.text" },
    Category { id: "text", title: "Text & speech", symbol: "text.bubble" },
    Category { id: "files", title: "Files", symbol: "folder" },
    Category { id: "windows", title: "Windows", symbol: "macbook" },
    Category { id: "developer", title: "Developer", symbol: "chevron.left.forwardslash.chevron.right" },
];

/// One tool's metadata. The same record drives the sidebar, the lists and the search engine.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Tool {
    pub id: String,
    pub name: String,
    pub symbol: String,
    pub summary: String,
    pub category: &'static str,
    /// Uniform Type Identifiers this tool accepts as input ("public.movie", "com.adobe.pdf"…).
    pub accepts: Vec<String>,
    pub keywords: Vec<String>,
    pub objects: Vec<String>,
    pub excludes: Vec<String>,
    pub phrases: Vec<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Synonyms {
    pub multiword: HashMap<String, String>,
    pub words: HashMap<String, String>,
}

#[derive(Deserialize)]
struct Entry {
    id: String,
    name: String,
    symbol: String,
    summary: String,
    #[serde(default)]
    accepts: Vec<String>,
    #[serde(default)]
    keywords: Vec<String>,
    #[serde(default)]
    objects: Vec<String>,
    #[serde(default)]
    excludes: Vec<String>,
    #[serde(default)]
    phrases: Vec<String>,
}

#[derive(Deserialize)]
struct CategoryFile {
    tools: Vec<Entry>,
}

/// Per-category changes for Windows, in `windows/catalog/overrides/<category>.json`: tools to drop,
/// and fields to replace or phrases to add on the tools that stay.
#[derive(Deserialize, Default)]
struct Overrides {
    #[serde(default)]
    remove: Vec<String>,
    #[serde(default)]
    tools: HashMap<String, Patch>,
}

#[derive(Deserialize, Default)]
struct Patch {
    name: Option<String>,
    symbol: Option<String>,
    summary: Option<String>,
    accepts: Option<Vec<String>>,
    keywords: Option<Vec<String>>,
    objects: Option<Vec<String>>,
    excludes: Option<Vec<String>>,
    #[serde(default)]
    add_phrases: Vec<String>,
    #[serde(default)]
    remove_phrases: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct Catalog {
    pub tools: Vec<Tool>,
    pub synonyms: Synonyms,
}

/// The shared catalog in the repo's `Catalog/` folder, compiled into the binary.
const SHARED: &[(&str, &str)] = &[
    ("video", include_str!("../../../../Catalog/video.json")),
    ("audio", include_str!("../../../../Catalog/audio.json")),
    ("images", include_str!("../../../../Catalog/images.json")),
    ("docs", include_str!("../../../../Catalog/docs.json")),
    ("text", include_str!("../../../../Catalog/text.json")),
    ("files", include_str!("../../../../Catalog/files.json")),
    ("windows", include_str!("../../../catalog/windows.json")),
    ("developer", include_str!("../../../../Catalog/developer.json")),
];

const OVERRIDES: &[(&str, &str)] = &[
    ("video", include_str!("../../../catalog/overrides/video.json")),
    ("audio", include_str!("../../../catalog/overrides/audio.json")),
    ("images", include_str!("../../../catalog/overrides/images.json")),
    ("docs", include_str!("../../../catalog/overrides/docs.json")),
    ("text", include_str!("../../../catalog/overrides/text.json")),
    ("files", include_str!("../../../catalog/overrides/files.json")),
    ("developer", include_str!("../../../catalog/overrides/developer.json")),
];

const SYNONYMS: &str = include_str!("../../../../Catalog/synonyms.json");

impl Catalog {
    /// The catalog built into the binary: the shared category files with the Windows overrides
    /// applied, and `windows/catalog/windows.json` in place of the Mac category.
    pub fn embedded() -> Catalog {
        let mut tools = Vec::new();
        for category in CATEGORIES {
            let text = SHARED.iter().find(|(id, _)| *id == category.id).map(|(_, t)| *t).unwrap_or("{\"tools\":[]}");
            let file: CategoryFile = serde_json::from_str(text)
                .unwrap_or_else(|e| panic!("Catalog {}.json is not valid: {e}", category.id));
            let overrides: Overrides = OVERRIDES
                .iter()
                .find(|(id, _)| *id == category.id)
                .map(|(id, t)| serde_json::from_str(t).unwrap_or_else(|e| panic!("overrides/{id}.json is not valid: {e}")))
                .unwrap_or_default();
            for e in file.tools {
                if overrides.remove.contains(&e.id) {
                    continue;
                }
                let mut tool = Tool {
                    id: e.id,
                    name: e.name,
                    symbol: e.symbol,
                    summary: e.summary,
                    category: category.id,
                    accepts: e.accepts,
                    keywords: e.keywords,
                    objects: e.objects,
                    excludes: e.excludes,
                    phrases: e.phrases,
                };
                if let Some(p) = overrides.tools.get(&tool.id) {
                    if let Some(v) = &p.name { tool.name = v.clone() }
                    if let Some(v) = &p.symbol { tool.symbol = v.clone() }
                    if let Some(v) = &p.summary { tool.summary = v.clone() }
                    if let Some(v) = &p.accepts { tool.accepts = v.clone() }
                    if let Some(v) = &p.keywords { tool.keywords = v.clone() }
                    if let Some(v) = &p.objects { tool.objects = v.clone() }
                    if let Some(v) = &p.excludes { tool.excludes = v.clone() }
                    tool.phrases.retain(|ph| !p.remove_phrases.contains(ph));
                    tool.phrases.extend(p.add_phrases.iter().cloned());
                }
                // The shared catalog is in title case for the Mac; Windows uses sentence case.
                tool.name = crate::sentence_case(&tool.name);
                tools.push(tool);
            }
        }
        #[derive(Deserialize)]
        struct SynFile {
            multiword: HashMap<String, String>,
            words: HashMap<String, String>,
        }
        let syn: SynFile = serde_json::from_str(SYNONYMS).expect("Catalog/synonyms.json is not valid");
        Catalog { tools, synonyms: Synonyms { multiword: syn.multiword, words: syn.words } }
    }

    pub fn tools_in(&self, category: &str) -> Vec<&Tool> {
        self.tools.iter().filter(|t| t.category == category).collect()
    }

    pub fn tool(&self, id: &str) -> Option<&Tool> {
        self.tools.iter().find(|t| t.id == id)
    }

    /// Tools that take every one of these files by a specific type. "Any file" tools (Zip, Hash)
    /// are left out, so a "Send To" menu stays about the file itself.
    pub fn tools_accepting(&self, files: &[Vec<&str>]) -> Vec<&Tool> {
        if files.is_empty() {
            return Vec::new();
        }
        self.tools
            .iter()
            .filter(|tool| {
                let accepts: Vec<&str> =
                    tool.accepts.iter().map(String::as_str).filter(|a| !uti::GENERIC.contains(a)).collect();
                !accepts.is_empty() && files.iter().all(|types| accepts.iter().any(|a| uti::conforms(types, a)))
            })
            .collect()
    }
}

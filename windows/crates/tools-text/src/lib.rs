//! Text and speech tools: word counter, change case, sort lines, translate and text to speech.

pub mod case;
pub mod count;
pub mod fetch;
pub mod sort;
pub mod speech;
mod spm;
pub mod translate;

use toolshed_kit::ToolDef;

/// Every tool this crate implements, by catalog id.
pub fn tools() -> Vec<ToolDef> {
    vec![
        ToolDef::new("word-counter", count::ui).text(count::run),
        ToolDef::new("change-case", case::ui).text(case::run),
        ToolDef::new("sort-lines", sort::ui).text(sort::run),
        ToolDef::new("translate", translate::ui).text(translate::run).call(translate::call),
        ToolDef::new("text-to-speech", speech::ui).call(speech::call),
    ]
}

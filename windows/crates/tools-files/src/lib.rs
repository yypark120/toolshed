//! File tools: QR Code, Batch Rename, Find Duplicates, Zip & Unzip, Organize Downloads, and
//! Find & Replace in Files.

pub mod archive;
pub mod duplicates;
pub mod organize;
pub mod qr;
pub mod rename;
pub mod replace;
mod util;
mod win;

use toolshed_kit::ToolDef;

/// Every tool this crate implements, by catalog id.
pub fn tools() -> Vec<ToolDef> {
    vec![
        ToolDef::new("qr-code", qr::ui).call(qr::call),
        ToolDef::new("batch-rename", rename::ui).each(rename::each).call(rename::call),
        ToolDef::new("find-duplicates", duplicates::ui).call(duplicates::call),
        ToolDef::new("zip-unzip", archive::ui).each(archive::each).combine(archive::combine),
        ToolDef::new("organize-downloads", organize::ui).call(organize::call),
        ToolDef::new("find-replace-files", replace::ui).call(replace::call),
    ]
}

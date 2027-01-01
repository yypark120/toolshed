//! PDF rendering, OCR and the interactive PDF tools.

pub mod bitmap;
pub mod engine;
pub mod fonts;
pub mod forms;
pub mod models;
pub mod ocr;
pub mod paddle;
pub mod pdf;
pub mod redact;
pub mod render;
pub mod searchable;
pub mod signature;
pub mod tables;
pub mod textlayer;
pub mod tools;
pub mod winrt;

use toolshed_kit::ToolDef;

/// Every tool this crate implements, by catalog id.
pub fn tools() -> Vec<ToolDef> {
    vec![
        tools::pdf_images::def(),
        tools::ocr_pdf::def(),
        tools::extract_text::def(),
        tools::capture_text::def(),
        tools::redact_pdf::def(),
        tools::fill_forms::def(),
        tools::sign_pdf::def(),
        tools::pdf_to_csv::def(),
        tools::compare_pdfs::def(),
    ]
}

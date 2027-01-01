//! Document tools: the LibreOffice conversions, Web Page and Markdown to PDF (through Microsoft
//! Edge), and Scan Document (scanners through WIA, or photos of pages).

pub mod edge;
pub mod markdown;
pub mod office;
pub mod pdfwrite;
pub mod picture;
mod process;
pub mod scan;
pub mod web;

use toolshed_kit::ToolDef;

/// Every tool this crate implements, by catalog id.
pub fn tools() -> Vec<ToolDef> {
    vec![
        ToolDef::new("convert-documents", office::convert_ui).each(office::convert_each),
        ToolDef::new("word-to-pdf", office::word_ui).each(office::pdf_each),
        ToolDef::new("powerpoint-to-pdf", office::powerpoint_ui).each(office::pdf_each),
        ToolDef::new("excel-to-pdf", office::excel_ui).each(office::pdf_each),
        ToolDef::new("webpage-to-pdf", web::web_ui).call(web::call),
        ToolDef::new("markdown-to-pdf", web::markdown_ui).each(web::markdown_each),
        ToolDef::new("scan-document", scan::ui).call(scan::call),
    ]
}

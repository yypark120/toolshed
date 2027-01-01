//! PDF tools that restructure or stamp PDFs: merge, split, organize, delete and extract pages,
//! images to PDF, crop, passwords, compression, page numbers and watermarks.

mod compress;
mod images;
mod marks;
mod organize;
pub mod pdf;
#[doc(hidden)]
pub mod render;
mod stamp;
mod structure;
mod text;

pub use marks::page_label;

use toolshed_kit::{ext, pkg, CustomUi, Field, FilesUi, Preview, ToolDef, Ui};

fn merge_ui() -> Ui {
    FilesUi::new(ext::PDF, "Merge").combine().ui()
}

fn split_ui() -> Ui {
    FilesUi::new(ext::PDF, "Split")
        .parallel()
        .preview(Preview::None)
        .options(vec![Field::number("every", "Pages in each file", 1.0, 500.0, 1.0, 1.0, "")])
        .ui()
}

fn pages_ui(action: &str, label: &str, placeholder: &str) -> Ui {
    FilesUi::new(ext::PDF, action).single().own_view().options(vec![Field::text("pages", label, "", placeholder)]).ui()
}

fn delete_ui() -> Ui {
    pages_ui("Delete Pages", "Pages to delete", "e.g. 1, 4-6")
}

fn extract_ui() -> Ui {
    pages_ui("Extract Pages", "Pages to keep", "e.g. 2-5, 9")
}

fn images_ui() -> Ui {
    FilesUi::new(ext::IMAGE, "Make PDF").combine().ui()
}

fn crop_ui() -> Ui {
    FilesUi::new(ext::PDF, "Crop")
        .parallel()
        .own_view()
        .options(vec![
            Field::segmented("mode", "Mode", &[("auto", "Trim white margins"), ("fixed", "Fixed margins")], "auto"),
            Field::slider("padding", "Keep around the content", 0.0, 72.0, 1.0, 12.0, "pt").when("mode", &["auto"]),
            Field::slider("margin", "Cut from each edge", 0.0, 144.0, 1.0, 36.0, "pt").when("mode", &["fixed"]),
        ])
        .ui()
}

fn add_password_ui() -> Ui {
    FilesUi::new(ext::PDF, "Protect")
        .parallel()
        .own_view()
        .preview(Preview::None)
        .options(vec![Field::password("password", "New password"), Field::password("confirm", "Confirm password")])
        .ui()
}

fn remove_password_ui() -> Ui {
    FilesUi::new(ext::PDF, "Remove Password")
        .parallel()
        .preview(Preview::ResultOnly)
        .options(vec![Field::password("password", "Current password")])
        .note("You need to know the password. This removes it; it can't crack it.")
        .ui()
}

fn compress_ui() -> Ui {
    let mut options = vec![Field::segmented(
        "level",
        "Level",
        &[("strong", "Smallest (72 dpi images)"), ("balanced", "Balanced (150 dpi)"), ("light", "Light (300 dpi)")],
        "balanced",
    )];
    // Nothing has to be installed; Ghostscript is offered to people who have it.
    if pkg::find("ghostscript").is_some() {
        options.push(Field::toggle("ghostscript", "Use Ghostscript", false).help("Rewrites the whole file. Can shrink more when a PDF carries complete fonts."));
    }
    FilesUi::new(ext::PDF, "Compress")
        .parallel()
        .options(options)
        .note("Biggest gains on scans and photo-heavy PDFs. Text-only PDFs are usually already small.")
        .ui()
}

fn numbers_ui() -> Ui {
    FilesUi::new(ext::PDF, "Add Page Numbers")
        .parallel()
        .options(vec![
            Field::select(
                "position",
                "Position",
                &[
                    ("bottom-center", "Bottom center"),
                    ("bottom-right", "Bottom right"),
                    ("bottom-left", "Bottom left"),
                    ("top-center", "Top center"),
                    ("top-right", "Top right"),
                    ("top-left", "Top left"),
                ],
                "bottom-center",
            ),
            Field::segmented("style", "Style", &[("plain", "1"), ("page", "Page 1"), ("page-of", "Page 1 of 9"), ("slash", "1 / 9"), ("dashes", "– 1 –")], "plain"),
            Field::number("start", "Start at", 0.0, 1_000_000.0, 1.0, 1.0, ""),
            Field::toggle("skip_first", "Don't number the first page (cover)", false),
            Field::slider("font_size", "Size", 6.0, 24.0, 1.0, 10.0, "pt"),
        ])
        .ui()
}

fn watermark_ui() -> Ui {
    let accepts = ext::join(&[ext::IMAGE, ext::PDF]);
    FilesUi::new(&accepts, "Add Watermark")
        .parallel()
        .options(vec![
            Field::segmented("kind", "Watermark", &[("text", "Text"), ("logo", "Logo image")], "text"),
            Field::text("text", "Watermark text", "CONFIDENTIAL", "").when("kind", &["text"]),
            Field::segmented("color", "Color", &[("dark", "Dark"), ("light", "Light")], "dark").when("kind", &["text"]),
            Field::file("logo", "Logo", ext::IMAGE).help("A PNG with a transparent background looks best.").when("kind", &["logo"]),
            Field::select(
                "position",
                "Position",
                &[
                    ("diagonal", "Diagonal"),
                    ("tiled", "Tiled"),
                    ("center", "Center"),
                    ("bottom-right", "Bottom right"),
                    ("bottom-left", "Bottom left"),
                    ("top-right", "Top right"),
                    ("top-left", "Top left"),
                ],
                "diagonal",
            ),
            Field::slider("size", "Size (of the width)", 5.0, 90.0, 1.0, 50.0, "%"),
            Field::slider("opacity", "Opacity", 5.0, 100.0, 1.0, 25.0, "%"),
        ])
        .ui()
}

fn watermark_pdf_ui() -> Ui {
    FilesUi::new(ext::PDF, "Add Watermark")
        .parallel()
        .options(vec![
            Field::text("text", "Watermark text", "CONFIDENTIAL", ""),
            Field::select(
                "position",
                "Position",
                &[
                    ("diagonal", "Diagonal"),
                    ("tiled", "Tiled"),
                    ("center", "Center"),
                    ("bottom-right", "Bottom right"),
                    ("bottom-left", "Bottom left"),
                    ("top-right", "Top right"),
                    ("top-left", "Top left"),
                ],
                "diagonal",
            ),
            Field::slider("size", "Size (of the width)", 10.0, 90.0, 1.0, 50.0, "%"),
            Field::slider("opacity", "Opacity", 5.0, 100.0, 1.0, 20.0, "%"),
            Field::segmented("color", "Color", &[("dark", "Dark"), ("light", "White")], "dark"),
        ])
        .ui()
}

fn organize_ui() -> Ui {
    CustomUi::new("organize-pdf").accepts(ext::PDF).ui()
}

/// Every tool this crate implements, by catalog id.
pub fn tools() -> Vec<ToolDef> {
    vec![
        ToolDef::new("merge-pdfs", merge_ui).combine(structure::merge),
        ToolDef::new("split-pdf", split_ui).each(structure::split),
        ToolDef::new("organize-pdf", organize_ui).call(organize::call),
        ToolDef::new("delete-pages", delete_ui).each(structure::delete_pages).call(structure::page_count),
        ToolDef::new("extract-pages", extract_ui).each(structure::extract_pages).call(structure::page_count),
        ToolDef::new("images-to-pdf", images_ui).combine(structure::images_to_pdf),
        ToolDef::new("crop-pdf", crop_ui).each(structure::crop),
        ToolDef::new("add-password", add_password_ui).each(structure::add_password),
        ToolDef::new("remove-password", remove_password_ui).each(structure::remove_password),
        ToolDef::new("compress-pdf", compress_ui).each(compress::compress),
        ToolDef::new("page-numbers", numbers_ui).each(marks::page_numbers),
        ToolDef::new("watermark", watermark_ui).each(marks::watermark),
        ToolDef::new("watermark-pdf", watermark_pdf_ui).each(marks::watermark),
    ]
}

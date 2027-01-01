//! Image tools.

pub mod annotate;
pub mod appicon;
pub mod background;
pub mod basic;
pub mod beautify;
pub mod codec;
pub mod color;
pub mod crop;
pub mod download;
pub mod exif;
pub mod faces;
pub mod heif;
pub mod jpegmeta;
pub mod ml;
pub mod preview;
pub mod qr;
pub mod segment;
pub mod stitch;
mod tiffmeta;
pub mod upscale;
pub mod wic;

pub use preview::preview_image;
use toolshed_kit::{ext, CustomUi, Field, FilesUi, Preview, ToolDef, Ui};

const IMAGES: &[&str] = ext::IMAGE;

/// The output formats this PC can write. HEIC only appears when an HEVC encoder is installed.
fn formats(choices: &[(&'static str, &'static str)]) -> Vec<(&'static str, &'static str)> {
    choices.iter().copied().filter(|c| c.0 != "heic" || wic::can_write_heic()).collect()
}

fn convert_ui() -> Ui {
    let formats = formats(&[("jpeg", "JPEG"), ("png", "PNG"), ("heic", "HEIC"), ("tiff", "TIFF"), ("webp", "WebP")]);
    FilesUi::new(IMAGES, "Convert")
        .options(vec![
            Field::segmented("format", "Format", &formats, "jpeg"),
            Field::slider("quality", "Quality", 30.0, 100.0, 1.0, 85.0, "%").when("format", &["jpeg", "webp", "heic"]),
            Field::toggle("keep_metadata", "Keep metadata (date, camera, location)", true),
        ])
        .parallel()
        .ui()
}

fn compress_ui() -> Ui {
    let formats = formats(&[("jpeg", "JPEG (works everywhere)"), ("heic", "HEIC (smaller, needs HEVC to open)"), ("webp", "WebP (smaller)")]);
    FilesUi::new(IMAGES, "Compress")
        .options(vec![
            Field::slider("quality", "Quality", 20.0, 95.0, 1.0, 70.0, "%"),
            Field::select("format", "Save as", &formats, "jpeg"),
            Field::toggle("limit_size", "Also limit the longest side", false),
            Field::slider("max_side", "Longest side", 640.0, 4096.0, 64.0, 2560.0, "px").when_on("limit_size"),
        ])
        .parallel()
        .ui()
}

fn resize_ui() -> Ui {
    FilesUi::new(IMAGES, "Resize")
        .options(vec![
            Field::segmented("mode", "Resize by", &[("longest", "Longest side"), ("percent", "Percent"), ("width", "Width")], "longest"),
            Field::slider("percent", "Percent", 5.0, 200.0, 5.0, 50.0, "%").when("mode", &["percent"]),
            Field::number("pixels", "Pixels", 1.0, 30000.0, 1.0, 1920.0, "px").when("mode", &["longest", "width"]),
        ])
        .note("Aspect ratio is always kept.")
        .parallel()
        .ui()
}

fn rotate_ui() -> Ui {
    FilesUi::new(IMAGES, "Rotate")
        .options(vec![Field::select(
            "turn",
            "Rotate",
            &[("right", "90° right"), ("left", "90° left"), ("half", "180°"), ("flip_h", "Flip horizontal"), ("flip_v", "Flip vertical")],
            "right",
        )])
        .parallel()
        .ui()
}

fn metadata_ui() -> Ui {
    FilesUi::new(IMAGES, "Remove Metadata")
        .note("Saves a clean copy with no EXIF, GPS location, camera or date info. The original is untouched.")
        .parallel()
        .ui()
}

fn background_ui() -> Ui {
    // The page (ui/tools/remove-background.js) adds the model's size, download and delete.
    FilesUi::new(IMAGES, "Remove Background").own_view().ui()
}

fn faces_ui() -> Ui {
    FilesUi::new(IMAGES, "Hide Faces")
        .options(vec![
            Field::segmented("style", "Style", &[("pixelate", "Pixelate"), ("blur", "Blur"), ("block", "Solid")], "blur"),
            Field::slider("strength", "Strength", 10.0, 100.0, 1.0, 60.0, "%"),
            Field::slider("feather", "Soft edges", 0.0, 100.0, 1.0, 60.0, "%"),
        ])
        .preview(Preview::ResultOnly)
        .note("The preview updates as you change these. Faces are covered with soft-edged ovals.")
        .parallel()
        .own_view()
        .ui()
}

fn crop_ui() -> Ui {
    let ratios = ["1:1", "4:5", "3:4", "2:3", "3:2", "4:3", "16:9", "9:16"].map(|r| (r, r));
    FilesUi::new(IMAGES, "Crop")
        .options(vec![
            Field::segmented("mode", "Crop", &[("ratio", "Aspect ratio"), ("trim", "Trim plain borders")], "ratio"),
            Field::select("ratio", "Shape", &ratios, "1:1").when("mode", &["ratio"]),
            Field::select("anchor", "Keep", &[("smart", "Keep the subject"), ("center", "Middle"), ("start", "Top or left"), ("end", "Bottom or right")], "smart")
                .when("mode", &["ratio"])
                .help("\"Keep the subject\" finds what draws the eye (a face, a product) and keeps it in the frame."),
            Field::number("width", "Width", 0.0, 30000.0, 1.0, 0.0, "px")
                .when("mode", &["ratio"])
                .help("Leave at 0 to keep full resolution; otherwise the height follows the shape."),
            Field::slider("tolerance", "Tolerance", 0.0, 60.0, 1.0, 12.0, "")
                .when("mode", &["trim"])
                .help("Cuts away solid-color edges: white margins, black bars, a scanner's border."),
        ])
        .parallel()
        .ui()
}

fn beautify_ui() -> Ui {
    let backgrounds = beautify::BACKGROUNDS.map(|b| (b.0, b.1));
    FilesUi::new(IMAGES, "Beautify")
        .options(vec![
            Field::select("background", "Background", &backgrounds, "sky"),
            Field::slider("padding", "Padding", 2.0, 25.0, 1.0, 8.0, "%"),
            Field::slider("radius", "Corners", 0.0, 40.0, 1.0, 14.0, ""),
            Field::toggle("shadow", "Shadow", true),
        ])
        .preview(Preview::ResultOnly)
        .parallel()
        .own_view()
        .ui()
}

fn color_ui() -> Ui {
    CustomUi::new("color-picker").accepts(IMAGES).ui()
}

fn stitch_ui() -> Ui {
    // The page (ui/tools/stitch-images.js) adds the live preview of the layout.
    FilesUi::new(IMAGES, "Stitch")
        .combine()
        .options(vec![
            Field::select("layout", "Layout", &[("column", "Top to bottom"), ("row", "Side by side"), ("grid", "Grid")], "column"),
            Field::slider("gap", "Gap", 0.0, 80.0, 4.0, 0.0, "px"),
        ])
        .note("Pictures are joined in the order listed.")
        .own_view()
        .ui()
}

fn upscale_ui() -> Ui {
    FilesUi::new(IMAGES, "Upscale")
        .options(vec![Field::segmented("factor", "Size", &[("2", "2×"), ("4", "4×")], "2")])
        .note("Enlarges and sharpens. It can't bring back detail the picture never had.")
        .ui()
}

fn icon_ui() -> Ui {
    FilesUi::new(IMAGES, "Make Icons")
        .options(vec![
            Field::toggle("rounded", "Rounded shape on the Mac icon", true),
            Field::color("background", "Behind transparent parts", "#ffffff"),
            Field::toggle("clear_ico", "Keep the Windows icon transparent", true),
        ])
        .note("Start from a square picture, 1024 pixels or larger. You get a Windows .ico, an Xcode icon set, a .icns file and website icons.")
        .ui()
}

fn annotate_ui() -> Ui {
    CustomUi::new("annotate-image").accepts(IMAGES).ui()
}

fn qr_ui() -> Ui {
    CustomUi::new("read-qr").accepts(IMAGES).ui()
}

/// Every tool this crate implements, by catalog id.
pub fn tools() -> Vec<ToolDef> {
    vec![
        ToolDef::new("convert-images", convert_ui).each(basic::convert),
        ToolDef::new("compress-images", compress_ui).each(basic::compress),
        ToolDef::new("resize-images", resize_ui).each(basic::resize),
        ToolDef::new("rotate-images", rotate_ui).each(basic::rotate),
        ToolDef::new("remove-metadata", metadata_ui).each(basic::remove_metadata),
        ToolDef::new("remove-background", background_ui).each(background::remove).call(background::call),
        ToolDef::new("blur-faces", faces_ui).each(faces::hide).call(faces::call),
        ToolDef::new("crop-images", crop_ui).each(crop::crop),
        ToolDef::new("beautify-screenshot", beautify_ui).each(beautify::beautify).call(beautify::call),
        ToolDef::new("color-picker", color_ui).call(color::call),
        ToolDef::new("stitch-images", stitch_ui).combine(stitch::stitch).call(stitch::call),
        ToolDef::new("upscale-image", upscale_ui).each(upscale::upscale),
        ToolDef::new("app-icon", icon_ui).each(appicon::make),
        ToolDef::new("annotate-image", annotate_ui).call(annotate::call),
        ToolDef::new("read-qr", qr_ui).call(qr::call),
    ]
}

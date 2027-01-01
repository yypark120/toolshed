//! Stitch, Upscale, Annotate, App Icon, Read QR and the picture side of the Color Picker.

use image::{DynamicImage, GenericImageView, Rgb, RgbImage, Rgba, RgbaImage};
use std::path::{Path, PathBuf};
use toolshed_kit::{json, Ctx, Value};
use toolshed_tools_images::{annotate, appicon, codec, color, qr, stitch, tools};

struct Temp(PathBuf);
impl Temp {
    fn new() -> Temp {
        Temp(toolshed_kit::paths::temp_dir().unwrap())
    }
    fn save(&self, name: &str, image: &DynamicImage) -> PathBuf {
        let path = self.0.join(name);
        image.save(&path).unwrap();
        path
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn solid(w: u32, h: u32, c: [u8; 3]) -> DynamicImage {
    DynamicImage::ImageRgb8(RgbImage::from_pixel(w, h, Rgb(c)))
}

fn opts(id: &str, changes: Value) -> Value {
    let def = tools().into_iter().find(|t| t.id == id).unwrap();
    let mut opts = (def.ui)().default_opts();
    for (k, v) in changes.as_object().into_iter().flatten() {
        opts[k] = v.clone();
    }
    opts
}

fn open(path: &Path) -> DynamicImage {
    codec::load(path).unwrap().image
}

#[test]
fn stitch_layouts_match_the_mac() {
    use stitch::{arrange, Layout};
    let sizes = [(100.0, 50.0), (200.0, 200.0), (50.0, 100.0)];
    let (frames, size) = arrange(&sizes, Layout::Column, 4.0);
    assert_eq!(size, (50.0, 25.0 + 4.0 + 50.0 + 4.0 + 100.0));
    assert_eq!((frames[1].y, frames[1].width, frames[1].height), (29.0, 50.0, 50.0));
    let (frames, size) = arrange(&sizes, Layout::Row, 0.0);
    assert_eq!(size, (100.0 + 50.0 + 25.0, 50.0));
    assert_eq!(frames[2].x, 150.0);
    // Three pictures make a 2 × 2 grid of cells the first one's size.
    let (frames, size) = arrange(&sizes, Layout::Grid, 8.0);
    assert_eq!(size, (208.0, 108.0));
    assert_eq!((frames[1].x, frames[1].y, frames[1].width), (100.0 + 8.0 + 25.0, 0.0, 50.0));
    assert_eq!((frames[2].x, frames[2].y), (38.0, 58.0));
}

#[test]
fn stitch_keeps_jpeg_or_makes_a_clear_png() {
    let t = Temp::new();
    let (a, b) = (t.save("a.jpg", &solid(40, 20, [255, 0, 0])), t.save("b.jpg", &solid(40, 20, [0, 0, 255])));
    let out = stitch::stitch(&Ctx::silent(), &[a.clone(), b.clone()], &opts("stitch-images", json!({ "gap": 8 }))).unwrap();
    assert_eq!(out.file_name().unwrap(), "Stitched.jpg");
    let image = open(&out);
    assert_eq!(image.dimensions(), (40, 48));
    assert!(image.get_pixel(20, 24).0[..3].iter().all(|v| *v > 245), "the gap is white");
    // A second run never writes over the first.
    assert_eq!(stitch::stitch(&Ctx::silent(), &[a.clone(), b], &opts("stitch-images", json!({}))).unwrap().file_name().unwrap(), "Stitched 2.jpg");

    let c = t.save("c.png", &solid(20, 20, [0, 255, 0]));
    let out = stitch::stitch(&Ctx::silent(), &[a.clone(), c], &opts("stitch-images", json!({ "layout": "row", "gap": 4 }))).unwrap();
    assert_eq!(out.extension().unwrap(), "png");
    let image = open(&out);
    assert_eq!(image.dimensions(), (40 + 4 + 20, 20));
    assert_eq!(image.get_pixel(42, 10).0[3], 0, "the gap is clear");
    let one = stitch::stitch(&Ctx::silent(), &[a], &opts("stitch-images", json!({}))).unwrap_err();
    assert_eq!(one.message, "Add at least two pictures.");
}

#[test]
fn upscale_enlarges_and_keeps_the_format() {
    let t = Temp::new();
    let input = t.save("edge.jpg", &DynamicImage::ImageRgb8(RgbImage::from_fn(60, 40, |x, _| if x < 30 { Rgb([60, 60, 60]) } else { Rgb([200, 200, 200]) })));
    let def = tools().into_iter().find(|t| t.id == "upscale-image").unwrap();
    let run = |factor: &str| (def.each.unwrap())(&Ctx::silent(), &input, &opts("upscale-image", json!({ "factor": factor })));
    let out = run("2").unwrap();
    assert_eq!(out.file_name().unwrap(), "edge 2x.jpg");
    assert_eq!(open(&out).dimensions(), (120, 80));
    assert_eq!(open(&run("4").unwrap()).dimensions(), (240, 160));
    let wide = t.save("wide.png", &solid(6000, 4, [0, 0, 0]));
    let error = (def.each.unwrap())(&Ctx::silent(), &wide, &opts("upscale-image", json!({ "factor": "4" }))).unwrap_err();
    assert_eq!(error.message, "That would be 24000 × 16 pixels, which is too large.");
}

#[test]
fn annotate_draws_each_shape() {
    let t = Temp::new();
    let input = t.save("shot.png", &solid(400, 300, [255, 255, 255]));
    let marks: Vec<annotate::Mark> = [
        json!({ "shape": "box", "start": [20, 20], "end": [120, 100], "color": "#ff0000", "width": 6 }),
        json!({ "shape": "highlight", "start": [300, 20], "end": [380, 60], "color": "#ffff00", "width": 6 }),
        json!({ "shape": "arrow", "start": [40, 200], "end": [200, 200], "color": "#0000ff", "width": 6 }),
        json!({ "shape": "text", "start": [220, 220], "end": [220, 220], "color": "#000000", "width": 8, "text": "Hello" }),
    ]
    .iter()
    .filter_map(annotate::Mark::from)
    .collect();
    let out = annotate::render(&Ctx::silent(), &input, &marks).unwrap();
    assert_eq!(out.file_name().unwrap(), "shot annotated.png");
    let image = open(&out).to_rgb8();
    assert_eq!(image.get_pixel(70, 20).0, [255, 0, 0], "box edge");
    assert_eq!(image.get_pixel(70, 60).0, [255, 255, 255], "box inside");
    assert_eq!(image.get_pixel(340, 40).0, [255, 255, 153], "highlight at 40 %");
    assert_eq!(image.get_pixel(100, 200).0, [0, 0, 255], "arrow line");
    assert_eq!(image.get_pixel(180, 196).0, [0, 0, 255], "arrow head is wider than the line");
    let dark = (220..360).flat_map(|x| (225..275).map(move |y| (x, y))).filter(|&(x, y)| image.get_pixel(x, y)[0] < 80).count();
    assert!(dark > 300, "text drew {dark} dark pixels");
}

#[test]
fn app_icon_writes_every_file() {
    let t = Temp::new();
    let source = t.save("logo.png", &DynamicImage::ImageRgba8(RgbaImage::from_fn(1024, 1024, |x, y| {
        if (x as i32 - 512).pow(2) + (y as i32 - 512).pow(2) < 400 * 400 {
            Rgba([10, 120, 220, 255])
        } else {
            Rgba([0, 0, 0, 0])
        }
    })));
    let folder = appicon::make(&Ctx::silent(), &source, &opts("app-icon", json!({}))).unwrap();
    assert_eq!(folder.file_name().unwrap(), "logo icons");
    for name in ["AppIcon.ico", "AppIcon.icns", "favicon.ico", "apple-touch-icon.png", "icon-192.png", "icon-512.png"] {
        assert!(folder.join(name).is_file(), "{name}");
    }
    assert_eq!(std::fs::read_dir(folder.join("AppIcon.appiconset")).unwrap().count(), 12);

    let ico = std::fs::read(folder.join("AppIcon.ico")).unwrap();
    assert_eq!(u16::from_le_bytes([ico[4], ico[5]]), 10);
    for (i, &side) in appicon::WINDOWS_SIZES.iter().enumerate() {
        let entry = &ico[6 + 16 * i..][..16];
        assert_eq!(entry[0], if side == 256 { 0 } else { side as u8 });
        let at = u32::from_le_bytes(entry[12..16].try_into().unwrap()) as usize;
        let length = u32::from_le_bytes(entry[8..12].try_into().unwrap()) as usize;
        assert!(at + length <= ico.len());
    }
    // Windows itself reads it, largest size and all.
    let largest = image::open(folder.join("AppIcon.ico")).unwrap();
    assert_eq!(largest.dimensions(), (256, 256));
    assert_eq!(largest.get_pixel(0, 0).0[3], 0, "the Windows icon stays transparent");
    let touch = open(&folder.join("apple-touch-icon.png"));
    assert_eq!(touch.get_pixel(0, 0).0[..3], [255, 255, 255], "the others get the background");
    let mac = open(&folder.join("AppIcon.appiconset/icon_512x512@2x.png"));
    assert_eq!(mac.get_pixel(0, 0).0[3], 0, "the Mac icon has a margin");
    assert_eq!(mac.get_pixel(110, 512).0[..3], [255, 255, 255]);

    let icns = std::fs::read(folder.join("AppIcon.icns")).unwrap();
    assert_eq!(&icns[..4], b"icns");
    assert_eq!(u32::from_be_bytes(icns[4..8].try_into().unwrap()) as usize, icns.len());
}

#[test]
fn reads_qr_codes_and_barcodes() {
    use rxing::{BarcodeFormat, MultiFormatWriter, Writer};
    let draw = |text: &str, format: BarcodeFormat, w: i32, h: i32| {
        let bits = MultiFormatWriter.encode(text, &format, w, h).unwrap();
        image::GrayImage::from_fn(bits.width(), bits.height(), |x, y| image::Luma([if bits.get(x, y) { 0 } else { 255 }]))
    };
    let mut page = image::GrayImage::from_pixel(900, 600, image::Luma([255]));
    image::imageops::replace(&mut page, &draw("https://example.com/a", BarcodeFormat::QR_CODE, 300, 300), 40, 40);
    image::imageops::replace(&mut page, &draw("TOOLSHED-128", BarcodeFormat::CODE_128, 400, 120), 450, 400);
    let found = qr::codes(&Ctx::silent(), &DynamicImage::ImageLuma8(page)).unwrap();
    assert!(found.contains(&"https://example.com/a".to_string()), "{found:?}");
    assert!(found.contains(&"TOOLSHED-128".to_string()), "{found:?}");

    let mut light = draw("light on dark", BarcodeFormat::QR_CODE, 300, 300);
    image::imageops::invert(&mut light);
    assert_eq!(qr::codes(&Ctx::silent(), &DynamicImage::ImageLuma8(light)).unwrap(), ["light on dark"]);
    assert!(qr::codes(&Ctx::silent(), &solid(200, 200, [255, 255, 255])).unwrap().is_empty());
}

#[test]
fn only_web_links_can_be_opened() {
    assert!(qr::web_link("https://example.com/x").is_some());
    assert!(qr::web_link("HTTP://example.com").is_some());
    for text in ["file:///c:/x", "ms-settings://x", "https://", "https://:80", "https://a b", "example.com"] {
        assert!(qr::web_link(text).is_none(), "{text}");
    }
}

#[test]
fn main_colors_come_largest_first() {
    let t = Temp::new();
    let path = t.save("bands.png", &DynamicImage::ImageRgb8(RgbImage::from_fn(100, 100, |x, _| if x < 70 { Rgb([200, 20, 20]) } else { Rgb([20, 20, 200]) })));
    let colors = color::main_colors(&path, 6).unwrap();
    assert_eq!(&colors[..2], &[(200, 20, 20), (20, 20, 200)]);
}

/// Times the new tools on 12-megapixel pictures:
/// `cargo test --release -p toolshed-tools-images --test new_tools bench -- --ignored --nocapture`
#[test]
#[ignore]
fn bench_new_tools() {
    let t = Temp::new();
    let photo = t.save("photo.jpg", &DynamicImage::ImageRgb8(RgbImage::from_fn(4000, 3000, |x, y| {
        let grain = (x.wrapping_mul(2_654_435_761) ^ y.wrapping_mul(40_503)) % 17;
        Rgb([(x / 16) as u8, (y / 12) as u8, ((x + y) / 28) as u8 + grain as u8])
    })));
    let time = |name: &str, run: &dyn Fn()| {
        let start = std::time::Instant::now();
        run();
        println!("{name}: {:.0} ms", start.elapsed().as_secs_f64() * 1000.0);
    };
    let ctx = Ctx::silent();
    let def = |id: &str| tools().into_iter().find(|t| t.id == id).unwrap();
    for factor in ["2", "4"] {
        time(&format!("upscale {factor}×, 12 MP"), &|| {
            (def("upscale-image").each.unwrap())(&ctx, &photo, &opts("upscale-image", json!({ "factor": factor }))).unwrap();
        });
    }
    time("stitch three 12 MP photos", &|| {
        stitch::stitch(&ctx, &[photo.clone(), photo.clone(), photo.clone()], &opts("stitch-images", json!({}))).unwrap();
    });
    time("stitch preview, first read", &|| {
        stitch::call(&ctx, "pictures", &json!({ "files": [photo] })).unwrap();
    });
    let marks: Vec<annotate::Mark> = [
        json!({ "shape": "arrow", "start": [100, 100], "end": [3000, 2000], "color": "#ff3b30", "width": 16 }),
        json!({ "shape": "text", "start": [500, 500], "end": [500, 500], "color": "#ff3b30", "width": 16, "text": "Here" }),
    ]
    .iter()
    .filter_map(annotate::Mark::from)
    .collect();
    time("annotate and save, 12 MP", &|| {
        annotate::render(&ctx, &photo, &marks).unwrap();
    });
    time("app icons from 12 MP", &|| {
        appicon::make(&ctx, &photo, &opts("app-icon", json!({}))).unwrap();
    });
    time("read QR, 12 MP with no code", &|| {
        qr::call(&ctx, "read", &json!({ "path": photo })).unwrap();
    });
    time("main colors, 12 MP", &|| {
        color::main_colors(&photo, 6).unwrap();
    });
}

#[test]
fn upscale_sharpens_brightness_only() {
    let flat = solid(40, 40, [90, 140, 200]);
    let out = toolshed_tools_images::upscale::enlarge(&Ctx::silent(), &flat, 2).unwrap();
    assert_eq!(out.to_rgb8().get_pixel(0, 0).0, [90, 140, 200]);
    assert_eq!(out.to_rgb8().get_pixel(79, 79).0, [90, 140, 200]);
    // A soft edge gets darker on its dark side and lighter on its light one, by the same in R, G and B.
    let step = DynamicImage::ImageRgb8(RgbImage::from_fn(40, 10, |x, _| if x < 20 { Rgb([80, 80, 80]) } else { Rgb([180, 180, 180]) }));
    let out = toolshed_tools_images::upscale::enlarge(&Ctx::silent(), &step, 2).unwrap().to_rgb8();
    let row: Vec<[u8; 3]> = (0..80).map(|x| out.get_pixel(x, 10).0).collect();
    assert!(row.iter().any(|p| p[0] < 80) && row.iter().any(|p| p[0] > 180), "{row:?}");
    assert!(row.iter().all(|p| p[0] == p[1] && p[1] == p[2]));
    // A picture narrower than the blur still works.
    assert_eq!(toolshed_tools_images::upscale::enlarge(&Ctx::silent(), &solid(1, 1, [7, 7, 7]), 2).unwrap().width(), 2);
}

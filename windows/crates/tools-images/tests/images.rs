//! The Windows counterpart of the image checks in `Tests/ToolChecks/main.swift`.
//!
//! Remove Background needs its downloaded model: point `TOOLSHED_MODELS` at a folder holding
//! `isnet-general-use.onnx`, and `TOOLSHED_TEST_PHOTOS` at a folder of real photos for the checks
//! that need a person in them. Those tests print "skipped" otherwise.

use image::{DynamicImage, GenericImageView, Rgb, RgbImage, Rgba, RgbaImage};
use std::path::{Path, PathBuf};
use toolshed_kit::{json, Ctx, Opts, ToolDef, Value};
use toolshed_tools_images::codec::{self, Format, Meta, Save, Source};
use toolshed_tools_images::{background, beautify, color, crop, exif, faces, jpegmeta, preview_image, tools, wic};

struct Temp(PathBuf);
impl Temp {
    fn new() -> Temp {
        Temp(toolshed_kit::paths::temp_dir().unwrap())
    }
    fn file(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn tool(id: &str) -> ToolDef {
    tools().into_iter().find(|t| t.id == id).unwrap()
}

/// Runs a batch tool with its default options plus `changes`.
fn run(id: &str, input: &Path, changes: Value) -> toolshed_kit::Result<PathBuf> {
    let def = tool(id);
    let mut opts: Opts = (def.ui)().default_opts();
    if let (Some(map), Some(changes)) = (opts.as_object_mut(), changes.as_object()) {
        for (k, v) in changes {
            map.insert(k.clone(), v.clone());
        }
    }
    (def.each.unwrap())(&Ctx::silent(), input, &opts)
}

/// Left half red, right half blue (the Mac test picture).
fn two_colors(w: u32, h: u32) -> DynamicImage {
    DynamicImage::ImageRgb8(RgbImage::from_fn(w, h, |x, _| if x < w / 2 { Rgb([255, 0, 0]) } else { Rgb([0, 0, 255]) }))
}

fn pixel(image: &DynamicImage, x: u32, y: u32) -> [u8; 4] {
    image.get_pixel(x, y).0
}

fn write(path: &Path, image: &DynamicImage, format: Format, meta: &Meta) {
    std::fs::write(path, codec::encode(image, Save::new(format, 0.9), meta).unwrap()).unwrap();
}

/// An EXIF block with orientation, a camera make, a thumbnail directory and a GPS directory.
fn camera_exif(orientation: u16) -> Vec<u8> {
    let mut d = vec![b'M', b'M', 0, 42, 0, 0, 0, 8];
    let entry = |tag: u16, typ: u16, count: u32, value: [u8; 4]| {
        let mut e = tag.to_be_bytes().to_vec();
        e.extend_from_slice(&typ.to_be_bytes());
        e.extend_from_slice(&count.to_be_bytes());
        e.extend_from_slice(&value);
        e
    };
    // IFD0 at 8: 3 entries, then the next-IFD pointer.
    let ifd0_end = 8 + 2 + 3 * 12 + 4;
    let make_at = ifd0_end as u32;
    let make = b"SecretCam\0";
    let gps_at = make_at + make.len() as u32;
    let thumb_at = gps_at + 2 + 12 + 4;
    d.extend_from_slice(&3u16.to_be_bytes());
    d.extend(entry(0x010F, 2, make.len() as u32, make_at.to_be_bytes()));
    d.extend(entry(0x0112, 3, 1, [0, orientation as u8, 0, 0]));
    d.extend(entry(0x8825, 4, 1, gps_at.to_be_bytes()));
    d.extend_from_slice(&thumb_at.to_be_bytes());
    d.extend_from_slice(make);
    d.extend_from_slice(&1u16.to_be_bytes());
    d.extend(entry(0x0001, 2, 2, [b'N', 0, 0, 0]));
    d.extend_from_slice(&0u32.to_be_bytes());
    d.extend_from_slice(&1u16.to_be_bytes());
    d.extend(entry(0x0103, 3, 1, [0, 6, 0, 0]));
    d.extend_from_slice(&0u32.to_be_bytes());
    d
}

/// A small but well-formed ICC profile header, enough to be carried along.
fn fake_icc() -> Vec<u8> {
    let mut p = vec![0u8; 160];
    p[..4].copy_from_slice(&160u32.to_be_bytes());
    p[12..16].copy_from_slice(b"mntr");
    p[16..20].copy_from_slice(b"RGB ");
    p[36..40].copy_from_slice(b"acsp");
    p
}

#[test]
fn convert_keeps_or_drops_metadata_and_turns_upright() {
    let t = Temp::new();
    let src = t.file("test.png");
    two_colors(400, 200).save(&src).unwrap();
    let jpg = run("convert-images", &src, json!({})).unwrap();
    assert_eq!(jpg.file_name().unwrap(), "test.jpg");
    assert_eq!(codec::load(&jpg).unwrap().source, Source::Jpeg);

    // A camera JPEG stored sideways.
    let cam = t.file("cam.jpg");
    let meta = Meta { exif: Some(camera_exif(6)), icc: Some(fake_icc()), ..Meta::default() };
    // Write the tags untouched (encode would reset the orientation).
    let plain = codec::encode(&two_colors(400, 200), Save::new(Format::Jpeg, 0.9), &Meta { icc: meta.icc.clone(), ..Meta::default() }).unwrap();
    let mut tagged = plain[..2].to_vec();
    let block = meta.exif.clone().unwrap();
    tagged.extend_from_slice(&[0xFF, 0xE1]);
    tagged.extend_from_slice(&((block.len() + 8) as u16).to_be_bytes());
    tagged.extend_from_slice(b"Exif\0\0");
    tagged.extend_from_slice(&block);
    tagged.extend_from_slice(&plain[2..]);
    std::fs::write(&cam, &tagged).unwrap();
    assert_eq!(codec::load(&cam).unwrap().image.dimensions(), (200, 400), "EXIF orientation applied");

    for format in ["png", "tiff", "webp", "jpeg"] {
        let out = run("convert-images", &cam, json!({ "format": format })).unwrap();
        let loaded = codec::load(&out).unwrap();
        assert_eq!(loaded.image.dimensions(), (200, 400), "{format}: upright once, not twice");
        let m = loaded.metadata();
        assert!(m.icc.is_some(), "{format} keeps the color profile");
        let bytes = std::fs::read(&out).unwrap();
        assert!(bytes.windows(9).any(|w| w == b"SecretCam"), "{format} keeps metadata");

        let bare = run("convert-images", &cam, json!({ "format": format, "keep_metadata": false })).unwrap();
        let bytes = std::fs::read(&bare).unwrap();
        assert!(!bytes.windows(9).any(|w| w == b"SecretCam"), "{format} without metadata");
        assert!(codec::load(&bare).unwrap().metadata().icc.is_some(), "{format} still keeps the profile");
    }
}

#[test]
fn convert_keeps_alpha_and_fills_jpeg_with_white() {
    let t = Temp::new();
    let src = t.file("a.png");
    let img = DynamicImage::ImageRgba8(RgbaImage::from_fn(40, 20, |x, _| if x < 20 { Rgba([0, 0, 0, 0]) } else { Rgba([10, 200, 30, 255]) }));
    img.save(&src).unwrap();
    for format in ["png", "tiff", "webp"] {
        let out = run("convert-images", &src, json!({ "format": format })).unwrap();
        assert_eq!(pixel(&codec::load(&out).unwrap().image, 5, 5)[3], 0, "{format} keeps alpha");
    }
    let jpg = run("convert-images", &src, json!({ "format": "jpeg", "quality": 100 })).unwrap();
    assert!(pixel(&codec::load(&jpg).unwrap().image, 5, 5)[0] > 250);
}

#[test]
fn gray_and_sixteen_bit_survive() {
    let t = Temp::new();
    let gray = t.file("g.png");
    image::GrayImage::from_fn(64, 48, |x, y| image::Luma([(x + y) as u8])).save(&gray).unwrap();
    let deep = t.file("d.png");
    image::ImageBuffer::<Rgb<u16>, _>::from_fn(32, 32, |x, y| Rgb([x as u16 * 2000, y as u16 * 2000, 5])).save(&deep).unwrap();
    for (src, id) in [(&gray, "rotate-images"), (&deep, "rotate-images")] {
        let out = run(id, src, json!({})).unwrap();
        assert_eq!(codec::load(&out).unwrap().image.color(), codec::load(src).unwrap().image.color());
    }
    for format in ["jpeg", "tiff", "webp"] {
        run("convert-images", &gray, json!({ "format": format })).unwrap();
        run("convert-images", &deep, json!({ "format": format })).unwrap();
    }
    run("remove-metadata", &gray, json!({})).unwrap();
}

#[test]
fn compress_limits_size_and_names_the_copy() {
    let t = Temp::new();
    let src = t.file("photo.png");
    two_colors(3000, 1500).save(&src).unwrap();
    let out = run("compress-images", &src, json!({})).unwrap();
    assert_eq!(out.file_name().unwrap(), "photo compressed.jpg");
    assert_eq!(codec::load(&out).unwrap().image.dimensions(), (3000, 1500));
    let small = run("compress-images", &src, json!({ "limit_size": true, "max_side": 640, "format": "webp", "quality": 40 })).unwrap();
    assert_eq!(small.file_name().unwrap(), "photo compressed.webp");
    assert_eq!(codec::load(&small).unwrap().image.dimensions(), (640, 320));
    // Never over an existing file.
    assert_eq!(run("compress-images", &src, json!({})).unwrap().file_name().unwrap(), "photo compressed 2.jpg");
}

#[test]
fn resize_by_side_percent_and_width() {
    let t = Temp::new();
    let src = t.file("test.png");
    two_colors(400, 200).save(&src).unwrap();
    let a = run("resize-images", &src, json!({ "pixels": 100 })).unwrap();
    assert_eq!(a.file_name().unwrap(), "test 100x50.png");
    assert_eq!(codec::load(&a).unwrap().image.dimensions(), (100, 50));
    let b = run("resize-images", &src, json!({ "mode": "percent", "percent": 150 })).unwrap();
    assert_eq!(codec::load(&b).unwrap().image.dimensions(), (600, 300));
    let c = run("resize-images", &src, json!({ "mode": "width", "pixels": 1 })).unwrap();
    assert_eq!(codec::load(&c).unwrap().image.dimensions(), (1, 1));
    for pixels in [0, -5, 30_001] {
        let e = run("resize-images", &src, json!({ "pixels": pixels })).unwrap_err();
        assert_eq!(e.message, "Enter a size between 1 and 30,000 pixels.");
    }
}

#[test]
fn rotate_and_flip() {
    let t = Temp::new();
    let src = t.file("test.png");
    two_colors(400, 200).save(&src).unwrap();
    let right = run("rotate-images", &src, json!({})).unwrap();
    assert_eq!(right.file_name().unwrap(), "test rotated.png");
    let r = codec::load(&right).unwrap().image;
    assert_eq!(r.dimensions(), (200, 400));
    assert!(pixel(&r, 100, 10)[0] > 200 && pixel(&r, 100, 390)[2] > 200, "90° right puts the left edge on top");
    let left = codec::load(&run("rotate-images", &src, json!({ "turn": "left" })).unwrap()).unwrap().image;
    assert!(pixel(&left, 100, 10)[2] > 200);
    let flip = codec::load(&run("rotate-images", &src, json!({ "turn": "flip_h" })).unwrap()).unwrap().image;
    assert!(pixel(&flip, 10, 10)[2] > 200);
    for turn in ["half", "flip_v"] {
        run("rotate-images", &src, json!({ "turn": turn })).unwrap();
    }
}

#[test]
fn lossless_clean_removes_secrets_and_keeps_pixels() {
    let t = Temp::new();
    let plain = codec::encode(&two_colors(400, 200), Save::new(Format::Jpeg, 0.9), &Meta { icc: Some(fake_icc()), ..Meta::default() }).unwrap();
    // Orientation 6, GPS and camera make, XMP, IPTC, a comment, and something after the end.
    let mut tagged = plain[..2].to_vec();
    let mut add = |marker: u8, body: &[u8]| {
        tagged.extend_from_slice(&[0xFF, marker]);
        tagged.extend_from_slice(&((body.len() + 2) as u16).to_be_bytes());
        tagged.extend_from_slice(body);
    };
    add(0xE1, &[&b"Exif\0\0"[..], &camera_exif(6)].concat());
    add(0xE1, b"http://ns.adobe.com/xap/1.0/\0<x>secretxmp</x>");
    add(0xED, b"Photoshop 3.0\0secretauthor");
    add(0xFE, b"secretcomment");
    tagged.extend_from_slice(&plain[2..]);
    tagged.extend_from_slice(b"secrettrailer");
    let src = t.file("tagged.jpg");
    std::fs::write(&src, &tagged).unwrap();

    let out = run("remove-metadata", &src, json!({})).unwrap();
    assert_eq!(out.file_name().unwrap(), "tagged clean.jpg");
    let cleaned = std::fs::read(&out).unwrap();
    assert!(!cleaned.windows(6).any(|w| w.eq_ignore_ascii_case(b"secret")), "nothing identifying is left");
    assert!(jpegmeta::same_pixels(&tagged, &cleaned), "the picture wasn't re-encoded");
    assert_eq!(codec::load(&out).unwrap().image.dimensions(), (200, 400), "orientation stays");
    assert!(codec::load(&out).unwrap().metadata().icc.is_some());

    // Anything it doesn't understand is left to re-encoding.
    let splice = |extra: &[u8]| [&plain[..2], extra, &plain[2..]].concat();
    let unknown = splice(&[0xFF, 0xE4, 0, 6, 1, 2, 3, 4]);
    let multi_picture = splice(&[0xFF, 0xE2, 0, 6, b'M', b'P', b'F', 0]);
    let stray = splice(&[1, 2]);
    for (name, bad) in [("truncated", &plain[..plain.len() / 2]), ("empty", &[][..]), ("unknown segment", &unknown), ("multi-picture", &multi_picture), ("stray bytes", &stray)] {
        assert!(jpegmeta::strip(bad, 1).is_none(), "lossless clean refuses {name}");
    }
    // Every truncation of a tagged file is refused or handled, never a crash.
    for cut in (0..tagged.len()).step_by(7) {
        let _ = jpegmeta::clean(&tagged[..cut]);
    }
    // A JPEG it refuses still comes out clean, by re-encoding.
    let odd = t.file("odd.jpg");
    std::fs::write(&odd, splice(&[0xFF, 0xE4, 0, 6, b's', b'e', b'c', b'r'])).unwrap();
    let out = run("remove-metadata", &odd, json!({})).unwrap();
    assert!(!std::fs::read(&out).unwrap().windows(4).any(|w| w == b"secr"));
}

#[test]
fn bad_files_are_reported_not_crashed_on() {
    let t = Temp::new();
    for (name, bytes) in [("empty.jpg", &b""[..]), ("junk.png", b"not an image"), ("cut.jpg", &[0xFF, 0xD8, 0xFF, 0xE1, 0, 9]), ("x.heic", b"\0\0\0\x18ftypheic\0\0\0\0mif1heic")] {
        let path = t.file(name);
        std::fs::write(&path, bytes).unwrap();
        for id in ["convert-images", "compress-images", "resize-images", "rotate-images", "remove-metadata", "crop-images", "blur-faces", "beautify-screenshot"] {
            assert!(run(id, &path, json!({})).is_err(), "{id} accepted {name}");
        }
    }
    assert_eq!(std::fs::read_dir(&t.0).unwrap().count(), 4, "nothing half-written is left behind");
}

#[test]
fn heic_round_trip_when_this_pc_can() {
    let t = Temp::new();
    let src = t.file("test.png");
    two_colors(400, 200).save(&src).unwrap();
    if !wic::can_write_heic() {
        println!("skipped: no HEVC encoder on this PC");
        return;
    }
    let heic = run("convert-images", &src, json!({ "format": "heic" })).unwrap();
    let back = codec::load(&heic).unwrap();
    assert_eq!((back.source, back.image.dimensions()), (Source::Heic, (400, 200)));
    assert!(pixel(&back.image, 10, 10)[0] > 230 && pixel(&back.image, 390, 10)[2] > 230);
    let turned = run("rotate-images", &heic, json!({})).unwrap();
    assert_eq!(turned.extension().unwrap(), "heic");
    assert_eq!(codec::load(&turned).unwrap().image.dimensions(), (200, 400));
    let clean = run("remove-metadata", &heic, json!({})).unwrap();
    assert!(codec::load(&clean).unwrap().metadata().exif.is_none());
    assert!(std::fs::metadata(run("compress-images", &src, json!({ "format": "heic" })).unwrap()).unwrap().len() > 100);

    // Date, camera and location travel into a HEIC copy, and Windows itself can read them there.
    let tagged = t.file("tagged.jpg");
    let plain = codec::encode(&two_colors(400, 200), Save::new(Format::Jpeg, 0.9), &Meta::default()).unwrap();
    let block = camera_exif(6);
    let length = ((block.len() + 8) as u16).to_be_bytes();
    std::fs::write(&tagged, [&plain[..2], &[0xFF, 0xE1], &length, b"Exif\0\0", &block, &plain[2..]].concat()).unwrap();
    let kept = run("convert-images", &tagged, json!({ "format": "heic" })).unwrap();
    let back = codec::load(&kept).unwrap();
    assert_eq!(back.image.dimensions(), (200, 400), "still upright, turned once");
    assert!(back.metadata().exif.expect("EXIF in the HEIC").windows(9).any(|w| w == b"SecretCam"));
    assert_eq!(windows_reads_camera(&kept), "SecretCam");
    let bare = run("convert-images", &tagged, json!({ "format": "heic", "keep_metadata": false })).unwrap();
    assert!(codec::load(&bare).unwrap().metadata().exif.is_none());
    let stripped = run("remove-metadata", &kept, json!({})).unwrap();
    assert!(!std::fs::read(&stripped).unwrap().windows(9).any(|w| w == b"SecretCam"));
}

#[test]
fn crop_rects() {
    use crop::{crop_rect, Anchor, Rect};
    assert_eq!(crop_rect(400, 200, 1.0, Anchor::Center, None), Rect { x: 100, y: 0, width: 200, height: 200 });
    assert_eq!(crop_rect(400, 200, 1.0, Anchor::Start, None).x, 0);
    assert_eq!(crop_rect(400, 200, 1.0, Anchor::End, None).x, 200);
    let near_edge = crop_rect(400, 200, 1.0, Anchor::Smart, Some((0.95, 0.5)));
    assert_eq!(near_edge.x + near_edge.width, 400, "a subject near the edge stays inside");
    let tall = crop_rect(400, 200, 9.0 / 16.0, Anchor::Center, None);
    assert_eq!((tall.width, tall.height), (113, 200));
}

#[test]
fn trim_plain_borders() {
    let framed = DynamicImage::ImageRgb8(RgbImage::from_fn(300, 200, |x, y| {
        if (50..150).contains(&x) && (40..100).contains(&y) {
            Rgb([0, 0, 0])
        } else {
            Rgb([255, 255, 255])
        }
    }));
    assert_eq!(crop::trim_rect(&framed, 12), Some(crop::Rect { x: 50, y: 40, width: 100, height: 60 }));
    assert_eq!(crop::trim_rect(&DynamicImage::ImageRgb8(RgbImage::from_pixel(50, 50, Rgb([255; 3]))), 12), None);
    let t = Temp::new();
    let src = t.file("framed.png");
    framed.save(&src).unwrap();
    let out = run("crop-images", &src, json!({ "mode": "trim" })).unwrap();
    assert_eq!(out.file_name().unwrap(), "framed cropped.png");
    assert_eq!(codec::load(&out).unwrap().image.dimensions(), (100, 60));
    let blank = t.file("blank.png");
    RgbImage::from_pixel(50, 50, Rgb([255; 3])).save(&blank).unwrap();
    assert_eq!(run("crop-images", &blank, json!({ "mode": "trim" })).unwrap_err().message, "No plain border to trim.");
}

#[test]
fn crop_to_shapes() {
    let t = Temp::new();
    let src = t.file("test.png");
    two_colors(400, 200).save(&src).unwrap();
    let left = codec::load(&run("crop-images", &src, json!({ "anchor": "start" })).unwrap()).unwrap().image;
    assert!(pixel(&left, 10, 10)[0] > 200 && pixel(&left, 190, 190)[2] < 60, "keeps the chosen side");
    let sized = run("crop-images", &src, json!({ "ratio": "16:9", "width": 160, "anchor": "center" })).unwrap();
    assert_eq!(codec::load(&sized).unwrap().image.dimensions(), (160, 90));
    // "Keep the subject" (the default): a bright disc on the right of a dark picture.
    let disc = t.file("disc.png");
    RgbImage::from_fn(900, 400, |x, y| {
        let (dx, dy) = (x as f32 - 730.0, y as f32 - 200.0);
        if dx * dx + dy * dy < 90.0 * 90.0 {
            Rgb([250, 220, 40])
        } else {
            Rgb([30, 40, 60])
        }
    })
    .save(&disc)
    .unwrap();
    let out = codec::load(&run("crop-images", &disc, json!({})).unwrap()).unwrap().image;
    assert_eq!(out.dimensions(), (400, 400));
    assert!(pixel(&out, 230, 200)[0] > 200, "the disc is in the frame: {:?}", pixel(&out, 230, 200));
}

#[test]
fn beautify_pads_and_previews() {
    let t = Temp::new();
    let src = t.file("shot.png");
    two_colors(400, 200).save(&src).unwrap();
    let look = beautify::Look { background: 99, padding: 0.1, radius: 14.0, shadow: true };
    let pretty = beautify::render(&two_colors(400, 200), look).unwrap();
    assert_eq!(pretty.dimensions(), (480, 280), "pads and tolerates a bad background index");
    assert_eq!(pixel(&pretty, 240 - 100, 140), [255, 0, 0, 255]);
    let out = run("beautify-screenshot", &src, json!({})).unwrap();
    assert_eq!(out.file_name().unwrap(), "shot pretty.png");
    assert_eq!(codec::load(&out).unwrap().image.dimensions(), (464, 264));
    run("beautify-screenshot", &src, json!({ "background": "paper", "padding": 25, "radius": 0, "shadow": false })).unwrap();

    let call = tool("beautify-screenshot").call.unwrap();
    let list = call(&Ctx::silent(), "backgrounds", &json!({})).unwrap();
    assert_eq!(list.as_array().unwrap().len(), 6);
    for radius in [0, 40] {
        let shown = call(&Ctx::silent(), "preview", &json!({ "path": src, "radius": radius, "padding": 8 })).unwrap();
        assert!(Path::new(shown["image"].as_str().unwrap()).is_file());
    }
}

#[test]
fn face_ovals_cover_the_face_and_nothing_else() {
    let base = two_colors(400, 200);
    let face = [faces::Face { x: 0.3, y: 0.3, width: 0.25, height: 0.4 }];
    let hard = faces::render(&base, &face, faces::Style::Block, 0.7, 0.0).unwrap();
    let soft = faces::render(&base, &face, faces::Style::Block, 0.7, 0.9).unwrap();
    assert!(pixel(&hard, 170, 100)[0] < 40, "covers the face");
    assert_eq!(pixel(&hard, 390, 10), pixel(&base, 390, 10), "leaves the rest untouched");
    let probe = 170 + (0.25 * 400.0 * 0.72) as u32 + 4;
    assert_eq!(pixel(&hard, probe, 100), pixel(&base, probe, 100));
    assert_ne!(pixel(&soft, probe, 100), pixel(&base, probe, 100), "feathering softens the edge");
    // Grayscale, transparent, tiny and off-picture inputs once mattered or could.
    let gray = DynamicImage::ImageLuma8(image::GrayImage::new(100, 100));
    for style in [faces::Style::Blur, faces::Style::Pixelate, faces::Style::Block] {
        faces::render(&gray, &[faces::Face { x: 0.3, y: 0.3, width: 0.3, height: 0.3 }], style, 0.5, 0.5).unwrap();
        faces::render(&base, &[faces::Face { x: 0.95, y: 0.95, width: 0.2, height: 0.2 }], style, 1.0, 1.0).unwrap();
        faces::render(&DynamicImage::ImageRgba8(RgbaImage::new(3, 3)), &face, style, 0.1, 0.0).unwrap();
    }
    assert!(faces::detect(&base).unwrap().is_empty());
}

#[test]
fn blur_faces_reports_none() {
    let t = Temp::new();
    let src = t.file("test.png");
    two_colors(400, 200).save(&src).unwrap();
    assert_eq!(run("blur-faces", &src, json!({})).unwrap_err().message, "No faces found.");
    let call = tool("blur-faces").call.unwrap();
    let found = call(&Ctx::silent(), "detect", &json!({ "path": src })).unwrap();
    assert_eq!(found["faces"].as_array().unwrap().len(), 0);
    assert!(Path::new(found["original"].as_str().unwrap()).is_file());
    assert!(call(&Ctx::silent(), "preview", &json!({ "path": src })).unwrap()["image"].is_null());
}

fn photos() -> Option<PathBuf> {
    std::env::var_os("TOOLSHED_TEST_PHOTOS").map(PathBuf::from)
}

#[test]
fn faces_in_real_photos() {
    let Some(dir) = photos() else {
        println!("skipped: set TOOLSHED_TEST_PHOTOS");
        return;
    };
    let t = Temp::new();
    // (file, number of faces in it)
    let cases = [("crowd.jpg", 29), ("STS-135_Official_Crew_Photo.jpg", 4), ("Apollo_11_Crew.jpg", 3), ("girl-1.jpg", 1), ("girl-3.jpg", 1), ("car-1.jpg", 0)];
    for (name, expected) in cases {
        let path = dir.join(name);
        if !path.is_file() {
            println!("skipped: no {name}");
            continue;
        }
        let found = faces::detect(&codec::load(&path).unwrap().image).unwrap();
        assert_eq!(found.len(), expected, "{name}");
        if expected > 0 {
            let copy = t.file(name);
            std::fs::copy(&path, &copy).unwrap();
            for style in ["blur", "pixelate", "block"] {
                let out = run("blur-faces", &copy, json!({ "style": style, "strength": 90, "feather": 20 })).unwrap();
                assert!(out.file_stem().unwrap().to_string_lossy().contains("faces hidden"));
            }
            let call = tool("blur-faces").call.unwrap();
            let shown = call(&Ctx::silent(), "preview", &json!({ "path": copy, "style": "pixelate" })).unwrap();
            assert_eq!(shown["faces"].as_array().unwrap().len(), expected);
            assert!(Path::new(shown["image"].as_str().unwrap()).is_file());
        }
    }
}

#[test]
fn remove_background_on_a_real_photo() {
    let (Some(dir), true) = (photos(), background::is_downloaded()) else {
        println!("skipped: set TOOLSHED_TEST_PHOTOS and TOOLSHED_MODELS");
        return;
    };
    let t = Temp::new();
    let src = t.file("girl-1.jpg");
    std::fs::copy(dir.join("girl-1.jpg"), &src).unwrap();
    let out = run("remove-background", &src, json!({})).unwrap();
    assert_eq!(out.file_name().unwrap(), "girl-1 cutout.png");
    let cut = codec::load(&out).unwrap().image;
    assert_eq!(cut.dimensions(), (600, 399), "full size, not cropped to the subject");
    assert_eq!(pixel(&cut, 20, 20)[3], 0, "sky is transparent");
    assert_eq!(pixel(&cut, 225, 270)[3], 255, "the person stays");
    let blank = t.file("blank.png");
    RgbImage::from_pixel(300, 200, Rgb([128; 3])).save(&blank).unwrap();
    let e = run("remove-background", &blank, json!({}));
    println!("blank picture → {:?}", e.map_err(|e| e.message));
    let status = (tool("remove-background").call.unwrap())(&Ctx::silent(), "model_status", &json!({})).unwrap();
    assert_eq!(status["downloaded"], true);
}

#[test]
#[ignore]
fn download_the_model() {
    // Downloads into TOOLSHED_MODELS (set it to an empty scratch folder).
    assert!(std::env::var_os("TOOLSHED_MODELS").is_some(), "set TOOLSHED_MODELS");
    let call = tool("remove-background").call.unwrap();
    assert_eq!(call(&Ctx::silent(), "model_status", &json!({})).unwrap()["downloaded"], false);
    let done = call(&Ctx::silent(), "download_model", &json!({})).unwrap();
    assert_eq!(done["downloaded"], true);
    assert_eq!(call(&Ctx::silent(), "delete_model", &json!({})).unwrap()["downloaded"], false);
}

#[test]
fn color_formats_and_history() {
    assert_eq!(color::hex((10, 132, 255)), "#0A84FF");
    assert_eq!(color::rgb((255, 136, 0)), "rgb(255, 136, 0)");
    assert_eq!(color::hsl((255, 136, 0)), "hsl(32, 100%, 50%)");
    assert_eq!(color::hsl((0, 0, 0)), "hsl(0, 0%, 0%)");
    assert_eq!(color::xaml((255, 136, 0)), "<Color>#FFFF8800</Color>");
    let call = tool("color-picker").call.unwrap();
    let ctx = Ctx::silent();
    call(&ctx, "clear", &json!({})).unwrap();
    for i in 0..14 {
        call(&ctx, "pick", &json!({ "r": i, "g": 0, "b": 0, "x": 5, "y": 5 })).unwrap();
    }
    let history = call(&ctx, "history", &json!({})).unwrap();
    assert_eq!(history.as_array().unwrap().len(), 12);
    assert_eq!(history[0]["hex"], "#0D0000");
    assert_eq!(call(&ctx, "show", &json!({ "r": 255, "g": 255, "b": 255 })).unwrap()["rows"].as_array().unwrap().len(), 5);
    assert!(call(&ctx, "pick", &json!({})).is_err() && call(&ctx, "pick", &json!({ "r": 300, "g": 0, "b": 0 })).is_err());
    assert!(call(&ctx, "nonsense", &json!({})).is_err());
}

#[test]
fn every_tool_has_a_page() {
    let ids: Vec<_> = tools().iter().map(|t| t.id).collect();
    assert_eq!(ids.len(), 15);
    for t in tools() {
        let ui = serde_json::to_value((t.ui)()).unwrap();
        assert!(ui["kind"] == "files" || ui["kind"] == "custom");
        assert!(t.each.is_some() || t.combine.is_some() || t.call.is_some());
    }
}

/// Times the three everyday tools on a 12-megapixel photo:
/// `cargo test -p toolshed-tools-images --test images bench -- --ignored --nocapture`
#[test]
#[ignore]
fn bench_12mp() {
    let t = Temp::new();
    // Smooth shapes plus fine grain, so the codecs have realistic work.
    let photo = DynamicImage::ImageRgb8(RgbImage::from_fn(4032, 3024, |x, y| {
        let n = (x.wrapping_mul(2654435761) ^ y.wrapping_mul(1597334677)) >> 27;
        let a = ((x as f32 / 211.0).sin() * 60.0 + 120.0) as u32;
        let b = ((y as f32 / 137.0).cos() * 60.0 + 120.0) as u32;
        Rgb([(a + n) as u8, (b + n) as u8, ((a + b) / 2 + n) as u8])
    }));
    let jpg = t.file("photo.jpg");
    write(&jpg, &photo, Format::Jpeg, &Meta { exif: Some(exif::orientation_only(1)), ..Meta::default() });
    println!("input: 4032 × 3024 JPEG, {} KB", std::fs::metadata(&jpg).unwrap().len() / 1024);
    let time = |label: &str, id: &str, opts: Value| {
        let mut best = f64::MAX;
        let mut size = 0;
        for _ in 0..5 {
            let start = std::time::Instant::now();
            let out = run(id, &jpg, opts.clone()).unwrap();
            best = best.min(start.elapsed().as_secs_f64() * 1000.0);
            size = std::fs::metadata(&out).unwrap().len() / 1024;
            std::fs::remove_file(out).unwrap();
        }
        println!("{label:<34} {best:>7.0} ms  {size:>6} KB");
    };
    time("convert → JPEG 85%", "convert-images", json!({}));
    time("convert → PNG", "convert-images", json!({ "format": "png" }));
    time("convert → WebP 85%", "convert-images", json!({ "format": "webp" }));
    time("convert → TIFF", "convert-images", json!({ "format": "tiff" }));
    if wic::can_write_heic() {
        time("convert → HEIC 85%", "convert-images", json!({ "format": "heic" }));
    }
    time("compress (JPEG 70%)", "compress-images", json!({}));
    time("compress (JPEG 70%, 2560 px)", "compress-images", json!({ "limit_size": true }));
    time("resize (longest side 1920)", "resize-images", json!({}));
    time("rotate 90°", "rotate-images", json!({}));
    time("remove metadata (lossless)", "remove-metadata", json!({}));
    time("crop 1:1 (keep subject)", "crop-images", json!({}));
    time("beautify", "beautify-screenshot", json!({}));
    let start = std::time::Instant::now();
    let found = faces::detect(&photo).unwrap();
    println!("face search on 12 MP: {:.0} ms ({} found)", start.elapsed().as_secs_f64() * 1000.0, found.len());
}

#[test]
fn quarter_turns_match_the_plain_ones() {
    let odd = DynamicImage::ImageRgb8(RgbImage::from_fn(203, 71, |x, y| Rgb([x as u8, y as u8, (x + y) as u8])));
    for image in [odd.clone(), DynamicImage::ImageRgba8(odd.to_rgba8()), DynamicImage::ImageLuma16(odd.to_luma16()), DynamicImage::ImageLumaA8(odd.to_luma_alpha8())] {
        assert_eq!(codec::quarter_turn(&image, true).as_bytes(), image.rotate90().as_bytes());
        assert_eq!(codec::quarter_turn(&image, false).as_bytes(), image.rotate270().as_bytes());
    }
}

#[test]
fn reads_avif() {
    if toolshed_kit::ffmpeg::path().is_none() {
        println!("skipped: FFmpeg not found (set TOOLSHED_BIN)");
        return;
    }
    let t = Temp::new();
    let src = t.file("clip.avif");
    let made = toolshed_kit::ffmpeg::run(
        &Ctx::silent(),
        &["-f", "lavfi", "-i", "color=c=red:size=320x240", "-frames:v", "1", "-c:v", "libaom-av1", "-still-picture", "1", "-pix_fmt", "yuv420p", src.to_str().unwrap()],
    );
    if let Err(e) = made {
        println!("skipped: this FFmpeg can't write AVIF ({})", e.message);
        return;
    }
    let out = run("convert-images", &src, json!({ "format": "png" })).unwrap();
    let back = codec::load(&out).unwrap().image;
    assert_eq!(back.dimensions(), (320, 240));
    assert!(pixel(&back, 100, 100)[0] > 220 && pixel(&back, 100, 100)[2] < 40);
}

#[test]
fn model_hash_is_well_formed() {
    assert_eq!(background::MODEL.sha256.len(), 64);
    assert!(background::MODEL.sha256.bytes().all(|b| b.is_ascii_hexdigit()));
}

fn windows_reads_camera(path: &Path) -> String {
    use windows::core::{w, HSTRING};
    use windows::Win32::Foundation::GENERIC_READ;
    use windows::Win32::Graphics::Imaging::*;
    use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
    wic::init_com();
    unsafe {
        let factory: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).unwrap();
        let decoder = factory.CreateDecoderFromFilename(&HSTRING::from(path), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand).unwrap();
        let reader = decoder.GetFrame(0).unwrap().GetMetadataQueryReader().unwrap();
        let mut value = PROPVARIANT::default();
        reader.GetMetadataByName(w!("System.Photo.CameraManufacturer"), &mut value).unwrap();
        value.to_string()
    }
}

#[test]
fn preview_images_for_the_window() {
    use tiff::encoder::{colortype, TiffEncoder};
    use tiff::tags::Tag;
    let t = Temp::new();
    // Returns the decoded preview and its extension, and removes the preview's folder.
    let preview = |src: &Path, max: u32| {
        let start = std::time::Instant::now();
        let out = preview_image(src, max).unwrap();
        println!("{} → {max}: {:?}", src.file_name().unwrap().to_string_lossy(), start.elapsed());
        let ext = out.extension().unwrap().to_string_lossy().into_owned();
        let image = image::open(&out).unwrap();
        std::fs::remove_dir_all(out.parent().unwrap()).unwrap();
        (image, ext)
    };
    let close = |got: [u8; 4], want: [u8; 3]| (0..3).all(|c| got[c].abs_diff(want[c]) < 40);

    // 16-bit TIFF stored on its side (orientation 6): red half on the left becomes the top.
    let deep = t.file("deep.tiff");
    let data: Vec<u16> = (0..400 * 200).flat_map(|i| if i % 400 < 200 { [65535, 0, 0] } else { [0, 0, 65535] }).collect();
    let mut encoder = TiffEncoder::new(std::fs::File::create(&deep).unwrap()).unwrap();
    let mut page = encoder.new_image::<colortype::RGB16>(400, 200).unwrap();
    page.encoder().write_tag(Tag::Orientation, 6u16).unwrap();
    page.write_data(&data).unwrap();
    let (image, ext) = preview(&deep, 100);
    assert_eq!((ext.as_str(), image.dimensions(), image.color()), ("jpg", (50, 100), image::ColorType::Rgb8));
    assert!(close(pixel(&image, 25, 20), [255, 0, 0]) && close(pixel(&image, 25, 80), [0, 0, 255]));

    // CMYK TIFF: all cyan.
    let cmyk = t.file("cmyk.tiff");
    let data: Vec<u8> = [255u8, 0, 0, 0].repeat(64 * 32);
    TiffEncoder::new(std::fs::File::create(&cmyk).unwrap()).unwrap().write_image::<colortype::CMYK8>(64, 32, &data).unwrap();
    let (image, _) = preview(&cmyk, 2000);
    assert_eq!(image.dimensions(), (64, 32), "never enlarged");
    assert!(close(pixel(&image, 5, 5), [0, 255, 255]), "{:?}", pixel(&image, 5, 5));

    // Transparency keeps it a PNG; an opaque alpha channel doesn't.
    let clear = t.file("clear.png");
    RgbaImage::from_fn(300, 100, |x, _| Rgba([0, 255, 0, if x < 150 { 0 } else { 255 }])).save(&clear).unwrap();
    let (image, ext) = preview(&clear, 150);
    assert_eq!((ext.as_str(), image.dimensions(), pixel(&image, 10, 10)[3]), ("png", (150, 50), 0));
    let solid = t.file("solid.png");
    RgbaImage::from_pixel(20, 20, Rgba([1, 2, 3, 255])).save(&solid).unwrap();
    assert_eq!(preview(&solid, 100).1, "jpg");

    // A 12-megapixel HEIC, where this PC can make one.
    if wic::can_write_heic() {
        let heic = t.file("photo.heic");
        write(&heic, &two_colors(4032, 3024), Format::Heic, &Meta::default());
        let (image, ext) = preview(&heic, 1600);
        assert_eq!((ext.as_str(), image.dimensions()), ("jpg", (1600, 1200)));
        assert!(close(pixel(&image, 100, 600), [255, 0, 0]));
    } else {
        println!("skipped HEIC: no encoder here");
    }

    assert_eq!(preview_image(&t.file("missing.heic"), 100).unwrap_err().message, "Can't read this image.");
    let junk = t.file("junk.tiff");
    std::fs::write(&junk, b"not a picture").unwrap();
    assert!(preview_image(&junk, 100).is_err());
}

//! Picking FFmpeg's H.264 encoder. The Mac exports with VideoToolbox (hardware); here the graphics
//! card's encoder is used when FFmpeg can really open it, and x264 otherwise.

use std::path::PathBuf;
use std::sync::Mutex;
use toolshed_kit::{ffmpeg, shell, Ctx};

static PICKED: Mutex<Option<(PathBuf, &'static str)>> = Mutex::new(None);

const HARDWARE: [&str; 3] = ["h264_nvenc", "h264_qsv", "h264_amf"];

/// The name of the H.264 encoder to use: "h264_nvenc", "h264_qsv", "h264_amf" or "libx264".
pub fn h264_name(ctx: &Ctx) -> &'static str {
    let Some(ffmpeg) = ffmpeg::path() else { return "libx264" };
    if let Some((path, name)) = PICKED.lock().ok().and_then(|g| g.clone()) {
        if path == ffmpeg {
            return name;
        }
    }
    let mut picked = "libx264";
    for name in HARDWARE {
        // Being listed isn't enough: the encoder only opens with the right card and driver.
        let tried = shell::capture(
            ctx,
            &ffmpeg,
            &["-hide_banner", "-loglevel", "error", "-f", "lavfi", "-i", "color=c=black:s=256x144:r=30", "-frames:v", "3", "-c:v", name, "-f", "null", "-"],
            shell::Options { allow_failure: true, ..Default::default() },
        );
        match tried {
            Ok(out) if out.status == 0 => {
                picked = name;
                break;
            }
            Ok(_) => {}
            // Cancelled part-way: don't remember a half-made choice.
            Err(_) => return "libx264",
        }
    }
    if let Ok(mut guard) = PICKED.lock() {
        *guard = Some((ffmpeg, picked));
    }
    picked
}

/// `-c:v …` and quality flags for a visually lossless H.264 encode.
pub fn h264(ctx: &Ctx) -> Vec<String> {
    let args: &[&str] = match h264_name(ctx) {
        "h264_nvenc" => &["-c:v", "h264_nvenc", "-preset", "p5", "-rc", "vbr", "-cq", "20", "-b:v", "0"],
        "h264_qsv" => &["-c:v", "h264_qsv", "-global_quality", "20"],
        "h264_amf" => &["-c:v", "h264_amf", "-quality", "quality", "-rc", "cqp", "-qp_i", "20", "-qp_p", "20", "-qp_b", "22"],
        _ => &["-c:v", "libx264", "-preset", "veryfast", "-crf", "18"],
    };
    args.iter().map(|s| s.to_string()).collect()
}

//! Recording, downloading and speech-to-text tools.

pub mod add_subtitles;
pub mod download;
pub mod encoder;
mod mf;
pub mod models;
pub mod recording;
mod screens;
pub mod speech;
pub mod subtitles;
pub mod transcribe;
pub mod voice;
mod wasapi;

use toolshed_kit::{ext, CustomUi, ToolDef, Ui};

fn transcribe_ui() -> Ui {
    CustomUi::new("transcribe").requires("ffmpeg").accepts(&ext::join(&[ext::AUDIO, ext::VIDEO])).ui()
}

/// Every tool this crate implements, by catalog id.
pub fn tools() -> Vec<ToolDef> {
    vec![
        ToolDef::new("record-screen", || CustomUi::new("record-screen").ui()).call(recording::call),
        ToolDef::new("record-audio", || CustomUi::new("record-audio").ui()).call(voice::call),
        ToolDef::new("download-video", || CustomUi::new("download-video").requires("yt-dlp").requires("ffmpeg").ui()).call(download::call),
        ToolDef::new("transcribe", transcribe_ui).call(transcribe::call),
        ToolDef::new("add-subtitles", add_subtitles::ui).each(add_subtitles::each),
    ]
}

/// "2027-01-31T14.05.09", local time, for recording names.
fn timestamp() -> String {
    // SAFETY: returns a value.
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    format!("{:04}-{:02}-{:02}T{:02}.{:02}.{:02}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond)
}

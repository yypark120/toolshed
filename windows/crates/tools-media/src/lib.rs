//! The video and audio file tools, all built on FFmpeg and ffprobe. Ported from
//! `FFmpegTools.swift`, `VideoEffectTools.swift` and `MediaTools.swift`, and the audio tools of `DJTools.swift`.
//!
//! The Mac's FFmpeg tools encode in software (libx264, libx265, ProRes, VP9) with fixed presets and
//! CRF values, so these do too: the files come out the same size and quality on both systems.

pub mod analysis;
pub mod audio;
pub mod dj;
pub mod frames;
pub mod info;
pub mod player;
pub mod samples;
pub mod split;
mod util;
pub mod video;

pub use util::audio_codec_args;

use toolshed_kit::ToolDef;

/// Every tool this crate implements, by catalog id.
pub fn tools() -> Vec<ToolDef> {
    vec![
        ToolDef::new("compress-video", video::compress_ui).each(video::compress),
        ToolDef::new("convert-video", video::convert_ui).each(video::convert),
        ToolDef::new("resize-video", video::resize_ui).each(video::resize),
        ToolDef::new("crop-rotate-video", video::crop_rotate_ui).each(video::crop_rotate),
        ToolDef::new("trim-video", video::trim_video_ui).each(video::trim_video).call(video::trim_video_call),
        ToolDef::new("trim-audio", video::trim_audio_ui).each(video::trim_audio).call(video::trim_audio_call),
        ToolDef::new("merge-videos", video::merge_ui).combine(video::merge),
        ToolDef::new("replace-audio", video::replace_audio_ui).combine(video::replace_audio),
        ToolDef::new("video-to-gif", video::gif_ui).each(video::gif),
        ToolDef::new("change-speed", video::speed_ui).each(video::change_speed),
        ToolDef::new("extract-frames", video::frames_ui).each(video::extract_frames),
        ToolDef::new("stabilize-video", video::stabilize_ui).each(video::stabilize_video),
        ToolDef::new("reverse-video", video::reverse_ui).each(video::reverse_video),
        ToolDef::new("media-info", info::ui).inspect(info::inspect),
        ToolDef::new("mute-video", video::mute_ui).each(video::mute),
        ToolDef::new("extract-audio", audio::extract_ui).each(audio::extract),
        ToolDef::new("convert-audio", audio::convert_ui).each(audio::convert).call(player::call),
        ToolDef::new("clean-audio", audio::clean_ui).each(audio::clean),
        ToolDef::new("even-loudness", audio::loudness_ui).each(audio::even_loudness),
        ToolDef::new("merge-audio", split::merge_ui).combine(split::merge),
        ToolDef::new("split-media", split::split_ui).each(split::split),
        ToolDef::new("bpm-finder", dj::bpm_ui).inspect(dj::bpm_inspect).each(dj::bpm_tag).call(dj::bpm_call),
        ToolDef::new("audio-quality", dj::quality_ui).inspect(dj::quality_inspect).call(dj::quality_call),
        ToolDef::new("audio-tags", dj::tags_ui).each(dj::tags_each).call(dj::tags_call),
        ToolDef::new("tempo-pitch", dj::tempo_ui).each(dj::tempo_each).call(dj::tempo_call),
        ToolDef::new("loop-chopper", dj::loop_ui).each(dj::loop_each).call(dj::loop_call),
    ]
}

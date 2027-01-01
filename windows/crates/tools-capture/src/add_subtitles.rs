//! Add Subtitles. Port of `AddSubtitlesTool` in `VideoEffectTools.swift`.

use crate::speech::{self, Request};
use crate::subtitles::{self, Cue};
use std::path::{Path, PathBuf};
use toolshed_kit::{bail, ext, opt_path, opt_str, paths, Ctx, Field, FilesUi, Opts, Result, Ui};

pub fn ui() -> Ui {
    let language = speech::whisper_language("");
    let language = if speech::LANGUAGES.iter().any(|(c, _)| *c == language) { language } else { "auto".into() };
    let mut models: Vec<(&str, &str)> = vec![("auto", "Automatic (best downloaded)")];
    models.extend(crate::models::MODELS.iter().map(|m| (m.id, m.name)));
    FilesUi::new(ext::VIDEO, "Add Subtitles")
        .options(vec![
            Field::segmented("source", "Subtitles", &[("speech", "Transcribe the speech"), ("file", "Use a subtitle file")], "speech"),
            Field::select("language", "Language", speech::LANGUAGES, &language).when("source", &["speech"]),
            Field::select(
                "engine",
                "Speech engine",
                &[("auto", "Automatic"), ("whisper", "Whisper"), ("windows", "Windows dictation (no download, less accurate)")],
                "auto",
            )
            .when("source", &["speech"]),
            Field::select("model", "Speech model", &models, "auto")
                .help("Whisper downloads its model the first time (Base is 141 MB). Speech never leaves this PC.")
                .when("source", &["speech"]),
            Field::file("subtitle_file", "Subtitle file", &["srt", "vtt"])
                .help("A file with the same name as a video, next to it, is used for that video.")
                .when("source", &["file"]),
            Field::select(
                "style",
                "Style",
                &[("burned", "Burned in"), ("soft", "Can be turned on and off"), ("srt", "Just save an .srt file")],
                "burned",
            ),
            Field::segmented("size", "Text size", &[("small", "Small"), ("medium", "Medium"), ("large", "Large")], "medium")
                .when("style", &["burned"]),
        ])
        .requires("ffmpeg")
        .ui()
}

fn sibling(video: &Path) -> Option<PathBuf> {
    ["srt", "vtt"].iter().map(|e| video.with_extension(e)).find(|p| p.is_file())
}

pub fn each(ctx: &Ctx, input: &Path, opts: &Opts) -> Result<PathBuf> {
    let from_speech = opt_str(opts, "source") != "file";
    let style = opt_str(opts, "style");
    let cues: Vec<Cue> = if from_speech {
        let request = Request {
            engine: opt_str(opts, "engine"),
            model: opt_str(opts, "model"),
            language: opt_str(opts, "language"),
            download: true,
        };
        let part = if style == "srt" { 1.0 } else { 0.6 };
        subtitles::cues(&speech::transcribe(&ctx.slice(0.0, part), input, &request)?.words)
    } else {
        let Some(file) = sibling(input).or_else(|| opt_path(opts, "subtitle_file")) else {
            bail!("Choose a subtitle file first.")
        };
        subtitles::read(&file)?
    };
    if cues.is_empty() {
        bail!("{}", if from_speech { "No speech was recognized." } else { "No subtitles found in that file." });
    }
    ctx.check()?;
    let extension = paths::extension(input);
    match style {
        "srt" => {
            let out = paths::beside(input, "", Some("srt"));
            std::fs::write(&out, subtitles::srt(&cues))?;
            Ok(out)
        }
        "soft" => {
            // The video is copied as it is, and WebM's VP8 can't go into .mp4.
            let keep = if matches!(extension.as_str(), "mov" | "webm") { extension.as_str() } else { "mp4" };
            let out = paths::beside(input, " subtitled", Some(keep));
            subtitles::embed(ctx, &cues, input, &out)?;
            Ok(out)
        }
        _ => {
            let out = paths::beside(input, " subtitled", Some(if extension == "mov" { "mov" } else { "mp4" }));
            let ctx = if from_speech { ctx.slice(0.6, 1.0) } else { ctx.clone() };
            subtitles::burn(&ctx, &cues, input, &out, subtitles::text_scale(opt_str(opts, "size")))?;
            Ok(out)
        }
    }
}

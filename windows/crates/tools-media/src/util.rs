//! Small helpers shared by the FFmpeg tools.

use std::path::{Path, PathBuf};
use toolshed_kit::{bail, ext, ffmpeg, paths, pkg, shell, Ctx, Result};

/// A `Vec<String>` of FFmpeg arguments from a mix of `&str` and `String`.
macro_rules! args {
    ($($a:expr),* $(,)?) => { vec![$(($a).to_string()),*] };
}
pub(crate) use args;

/// A path as an argument.
pub fn p(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// A number the way Swift writes a `Double` ("2.0", "0.5"), so the FFmpeg arguments match the Mac's.
pub fn num(v: f64) -> String {
    format!("{v:?}")
}

pub fn run(ctx: &Ctx, args: &[String]) -> Result<()> {
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    ffmpeg::run(ctx, &refs)
}

pub fn run_in(ctx: &Ctx, args: &[String], dir: &Path) -> Result<()> {
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    ffmpeg::run_in(ctx, &refs, Some(dir))
}

/// The command line and the MCP server get here without the tool page's install prompt.
pub fn need_ffmpeg() -> Result<()> {
    if ffmpeg::path().is_none() {
        bail!("FFmpeg isn't installed: {}", pkg::install_command("ffmpeg"));
    }
    Ok(())
}

pub fn file_len(path: &Path) -> u64 {
    std::fs::metadata(path).map(|m| m.len()).unwrap_or(0)
}

/// Whether the file has a picture track that isn't just cover art.
pub fn has_picture(ctx: &Ctx, file: &Path) -> bool {
    let Some(probe) = ffmpeg::probe_path() else { return true };
    match shell::run_text(ctx, probe, &["-v", "error", "-select_streams", "V", "-show_entries", "stream=index", "-of", "csv=p=0", &p(file)]) {
        Ok(out) => !out.trim().is_empty(),
        Err(_) => true,
    }
}

/// Video or audio file? The Mac goes by the file's type, which comes from its extension; so does
/// this, and a file with an unfamiliar extension is looked into.
pub fn is_video(ctx: &Ctx, file: &Path) -> bool {
    let e = paths::extension(file);
    if ext::VIDEO.contains(&e.as_str()) {
        return true;
    }
    if ext::AUDIO.contains(&e.as_str()) {
        return false;
    }
    ffmpeg::probe_path().is_some() && has_picture(ctx, file)
}

/// The encoder for an audio file of the given extension.
pub fn audio_codec_args(ext: &str, kbps: i64) -> Vec<String> {
    match ext {
        "mp3" => args!["-c:a", "libmp3lame", "-b:a", format!("{kbps}k")],
        "wav" => args!["-c:a", "pcm_s16le"],
        "aiff" => args!["-c:a", "pcm_s16be"],
        "flac" => args!["-c:a", "flac"],
        // libopus tops out at 256 for mono
        "opus" => args!["-c:a", "libopus", "-b:a", format!("{}k", kbps.min(256))],
        _ => args!["-c:a", "aac", "-b:a", format!("{kbps}k")],
    }
}

/// A scratch folder that is removed when it goes out of scope.
pub struct TempDir(pub PathBuf);

impl TempDir {
    pub fn new() -> Result<Self> {
        Ok(TempDir(paths::temp_dir()?))
    }
    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

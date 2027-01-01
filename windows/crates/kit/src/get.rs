//! Toolshed's own download of FFmpeg, for a copy of the app that didn't come with it (the
//! installer doesn't carry it). The build is Gyan Doshi's "full, shared" Windows build, licensed
//! GPL version 3; Toolshed fetches it from the builder's own release page, runs it as a separate
//! program and never links to it. `support\fetch-ffmpeg.ps1` pins the same file for local builds:
//! change both together.

use crate::{bail, err, paths, Ctx, Result};
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};

pub const FFMPEG_VERSION: &str = "9.1";
const FFMPEG_URL: &str = "https://github.com/GyanD/codexffmpeg/releases/download/9.1/ffmpeg-9.1-full_build-shared.zip";
const FFMPEG_SHA256: &str = "d010a19b78d5eae62dca8d4c7f195acd56dae8ed6fb85f72821edd9437da2898";
/// Size of the archive in bytes; unpacked, the programs take about 235 MB.
pub const FFMPEG_BYTES: u64 = 104_990_867;
/// Where the build and the source it was made from are published.
pub const FFMPEG_PAGE: &str = "https://github.com/GyanD/codexffmpeg/releases/tag/9.1";

/// Whether Toolshed can fetch this package itself, and how many bytes that is.
pub fn download_size(id: &str) -> Option<u64> {
    (id == "ffmpeg").then_some(FFMPEG_BYTES)
}

/// Downloads a package into `%APPDATA%\Toolshed\bin`, where `pkg::find` looks first.
pub fn download(ctx: &Ctx, id: &str) -> Result<PathBuf> {
    match id {
        "ffmpeg" => ffmpeg(ctx),
        _ => bail!("Toolshed can't download this one itself."),
    }
}

fn ffmpeg(ctx: &Ctx) -> Result<PathBuf> {
    let bin = paths::app_data().join("bin");
    std::fs::create_dir_all(&bin)?;
    // Names of their own per process, so the app and the command line can't collide.
    let archive = bin.join(format!("ffmpeg-{FFMPEG_VERSION}.{}.part", std::process::id()));
    let staging = bin.join(format!(".ffmpeg-{}", std::process::id()));
    let result = fetch(ctx, &archive).and_then(|()| unpack(ctx, &archive, &staging, &bin));
    let _ = std::fs::remove_file(&archive);
    let _ = std::fs::remove_dir_all(&staging);
    result?;
    ctx.progress(1.0);
    Ok(bin.join("ffmpeg.exe"))
}

/// The download is the first 92% of the bar; unpacking is the rest.
const DOWNLOAD_SHARE: f64 = 0.92;

fn fetch(ctx: &Ctx, archive: &Path) -> Result<()> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .tls_config(TlsConfig::builder().provider(TlsProvider::NativeTls).root_certs(RootCerts::PlatformVerifier).build())
        .user_agent("Toolshed")
        .build()
        .into();
    let mut response = agent.get(FFMPEG_URL).call().map_err(|e| err!("Couldn't download FFmpeg: {e}"))?;
    let mut body = response.body_mut().with_config().limit(u64::MAX).reader();
    let mut out = File::create(archive)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 256 * 1024];
    let mut received = 0u64;
    loop {
        ctx.check()?;
        let n = body.read(&mut buffer).map_err(|e| err!("The FFmpeg download was interrupted: {e}"))?;
        if n == 0 {
            break;
        }
        out.write_all(&buffer[..n])?;
        hasher.update(&buffer[..n]);
        received += n as u64;
        ctx.progress(DOWNLOAD_SHARE * (received as f64 / FFMPEG_BYTES as f64).min(1.0));
    }
    out.flush()?;
    if received != FFMPEG_BYTES {
        bail!("The FFmpeg download was incomplete. Try again.");
    }
    let sha256: String = hasher.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if sha256 != FFMPEG_SHA256 {
        bail!("The downloaded FFmpeg doesn't match its checksum, so it was discarded.");
    }
    Ok(())
}

/// Takes the two programs Toolshed runs, the libraries they load, and the licence out of the
/// archive. ffplay, headers and documentation stay out.
fn unpack(ctx: &Ctx, archive: &Path, staging: &Path, bin: &Path) -> Result<()> {
    let wanted = |inside: &str| -> Option<String> {
        let mut parts = inside.split('/').skip(1); // the archive has one top folder
        match (parts.next()?, parts.next(), parts.next()) {
            ("bin", Some(name), None) if name == "ffmpeg.exe" || name == "ffprobe.exe" || name.ends_with(".dll") => Some(name.to_string()),
            ("LICENSE", None, None) => Some("FFmpeg-LICENSE.txt".to_string()),
            ("README.txt", None, None) => Some("FFmpeg-README.txt".to_string()),
            _ => None,
        }
    };
    let _ = std::fs::remove_dir_all(staging);
    std::fs::create_dir_all(staging)?;
    let mut zip = zip::ZipArchive::new(File::open(archive)?)?;
    let mut total = 0u64;
    for i in 0..zip.len() {
        let entry = zip.by_index(i)?;
        if wanted(&inside(&entry)).is_some() {
            total += entry.size();
        }
    }
    let mut written = 0u64;
    let mut names = Vec::new();
    let mut buffer = vec![0u8; 256 * 1024];
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i)?;
        let Some(name) = wanted(&inside(&entry)) else { continue };
        let mut out = File::create(staging.join(&name))?;
        loop {
            ctx.check()?;
            let n = entry.read(&mut buffer)?;
            if n == 0 {
                break;
            }
            out.write_all(&buffer[..n])?;
            written += n as u64;
            ctx.progress(DOWNLOAD_SHARE + (1.0 - DOWNLOAD_SHARE) * (written as f64 / total.max(1) as f64).min(1.0));
        }
        names.push(name);
    }
    if !names.iter().any(|n| n == "ffmpeg.exe") || !names.iter().any(|n| n == "ffprobe.exe") {
        bail!("The FFmpeg archive didn't contain the programs Toolshed expected.");
    }
    // ffmpeg.exe moves last: until it is there, nothing treats the folder as an installed FFmpeg.
    names.sort_by_key(|n| n == "ffmpeg.exe");
    for name in &names {
        let dest = bin.join(name);
        let _ = std::fs::remove_file(&dest);
        std::fs::rename(staging.join(name), &dest).map_err(|e| err!("Couldn't put {name} in place: {e}"))?;
    }
    Ok(())
}

/// An entry's path inside the archive with forward slashes, or nothing for a name that would
/// escape the folder it is unpacked into.
fn inside<R: Read>(entry: &zip::read::ZipFile<'_, R>) -> String {
    entry.enclosed_name().map(|path| path.to_string_lossy().replace('\\', "/")).unwrap_or_default()
}

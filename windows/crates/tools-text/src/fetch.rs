//! First-use downloads (translation models, voices and the programs that run them) into
//! `%APPDATA%\Toolshed`. Nothing here runs unless the user asked for the download, and every
//! file is pinned to a revision and checked before it is kept.

use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use toolshed_kit::{bail, err, paths, Ctx, Result};
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};

/// `%APPDATA%\Toolshed`, or `TOOLSHED_DATA` when set (tests).
pub fn root() -> PathBuf {
    std::env::var_os("TOOLSHED_DATA").map(PathBuf::from).unwrap_or_else(paths::app_data)
}

#[derive(Debug, Clone)]
pub struct Remote {
    pub url: String,
    pub dest: PathBuf,
    pub size: u64,
    /// Lowercase hex. A file is never kept without matching it.
    pub sha256: String,
}

impl Remote {
    pub fn present(&self) -> bool {
        std::fs::metadata(&self.dest).is_ok_and(|m| m.is_file() && (self.size == 0 || m.len() == self.size))
    }
}

pub fn missing_bytes(files: &[Remote]) -> u64 {
    files.iter().filter(|f| !f.present()).map(|f| f.size).sum()
}

/// Downloads whichever files aren't already there. Progress covers all of them together.
pub fn download(ctx: &Ctx, files: &[Remote]) -> Result<()> {
    let total = missing_bytes(files).max(1);
    let mut done = 0u64;
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .tls_config(TlsConfig::builder().provider(TlsProvider::NativeTls).root_certs(RootCerts::PlatformVerifier).build())
        .user_agent("Toolshed")
        .build()
        .into();
    for file in files.iter().filter(|f| !f.present()) {
        ctx.check()?;
        let folder = file.dest.parent().ok_or_else(|| err!("Bad download location."))?;
        std::fs::create_dir_all(folder)?;
        // Its own name per process, so the app and the command line can't write into one file.
        let part = part_path(&file.dest);
        let result = fetch_one(ctx, &agent, file, &part, |n| {
            done += n;
            ctx.progress(done as f64 / total as f64);
        });
        if let Err(e) = result {
            let _ = std::fs::remove_file(&part);
            return Err(e);
        }
        std::fs::rename(&part, &file.dest)?;
    }
    Ok(())
}

fn fetch_one(ctx: &Ctx, agent: &ureq::Agent, file: &Remote, part: &Path, mut advanced: impl FnMut(u64)) -> Result<()> {
    let name = paths::name(&file.dest);
    let mut response = agent.get(&file.url).call().map_err(|e| err!("Couldn't download {name}: {e}"))?;
    let mut body = response.body_mut().with_config().limit(u64::MAX).reader();
    let mut out = File::create(part)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 256 * 1024];
    let mut received = 0u64;
    loop {
        ctx.check()?;
        let n = body.read(&mut buffer).map_err(|e| err!("The download of {name} was interrupted: {e}"))?;
        if n == 0 {
            break;
        }
        out.write_all(&buffer[..n])?;
        hasher.update(&buffer[..n]);
        received += n as u64;
        advanced(n as u64);
    }
    out.flush()?;
    if file.size != 0 && received != file.size {
        bail!("The download of {name} was incomplete. Try again.");
    }
    if hex(hasher) != file.sha256 {
        bail!("The downloaded {name} doesn't match its checksum, so it was discarded.");
    }
    Ok(())
}

fn hex(hasher: Sha256) -> String {
    hasher.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// `model.onnx` → `model.onnx.1234.part`.
pub(crate) fn part_path(dest: &Path) -> PathBuf {
    let mut name = dest.as_os_str().to_owned();
    name.push(format!(".{}.part", std::process::id()));
    name.into()
}

/// Checks a file that is already on disk against its pin, and deletes it if it doesn't match.
/// For archives, immediately before they are unpacked: [`download`] only looks at the size of a
/// file that is already there.
pub fn verify(file: &Remote) -> Result<()> {
    let mut hasher = Sha256::new();
    let mut input = File::open(&file.dest)?;
    let mut buffer = vec![0u8; 256 * 1024];
    loop {
        let n = input.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        hasher.update(&buffer[..n]);
    }
    if hex(hasher) != file.sha256 {
        drop(input);
        std::fs::remove_file(&file.dest)?;
        bail!("The downloaded {} doesn't match its checksum, so it was discarded. Try again.", paths::name(&file.dest));
    }
    Ok(())
}

/// Takes the entries `keep` maps to a destination out of a zip archive.
pub fn unzip(archive: &Path, keep: impl Fn(&str) -> Option<PathBuf>) -> Result<()> {
    let mut zip = zip::ZipArchive::new(File::open(archive)?)?;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i)?;
        if entry.is_dir() {
            continue;
        }
        // `enclosed_name` rejects paths that would escape the destination.
        let Some(inside) = entry.enclosed_name() else { continue };
        let Some(dest) = keep(&inside.to_string_lossy().replace('\\', "/")) else { continue };
        if let Some(folder) = dest.parent() {
            std::fs::create_dir_all(folder)?;
        }
        let part = part_path(&dest);
        let written = File::create(&part)
            .and_then(|mut out| std::io::copy(&mut entry, &mut out))
            .and_then(|_| std::fs::rename(&part, &dest));
        if let Err(e) = written {
            let _ = std::fs::remove_file(&part);
            return Err(e.into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_that_fails_its_checksum_is_deleted() {
        let path = std::env::temp_dir().join(format!("toolshed-verify-{}.bin", std::process::id()));
        std::fs::write(&path, b"pretend model").unwrap();
        let mut file = Remote {
            url: String::new(),
            dest: path.clone(),
            size: 13,
            sha256: "4be2816a58063e1b41d9d88205d108e1aac6493ebb67839ca8976e0ea0c02be5".into(),
        };
        verify(&file).unwrap();
        assert!(path.is_file());
        file.sha256 = "0".repeat(64);
        assert!(verify(&file).unwrap_err().message.contains("checksum"));
        assert!(!path.exists());
    }

    #[test]
    fn every_model_and_voice_is_pinned() {
        fn walk(value: &serde_json::Value, count: &mut usize) {
            if let Some(map) = value.as_object() {
                if let Some(pin) = map.get("sha256") {
                    let pin = pin.as_str().unwrap();
                    assert!(pin.len() == 64 && pin.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')), "{value}");
                    *count += 1;
                }
                if let Some(rev) = map.get("rev") {
                    assert_eq!(rev.as_str().unwrap().len(), 40, "{rev} is not a commit");
                }
            }
            for inner in value.as_object().into_iter().flat_map(|m| m.values()).chain(value.as_array().into_iter().flatten()) {
                walk(inner, count);
            }
        }
        let mut count = 0;
        walk(&serde_json::from_str(include_str!("packs.json")).unwrap(), &mut count);
        assert!(count > 100, "{count}");
    }
}

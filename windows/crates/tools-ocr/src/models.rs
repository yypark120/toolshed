//! The recognition models of the accurate OCR engine: PaddlePaddle's PP-OCRv5 ONNX exports
//! (Apache-2.0), downloaded once from Hugging Face into `%APPDATA%\Toolshed\models\ocr`. Every file
//! is pinned to a revision and checked against its SHA-256. `TOOLSHED_OCR_MODELS` names another
//! folder (tests, or a copy made on another PC).

use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use toolshed_kit::{bail, err, format_bytes, paths, shell, Ctx, Result};

pub struct ModelFile {
    pub name: &'static str,
    repo: &'static str,
    revision: &'static str,
    remote: &'static str,
    pub sha256: &'static str,
    pub bytes: u64,
}

impl ModelFile {
    pub fn url(&self) -> String {
        format!("https://huggingface.co/PaddlePaddle/{}/resolve/{}/{}", self.repo, self.revision, self.remote)
    }
}

macro_rules! model {
    ($name:literal, $repo:literal, $revision:literal, $remote:literal, $sha:literal, $bytes:literal) => {
        ModelFile { name: $name, repo: $repo, revision: $revision, remote: $remote, sha256: $sha, bytes: $bytes }
    };
}

pub const DETECTOR: ModelFile = model!("det.onnx", "PP-OCRv5_mobile_det_onnx", "e6f4fa85f00e168c862bc462aebca69eef9b3d3d", "inference.onnx",
    "a431985659dc921974177a95adcfbb90fd9e51989a5e04d70d0b75f597b6e61d", 4826518);

/// Latin script: English, French, German, Spanish, Italian, Portuguese, Turkish, Vietnamese…
pub const LATIN: [ModelFile; 2] = [
    model!("rec_latin.onnx", "latin_PP-OCRv5_mobile_rec_onnx", "89d3a50e2c27e2e7cceeab0e944c25c807d5db4f", "inference.onnx",
        "7888113072263cb471b93f66dd5e2ad70548dc526fa1ace760d0d973dd121498", 8042023),
    model!("rec_latin.yml", "latin_PP-OCRv5_mobile_rec_onnx", "89d3a50e2c27e2e7cceeab0e944c25c807d5db4f", "inference.yml",
        "0bbe984570f597af3638e50bdf2e8276f3ab26a61966096538b3b0d1849f5c84", 6817),
];
/// Simplified and Traditional Chinese, Japanese (and English).
pub const CJK: [ModelFile; 2] = [
    model!("rec_cjk.onnx", "PP-OCRv5_mobile_rec_onnx", "ed152b8b495f84de93cda5709d768548a9127622", "inference.onnx",
        "da72dc72ca4dc220df0dfde68c1dedc31c58d3e76a25871122e5056227d50092", 16534782),
    model!("rec_cjk.yml", "PP-OCRv5_mobile_rec_onnx", "ed152b8b495f84de93cda5709d768548a9127622", "inference.yml",
        "5dfeb2777f6d0db8177d8128a8acfcf6e6276dc4ac73ea3bf0dc06d6a5e85d8e", 148345),
];
pub const KOREAN: [ModelFile; 2] = [
    model!("rec_korean.onnx", "korean_PP-OCRv5_mobile_rec_onnx", "5c6f574b8e2230adf4287b33e736d71b9fabd28e", "inference.onnx",
        "92f0b7785e64fc9090106a241cf4c1eb97472824558272751b88a2a4476d3a08", 13418787),
    model!("rec_korean.yml", "korean_PP-OCRv5_mobile_rec_onnx", "5c6f574b8e2230adf4287b33e736d71b9fabd28e", "inference.yml",
        "f757fa1c40e99edcf27e9cce879b93eb2a51fa46f5ef39095689b8c37dd75998", 96039),
];
/// Russian, Ukrainian, Belarusian (and English).
pub const CYRILLIC: [ModelFile; 2] = [
    model!("rec_eslav.onnx", "eslav_PP-OCRv5_mobile_rec_onnx", "9a32171fc5718746875e1a261818884517975013", "inference.onnx",
        "b3018ef2b09a0250b6e0c8e871c927098363e5fd4df890cc68e8358eb0aaf1bd", 7887627),
    model!("rec_eslav.yml", "eslav_PP-OCRv5_mobile_rec_onnx", "9a32171fc5718746875e1a261818884517975013", "inference.yml",
        "025039bac23eb4a308efcefa4d58eab3af440767815c6ba6938468bf6353ee5a", 4538),
];

pub fn dir() -> PathBuf {
    match std::env::var_os("TOOLSHED_OCR_MODELS") {
        Some(dir) => PathBuf::from(dir),
        None => paths::app_data().join("models").join("ocr"),
    }
}

/// Whether every file is already there (by size; the hash was checked when it arrived).
pub fn installed(files: &[&ModelFile]) -> bool {
    let dir = dir();
    files.iter().all(|f| std::fs::metadata(dir.join(f.name)).is_ok_and(|m| m.len() == f.bytes))
}

fn sha256(path: &Path) -> Result<String> {
    let mut hasher = Sha256::new();
    std::io::copy(&mut std::fs::File::open(path)?, &mut hasher)?;
    Ok(hasher.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// How much [`ensure`] would still download.
pub fn missing_bytes(files: &[&ModelFile]) -> u64 {
    files.iter().filter(|f| !installed(&[**f])).map(|f| f.bytes).sum()
}

/// Downloads whatever is missing. Progress is the share of the missing bytes that has arrived;
/// the view also gets a "download" event with the sizes.
pub fn ensure(ctx: &Ctx, files: &[&ModelFile]) -> Result<()> {
    // One download at a time: parallel runs wait here and then find the files in place.
    static LOCK: Mutex<()> = Mutex::new(());
    if installed(files) {
        return Ok(());
    }
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = dir();
    std::fs::create_dir_all(&dir).map_err(|e| err!("Couldn't create the model folder: {e}"))?;
    let missing: Vec<&&ModelFile> = files.iter().filter(|f| !installed(&[**f])).collect();
    let total: u64 = missing.iter().map(|f| f.bytes).sum();
    let mut done = 0u64;
    for file in missing {
        ctx.check()?;
        clear_partials(&dir, file.name);
        let partial = dir.join(format!("{}.{}.part", file.name, std::process::id()));
        let result = download(ctx, file, &partial, done, total);
        if let Err(e) = result {
            let _ = std::fs::remove_file(&partial);
            if e.cancelled {
                return Err(e);
            }
            bail!(
                "Couldn't download the text recognition model ({} in total, needed once). Check the internet connection, or choose the Windows built-in engine.\n{}",
                format_bytes(total),
                e.message
            );
        }
        if sha256(&partial)? != file.sha256 {
            let _ = std::fs::remove_file(&partial);
            bail!("The downloaded text recognition model didn't match its checksum, so it was thrown away. Try again.");
        }
        let target = dir.join(file.name);
        let _ = std::fs::remove_file(&target);
        std::fs::rename(&partial, &target).map_err(|e| err!("Couldn't save the model: {e}"))?;
        done += file.bytes;
    }
    Ok(())
}

/// Removes what a download that was cut off (the app quit) left behind. One that is still running
/// holds its file open, so Windows refuses to delete it.
fn clear_partials(dir: &Path, name: &str) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let prefix = format!("{name}.");
    for entry in entries.flatten() {
        let file = entry.file_name().to_string_lossy().into_owned();
        if file.starts_with(&prefix) && file.ends_with(".part") {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

fn download(ctx: &Ctx, file: &ModelFile, to: &Path, done: u64, total: u64) -> Result<()> {
    // curl ships with Windows 10 and 11. Use that one, not whatever "curl" is first on PATH.
    let curl = std::env::var_os("SystemRoot").map(|r| PathBuf::from(r).join(r"System32\curl.exe")).filter(|p| p.is_file());
    let curl = curl.ok_or_else(|| err!("curl.exe is missing from Windows."))?;
    let url = file.url();
    let target = to.to_string_lossy();
    let args = ["-sS", "-f", "-L", "--proto", "=https", "--connect-timeout", "20", "--retry", "2", "-o", &target, &url];
    let finished = std::sync::atomic::AtomicBool::new(false);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            while !finished.load(std::sync::atomic::Ordering::Relaxed) {
                let got = std::fs::metadata(to).map(|m| m.len()).unwrap_or(0).min(file.bytes);
                ctx.progress((done + got) as f64 / total.max(1) as f64);
                ctx.emit("download", toolshed_kit::json!({ "received": done + got, "total": total }));
                std::thread::park_timeout(std::time::Duration::from_millis(150));
            }
        });
        let result = shell::capture(ctx, &curl, &args, shell::Options::default()).map(|_| ());
        finished.store(true, std::sync::atomic::Ordering::Relaxed);
        result
    })
}

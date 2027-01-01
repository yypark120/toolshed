//! Whisper speech models: which ones there are, where they live (`%APPDATA%\Toolshed\models`, or
//! `TOOLSHED_MODELS`) and fetching them on first use from the official whisper.cpp repository.

use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;
use toolshed_kit::{bail, paths, shell, Ctx, Result};

pub struct Model {
    pub id: &'static str,
    pub name: &'static str,
    pub file: &'static str,
    pub bytes: u64,
    pub sha256: &'static str,
}

/// Smallest first; a later one is more accurate.
pub const MODELS: &[Model] = &[
    Model {
        id: "tiny",
        name: "Tiny (fastest, least accurate)",
        file: "ggml-tiny.bin",
        bytes: 77_691_713,
        sha256: "be07e048e1e599ad46341c8d2a135645097a538221678b7acdd1b1919c6e1b21",
    },
    Model {
        id: "base",
        name: "Base (fast)",
        file: "ggml-base.bin",
        bytes: 147_951_465,
        sha256: "60ed5bc3dd14eea856493d334349b405782ddcaf0028d4b5df4088345fba2efe",
    },
    Model {
        id: "small",
        name: "Small (more accurate)",
        file: "ggml-small.bin",
        bytes: 487_601_967,
        sha256: "1be3a9b2063867b937e64e2ec7483364a79917e157fa98c5d94b5c1fffea987b",
    },
    Model {
        id: "large-v3-turbo",
        name: "Large v3 Turbo (most accurate)",
        file: "ggml-large-v3-turbo-q5_0.bin",
        bytes: 574_041_195,
        sha256: "394221709cd5ad1f40c46e6031ca61bce88931e6e088c188294c6d5a55ffa7e2",
    },
];

/// What is fetched when no model has been chosen and none is there yet.
pub const DEFAULT_MODEL: &str = "base";

// A fixed revision, so the files behind these names (and their checksums above) never change.
const SOURCE: &str = "https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/";

pub fn folder() -> PathBuf {
    std::env::var_os("TOOLSHED_MODELS").map(PathBuf::from).unwrap_or_else(|| paths::app_data().join("models"))
}

pub fn url(model: &Model) -> String {
    format!("{SOURCE}{}", model.file)
}

pub fn find(id: &str) -> Result<&'static Model> {
    match MODELS.iter().find(|m| m.id == id) {
        Some(m) => Ok(m),
        None => bail!("There is no speech model called {id}."),
    }
}

pub fn installed(model: &Model) -> Option<PathBuf> {
    let path = folder().join(model.file);
    // A file of the wrong length is a broken download.
    std::fs::metadata(&path).is_ok_and(|m| m.len() == model.bytes).then_some(path)
}

/// The model a run asks for: an id, or "auto" for the most accurate one that is already here (the
/// default one if none is).
pub fn resolve(id: &str) -> Result<&'static Model> {
    if id.is_empty() || id == "auto" {
        if let Some(m) = MODELS.iter().rev().find(|m| installed(m).is_some()) {
            return Ok(m);
        }
        return find(DEFAULT_MODEL);
    }
    find(id)
}

static DOWNLOADING: Mutex<()> = Mutex::new(());

/// The model's file, downloading it first if allowed to.
pub fn ensure(ctx: &Ctx, model: &Model, download: bool) -> Result<PathBuf> {
    if let Some(path) = installed(model) {
        return Ok(path);
    }
    if !download {
        bail!("The {} speech model isn't downloaded yet ({}). Download it first.", model.id, toolshed_kit::format_bytes(model.bytes));
    }
    let _one_at_a_time = DOWNLOADING.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(path) = installed(model) {
        return Ok(path);
    }
    let out = folder().join(model.file);
    fetch(ctx, &url(model), &out, model.bytes, model.sha256)?;
    Ok(out)
}

/// Downloads `url` to `out` with the copy of curl that ships with Windows, reporting progress from
/// the size of the partial file, and keeps it only if it is the expected file.
pub fn fetch(ctx: &Ctx, url: &str, out: &Path, bytes: u64, sha256: &str) -> Result<()> {
    if let Some(dir) = out.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let part = out.with_extension(format!("{}.part", std::process::id()));
    let curl = std::env::var_os("SystemRoot").map(|r| PathBuf::from(r).join("System32\\curl.exe")).unwrap_or_else(|| "curl.exe".into());
    let part_s = part.to_string_lossy().into_owned();
    let done = AtomicBool::new(false);
    let result = std::thread::scope(|scope| {
        scope.spawn(|| {
            while !done.load(Ordering::Relaxed) {
                if let Ok(meta) = std::fs::metadata(&part) {
                    ctx.progress(meta.len() as f64 / bytes.max(1) as f64 * 0.99);
                }
                std::thread::sleep(Duration::from_millis(150));
            }
        });
        let result = shell::run(ctx, &curl, &["-L", "--fail", "--silent", "--show-error", "--retry", "2", "-o", &part_s, url]);
        done.store(true, Ordering::Relaxed);
        result
    });
    let checked = result
        .map_err(|e| if e.cancelled { e } else { toolshed_kit::err!("Couldn't download the speech model. Check the internet connection.\n{}", e.message) })
        .and_then(|_| verify(&part, bytes, sha256))
        .and_then(|_| {
            let _ = std::fs::remove_file(out);
            Ok(std::fs::rename(&part, out)?)
        });
    if checked.is_err() {
        let _ = std::fs::remove_file(&part);
    } else {
        ctx.progress(1.0);
    }
    checked
}

fn verify(path: &Path, bytes: u64, sha256: &str) -> Result<()> {
    let mut file = std::fs::File::open(path)?;
    let mut hash = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    let mut total = 0u64;
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        total += n as u64;
        hash.update(&buf[..n]);
    }
    let digest: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if total != bytes || !digest.eq_ignore_ascii_case(sha256) {
        bail!("The downloaded speech model is damaged. Try again.");
    }
    Ok(())
}

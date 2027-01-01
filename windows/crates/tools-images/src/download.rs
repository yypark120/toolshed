//! Fetching a model file once, with progress, through Windows' own HTTP client (so the system
//! proxy is honoured). The file is checked against its published hash before it is used.

use crate::wic::init_com;
use sha2::{Digest, Sha256};
use std::io::Write;
use std::path::Path;
use toolshed_kit::{bail, err, Ctx, Result};
use windows::core::HSTRING;
use windows::Foundation::Uri;
use windows::Security::Cryptography::CryptographicBuffer;
use windows::Storage::Streams::{Buffer, InputStreamOptions};
use windows::Web::Http::{HttpClient, HttpCompletionOption};

/// A model file that isn't part of the app.
pub struct Download {
    pub file: &'static str,
    pub name: &'static str,
    pub url: &'static str,
    pub bytes: u64,
    pub sha256: &'static str,
    pub license: &'static str,
}

/// Removes half-finished downloads of `item`: closing the app mid-download leaves one behind.
pub fn discard_partials(item: &Download, folder: &Path) {
    let start = format!("{}.", item.file);
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let name = entry.file_name();
        if name.to_str().is_some_and(|n| n.starts_with(&start) && n.ends_with(".part")) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

pub fn fetch(ctx: &Ctx, item: &Download, folder: &Path) -> Result<()> {
    init_com();
    std::fs::create_dir_all(folder)?;
    discard_partials(item, folder);
    let target = folder.join(item.file);
    // Its own name per attempt, so two downloads started together can't write into one file.
    let part = folder.join(format!("{}.{}.part", item.file, std::process::id()));
    let result = stream(ctx, item, &part).and_then(|_| {
        std::fs::rename(&part, &target).or_else(|e| if target.is_file() { Ok(()) } else { Err(err!("Couldn't save the model: {e}")) })
    });
    let _ = std::fs::remove_file(&part);
    result
}

fn stream(ctx: &Ctx, item: &Download, part: &Path) -> Result<()> {
    let offline = |e: windows::core::Error| err!("Couldn't download the model: {} Check the internet connection and try again.", e.message());
    let client = HttpClient::new().map_err(offline)?;
    let uri = Uri::CreateUri(&HSTRING::from(item.url)).map_err(offline)?;
    let response = client.GetWithOptionAsync(&uri, HttpCompletionOption::ResponseHeadersRead).map_err(offline)?.get().map_err(offline)?;
    if !response.IsSuccessStatusCode().map_err(offline)? {
        bail!("Couldn't download the model: the server answered {}.", response.StatusCode().map(|s| s.0).unwrap_or(0));
    }
    let input = response.Content().and_then(|c| c.ReadAsInputStreamAsync()).and_then(|op| op.get()).map_err(offline)?;
    let mut file = std::fs::File::create(part)?;
    let mut hash = Sha256::new();
    let mut total = 0u64;
    let buffer = Buffer::Create(1 << 20).map_err(offline)?;
    loop {
        ctx.check()?;
        let read = input.ReadAsync(&buffer, 1 << 20, InputStreamOptions::Partial).and_then(|op| op.get()).map_err(offline)?;
        let mut chunk = windows::core::Array::<u8>::new();
        CryptographicBuffer::CopyToByteArray(&read, &mut chunk).map_err(offline)?;
        if chunk.is_empty() {
            break;
        }
        total += chunk.len() as u64;
        if total > item.bytes {
            bail!("The downloaded model isn't the expected file.");
        }
        hash.update(&chunk[..]);
        file.write_all(&chunk[..])?;
        ctx.progress(total as f64 / item.bytes as f64);
    }
    file.flush()?;
    let digest: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if total != item.bytes || digest != item.sha256 {
        bail!("The model download was incomplete or damaged. Try again.");
    }
    Ok(())
}

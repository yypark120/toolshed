//! Hash Generator: MD5, SHA-1, SHA-256 and SHA-512 of text or a file, and checksum verification.
//! The SHA functions use the processor's SHA instructions when it has them. Files are read once
//! and hashed on four threads, so all four digests take about as long as the slowest one.

use md5::Md5;
use sha1::Sha1;
use sha2::{Digest, Sha256, Sha512};
use std::fmt::Write as _;
use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::sync::mpsc::sync_channel;
use std::sync::Arc;
use toolshed_kit::{bail, format_bytes, json, opt_str, paths, Ctx, CustomUi, Opts, Report, Result, TextOut, Ui, Value};

pub type Hashes = [(&'static str, String); 4];

const NAMES: [&str; 4] = ["MD5", "SHA-1", "SHA-256", "SHA-512"];
const CHUNK: usize = 1 << 20;

fn hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(s, "{b:02x}");
    }
    s
}

fn digest_of<D: Digest>(data: &[u8]) -> String {
    hex(&D::digest(data))
}

pub fn hashes(data: &[u8]) -> Hashes {
    [
        (NAMES[0], digest_of::<Md5>(data)),
        (NAMES[1], digest_of::<Sha1>(data)),
        (NAMES[2], digest_of::<Sha256>(data)),
        (NAMES[3], digest_of::<Sha512>(data)),
    ]
}

fn consume<D: Digest>(chunks: std::sync::mpsc::Receiver<Arc<Vec<u8>>>) -> String {
    let mut hasher = D::new();
    for chunk in chunks {
        hasher.update(chunk.as_slice());
    }
    hex(&hasher.finalize())
}

pub fn hash_file(ctx: &Ctx, path: &Path) -> Result<Hashes> {
    if path.is_dir() {
        bail!("{} is a folder. Choose a file.", paths::name(path));
    }
    let mut file = File::open(path).map_err(|e| toolshed_kit::err!("Couldn't open {}: {e}", paths::name(path)))?;
    let size = file.metadata().map(|m| m.len()).unwrap_or(0);
    let digests = std::thread::scope(|scope| -> Result<[String; 4]> {
        let consumers: [fn(std::sync::mpsc::Receiver<Arc<Vec<u8>>>) -> String; 4] =
            [consume::<Md5>, consume::<Sha1>, consume::<Sha256>, consume::<Sha512>];
        let mut senders = Vec::new();
        let workers: Vec<_> = consumers
            .into_iter()
            .map(|work| {
                let (tx, rx) = sync_channel(4);
                senders.push(tx);
                scope.spawn(move || work(rx))
            })
            .collect();
        let mut done = 0u64;
        loop {
            ctx.check()?;
            let mut buffer = vec![0u8; CHUNK];
            let n = match file.read(&mut buffer) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => bail!("Couldn't read {}: {e}", paths::name(path)),
            };
            buffer.truncate(n);
            let chunk = Arc::new(buffer);
            for tx in &senders {
                // A worker only stops early if it panicked, which join reports below.
                let _ = tx.send(chunk.clone());
            }
            done += n as u64;
            if size > 0 {
                ctx.progress(done as f64 / size as f64);
            }
        }
        drop(senders);
        let mut out: [String; 4] = Default::default();
        for (slot, worker) in out.iter_mut().zip(workers) {
            *slot = worker.join().map_err(|_| toolshed_kit::err!("Hashing failed."))?;
        }
        Ok(out)
    })?;
    let mut digests = digests.into_iter();
    Ok(NAMES.map(|name| (name, digests.next().unwrap_or_default())))
}

/// The name of the hash that `expected` matches, ignoring case and surrounding spaces.
pub fn matching(list: &[(&'static str, String)], expected: &str) -> Option<&'static str> {
    let expected = expected.trim();
    list.iter().find(|(_, h)| h.eq_ignore_ascii_case(expected)).map(|(name, _)| *name)
}

fn as_json(list: &Hashes, expected: &str) -> Value {
    let rows: Vec<Value> = list.iter().map(|(label, value)| json!({ "label": label, "value": value })).collect();
    let verdict = (!expected.is_empty()).then(|| match matching(list, expected) {
        Some(name) => json!({ "ok": true, "text": format!("Matches {name}") }),
        None => json!({ "ok": false, "text": "No match" }),
    });
    json!({ "rows": rows, "verify": verdict })
}

pub fn ui() -> Ui {
    CustomUi::new("hash-generator").ui()
}

/// The text box (also what the command line uses).
pub fn run(input: &str, opts: &Opts) -> TextOut {
    let list = hashes(input.as_bytes());
    let expected = opt_str(opts, "verify");
    let mut out = TextOut::default();
    for (label, value) in &list {
        out = out.with_row(label, value.clone());
    }
    if !expected.is_empty() {
        let verdict = matching(&list, expected).map(|n| format!("Matches {n}")).unwrap_or_else(|| "No match".into());
        out.output = verdict;
    }
    out
}

/// A file's hashes as a report (command line; `verify` is an optional expected checksum).
pub fn inspect(ctx: &Ctx, path: &Path, opts: &Opts) -> Result<Report> {
    let list = hash_file(ctx, path)?;
    let mut report = Report::rows(list.iter().map(|(l, v)| (*l, v.clone())).collect());
    let expected = opt_str(opts, "verify");
    if !expected.is_empty() {
        report.text = matching(&list, expected).map(|n| format!("Matches {n}")).unwrap_or_else(|| "No match".into());
    }
    Ok(report)
}

/// Actions: `text` {text, verify?} and `file` {path, verify?} → {rows, verify}.
pub fn call(ctx: &Ctx, action: &str, args: &Value) -> Result<Value> {
    let expected = opt_str(args, "verify");
    match action {
        "text" => Ok(as_json(&hashes(opt_str(args, "text").as_bytes()), expected)),
        "file" => {
            let path = Path::new(opt_str(args, "path"));
            let list = hash_file(ctx, path)?;
            let mut out = as_json(&list, expected);
            out["name"] = json!(paths::name(path));
            out["size"] = json!(std::fs::metadata(path).map(|m| format_bytes(m.len())).unwrap_or_default());
            Ok(out)
        }
        // Checking a pasted checksum against hashes already shown doesn't reread the file.
        "verify" => {
            let shown: Vec<(&str, &str)> = args["rows"]
                .as_array()
                .map(|rows| rows.iter().map(|r| (opt_str(r, "label"), opt_str(r, "value"))).collect())
                .unwrap_or_default();
            let want = expected.trim();
            Ok(match shown.iter().find(|(_, v)| v.eq_ignore_ascii_case(want)) {
                Some((label, _)) => json!({ "ok": true, "text": format!("Matches {label}") }),
                None => json!({ "ok": false, "text": "No match" }),
            })
        }
        other => bail!("Unknown action {other}."),
    }
}


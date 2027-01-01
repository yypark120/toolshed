//! Small helpers shared by the file tools.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use toolshed_kit::{Result, Value};

/// `items.iter().map(f)` with at most `width` running at once; results stay in input order.
pub fn concurrent_map<T: Sync, R: Send>(items: &[T], width: usize, f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let width = width.clamp(1, items.len().max(1));
    if width == 1 {
        return items.iter().map(f).collect();
    }
    let next = AtomicUsize::new(0);
    let done: Mutex<Vec<(usize, R)>> = Mutex::new(Vec::with_capacity(items.len()));
    std::thread::scope(|scope| {
        for _ in 0..width {
            scope.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                let Some(item) = items.get(i) else { return };
                let result = f(item);
                if let Ok(mut done) = done.lock() {
                    done.push((i, result));
                }
            });
        }
    });
    let mut done = done.into_inner().unwrap_or_else(|e| e.into_inner());
    done.sort_by_key(|(i, _)| *i);
    done.into_iter().map(|(_, r)| r).collect()
}

/// How many threads a CPU-bound step may use.
pub fn cores() -> usize {
    std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2)
}

pub fn arg_str<'a>(args: &'a Value, key: &str) -> &'a str {
    args.get(key).and_then(Value::as_str).unwrap_or("")
}

pub fn arg_bool(args: &Value, key: &str) -> bool {
    toolshed_kit::opt_bool(args, key)
}

/// A list of paths: an array of strings, or one string.
pub fn arg_paths(args: &Value, key: &str) -> Vec<PathBuf> {
    match args.get(key) {
        Some(Value::Array(items)) => items.iter().filter_map(Value::as_str).filter(|s| !s.trim().is_empty()).map(PathBuf::from).collect(),
        Some(Value::String(s)) if !s.trim().is_empty() => vec![PathBuf::from(s)],
        _ => Vec::new(),
    }
}

pub fn path_text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// "1 file" / "3 files".
pub fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// The path with the user's home folder written as `~`, the way the Mac app shows folders.
pub fn tilde(path: &Path) -> String {
    let text = path_text(path);
    match std::env::var("USERPROFILE") {
        Ok(home) if !home.is_empty() && text.len() >= home.len() && text[..home.len()].eq_ignore_ascii_case(&home) => {
            format!("~{}", &text[home.len()..])
        }
        _ => text,
    }
}

pub fn base64(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = (b[0] as u32) << 16 | (b[1] as u32) << 8 | b[2] as u32;
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if chunk.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    out
}

/// Removes a half-written result and passes the error on.
pub fn discard_on_error<T>(result: Result<T>, output: &Path) -> Result<T> {
    if result.is_err() {
        if output.is_dir() {
            let _ = std::fs::remove_dir_all(output);
        } else {
            let _ = std::fs::remove_file(output);
        }
    }
    result
}

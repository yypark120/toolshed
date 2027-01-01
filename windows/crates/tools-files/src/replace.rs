//! Find & Replace in Files: preview, then rewrite, with Undo.
//!
//! Custom page. Actions:
//! * `preview` `{ paths: [files and folders], find, replace, match_case, whole_words, regex,
//!   extensions, include_hidden }` → `{ files: [{ path, name, folder, count, samples: [{ line,
//!   before, after }] }], matches, matched_files, scanned, title, message }` (at most 200 files
//!   listed; `apply` covers all of them).
//! * `apply` → `{ changed, message, failed, can_undo }`: rewrites what the last preview found.
//! * `undo` → `{ restored, message, can_undo }`.

use crate::util::{arg_bool, arg_paths, arg_str, concurrent_map, path_text, plural, tilde};
use crate::win;
use fancy_regex::{Captures, Regex, RegexBuilder};
use std::borrow::Cow;
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use toolshed_kit::{bail, err, json, paths, Ctx, CustomUi, Result, Ui, Value};

pub fn ui() -> Ui {
    CustomUi::new("find-replace-files").accepts(&["*", "folder"]).ui()
}

#[derive(Debug, Clone, Default)]
pub struct Query {
    pub find: String,
    pub replace: String,
    pub match_case: bool,
    pub whole_words: bool,
    pub regex: bool,
}

/// One part of the replacement text.
enum Piece {
    Text(String),
    Group(usize),
    Named(String),
}

/// A compiled search: the expression and what each match becomes.
pub struct Search {
    expression: Regex,
    template: Vec<Piece>,
}

/// In regular expression mode `$1` (or `${name}`) is a captured group and `\` takes the next
/// character as it is, as on the Mac. Otherwise the replacement is used exactly as typed.
fn template(text: &str, is_regex: bool, groups: usize) -> Vec<Piece> {
    if !is_regex {
        return vec![Piece::Text(text.to_string())];
    }
    let mut pieces = Vec::new();
    let mut plain = String::new();
    let mut chars = text.chars().peekable();
    let flush = |plain: &mut String, pieces: &mut Vec<Piece>| {
        if !plain.is_empty() {
            pieces.push(Piece::Text(std::mem::take(plain)));
        }
    };
    while let Some(c) = chars.next() {
        match c {
            '\\' => plain.push(chars.next().unwrap_or('\\')),
            '$' if chars.peek().is_some_and(|d| d.is_ascii_digit()) => {
                let mut number = 0usize;
                // Take further digits only while they still name a group.
                while let Some(d) = chars.peek().and_then(|d| d.to_digit(10)) {
                    let next = number * 10 + d as usize;
                    if next >= groups && number > 0 {
                        break;
                    }
                    number = next;
                    chars.next();
                    if number >= groups {
                        break;
                    }
                }
                flush(&mut plain, &mut pieces);
                pieces.push(Piece::Group(number));
            }
            '$' if chars.peek() == Some(&'{') => {
                chars.next();
                let name: String = chars.by_ref().take_while(|c| *c != '}').collect();
                flush(&mut plain, &mut pieces);
                pieces.push(match name.parse() {
                    Ok(n) => Piece::Group(n),
                    Err(_) => Piece::Named(name),
                });
            }
            c => plain.push(c),
        }
    }
    flush(&mut plain, &mut pieces);
    pieces
}

impl Search {
    pub fn new(q: &Query) -> Result<Search> {
        let mut pattern = if q.regex { q.find.clone() } else { fancy_regex::escape(&q.find).into_owned() };
        if q.whole_words {
            pattern = format!(r"\b(?:{pattern})\b");
        }
        let mut builder = RegexBuilder::new(&pattern);
        builder.case_insensitive(!q.match_case);
        // ^ and $ mean each line, whether it ends the Windows way or not.
        if q.regex {
            builder.multi_line(true).crlf(true);
        }
        let expression = builder.build().map_err(|_| err!("That isn't a valid regular expression."))?;
        let template = template(&q.replace, q.regex, expression.captures_len());
        Ok(Search { expression, template })
    }

    fn expand(&self, captures: &Captures<str>, out: &mut String) {
        for piece in &self.template {
            match piece {
                Piece::Text(t) => out.push_str(t),
                Piece::Group(n) => out.push_str(captures.get(*n).map(|m| m.as_str()).unwrap_or("")),
                Piece::Named(n) => out.push_str(captures.name(n).map(|m| m.as_str()).unwrap_or("")),
            }
        }
    }

    /// How many matches `text` has, and the text with them replaced.
    pub fn replace<'a>(&self, text: &'a str) -> Result<(usize, Cow<'a, str>)> {
        let mut out = String::new();
        let mut last = 0;
        let mut count = 0;
        for captures in self.expression.captures_iter(text) {
            let captures = captures.map_err(|_| err!("That regular expression takes too long on one of the files. Try a simpler one."))?;
            let Some(whole) = captures.get(0) else { continue };
            out.push_str(&text[last..whole.start()]);
            self.expand(&captures, &mut out);
            last = whole.end();
            count += 1;
        }
        if count == 0 {
            return Ok((0, Cow::Borrowed(text)));
        }
        out.push_str(&text[last..]);
        Ok((count, Cow::Owned(out)))
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Encoding {
    Utf8,
    Utf8Bom,
    Utf16Le,
    Utf16Be,
}

/// A text file's contents and how they were stored. `None` for anything that isn't text.
fn decode(bytes: Vec<u8>) -> Option<(String, Encoding)> {
    let wide = |rest: &[u8], big: bool| {
        if rest.len() % 2 != 0 {
            return None;
        }
        let units: Vec<u16> = rest.chunks_exact(2).map(|c| if big { u16::from_be_bytes([c[0], c[1]]) } else { u16::from_le_bytes([c[0], c[1]]) }).collect();
        String::from_utf16(&units).ok()
    };
    match bytes.as_slice() {
        [0xef, 0xbb, 0xbf, rest @ ..] => std::str::from_utf8(rest).ok().map(|t| (t.to_string(), Encoding::Utf8Bom)),
        [0xff, 0xfe, rest @ ..] => wide(rest, false).map(|t| (t, Encoding::Utf16Le)),
        [0xfe, 0xff, rest @ ..] => wide(rest, true).map(|t| (t, Encoding::Utf16Be)),
        _ => String::from_utf8(bytes).ok().map(|t| (t, Encoding::Utf8)),
    }
}

fn encode(text: &str, encoding: Encoding) -> Vec<u8> {
    match encoding {
        Encoding::Utf8 => text.as_bytes().to_vec(),
        Encoding::Utf8Bom => [&[0xef, 0xbb, 0xbf], text.as_bytes()].concat(),
        Encoding::Utf16Le => [0xff, 0xfe].into_iter().chain(text.encode_utf16().flat_map(u16::to_le_bytes)).collect(),
        Encoding::Utf16Be => [0xfe, 0xff].into_iter().chain(text.encode_utf16().flat_map(u16::to_be_bytes)).collect(),
    }
}

const SIZE_LIMIT: u64 = 20_000_000;

/// Judged by the first 8 KB: no zero bytes and readable as UTF-8 (or marked as UTF-16).
pub fn is_text(path: &Path) -> bool {
    let Ok(file) = File::open(path) else { return false };
    let mut head = Vec::new();
    if file.take(8192).read_to_end(&mut head).is_err() {
        return false;
    }
    if head.starts_with(&[0xff, 0xfe]) || head.starts_with(&[0xfe, 0xff]) {
        return true;
    }
    !head.contains(&0) && (std::str::from_utf8(&head).is_ok() || head.len() == 8192)
}

/// Text files under the given files and folders. Skips hidden items, binaries and huge files, and
/// never enters node_modules, .git or .build.
pub fn text_files(ctx: &Ctx, roots: &[PathBuf], extensions: &[String], include_hidden: bool) -> Result<Vec<PathBuf>> {
    let wanted: Vec<String> = extensions.iter().map(|e| e.to_lowercase().trim_matches(['*', '.', ' ']).to_string()).filter(|e| !e.is_empty()).collect();
    let consider = |path: PathBuf, size: u64, found: &mut Vec<PathBuf>| {
        if (wanted.is_empty() || wanted.contains(&paths::extension(&path))) && size <= SIZE_LIMIT && is_text(&path) {
            found.push(path);
        }
    };
    let mut found = Vec::new();
    for root in roots {
        let Ok(meta) = std::fs::metadata(root) else { continue };
        if !meta.is_dir() {
            consider(root.clone(), meta.len(), &mut found);
            continue;
        }
        let mut pending = vec![root.clone()];
        while let Some(dir) = pending.pop() {
            ctx.check()?;
            let Ok(entries) = std::fs::read_dir(&dir) else { continue };
            for entry in entries.flatten() {
                let Ok(meta) = entry.metadata() else { continue };
                let name = entry.file_name().to_string_lossy().into_owned();
                if ["node_modules", ".git", ".build"].contains(&name.as_str()) || win::is_link(&meta) || (!include_hidden && win::is_hidden(&name, &meta)) {
                    continue;
                }
                if meta.is_dir() {
                    pending.push(entry.path());
                } else if !win::is_online_only(&meta) {
                    consider(entry.path(), meta.len(), &mut found);
                }
            }
        }
    }
    found.sort();
    found.dedup();
    Ok(found)
}

#[derive(Debug, Clone)]
pub struct FileMatch {
    pub path: PathBuf,
    pub count: usize,
    /// Up to three changed lines: (line number, before, after).
    pub samples: Vec<(usize, String, String)>,
}

fn match_file(search: &Search, path: &Path) -> Result<Option<FileMatch>> {
    let Ok(bytes) = std::fs::read(path) else { return Ok(None) };
    let Some((text, _)) = decode(bytes) else { return Ok(None) };
    let (count, _) = search.replace(&text)?;
    if count == 0 {
        return Ok(None);
    }
    let mut samples = Vec::new();
    for (n, line) in text.split('\n').enumerate() {
        if samples.len() == 3 {
            break;
        }
        let line = line.trim_end_matches('\r');
        let (hits, after) = search.replace(line)?;
        if hits > 0 {
            samples.push((n + 1, clip(line), clip(&after)));
        }
    }
    Ok(Some(FileMatch { path: path.to_path_buf(), count, samples }))
}

/// A preview line short enough to show (minified files have lines of megabytes).
fn clip(line: &str) -> String {
    match line.char_indices().nth(500) {
        Some((at, _)) => format!("{}\u{2026}", &line[..at]),
        None => line.to_string(),
    }
}

pub fn scan(ctx: &Ctx, files: &[PathBuf], q: &Query) -> Result<Vec<FileMatch>> {
    let search = Search::new(q)?;
    let width = files.first().map(|f| win::read_width(f)).unwrap_or(1);
    let done = std::sync::atomic::AtomicUsize::new(0);
    let results = concurrent_map(files, width, |path| {
        ctx.check()?;
        let result = match_file(&search, path);
        let n = done.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
        ctx.progress(n as f64 / files.len() as f64);
        result
    });
    let mut matches = Vec::new();
    for result in results {
        matches.extend(result?);
    }
    Ok(matches)
}

/// Writes `bytes` over `target` in one step, keeping the file's permissions and attributes.
fn overwrite(target: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if std::fs::metadata(target)?.permissions().readonly() {
        return Err(std::io::Error::other("it is read-only."));
    }
    let mut temp = target.as_os_str().to_os_string();
    temp.push(format!(".toolshed-{}", std::process::id()));
    let temp = PathBuf::from(temp);
    let result = (|| {
        let mut file = File::options().write(true).create_new(true).open(&temp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        win::replace_file(target, &temp)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    result
}

/// What an apply did. `error` is set when it stopped part way; the files already changed can
/// still be undone.
#[derive(Debug, Default)]
pub struct Applied {
    pub changed: usize,
    pub error: Option<String>,
}

const MANIFEST: &str = "files.jsonl";

/// Rewrites each file, first copying the original into `backup` for Undo.
pub fn apply(ctx: &Ctx, matches: &[FileMatch], q: &Query, backup: &Path) -> Result<Applied> {
    let search = Search::new(q)?;
    std::fs::create_dir_all(backup)?;
    let mut manifest = File::options().create(true).append(true).open(backup.join(MANIFEST))?;
    let mut applied = Applied::default();
    for (i, m) in matches.iter().enumerate() {
        if ctx.is_cancelled() {
            applied.error = Some("Cancelled.".into());
            break;
        }
        ctx.progress(i as f64 / matches.len() as f64);
        let Ok(bytes) = std::fs::read(&m.path) else { continue };
        let Some((text, encoding)) = decode(bytes.clone()) else { continue };
        let (count, new) = search.replace(&text)?;
        if count == 0 || new == text {
            continue;
        }
        let stored = format!("{i}.bak");
        let step = (|| -> std::io::Result<()> {
            std::fs::write(backup.join(&stored), &bytes)?;
            overwrite(&m.path, &encode(&new, encoding))
        })();
        if let Err(e) = step {
            // It wasn't changed, so Undo mustn't try to put it back.
            let _ = std::fs::remove_file(backup.join(&stored));
            applied.error = Some(format!("Couldn't change {}: {e}", paths::name(&m.path)));
            break;
        }
        writeln!(manifest, "{}", json!({ "original": path_text(&m.path), "copy": stored }))?;
        applied.changed += 1;
    }
    Ok(applied)
}

/// Puts every backed-up file back where it came from. The backup is removed once all are back.
pub fn undo(backup: &Path) -> Result<usize> {
    let manifest = std::fs::read_to_string(backup.join(MANIFEST)).map_err(|e| err!("Couldn't read the saved originals: {e}"))?;
    let mut restored = 0;
    let mut problem = None;
    for line in manifest.lines() {
        let Ok(entry) = serde_json::from_str::<Value>(line) else { continue };
        let (Some(original), Some(copy)) = (entry["original"].as_str(), entry["copy"].as_str()) else { continue };
        let original = PathBuf::from(original);
        let step = std::fs::read(backup.join(copy)).and_then(|bytes| if original.exists() { overwrite(&original, &bytes) } else { std::fs::write(&original, &bytes) });
        match step {
            Ok(()) => restored += 1,
            Err(e) => problem = Some(err!("Couldn't restore {}: {e}", paths::name(&original))),
        }
    }
    match problem {
        Some(e) => Err(e),
        None => {
            let _ = std::fs::remove_dir_all(backup);
            Ok(restored)
        }
    }
}

pub fn backup_root() -> PathBuf {
    paths::app_data().join("Replace Backups")
}

fn new_backup() -> PathBuf {
    let stamp = win::local_time(std::time::SystemTime::now())
        .map(|(y, mo, d, h, mi, s)| format!("{y}-{mo:02}-{d:02} {h:02}.{mi:02}.{s:02}"))
        .unwrap_or_else(|| "backup".into());
    paths::unique(&backup_root().join(stamp))
}

#[derive(Default)]
struct State {
    preview: Option<(Query, Vec<FileMatch>)>,
    backup: Option<PathBuf>,
}

fn state() -> &'static Mutex<State> {
    static STATE: OnceLock<Mutex<State>> = OnceLock::new();
    STATE.get_or_init(Default::default)
}

fn query(args: &Value) -> Query {
    Query {
        find: arg_str(args, "find").to_string(),
        replace: arg_str(args, "replace").to_string(),
        match_case: arg_bool(args, "match_case"),
        whole_words: arg_bool(args, "whole_words"),
        regex: arg_bool(args, "regex"),
    }
}

pub fn call(ctx: &Ctx, action: &str, args: &Value) -> Result<Value> {
    let lock = || state().lock().unwrap_or_else(|e| e.into_inner());
    match action {
        "preview" => {
            lock().preview = None;
            let q = query(args);
            let roots = arg_paths(args, "paths");
            if roots.is_empty() {
                bail!("Choose a folder or some files first.");
            }
            if q.find.is_empty() {
                bail!("Type the text to find.");
            }
            Search::new(&q)?;
            let extensions: Vec<String> = arg_str(args, "extensions").split(',').map(str::to_string).collect();
            let files = text_files(ctx, &roots, &extensions, arg_bool(args, "include_hidden"))?;
            let matches = scan(ctx, &files, &q)?;
            let total: usize = matches.iter().map(|m| m.count).sum();
            let rows: Vec<Value> = matches
                .iter()
                .take(200)
                .map(|m| {
                    json!({
                        "path": path_text(&m.path),
                        "name": paths::name(&m.path),
                        "folder": tilde(&win::parent(&m.path)),
                        "count": m.count,
                        "samples": m.samples.iter().map(|(n, before, after)| json!({ "line": n, "before": before.trim(), "after": after.trim() })).collect::<Vec<_>>(),
                    })
                })
                .collect();
            let message = matches.is_empty().then(|| format!("No matches in {}.", plural(files.len(), "text file", "text files")));
            let result = json!({
                "files": rows,
                "matches": total,
                "matched_files": matches.len(),
                "scanned": files.len(),
                "title": format!("{} in {} of {} files", plural(total, "match", "matches"), matches.len(), files.len()),
                "message": message,
            });
            lock().preview = Some((q, matches));
            Ok(result)
        }
        "apply" => {
            let Some((q, matches)) = lock().preview.take() else { bail!("Preview the changes first.") };
            let backup = new_backup();
            let applied = apply(ctx, &matches, &q, &backup)?;
            let mut state = lock();
            if applied.changed > 0 {
                state.backup = Some(backup);
            } else {
                let _ = std::fs::remove_dir_all(&backup);
            }
            let n = applied.changed;
            let message = match &applied.error {
                None => format!("Changed {}. The originals are saved, so Undo can put them back.", plural(n, "file", "files")),
                Some(e) if n == 0 => e.clone(),
                Some(e) => format!("{e} {} already changed; Undo puts {} back.", if n == 1 { "1 file was".into() } else { format!("{n} files were") }, if n == 1 { "it" } else { "them" }),
            };
            Ok(json!({ "changed": n, "failed": applied.error.is_some(), "message": message, "can_undo": state.backup.is_some() }))
        }
        "undo" => {
            let Some(backup) = lock().backup.clone() else { bail!("There's nothing to undo.") };
            let restored = undo(&backup)?;
            lock().backup = None;
            Ok(json!({ "restored": restored, "message": format!("Restored {}.", plural(restored, "file", "files")), "can_undo": false }))
        }
        other => bail!("Find & Replace has no action called {other}."),
    }
}

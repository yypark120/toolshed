//! Diff Checker: a line diff that picks the same lines as the Mac app (Swift's
//! `CollectionDifference`, which is Myers' algorithm).

use std::collections::{HashMap, HashSet};
use std::path::Path;
use toolshed_kit::{bail, json, opt_bool, opt_str, paths, Ctx, CustomUi, Result, Ui, Value};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Line {
    Same(String),
    Added(String),
    Removed(String),
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Changes {
    pub removed: HashSet<usize>,
    pub inserted: HashSet<usize>,
}

/// Past this many edits the search would need gigabytes, so the differing middle is shown as
/// removed and added instead.
const MAX_EDITS: isize = 16_000;

/// The standard library's Myers search and backtrack, step for step, so ties break the same way.
/// `None` when there are more than `MAX_EDITS` changes.
fn myers<T: PartialEq>(a: &[T], b: &[T], ctx: &Ctx) -> Result<Option<Changes>> {
    let (n, m) = (a.len() as isize, b.len() as isize);
    // levels[d] holds the furthest x on each diagonal k = -d, -d+2, …, d after d edits.
    let mut levels: Vec<Vec<u32>> = Vec::new();
    let mut found = false;
    for d in 0..=(n + m) {
        if d > MAX_EDITS {
            return Ok(None);
        }
        if d % 128 == 0 {
            ctx.check()?;
        }
        let mut v = vec![0u32; d as usize + 1];
        for k in (-d..=d).step_by(2) {
            let mut x = match levels.last() {
                None => 0,
                Some(prev) => {
                    let at = |k: isize| prev[((k + d - 1) / 2) as usize] as isize;
                    if k == -d {
                        at(k + 1)
                    } else if k != d && at(k - 1) < at(k + 1) {
                        at(k + 1)
                    } else {
                        at(k - 1) + 1
                    }
                }
            };
            let mut y = x - k;
            while x < n && y < m && a[x as usize] == b[y as usize] {
                x += 1;
                y += 1;
            }
            v[((k + d) / 2) as usize] = x as u32;
            if x >= n && y >= m {
                found = true;
                break;
            }
        }
        levels.push(v);
        if found {
            break;
        }
    }

    let mut changes = Changes::default();
    let (mut x, mut y) = (n, m);
    for d in (1..levels.len() as isize).rev() {
        let prev = &levels[d as usize - 1];
        let at = |k: isize| prev[((k + d - 1) / 2) as usize] as isize;
        let k = x - y;
        let prev_k = if k == -d || (k != d && at(k - 1) < at(k + 1)) { k + 1 } else { k - 1 };
        let prev_x = at(prev_k);
        let prev_y = prev_x - prev_k;
        if y - prev_y > x - prev_x {
            changes.inserted.insert(prev_y as usize);
        } else {
            changes.removed.insert(prev_x as usize);
        }
        x = prev_x;
        y = prev_y;
    }
    Ok(Some(changes))
}

/// The line numbers removed from `old` and inserted into `new`. When more than `direct_limit`
/// lines differ between the common start and end, lines are numbered first (same matches, but
/// integers compare faster), and texts with no line in common skip the search.
pub fn changed_lines(ctx: &Ctx, old: &[&str], new: &[&str], direct_limit: usize) -> Result<Changes> {
    let shorter = old.len().min(new.len());
    let mut start = 0;
    while start < shorter && old[start] == new[start] {
        start += 1;
    }
    let mut end = 0;
    while start + end < shorter && old[old.len() - 1 - end] == new[new.len() - 1 - end] {
        end += 1;
    }
    let everything = |old_range: std::ops::Range<usize>, new_range: std::ops::Range<usize>| Changes {
        removed: old_range.collect(),
        inserted: new_range.collect(),
    };
    let middle = || everything(start..old.len() - end, start..new.len() - end);
    if old.len().max(new.len()) - start - end <= direct_limit {
        return Ok(myers(old, new, ctx)?.unwrap_or_else(middle));
    }
    let mut ids: HashMap<&str, isize> = HashMap::with_capacity(old.len());
    let a: Vec<isize> = old
        .iter()
        .map(|line| {
            let next = ids.len() as isize;
            *ids.entry(line).or_insert(next)
        })
        .collect();
    let mut shared = false;
    let b: Vec<isize> = new
        .iter()
        .map(|line| match ids.get(line) {
            Some(&id) => {
                shared = true;
                id
            }
            None => -1, // not in `old`, so it matches nothing
        })
        .collect();
    if !shared {
        return Ok(everything(0..old.len(), 0..new.len()));
    }
    Ok(myers(&a, &b, ctx)?.unwrap_or_else(middle))
}

fn squeeze(line: &str) -> String {
    line.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn diff(ctx: &Ctx, a: &str, b: &str, ignore_whitespace: bool) -> Result<Vec<Line>> {
    let la: Vec<&str> = a.split('\n').collect();
    let lb: Vec<&str> = b.split('\n').collect();
    let changes = if ignore_whitespace {
        let na: Vec<String> = la.iter().map(|l| squeeze(l)).collect();
        let nb: Vec<String> = lb.iter().map(|l| squeeze(l)).collect();
        let ra: Vec<&str> = na.iter().map(String::as_str).collect();
        let rb: Vec<&str> = nb.iter().map(String::as_str).collect();
        changed_lines(ctx, &ra, &rb, 1000)?
    } else {
        changed_lines(ctx, &la, &lb, 1000)?
    };
    let mut out = Vec::with_capacity(la.len().max(lb.len()));
    let (mut i, mut j) = (0, 0);
    while i < la.len() || j < lb.len() {
        if i < la.len() && changes.removed.contains(&i) {
            out.push(Line::Removed(la[i].to_string()));
            i += 1;
        } else if j < lb.len() && changes.inserted.contains(&j) {
            out.push(Line::Added(lb[j].to_string()));
            j += 1;
        } else if j < lb.len() {
            out.push(Line::Same(lb[j].to_string()));
            i += 1;
            j += 1;
        } else {
            out.push(Line::Removed(la[i].to_string()));
            i += 1;
        }
    }
    Ok(out)
}

/// The text of a dropped file: UTF-8, or UTF-16 as Windows tools often write it.
pub fn read_text(path: &Path) -> Result<String> {
    let size = std::fs::metadata(path).map_err(|e| toolshed_kit::err!("Couldn't open {}: {e}", paths::name(path)))?.len();
    if size > 20_000_000 {
        bail!("{} is too large to open (the limit is 20 MB).", paths::name(path));
    }
    let bytes = std::fs::read(path)?;
    let utf16 = |big: bool| {
        let units: Vec<u16> = bytes[2..]
            .chunks_exact(2)
            .map(|c| if big { u16::from_be_bytes([c[0], c[1]]) } else { u16::from_le_bytes([c[0], c[1]]) })
            .collect();
        String::from_utf16(&units).ok()
    };
    let text = match bytes.get(..2) {
        Some([0xFF, 0xFE]) => utf16(false),
        Some([0xFE, 0xFF]) => utf16(true),
        _ if bytes.contains(&0) => None,
        _ => String::from_utf8(bytes.clone()).ok(),
    };
    let Some(text) = text else { bail!("{} isn't a text file.", paths::name(path)) };
    // Line endings would otherwise make every line of a Windows file differ from a Unix one.
    Ok(text.trim_start_matches('\u{FEFF}').replace("\r\n", "\n"))
}

pub fn ui() -> Ui {
    CustomUi::new("diff-checker").accepts(&["txt", "md", "json", "csv", "log", "xml", "html", "css", "js", "ts", "py", "rs", "swift"]).ui()
}

/// Actions: `diff` {left, right, ignore_whitespace} → {lines: [{kind, text}], added, removed,
/// identical}; `load` {path} → {text, name}.
pub fn call(ctx: &Ctx, action: &str, args: &Value) -> Result<Value> {
    match action {
        "diff" => {
            let lines = diff(ctx, opt_str(args, "left"), opt_str(args, "right"), opt_bool(args, "ignore_whitespace"))?;
            let (mut added, mut removed) = (0, 0);
            let lines: Vec<Value> = lines
                .into_iter()
                .map(|line| {
                    let (kind, text) = match line {
                        Line::Same(t) => ("same", t),
                        Line::Added(t) => {
                            added += 1;
                            ("add", t)
                        }
                        Line::Removed(t) => {
                            removed += 1;
                            ("del", t)
                        }
                    };
                    json!({ "kind": kind, "text": text })
                })
                .collect();
            Ok(json!({ "lines": lines, "added": added, "removed": removed, "identical": added == 0 && removed == 0 }))
        }
        "load" => {
            let path = Path::new(opt_str(args, "path"));
            Ok(json!({ "text": read_text(path)?, "name": paths::name(path) }))
        }
        other => bail!("Unknown action {other}."),
    }
}

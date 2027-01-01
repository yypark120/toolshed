//! Watched folders: files that appear in one are run through its recipe, once they have finished
//! arriving.

use crate::run::{is_hidden, natural_key};
use crate::Recipe;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

/// Where a watched folder's results go. Inside it, and not looked at, so a recipe can't feed itself.
pub const PROCESSED: &str = "Processed";

#[derive(Default)]
struct Watch {
    /// Files already dealt with (or there before watching began).
    seen: HashSet<PathBuf>,
    /// New files, with their size and date at the last look: one is ready once those stop changing.
    pending: HashMap<PathBuf, (u64, u128)>,
}

/// Files that are ready to go through a recipe.
#[derive(Debug, PartialEq)]
pub struct Ready {
    pub recipe: String,
    pub files: Vec<PathBuf>,
    pub into: PathBuf,
}

#[derive(Default)]
pub struct Watcher {
    /// By recipe and folder, so changing the folder starts afresh.
    watches: HashMap<(String, String), Watch>,
}

impl Watcher {
    /// One look at every watched folder. `running` recipes are left for a later look.
    pub fn scan(&mut self, recipes: &[Recipe], running: &dyn Fn(&str) -> bool) -> Vec<Ready> {
        self.watches.retain(|(id, folder), _| recipes.iter().any(|r| r.id == *id && r.watch.as_deref() == Some(folder)));
        let mut out = Vec::new();
        for recipe in recipes {
            let Some(folder) = &recipe.watch else { continue };
            if recipe.problem().is_some() || running(&recipe.id) {
                continue;
            }
            let Some(found) = files(Path::new(folder)) else { continue };
            let Some(watch) = self.watches.get_mut(&(recipe.id.clone(), folder.clone())) else {
                let watch = Watch { seen: found.into_keys().collect(), ..Default::default() };
                self.watches.insert((recipe.id.clone(), folder.clone()), watch);
                continue;
            };
            watch.seen.retain(|p| found.contains_key(p)); // a file that left and comes back counts as new
            let fresh: HashMap<PathBuf, (u64, u128)> = found.into_iter().filter(|(p, _)| !watch.seen.contains(p) && recipe.accepts(p)).collect();
            let mut ready: Vec<PathBuf> =
                fresh.iter().filter(|(p, stamp)| watch.pending.get(*p) == Some(*stamp) && finished(p)).map(|(p, _)| p.clone()).collect();
            // A recipe that combines waits until everything arriving has arrived.
            if recipe.combines() && ready.len() < fresh.len() {
                ready.clear();
            }
            watch.pending = fresh;
            watch.seen.extend(ready.iter().cloned());
            if !ready.is_empty() {
                ready.sort_by_cached_key(|p| natural_key(&p.to_string_lossy()));
                out.push(Ready { recipe: recipe.id.clone(), files: ready, into: Path::new(folder).join(PROCESSED) });
            }
        }
        out
    }
}

/// Whether nothing has the file open for writing. A copy in File Explorer has its full size and
/// date from the start, so those alone don't say it has arrived.
fn finished(path: &Path) -> bool {
    let mut open = std::fs::OpenOptions::new();
    open.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        open.share_mode(0x1 | 0x4); // others may read or delete, not write
    }
    open.open(path).is_ok()
}

/// The files directly in a folder, each with its size and date. Unfinished downloads are left out.
fn files(folder: &Path) -> Option<HashMap<PathBuf, (u64, u128)>> {
    const UNFINISHED: &[&str] = &["download", "crdownload", "part", "partial", "tmp"];
    let mut found = HashMap::new();
    for entry in std::fs::read_dir(folder).ok()?.flatten() {
        let path = entry.path();
        let Ok(meta) = std::fs::metadata(&path) else { continue };
        if !meta.is_file() || meta.len() == 0 || is_hidden(&path) || UNFINISHED.contains(&toolshed_kit::paths::extension(&path).as_str()) {
            continue;
        }
        let date = meta.modified().ok().and_then(|m| m.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_nanos()).unwrap_or(0);
        found.insert(path, (meta.len(), date));
    }
    Some(found)
}

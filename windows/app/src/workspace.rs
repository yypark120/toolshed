//! Workspaces: one PDF, video or audio file, several edits, one Save. The counterpart of
//! `Workspace.swift`.
//!
//! Every version is a file in the session's own temporary folder, except the first: that one is the
//! original, handed to tools as a hard link in the folder, so opening a large video copies nothing.
//! Tools never write over their input, and where a link can't be made (another drive, a read-only
//! file) the tool reads the original itself and what it makes is moved into the folder.

use crate::jobs;
use crate::state::AppState;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Once};
use std::time::{Duration, Instant, SystemTime};
use tauri::{AppHandle, Emitter, Manager, State};
use toolshed_kit::{paths, Ctx, Mode, ToolDef, Ui};
use toolshed_registry::{self as registry, Destination, Outcome};

// MARK: Kinds

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Pdf,
    Video,
    Audio,
}

impl Kind {
    fn parse(id: &str) -> Result<Kind, String> {
        match id {
            "pdf" => Ok(Kind::Pdf),
            "video" => Ok(Kind::Video),
            "audio" => Ok(Kind::Audio),
            _ => Err("There is no such workspace.".into()),
        }
    }

    fn title(self) -> &'static str {
        match self {
            Kind::Pdf => "PDF",
            Kind::Video => "Video",
            Kind::Audio => "Audio",
        }
    }

    fn extensions(self) -> &'static [&'static str] {
        match self {
            Kind::Pdf => &["pdf"],
            // The same lists as the video and audio tools take (`toolshed_kit::accepts`).
            Kind::Video => &["mp4", "mov", "m4v", "mkv", "webm", "avi", "wmv", "flv", "mpg", "mpeg", "ts", "mts", "m2ts", "3gp", "ogv"],
            Kind::Audio => &["mp3", "m4a", "wav", "flac", "aac", "ogg", "opus", "aiff", "aif", "wma", "caf", "m4b", "oga"],
        }
    }

    /// Whether a file is of this workspace's own kind: one it opens, and one that becomes the next
    /// version when a tool makes it.
    pub fn accepts(self, path: &Path) -> bool {
        self.extensions().contains(&paths::extension(path).as_str())
    }
}

// MARK: The session

/// What became of a file a tool made.
#[derive(Debug, PartialEq)]
pub enum Taken {
    /// It is the new version being edited, at this path.
    Edit(PathBuf),
    /// Something else: saved for the user at this path; the file being edited is as it was.
    Aside(PathBuf),
}

/// One file being edited: the original, and a file for each edit so far.
pub struct Session {
    pub kind: Kind,
    pub original: PathBuf,
    folder: PathBuf,
    /// The original first, then one file per edit.
    versions: Vec<PathBuf>,
    /// Edits taken back, newest last, until a new edit replaces them.
    undone: Vec<PathBuf>,
    /// The version last written out by Save.
    saved: Option<PathBuf>,
    /// Which opening this is, so a job that outlives its session can't change the next one.
    serial: u64,
    next: u32,
    opened: SystemTime,
}

static SERIAL: AtomicU64 = AtomicU64::new(1);

impl Session {
    /// Starts on a file. `root` is this process's folder; nothing is copied.
    pub fn open(root: &Path, kind: Kind, original: &Path) -> Result<Session, String> {
        if !original.is_file() {
            return Err(format!("{} couldn't be found.", paths::name(original)));
        }
        if !kind.accepts(original) {
            return Err(format!("{} doesn't open in the {} workspace.", paths::name(original), kind.title()));
        }
        let serial = SERIAL.fetch_add(1, Ordering::Relaxed);
        let stamp = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        let folder = root.join(format!("{stamp:x}-{serial}"));
        std::fs::create_dir_all(&folder).map_err(|e| format!("Couldn't make a temporary folder: {e}"))?;
        Ok(Session { kind, original: original.to_path_buf(), folder, versions: vec![original.to_path_buf()], undone: Vec::new(), saved: None, serial, next: 0, opened: SystemTime::now() })
    }

    pub fn current(&self) -> &Path {
        self.versions.last().expect("a session always has its original")
    }

    /// The file tools are given: the current version, and for the original a hard link to it.
    pub fn input(&self) -> PathBuf {
        if self.versions.len() > 1 {
            return self.current().to_path_buf();
        }
        let link = self.folder.join("0").join(self.original.file_name().unwrap_or_default());
        if link.is_file() {
            return link;
        }
        // Deleting a link to a read-only file means clearing the flag, which the original shares.
        let writable = std::fs::metadata(&self.original).is_ok_and(|m| !m.permissions().readonly());
        if writable && std::fs::create_dir_all(self.folder.join("0")).is_ok() && std::fs::hard_link(&self.original, &link).is_ok() {
            return link;
        }
        self.original.clone()
    }

    pub fn can_undo(&self) -> bool {
        self.versions.len() > 1
    }

    pub fn can_redo(&self) -> bool {
        !self.undone.is_empty()
    }

    pub fn unsaved(&self) -> bool {
        self.can_undo() && self.saved.as_deref() != Some(self.current())
    }

    pub fn undo(&mut self) {
        if self.can_undo() {
            self.undone.extend(self.versions.pop());
        }
    }

    pub fn redo(&mut self) {
        self.versions.extend(self.undone.pop());
    }

    /// Whether a file is one of the session's own, or a tool's new output beside the original
    /// (where tools write when they were given the original itself). Those may be moved; anything
    /// else is the user's.
    fn ours(&self, path: &Path) -> bool {
        if path.starts_with(&self.folder) {
            return true;
        }
        path != self.original
            && path.parent() == self.original.parent()
            && std::fs::metadata(path).and_then(|m| m.created()).is_ok_and(|made| made + Duration::from_secs(2) >= self.opened)
    }

    /// Takes what a tool just made. A file of the workspace's own kind is the next version to edit;
    /// anything else (pictures, a transcript, a folder) goes to `save_folder`, or beside the
    /// original. Returns `None` when there is nothing new.
    pub fn take(&mut self, made: &Path, save_folder: Option<&Path>) -> Result<Option<Taken>, String> {
        if made == self.original || made == self.current() || made == self.input() {
            return Ok(None);
        }
        if !made.exists() {
            return Err(format!("{} couldn't be found.", paths::name(made)));
        }
        if made.is_file() && self.kind.accepts(made) {
            return self.apply(made).map(|next| Some(Taken::Edit(next)));
        }
        let home = self.original.parent().map(Path::to_path_buf).unwrap_or_default();
        let folder = save_folder.map(Path::to_path_buf).unwrap_or(home);
        // A place the user picked in a save dialog stays the place.
        if !self.ours(made) {
            return Ok(Some(Taken::Aside(made.to_path_buf())));
        }
        registry::move_into(made, &folder).map(|out| Some(Taken::Aside(out))).map_err(|e| e.message)
    }

    fn apply(&mut self, made: &Path) -> Result<PathBuf, String> {
        self.next += 1;
        // Each version gets the original's name in a folder of its own, so names don't grow with
        // every edit.
        let folder = self.folder.join(self.next.to_string());
        std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
        let stem = stem(&self.original);
        let extension = made.extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_default();
        let next = folder.join(format!("{stem}.{extension}"));
        let moved = self.ours(made) && std::fs::rename(made, &next).is_ok();
        if !moved {
            std::fs::copy(made, &next).map_err(|e| format!("Couldn't keep that edit: {e}"))?;
            if self.ours(made) {
                let _ = std::fs::remove_file(made);
            }
        }
        // A new edit replaces the ones that were taken back.
        for old in self.undone.drain(..) {
            if self.saved.as_ref() == Some(&old) {
                self.saved = None;
            }
            if let Some(folder) = old.parent().filter(|f| f.starts_with(&self.folder)) {
                let _ = std::fs::remove_dir_all(folder);
            }
        }
        self.versions.push(next.clone());
        Ok(next)
    }

    /// Writes the current version as "name edited" into `save_folder`, or beside the original.
    /// Never over anything.
    pub fn save(&mut self, save_folder: Option<&Path>) -> Result<PathBuf, String> {
        let home = self.original.parent().map(Path::to_path_buf).unwrap_or_default();
        let folder = save_folder.map(Path::to_path_buf).unwrap_or(home);
        let extension = self.current().extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_default();
        let out = paths::named(&format!("{} edited", stem(&self.original)), &folder, &extension);
        std::fs::copy(self.current(), &out).map_err(|e| format!("Couldn't save {}: {e}", paths::name(&out)))?;
        self.saved = Some(self.current().to_path_buf());
        Ok(out)
    }

    /// Deletes the session's temporary files. The original and what was saved stay.
    pub fn close(self) {
        let _ = std::fs::remove_dir_all(&self.folder);
    }

    fn snapshot(&self) -> Value {
        let text = |p: &Path| p.to_string_lossy().into_owned();
        json!({
            "original": text(&self.original),
            "name": paths::name(&self.original),
            "file": text(&self.input()),
            "serial": self.serial,
            "edits": self.versions.len() - 1,
            "canUndo": self.can_undo(),
            "canRedo": self.can_redo(),
            "unsaved": self.unsaved(),
        })
    }
}

fn stem(path: &Path) -> String {
    path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

fn same_file(a: &Path, b: &Path) -> bool {
    let norm = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    norm(a) == norm(b)
}

// MARK: Temporary folders

/// Every copy of Toolshed shares this folder, and each keeps to a folder named for its process.
fn temp_root() -> PathBuf {
    std::env::temp_dir().join("toolshed-workspaces")
}

fn mine() -> PathBuf {
    temp_root().join(std::process::id().to_string())
}

fn running(pid: u32) -> bool {
    use windows::Win32::Foundation::{CloseHandle, STILL_ACTIVE};
    use windows::Win32::System::Threading::{GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
    // SAFETY: the handle is checked, used for one call and closed.
    unsafe {
        let Ok(handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return false };
        let mut code = 0;
        let alive = GetExitCodeProcess(handle, &mut code).is_ok() && code == STILL_ACTIVE.0 as u32;
        let _ = CloseHandle(handle);
        alive
    }
}

/// Clears what earlier runs left (a crash, a file still playing at exit), and leaves alone what a
/// running copy may be using. `own` is this process, which has made nothing yet.
fn sweep_folder(root: &Path, own: u32) {
    for entry in std::fs::read_dir(root).into_iter().flatten().flatten() {
        let in_use = entry.file_name().to_string_lossy().parse::<u32>().is_ok_and(|pid| pid != own && running(pid));
        if !in_use {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

/// Runs once: at start-up, and before the first file is opened, whichever comes first.
pub fn sweep() {
    static SWEPT: Once = Once::new();
    SWEPT.call_once(|| sweep_folder(&temp_root(), std::process::id()));
}

// MARK: The open sessions

/// Sessions outlive their page, so going to another tool and back loses nothing.
static SESSIONS: Mutex<Option<HashMap<Kind, Session>>> = Mutex::new(None);

fn sessions<T>(work: impl FnOnce(&mut HashMap<Kind, Session>) -> T) -> T {
    let mut held = SESSIONS.lock().unwrap_or_else(|e| e.into_inner());
    work(held.get_or_insert_with(HashMap::new))
}

/// The names of the files with edits that haven't been saved.
fn unsaved_names() -> Vec<String> {
    let mut names: Vec<String> = sessions(|all| all.values().filter(|s| s.unsaved()).map(|s| paths::name(&s.original)).collect());
    names.sort();
    names
}

/// Workspace edits live in temporary files, so quitting with some unsaved asks first. False when
/// the page has been asked to put the question.
pub fn may_quit(app: &AppHandle) -> bool {
    let names = unsaved_names();
    if names.is_empty() {
        return true;
    }
    crate::show_main(app);
    let _ = app.emit_to("main", "workspace-quit", names);
    false
}

/// The app is going: its temporary files go with it.
pub fn shutdown() {
    sessions(|all| all.drain().for_each(|(_, s)| s.close()));
    let _ = std::fs::remove_dir_all(mine());
}

// MARK: Commands

#[tauri::command(async)]
pub fn workspace_state(kind: String) -> Result<Option<Value>, String> {
    let kind = Kind::parse(&kind)?;
    Ok(sessions(|all| all.get(&kind).map(Session::snapshot)))
}

/// Opens a file. With unsaved edits on another one, says so (`{ confirm: name }`) unless `discard`.
#[tauri::command(async)]
pub fn workspace_open(kind: String, path: String, discard: bool) -> Result<Value, String> {
    let kind = Kind::parse(&kind)?;
    let path = PathBuf::from(path);
    sweep();
    sessions(|all| {
        if let Some(held) = all.get(&kind) {
            if same_file(&held.original, &path) {
                return Ok(json!({ "session": held.snapshot() }));
            }
        }
        // Checked before anything is thrown away.
        let next = Session::open(&mine(), kind, &path)?;
        if let Some(held) = all.get(&kind) {
            if held.unsaved() && !discard {
                let name = paths::name(&held.original);
                next.close();
                return Ok(json!({ "confirm": name }));
            }
        }
        let snapshot = next.snapshot();
        if let Some(old) = all.insert(kind, next) {
            old.close();
        }
        Ok(json!({ "session": snapshot }))
    })
}

#[tauri::command(async)]
pub fn workspace_close(kind: String, discard: bool) -> Result<Value, String> {
    let kind = Kind::parse(&kind)?;
    sessions(|all| {
        if let Some(held) = all.get(&kind).filter(|s| s.unsaved() && !discard) {
            return Ok(json!({ "confirm": paths::name(&held.original) }));
        }
        if let Some(old) = all.remove(&kind) {
            old.close();
        }
        Ok(json!({}))
    })
}

#[tauri::command(async)]
pub fn workspace_step(kind: String, redo: bool) -> Result<Option<Value>, String> {
    let kind = Kind::parse(&kind)?;
    Ok(sessions(|all| {
        all.get_mut(&kind).map(|s| {
            if redo {
                s.redo()
            } else {
                s.undo()
            }
            s.snapshot()
        })
    }))
}

#[tauri::command(async)]
pub fn workspace_save(state: State<AppState>, kind: String) -> Result<Value, String> {
    let kind = Kind::parse(&kind)?;
    let folder = state.save_folder();
    let (out, snapshot) = sessions(|all| {
        let session = all.get_mut(&kind).ok_or("No file is open.")?;
        session.save(folder.as_deref()).map(|out| (out, session.snapshot()))
    })?;
    // The app's own Ctrl+Z, outside the workspace, can take the saved file back.
    state.undo.lock().unwrap().record(std::slice::from_ref(&out), None);
    Ok(json!({ "path": out.to_string_lossy(), "session": snapshot }))
}

/// `{ path, applied, saved }` for what a tool made: where it is now, whether it is the new version,
/// or (when it was saved beside the original) the same path again as `saved`.
fn taken_json(state: &AppState, taken: Option<Taken>, made: &Path) -> Value {
    match taken {
        Some(Taken::Edit(path)) => json!({ "path": path.to_string_lossy(), "applied": true }),
        Some(Taken::Aside(path)) => {
            state.undo.lock().unwrap().record(std::slice::from_ref(&path), None);
            json!({ "path": path.to_string_lossy(), "applied": false, "saved": path.to_string_lossy() })
        }
        None => json!({ "path": made.to_string_lossy(), "applied": false }),
    }
}

/// A tool's own page saved `path`. `serial` is the session the tool was working on.
#[tauri::command(async)]
pub fn workspace_take(state: State<AppState>, kind: String, serial: u64, path: String) -> Result<Value, String> {
    let kind = Kind::parse(&kind)?;
    let folder = state.save_folder();
    let made = PathBuf::from(path);
    let taken = sessions(|all| {
        let session = all.get_mut(&kind).filter(|s| s.serial == serial).ok_or("That file isn't open any more.")?;
        session.take(&made, folder.as_deref())
    })?;
    Ok(taken_json(&state, taken, &made))
}

// MARK: Running a file tool on the working copy

/// What a run left for the session to take, and the report of a tool that only reads.
enum Ran {
    Made(PathBuf),
    Nothing,
}

#[allow(clippy::too_many_arguments)]
fn run_tool(def: &ToolDef, mode: Mode, ctx: &Ctx, files: &[PathBuf], opts: &Value, work: &Path, emit: &dyn Fn(Value)) -> Ran {
    let Some(first) = files.first() else { return Ran::Nothing };
    // The tool writes beside its input; the result is moved here so nothing of it lands elsewhere.
    let destination = if mode == Mode::Inspect { Destination::BesideOriginals } else { Destination::Folder(work.to_path_buf()) };
    match registry::run_unit(def, mode, ctx, first, files, opts, &destination) {
        Outcome::Saved(path) => Ran::Made(path),
        Outcome::Report(report) => {
            emit(json!({ "type": "outcome", "index": 0, "input": first.to_string_lossy(), "report": report }));
            Ran::Nothing
        }
        Outcome::Failed(e) => {
            emit(json!({ "type": "outcome", "index": 0, "input": first.to_string_lossy(), "error": e.message, "cancelled": e.cancelled }));
            Ran::Nothing
        }
    }
}

/// The counterpart of `run_files` inside a workspace: the same `job` events drive the same page,
/// and the result goes to the session.
#[tauri::command]
pub async fn workspace_run(app: AppHandle, kind: String, serial: u64, job: String, id: String, files: Vec<String>, opts: Value) -> Result<Value, String> {
    tauri::async_runtime::spawn_blocking(move || run_job(app, Kind::parse(&kind)?, serial, job, id, files, opts))
        .await
        .map_err(|e| e.to_string())?
}

fn run_job(app: AppHandle, kind: Kind, serial: u64, job: String, id: String, files: Vec<String>, opts: Value) -> Result<Value, String> {
    let state = app.state::<AppState>();
    let emit = {
        let (app, job) = (app.clone(), job.clone());
        move |mut payload: Value| {
            payload["job"] = json!(job);
            let _ = app.emit("job", payload);
        }
    };
    let fail = |message: &str| {
        emit(json!({ "type": "done", "error": message }));
        Ok(json!({}))
    };
    let Some(def) = registry::find(&id) else { return fail("This tool isn't available.") };
    let Ui::Files(ui) = (def.ui)() else { return fail("This tool doesn't take files.") };
    // Each version the run starts from, to tell whether it is still the one being edited after.
    let Some((folder, start)) = sessions(|all| all.get(&kind).filter(|s| s.serial == serial).map(|s| (s.folder.clone(), s.current().to_path_buf()))) else {
        return fail("That file isn't open any more.");
    };
    let opts = registry::fill_defaults(&Ui::Files(ui.clone()), &opts);
    let files: Vec<PathBuf> = files.iter().map(PathBuf::from).collect();
    static RUN: AtomicU64 = AtomicU64::new(0);
    let work = folder.join(format!("run-{}", RUN.fetch_add(1, Ordering::Relaxed)));
    std::fs::create_dir_all(&work).map_err(|e| e.to_string())?;

    let cancel = state.register_cancel(&job);
    let started = Instant::now();
    *state.running_jobs.lock().unwrap() += 1;
    jobs::taskbar(&app, Some(None));
    emit(json!({ "type": "file", "index": 0 }));
    let ctx = {
        let (app, emit) = (app.clone(), emit.clone());
        let last = Arc::new(Mutex::new((Instant::now() - Duration::from_secs(1), -1i64)));
        Ctx::new(
            move |f| {
                let permille = (f * 1000.0) as i64;
                let mut last = last.lock().unwrap();
                if permille != last.1 && (last.0.elapsed() >= Duration::from_millis(40) || permille >= 1000) {
                    *last = (Instant::now(), permille);
                    emit(json!({ "type": "progress", "fraction": f }));
                    jobs::taskbar(&app, Some(Some(f)));
                }
            },
            |_, _| {},
            cancel.clone(),
            files.clone(),
        )
    };
    // A panic in a tool must not leave the page waiting for "done".
    let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run_tool(def, ui.mode, &ctx, &files, &opts, &work, &emit))).unwrap_or_else(|_| {
        emit(json!({ "type": "outcome", "index": 0, "input": "", "error": "Something went wrong inside this tool." }));
        Ran::Nothing
    });
    let cancelled = cancel.load(Ordering::Relaxed);
    state.finish(&job);

    let save_folder = state.save_folder();
    let mut result = json!({});
    let mut saved = Vec::new();
    let mut failed = 0;
    if let Ran::Made(made) = &ran {
        let taken = sessions(|all| match all.get_mut(&kind).filter(|s| s.serial == serial && s.current() == start) {
            Some(session) => session.take(made, save_folder.as_deref()),
            // The file was closed or changed while the tool ran: its result is no longer wanted.
            None => Ok(None),
        });
        match taken {
            Ok(taken) => {
                result = taken_json(&state, taken, made);
                saved.push(PathBuf::from(result["path"].as_str().unwrap_or_default()));
            }
            Err(message) => {
                failed = 1;
                emit(json!({ "type": "outcome", "index": 0, "input": files[0].to_string_lossy(), "error": message }));
            }
        }
    }
    let _ = std::fs::remove_dir(&work); // empty unless a run was cut short
    emit(json!({ "type": "done", "cancelled": cancelled }));
    let tool_name = registry::catalog().tool(&id).map(|t| t.name.clone()).unwrap_or(id);
    jobs::finished(&app, &tool_name, &saved, failed, cancelled, started.elapsed(), ui.mode == Mode::Inspect);
    Ok(result)
}

/// The answer to "Quit and discard unsaved edits?" was Quit.
#[tauri::command]
pub fn workspace_quit(app: AppHandle, state: State<AppState>) {
    sessions(|all| all.drain().for_each(|(_, s)| s.close()));
    state.quitting.store(true, Ordering::Relaxed);
    app.exit(0);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    /// A throwaway folder with an "original" in `docs` and the session root in `temp`.
    struct Bed(PathBuf);

    impl Bed {
        fn new(name: &str) -> Bed {
            let dir = std::env::temp_dir().join(format!("toolshed-workspace-test-{}-{name}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(dir.join("docs")).unwrap();
            Bed(dir)
        }
        fn file(&self, name: &str, text: &str) -> PathBuf {
            let path = self.0.join("docs").join(name);
            fs::write(&path, text).unwrap();
            path
        }
        fn open(&self, kind: Kind, original: &Path) -> Session {
            Session::open(&self.0.join("temp"), kind, original).unwrap()
        }
    }

    impl Drop for Bed {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn read(path: &Path) -> String {
        fs::read_to_string(path).unwrap()
    }

    /// Appends a mark to its input, writing beside it as every tool does.
    fn mark(_: &Ctx, input: &Path, opts: &Value) -> toolshed_kit::Result<PathBuf> {
        let out = paths::unique(&paths::beside(input, " marked", None));
        fs::write(&out, read(input) + opts["mark"].as_str().unwrap_or("+"))?;
        Ok(out)
    }

    /// Makes a file of another kind.
    fn words(_: &Ctx, input: &Path, _: &Value) -> toolshed_kit::Result<PathBuf> {
        let out = paths::unique(&paths::beside(input, "", Some("txt")));
        fs::write(&out, "words")?;
        Ok(out)
    }

    fn no_ui() -> Ui {
        unreachable!("the tests never ask for a page")
    }

    /// Runs a tool on the session's file the way `run_job` does.
    fn run(session: &mut Session, f: toolshed_kit::EachFn, opts: Value, save: Option<&Path>) -> Taken {
        let def = ToolDef::new("test", no_ui).each(f);
        let work = session.folder.join("run");
        fs::create_dir_all(&work).unwrap();
        let input = session.input();
        let Ran::Made(made) = run_tool(&def, Mode::Each, &Ctx::silent(), &[input], &opts, &work, &|v| panic!("{v}")) else { panic!("nothing made") };
        session.take(&made, save).unwrap().unwrap()
    }

    fn listing(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        names
    }

    #[test]
    fn opening_copies_nothing_and_checks_the_kind() {
        let bed = Bed::new("open");
        let original = bed.file("report.pdf", "A");
        let session = bed.open(Kind::Pdf, &original);
        assert_eq!(session.current(), original);
        assert!(!session.can_undo() && !session.can_redo() && !session.unsaved());
        // The tool's input is a link: one file on disk under two names.
        let input = session.input();
        assert_ne!(input, original);
        assert!(input.starts_with(bed.0.join("temp")));
        fs::write(&original, "B").unwrap();
        assert_eq!(read(&input), "B");
        assert!(Session::open(&bed.0.join("temp"), Kind::Video, &original).is_err());
        assert!(Session::open(&bed.0.join("temp"), Kind::Pdf, &bed.0.join("missing.pdf")).is_err());
        session.close();
        assert_eq!(read(&original), "B");
    }

    #[test]
    fn a_read_only_original_is_read_in_place() {
        let bed = Bed::new("readonly");
        let original = bed.file("locked.pdf", "A");
        let mut permissions = fs::metadata(&original).unwrap().permissions();
        permissions.set_readonly(true);
        fs::set_permissions(&original, permissions.clone()).unwrap();
        let mut session = bed.open(Kind::Pdf, &original);
        assert_eq!(session.input(), original);
        // The output lands beside the original, and is moved into the session all the same.
        let Taken::Edit(next) = run(&mut session, mark, json!({}), None) else { panic!("not an edit") };
        assert!(next.starts_with(&session.folder));
        assert_eq!(listing(&bed.0.join("docs")), ["locked.pdf"]);
        session.close();
        permissions.set_readonly(false);
        fs::set_permissions(&original, permissions).unwrap();
    }

    #[test]
    fn apply_undo_and_redo() {
        let bed = Bed::new("undo");
        let original = bed.file("report.pdf", "A");
        let mut session = bed.open(Kind::Pdf, &original);
        for m in ["1", "2", "3"] {
            run(&mut session, mark, json!({ "mark": m }), None);
        }
        assert_eq!(read(session.current()), "A123");
        // Versions keep the original's name however many edits there are.
        assert_eq!(paths::name(session.current()), "report.pdf");
        session.undo();
        session.undo();
        assert_eq!(read(session.current()), "A1");
        assert!(session.can_undo() && session.can_redo());
        session.redo();
        assert_eq!(read(session.current()), "A12");
        session.undo();
        session.undo();
        session.undo(); // one more than there is
        assert_eq!(read(session.current()), "A");
        assert!(!session.can_undo() && !session.unsaved());
        // A new edit replaces what was taken back, and its files are deleted.
        session.redo();
        run(&mut session, mark, json!({ "mark": "x" }), None);
        assert_eq!(read(session.current()), "A1x");
        assert!(!session.can_redo());
        assert!(!session.folder.join("2").exists() && !session.folder.join("3").exists());
        assert_eq!(read(&original), "A");
        assert_eq!(listing(&bed.0.join("docs")), ["report.pdf"]);
    }

    #[test]
    fn save_is_named_edited_and_never_overwrites() {
        let bed = Bed::new("save");
        let original = bed.file("report.pdf", "A");
        bed.file("report edited.pdf", "someone else's");
        let mut session = bed.open(Kind::Pdf, &original);
        run(&mut session, mark, json!({ "mark": "1" }), None);
        assert!(session.unsaved());
        let out = session.save(None).unwrap();
        assert_eq!(read(&out), "A1");
        assert_ne!(paths::name(&out), "report edited.pdf");
        assert!(paths::name(&out).starts_with("report edited"));
        assert_eq!(read(&bed.0.join("docs").join("report edited.pdf")), "someone else's");
        assert!(!session.unsaved());
        session.undo();
        run(&mut session, mark, json!({ "mark": "2" }), None);
        assert!(session.unsaved());
        // Into the default save folder, when one is set.
        let folder = bed.0.join("results");
        fs::create_dir_all(&folder).unwrap();
        let out = session.save(Some(&folder)).unwrap();
        assert_eq!(out, folder.join("report edited.pdf"));
        assert_eq!(read(&out), "A2");
    }

    #[test]
    fn another_kind_is_saved_aside_and_the_file_stays() {
        let bed = Bed::new("aside");
        let original = bed.file("clip.mp3", "A");
        let mut session = bed.open(Kind::Audio, &original);
        run(&mut session, mark, json!({ "mark": "1" }), None);
        let Taken::Aside(out) = run(&mut session, words, json!({}), None) else { panic!("not aside") };
        assert_eq!(out.parent(), original.parent());
        assert_eq!(paths::extension(&out), "txt");
        assert_eq!(read(session.current()), "A1");
        assert_eq!(listing(&bed.0.join("docs")), ["clip.mp3", "clip.txt"]);
        let folder = bed.0.join("results");
        fs::create_dir_all(&folder).unwrap();
        let Taken::Aside(out) = run(&mut session, words, json!({}), Some(&folder)) else { panic!("not aside") };
        assert_eq!(out.parent(), Some(folder.as_path()));
        // A folder of results goes the same way.
        let pages = session.folder.join("1").join("clip pages");
        fs::create_dir_all(&pages).unwrap();
        fs::write(pages.join("1.png"), "p").unwrap();
        assert_eq!(session.take(&pages, None).unwrap(), Some(Taken::Aside(bed.0.join("docs").join("clip pages"))));
    }

    #[test]
    fn a_file_the_user_placed_is_not_moved() {
        let bed = Bed::new("foreign");
        let original = bed.file("report.pdf", "A");
        let mut session = bed.open(Kind::Pdf, &original);
        let elsewhere = bed.0.join("elsewhere");
        fs::create_dir_all(&elsewhere).unwrap();
        let chosen = elsewhere.join("notes.txt");
        fs::write(&chosen, "n").unwrap();
        assert_eq!(session.take(&chosen, None).unwrap(), Some(Taken::Aside(chosen.clone())));
        let other = elsewhere.join("other.pdf");
        fs::write(&other, "O").unwrap();
        let Some(Taken::Edit(next)) = session.take(&other, None).unwrap() else { panic!("not an edit") };
        assert_eq!(read(&next), "O");
        assert_eq!(read(&other), "O");
        // The original handed back (nothing changed) is not an edit.
        assert_eq!(session.take(&original, None).unwrap(), None);
    }

    #[test]
    fn closing_and_the_next_start_clear_temporary_files() {
        let bed = Bed::new("cleanup");
        let original = bed.file("report.pdf", "A");
        let mut session = bed.open(Kind::Pdf, &original);
        run(&mut session, mark, json!({}), None);
        let folder = session.folder.clone();
        session.close();
        assert!(!folder.exists());
        assert_eq!(read(&original), "A");
        // Left by a process that is gone, by an earlier one with our own number, and by a running one.
        let root = bed.0.join("temp");
        let mut child = std::process::Command::new("ping").args(["-n", "30", "127.0.0.1"]).stdout(std::process::Stdio::null()).spawn().unwrap();
        for name in ["4000000001".to_string(), "77".to_string(), child.id().to_string()] {
            fs::create_dir_all(root.join(name).join("x")).unwrap();
        }
        sweep_folder(&root, 77);
        assert_eq!(listing(&root), [child.id().to_string()]);
        let _ = child.kill();
        let _ = child.wait();
    }
}

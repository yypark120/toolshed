//! Running a file tool on a batch: progress, cancel, results, undo, the taskbar bar and the
//! "finished" notification. The counterpart of `FileBatchView.run` and `JobActivity`.

use crate::state::AppState;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};
use tauri::{AppHandle, Emitter, Manager};
use toolshed_kit::{Ctx, Mode, Ui};
use toolshed_registry::{self as registry, Destination, Outcome};

/// Jobs shorter than this finish while you're still watching, so they don't notify.
const NOTIFY_AFTER: Duration = Duration::from_secs(8);

pub struct JobRequest {
    pub job_id: String,
    pub tool_id: String,
    pub tool_name: String,
    pub files: Vec<PathBuf>,
    pub opts: Value,
}

fn emit(app: &AppHandle, job: &str, mut payload: Value) {
    payload["job"] = json!(job);
    let _ = app.emit("job", payload);
}

/// Lets a worker report progress at most every 40 ms, so a chatty tool can't flood the page.
struct Throttle {
    last: Mutex<(Instant, i64)>,
}

impl Throttle {
    fn new() -> Self {
        Throttle { last: Mutex::new((Instant::now() - Duration::from_secs(1), -1)) }
    }
    fn pass(&self, fraction: f64) -> bool {
        let permille = (fraction * 1000.0) as i64;
        let mut last = self.last.lock().unwrap();
        if permille == last.1 || (last.0.elapsed() < Duration::from_millis(40) && permille < 1000) {
            return false;
        }
        *last = (Instant::now(), permille);
        true
    }
}

/// How many files a tool marked `parallel` works on at once (`FileBatchView.parallel`).
fn at_once() -> usize {
    std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).saturating_sub(2).clamp(2, 6)
}

fn distinct_names(files: &[PathBuf]) -> bool {
    let mut seen = std::collections::HashSet::new();
    files.iter().all(|file| seen.insert(file.file_stem().unwrap_or_default().to_string_lossy().to_lowercase()))
}

pub fn start(app: AppHandle, request: JobRequest) {
    std::thread::Builder::new()
        .name(format!("job-{}", request.tool_id))
        .spawn(move || run(app, request))
        .ok();
}

fn run(app: AppHandle, request: JobRequest) {
    let state = app.state::<AppState>();
    let job = request.job_id.clone();
    let Some(def) = registry::find(&request.tool_id) else {
        emit(&app, &job, json!({ "type": "done", "error": "This tool isn't available." }));
        return;
    };
    let Ui::Files(ui) = (def.ui)() else {
        emit(&app, &job, json!({ "type": "done", "error": "This tool doesn't take files." }));
        return;
    };
    let opts = registry::fill_defaults(&Ui::Files(ui.clone()), &request.opts);
    // Tools that change the files themselves, or only read them, have nothing to put elsewhere.
    let destination = if ui.moves_inputs || ui.mode == Mode::Inspect {
        Destination::BesideOriginals
    } else {
        state.save_folder().map(Destination::Folder).unwrap_or(Destination::BesideOriginals)
    };
    let cancel = state.register_cancel(&job);
    let started = Instant::now();
    let started_at = SystemTime::now();
    let files = Arc::new(request.files.clone());
    let total = files.len();
    {
        *state.running_jobs.lock().unwrap() += 1;
    }
    taskbar(&app, Some(None));

    let saved: Arc<Mutex<Vec<PathBuf>>> = Arc::new(Mutex::new(Vec::new()));
    let failed = Arc::new(AtomicUsize::new(0));
    let handle = |index: usize, outcome: Outcome| {
        let input = files[index].to_string_lossy().into_owned();
        match outcome {
            Outcome::Saved(path) => {
                emit(&app, &job, json!({ "type": "outcome", "index": index, "input": input, "output": path.to_string_lossy(), "isDir": path.is_dir() }));
                saved.lock().unwrap().push(path);
            }
            Outcome::Report(report) => {
                emit(&app, &job, json!({ "type": "outcome", "index": index, "input": input, "report": report }));
            }
            Outcome::Failed(e) => {
                if !e.cancelled {
                    failed.fetch_add(1, Ordering::Relaxed);
                }
                emit(&app, &job, json!({ "type": "outcome", "index": index, "input": input, "error": e.message, "cancelled": e.cancelled }));
            }
        }
    };

    match ui.mode {
        Mode::Combine => {
            let throttle = Throttle::new();
            let (app2, job2) = (app.clone(), job.clone());
            let ctx = Ctx::new(
                move |f| {
                    if throttle.pass(f) {
                        emit(&app2, &job2, json!({ "type": "progress", "fraction": f }));
                        taskbar(&app2, Some(Some(f)));
                    }
                },
                |_, _| {},
                cancel.clone(),
                files.to_vec(),
            );
            if total > 0 {
                emit(&app, &job, json!({ "type": "file", "index": 0 }));
                handle(0, registry::run_unit(def, Mode::Combine, &ctx, &files[0], &files, &opts, &destination));
            }
        }
        mode => {
            // Up to six files at a time, as on the Mac. Outputs are named after their input, so a
            // batch with two inputs of one name goes one at a time: they could pick one output.
            let workers = if ui.parallel && distinct_names(&files) { at_once().min(total).max(1) } else { 1 };
            // The first file a cancel kept from starting.
            let skipped = AtomicUsize::new(total);
            let next = AtomicUsize::new(0);
            let done = AtomicUsize::new(0);
            // Each worker's progress on its current file, in thousandths, for the overall bar.
            let partial: Arc<Vec<AtomicUsize>> = Arc::new((0..workers).map(|_| AtomicUsize::new(0)).collect());
            let throttle = Throttle::new();
            let overall = |app: &AppHandle| {
                if total == 0 {
                    return;
                }
                let part: usize = partial.iter().map(|p| p.load(Ordering::Relaxed)).sum();
                let f = ((done.load(Ordering::Relaxed) as f64) + part as f64 / 1000.0) / total as f64;
                if throttle.pass(f) {
                    taskbar(app, Some(Some(f)));
                    if workers > 1 {
                        emit(app, &job, json!({ "type": "progress", "fraction": f, "done": done.load(Ordering::Relaxed) }));
                    }
                }
            };
            std::thread::scope(|scope| {
                for worker in 0..workers {
                    let (next, skipped, done, partial, overall, handle, files, cancel, app, job, opts, destination) =
                        (&next, &skipped, &done, &partial, &overall, &handle, &files, &cancel, &app, &job, &opts, &destination);
                    scope.spawn(move || loop {
                        let index = next.fetch_add(1, Ordering::Relaxed);
                        if index >= total {
                            break;
                        }
                        if cancel.load(Ordering::Relaxed) {
                            skipped.fetch_min(index, Ordering::Relaxed);
                            break;
                        }
                        if workers == 1 {
                            emit(app, job, json!({ "type": "file", "index": index }));
                        }
                        let file_throttle = Throttle::new();
                        let (app3, job3) = (app.clone(), job.clone());
                        let mine = partial.clone();
                        let single = workers == 1;
                        let ctx = Ctx::new(
                            move |f| {
                                mine[worker].store((f * 1000.0) as usize, Ordering::Relaxed);
                                if single && file_throttle.pass(f) {
                                    emit(&app3, &job3, json!({ "type": "progress", "fraction": f, "index": index }));
                                }
                            },
                            |_, _| {},
                            cancel.clone(),
                            files.to_vec(),
                        );
                        let outcome = registry::run_unit(def, mode, &ctx, &files[index], files, opts, destination);
                        let stop = matches!(&outcome, Outcome::Failed(e) if e.cancelled);
                        partial[worker].store(0, Ordering::Relaxed);
                        done.fetch_add(1, Ordering::Relaxed);
                        handle(index, outcome);
                        overall(app);
                        if stop {
                            break;
                        }
                    });
                }
                // Keep the taskbar bar moving while single files report their own progress.
                scope.spawn(|| {
                    while done.load(Ordering::Relaxed) < total && !cancel.load(Ordering::Relaxed) {
                        std::thread::sleep(Duration::from_millis(120));
                        overall(&app);
                    }
                });
            });
            // With several at once, every file in flight may have finished: say the rest was cancelled.
            let first = skipped.load(Ordering::Relaxed);
            if workers > 1 && first < total {
                handle(first, Outcome::Failed(toolshed_kit::ToolError { message: "Cancelled".into(), cancelled: true }));
            }
        }
    }

    let cancelled = cancel.load(Ordering::Relaxed);
    state.finish(&job);
    let saved = saved.lock().unwrap().clone();
    let failed = failed.load(Ordering::Relaxed);
    {
        let mut undo = state.undo.lock().unwrap();
        if ui.moves_inputs {
            if !saved.is_empty() {
                undo.forget();
            }
        } else if ui.mode != Mode::Inspect {
            let new: Vec<PathBuf> = saved.iter().filter(|p| !files.contains(p)).cloned().collect();
            undo.record(&new, Some(started_at));
        }
    }
    emit(&app, &job, json!({ "type": "done", "cancelled": cancelled }));
    finished(&app, &request.tool_name, &saved, failed, cancelled, started.elapsed(), ui.mode == Mode::Inspect);
}

/// The taskbar button's progress bar: `None` clears it, `Some(None)` is indeterminate.
pub fn taskbar(app: &AppHandle, progress: Option<Option<f64>>) {
    use tauri::window::{ProgressBarState, ProgressBarStatus};
    let Some(window) = app.get_webview_window("main") else { return };
    let state = match progress {
        None => ProgressBarState { status: Some(ProgressBarStatus::None), progress: None },
        Some(None) => ProgressBarState { status: Some(ProgressBarStatus::Indeterminate), progress: None },
        Some(Some(f)) => ProgressBarState { status: Some(ProgressBarStatus::Normal), progress: Some((f * 100.0).clamp(0.0, 100.0) as u64) },
    };
    let _ = window.set_progress_bar(state);
}

/// A job ended: clear the taskbar bar and, if you were in another app for a long job, say so.
pub fn finished(app: &AppHandle, tool: &str, saved: &[PathBuf], failed: usize, cancelled: bool, took: Duration, quiet: bool) {
    let state = app.state::<AppState>();
    let remaining = {
        let mut running = state.running_jobs.lock().unwrap();
        *running = running.saturating_sub(1);
        *running
    };
    if remaining == 0 {
        taskbar(app, None);
    }
    let Some(window) = app.get_webview_window("main") else { return };
    let focused = window.is_focused().unwrap_or(false) && window.is_visible().unwrap_or(false);
    if cancelled || quiet || focused || took < NOTIFY_AFTER {
        return;
    }
    let _ = window.request_user_attention(Some(tauri::UserAttentionType::Informational));
    if !state.get_bool("notifyWhenDone", true) {
        return;
    }
    let title = if failed == 0 { format!("{tool} finished") } else { format!("{tool} finished with problems") };
    let n = saved.len();
    let body = match (n, failed) {
        (1, 0) => format!("Saved {}.", toolshed_kit::paths::name(&saved[0])),
        (_, 0) => format!("Saved {n} files."),
        (0, _) => "None of the files could be processed.".to_string(),
        _ => format!("Saved {n} file{}; {failed} couldn't be processed.", if n == 1 { "" } else { "s" }),
    };
    use tauri_plugin_notification::NotificationExt;
    let _ = app.notification().builder().title(title).body(body).show();
}

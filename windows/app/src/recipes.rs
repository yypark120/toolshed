//! Recipes in the app: the saved ones, the runs going on, and the watched folders. The engine is
//! `crates/recipes`; running it here keeps a long recipe off the page and lets the folder watcher
//! work while the window is hidden in the notification area.

use crate::jobs;
use crate::state::AppState;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant, SystemTime};
use tauri::{AppHandle, Emitter, Manager};
use toolshed_recipes::{self as engine, Outcome, Recipe, Store, Watcher};

struct Running {
    cancel: Arc<AtomicBool>,
    fraction: f64,
    step: String,
}

struct Recipes {
    store: Store,
    running: HashMap<String, Running>,
    /// How each recipe's last run went.
    reports: HashMap<String, Outcome>,
    watcher: Watcher,
}

fn recipes() -> MutexGuard<'static, Recipes> {
    static RECIPES: OnceLock<Mutex<Recipes>> = OnceLock::new();
    RECIPES
        .get_or_init(|| {
            Mutex::new(Recipes {
                store: Store::load(toolshed_kit::paths::app_data().join("recipes.json")),
                running: HashMap::new(),
                reports: HashMap::new(),
                watcher: Watcher::default(),
            })
        })
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

fn emit(app: &AppHandle, payload: Value) {
    let _ = app.emit("recipes", payload);
}

/// Starts looking at the watched folders, every few seconds for as long as the app runs.
pub fn start(app: AppHandle) {
    std::thread::Builder::new()
        .name("recipe-watch".into())
        .spawn(move || loop {
            look(&app);
            std::thread::sleep(Duration::from_secs(3));
        })
        .ok();
}

/// One look at every watched folder.
fn look(app: &AppHandle) {
    // Claimed under the same lock as the look, so a run started by hand can't slip in between and
    // leave files marked as dealt with that never ran.
    let claimed: Vec<_> = {
        let mut recipes = recipes();
        let Recipes { store, running, watcher, .. } = &mut *recipes;
        let ready = watcher.scan(&store.recipes, &|id| running.contains_key(id));
        ready.into_iter().filter_map(|found| Some((claim(app, &mut recipes, &found.recipe)?, found))).collect()
    };
    for ((recipe, cancel), found) in claimed {
        run(app, recipe, cancel, found.files, Some(found.into), true);
    }
}

fn job_of(id: &str) -> String {
    format!("recipe-{id}")
}

/// Marks a recipe as running, unless it already is.
fn claim(app: &AppHandle, recipes: &mut Recipes, id: &str) -> Option<(Recipe, Arc<AtomicBool>)> {
    let recipe = recipes.store.get(id)?.clone();
    if recipes.running.contains_key(id) {
        return None;
    }
    recipes.reports.remove(id);
    let cancel = app.state::<AppState>().register_cancel(&job_of(id));
    recipes.running.insert(id.to_string(), Running { cancel: cancel.clone(), fraction: 0.0, step: String::new() });
    Some((recipe, cancel))
}

/// Runs a claimed recipe. Ctrl+Z takes back what a run by hand saved.
fn run(app: &AppHandle, recipe: Recipe, cancel: Arc<AtomicBool>, files: Vec<PathBuf>, into: Option<PathBuf>, watched: bool) {
    let job = job_of(&recipe.id);
    *app.state::<AppState>().running_jobs.lock().unwrap() += 1;
    jobs::taskbar(app, Some(None));
    emit(app, json!({ "type": "progress", "id": recipe.id, "fraction": 0.0, "step": "" }));

    let app = app.clone();
    std::thread::Builder::new()
        .name("recipe".into())
        .spawn(move || {
            let started = Instant::now();
            let progress: engine::Progress = {
                let (app, id) = (app.clone(), recipe.id.clone());
                let last = Mutex::new((Instant::now() - Duration::from_secs(1), String::new()));
                Arc::new(move |fraction, step: &str| {
                    let mut last = last.lock().unwrap();
                    // At most every 40 ms, but every new step, so a chatty tool can't flood the page.
                    if last.1 == step && last.0.elapsed() < Duration::from_millis(40) {
                        return;
                    }
                    *last = (Instant::now(), step.to_string());
                    if let Some(running) = recipes().running.get_mut(&id) {
                        running.fraction = fraction;
                        running.step = step.to_string();
                    }
                    jobs::taskbar(&app, Some(Some(fraction)));
                    emit(&app, json!({ "type": "progress", "id": id, "fraction": fraction, "step": step }));
                })
            };
            let outcome = engine::run(&recipe, &files, into.as_deref(), cancel, progress);
            let state = app.state::<AppState>();
            state.finish(&job);
            // A watched folder's runs happen on their own, so Ctrl+Z is left for what the person did.
            if !watched {
                state.undo.lock().unwrap().record(&outcome.saved, None::<SystemTime>);
            }
            {
                let mut recipes = recipes();
                recipes.running.remove(&recipe.id);
                if recipes.store.get(&recipe.id).is_some() {
                    recipes.reports.insert(recipe.id.clone(), outcome.clone());
                }
            }
            emit(&app, json!({ "type": "done", "id": recipe.id, "report": outcome }));
            jobs::finished(&app, &recipe.name, &outcome.saved, outcome.failures.len(), outcome.cancelled, started.elapsed(), false);
        })
        .ok();
}

fn with_check(recipe: &Recipe) -> Value {
    let mut value = serde_json::to_value(recipe).unwrap_or_default();
    value["check"] = recipe.check();
    value
}

// MARK: Commands

#[tauri::command(async)]
pub fn recipes_state() -> Value {
    let recipes = recipes();
    let running: HashMap<&String, Value> =
        recipes.running.iter().map(|(id, r)| (id, json!({ "fraction": r.fraction, "step": r.step }))).collect();
    json!({
        "recipes": recipes.store.recipes.iter().map(with_check).collect::<Vec<_>>(),
        "running": running,
        "reports": recipes.reports,
    })
}

#[tauri::command(async)]
pub fn recipe_steps() -> Vec<Value> {
    engine::step_catalog()
}

/// Whether a recipe being edited can run, and what could come next.
#[tauri::command(async)]
pub fn recipe_check(recipe: Recipe) -> Value {
    recipe.check()
}

#[tauri::command(async)]
pub fn recipe_save(app: AppHandle, recipe: Recipe) -> Result<Value, String> {
    if recipe.name.trim().is_empty() {
        return Err("Give the recipe a name.".into());
    }
    if let Some(problem) = recipe.problem() {
        return Err(problem);
    }
    let saved = recipes().store.save(recipe).map_err(|e| format!("Couldn't save the recipe: {e}"))?;
    // So a newly watched folder's existing files are noted now, not seconds later.
    look(&app);
    emit(&app, json!({ "type": "changed" }));
    Ok(with_check(&saved))
}

#[tauri::command(async)]
pub fn recipe_delete(app: AppHandle, id: String) -> Result<(), String> {
    {
        let mut recipes = recipes();
        if let Some(running) = recipes.running.get(&id) {
            running.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        recipes.reports.remove(&id);
        recipes.store.delete(&id).map_err(|e| format!("Couldn't delete the recipe: {e}"))?;
    }
    emit(&app, json!({ "type": "changed" }));
    Ok(())
}

#[tauri::command(async)]
pub fn recipe_run(app: AppHandle, id: String, files: Vec<String>) {
    if files.is_empty() {
        return;
    }
    let claimed = claim(&app, &mut recipes(), &id);
    if let Some((recipe, cancel)) = claimed {
        run(&app, recipe, cancel, files.into_iter().map(PathBuf::from).collect(), None, false);
    }
}

#[tauri::command(async)]
pub fn recipe_cancel(id: String) {
    if let Some(running) = recipes().running.get(&id) {
        running.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

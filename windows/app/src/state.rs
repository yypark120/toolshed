//! What the running app remembers: settings (a JSON file in %APPDATA%\Toolshed), running jobs,
//! and what should open when the window is ready.

use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use toolshed_kit::paths;

pub struct AppState {
    settings: Mutex<Map<String, Value>>,
    /// Cancel flags of running file jobs and tool calls, by id.
    pub cancels: Mutex<HashMap<String, Arc<AtomicBool>>>,
    /// Something asked for from outside (a link, files, the tray) before the page could take it.
    pub pending: Mutex<Vec<Value>>,
    pub page_ready: AtomicBool,
    pub undo: Mutex<crate::undo::SaveUndo>,
    /// File jobs running now, for the taskbar progress bar.
    pub running_jobs: Mutex<usize>,
    /// Set when the app is really quitting (tray → Quit), so closing isn't turned into hiding.
    pub quitting: AtomicBool,
}

fn settings_path() -> PathBuf {
    paths::app_data().join("settings.json")
}

impl AppState {
    pub fn load() -> Self {
        let settings = std::fs::read_to_string(settings_path())
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
            .and_then(|v| v.as_object().cloned())
            .unwrap_or_default();
        AppState {
            settings: Mutex::new(settings),
            cancels: Mutex::new(HashMap::new()),
            pending: Mutex::new(Vec::new()),
            page_ready: AtomicBool::new(false),
            undo: Mutex::new(crate::undo::SaveUndo::default()),
            running_jobs: Mutex::new(0),
            quitting: AtomicBool::new(false),
        }
    }

    pub fn all_settings(&self) -> Value {
        Value::Object(self.settings.lock().unwrap().clone())
    }

    pub fn get(&self, key: &str) -> Option<Value> {
        self.settings.lock().unwrap().get(key).cloned()
    }

    pub fn get_bool(&self, key: &str, default: bool) -> bool {
        self.get(key).and_then(|v| v.as_bool()).unwrap_or(default)
    }

    pub fn get_str(&self, key: &str) -> String {
        self.get(key).and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default()
    }

    pub fn get_ids(&self, key: &str) -> Vec<String> {
        self.get(key)
            .and_then(|v| v.as_array().map(|a| a.iter().filter_map(|s| s.as_str().map(str::to_string)).collect()))
            .unwrap_or_default()
    }

    pub fn set(&self, key: &str, value: Value) {
        let text = {
            let mut settings = self.settings.lock().unwrap();
            if value.is_null() {
                settings.remove(key);
            } else {
                settings.insert(key.to_string(), value);
            }
            serde_json::to_string_pretty(&*settings).unwrap_or_default()
        };
        // Written whole each time: the file is a few kilobytes.
        let path = settings_path();
        let tmp = path.with_extension("json.tmp");
        if std::fs::write(&tmp, text).is_ok() {
            let _ = std::fs::rename(&tmp, &path);
        }
    }

    /// The saved default folder for results, if it's set and still exists.
    pub fn save_folder(&self) -> Option<PathBuf> {
        let path = self.get_str("saveFolder");
        (!path.is_empty() && std::path::Path::new(&path).is_dir()).then(|| PathBuf::from(path))
    }

    pub fn register_cancel(&self, id: &str) -> Arc<AtomicBool> {
        let flag = Arc::new(AtomicBool::new(false));
        self.cancels.lock().unwrap().insert(id.to_string(), flag.clone());
        flag
    }

    pub fn finish(&self, id: &str) {
        self.cancels.lock().unwrap().remove(id);
    }

    pub fn cancel(&self, id: &str) {
        if let Some(flag) = self.cancels.lock().unwrap().get(id) {
            flag.store(true, std::sync::atomic::Ordering::Relaxed);
        }
    }
}

/// A request from outside the page: open a tool, search, show a category, or suggest tools for files.
pub fn launch_request(kind: &str, arg: &str, files: &[PathBuf]) -> Value {
    json!({ "kind": kind, "arg": arg, "files": files.iter().map(|f| f.to_string_lossy()).collect::<Vec<_>>() })
}

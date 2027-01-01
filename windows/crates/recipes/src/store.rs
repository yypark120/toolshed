//! The saved recipes, in a file of their own so an update of the app leaves them alone.

use crate::{new_id, Recipe, Step};
use serde_json::{json, Value};
use std::path::PathBuf;

/// Ships with the app, to show what a recipe is. It can be edited or deleted like any other.
pub fn example() -> Recipe {
    Recipe {
        id: new_id(),
        name: "Example: share photos (zip)".into(),
        note: Some("Prepare images for sharing.".into()),
        watch: None,
        steps: vec![
            Step::new("resize-images", json!({ "pixels": 2000 })),
            Step::new("convert-images", json!({ "format": "jpeg" })),
            Step::new("remove-metadata", json!({})),
            Step::new("zip", json!({})),
        ],
    }
}

pub struct Store {
    path: PathBuf,
    pub recipes: Vec<Recipe>,
}

impl Store {
    /// Reads the saved recipes. The first time there is no file, and the example is put in it, so
    /// deleting the example is final.
    pub fn load(path: PathBuf) -> Store {
        let mut store = Store { path, recipes: Vec::new() };
        match std::fs::read_to_string(&store.path) {
            Ok(text) => {
                let parsed = serde_json::from_str::<Value>(text.trim_start_matches('\u{feff}')).ok();
                match parsed.as_ref().and_then(|v| v["recipes"].as_array()) {
                    // One recipe that can't be read doesn't take the others with it.
                    Some(list) => store.recipes = list.iter().filter_map(|r| serde_json::from_value(r.clone()).ok()).collect(),
                    // Keep what's there to be rescued rather than writing over it.
                    None => {
                        let _ = std::fs::copy(&store.path, store.path.with_extension("damaged.json"));
                    }
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                store.recipes = vec![example()];
                let _ = store.persist();
            }
            Err(_) => {}
        }
        store
    }

    pub fn get(&self, id: &str) -> Option<&Recipe> {
        self.recipes.iter().find(|r| r.id == id)
    }

    pub fn save(&mut self, mut recipe: Recipe) -> std::io::Result<Recipe> {
        recipe.name = recipe.name.trim().to_string();
        recipe.note = recipe.note.map(|n| n.trim().to_string()).filter(|n| !n.is_empty());
        recipe.watch = recipe.watch.filter(|w| !w.is_empty());
        if recipe.id.is_empty() {
            recipe.id = new_id();
        }
        match self.recipes.iter_mut().find(|r| r.id == recipe.id) {
            Some(old) => *old = recipe.clone(),
            None => self.recipes.push(recipe.clone()),
        }
        self.persist()?;
        Ok(recipe)
    }

    pub fn delete(&mut self, id: &str) -> std::io::Result<()> {
        self.recipes.retain(|r| r.id != id);
        self.persist()
    }

    fn persist(&self) -> std::io::Result<()> {
        if let Some(folder) = self.path.parent() {
            std::fs::create_dir_all(folder)?;
        }
        let text = serde_json::to_string_pretty(&json!({ "recipes": self.recipes })).unwrap_or_default();
        let tmp = self.path.with_extension("json.tmp");
        std::fs::write(&tmp, text)?;
        std::fs::rename(&tmp, &self.path)
    }
}

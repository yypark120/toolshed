#![allow(dead_code)]
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use toolshed_recipes::{run, Outcome, Recipe, Step};

/// A fresh folder for one test, removed when dropped.
pub struct Dir(pub PathBuf);
impl Dir {
    pub fn new(name: &str) -> Dir {
        let path = std::env::current_dir().unwrap().join("../../target/recipe-tests").join(format!("{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Dir(path)
    }
    pub fn join(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub fn picture(path: &Path, width: u32, height: u32) {
    let image = image::RgbImage::from_fn(width, height, |x, y| image::Rgb([(x % 256) as u8, (y % 256) as u8, ((x * y) % 256) as u8]));
    image.save(path).unwrap();
}

pub fn recipe(steps: &[(&str, serde_json::Value)]) -> Recipe {
    Recipe { id: "test".into(), name: "Test".into(), steps: steps.iter().map(|(k, o)| Step::new(k, o.clone())).collect(), ..Default::default() }
}

pub fn go(recipe: &Recipe, files: &[PathBuf], into: Option<&Path>) -> Outcome {
    run(recipe, files, into, Arc::new(AtomicBool::new(false)), Arc::new(|_, _| {}))
}

pub fn listing(folder: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(folder).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    names
}

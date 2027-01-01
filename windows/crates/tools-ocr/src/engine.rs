//! The two recognizers behind one call, and the options that choose between them.
//!
//! * **Accurate** (default): PaddleOCR PP-OCRv5, downloaded once (about 40 MB). Reads small print,
//!   columns and mixed languages far better.
//! * **Windows**: the built-in engine. Nothing to download and faster, but it can drop whole lines.

use crate::bitmap::Bitmap;
use crate::ocr::{self, Recognized};
use crate::paddle::{self, Script};
use std::path::Path;
use toolshed_kit::{opt_str, Ctx, Field, Opts, Result};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Engine {
    Accurate(Script),
    Windows,
}

#[derive(Debug, Clone)]
pub struct Choice {
    pub engine: Engine,
    /// The Windows engine's language tag, or "auto".
    pub language: String,
}

impl Default for Choice {
    fn default() -> Self {
        Choice { engine: Engine::Accurate(Script::Auto), language: ocr::AUTO.into() }
    }
}

impl Choice {
    /// Reads the `engine`, `script` and `language` options; each is optional.
    pub fn from_opts(opts: &Opts) -> Choice {
        let language = match opt_str(opts, "language") {
            "" => ocr::AUTO.to_string(),
            tag => tag.to_string(),
        };
        let engine = if opt_str(opts, "engine") == "windows" {
            Engine::Windows
        } else {
            Engine::Accurate(Script::from_language(opt_str(opts, "script")))
        };
        Choice { engine, language }
    }

    /// Downloads the accurate engine's models if they're missing. Nothing to do for Windows'.
    pub fn prepare(&self, ctx: &Ctx) -> Result<()> {
        match self.engine {
            Engine::Accurate(script) => paddle::prepare(ctx, script),
            Engine::Windows => Ok(()),
        }
    }

    /// Reads a picture; word boxes are in its pixels. Call [`Choice::prepare`] first.
    pub fn read(&self, ctx: &Ctx, image: &Bitmap) -> Result<Recognized> {
        match self.engine {
            Engine::Accurate(script) => paddle::recognize(ctx, image, script),
            Engine::Windows => ocr::recognize_small(image, &self.language),
        }
    }

    pub fn read_file(&self, ctx: &Ctx, path: &Path) -> Result<Recognized> {
        self.read(ctx, &ocr::load_image(path)?)
    }
}

/// The option fields every text-recognition tool shows.
pub fn fields() -> Vec<Field> {
    let installed = ocr::language_choices();
    let installed: Vec<(&str, &str)> = installed.iter().map(|(v, l)| (v.as_str(), l.as_str())).collect();
    vec![
        Field::segmented("engine", "Recognition", &[("accurate", "Accurate"), ("windows", "Windows built-in")], "accurate")
            .help("Accurate uses PaddleOCR, downloaded once (about 41 MB) and run on this PC. Windows built-in needs no download but can miss lines."),
        Field::select(
            "script",
            "Language",
            &[("auto", "Automatic"), ("en", "English and other Latin-script"), ("zh-Hans", "Chinese and Japanese"), ("ko", "Korean"), ("ru", "Russian and Ukrainian")],
            "auto",
        )
        .when("engine", &["accurate"]),
        Field::select("language", "Language", &installed, ocr::AUTO).when("engine", &["windows"]),
    ]
}

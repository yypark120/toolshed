//! Web Page to PDF and Markdown to PDF.
//!
//! Web Page to PDF is a custom page with one action:
//! * `save` `{ link, paginate, folder? }` → `{ path, title }`. `paginate` on: Letter-size pages;
//!   off: one long page. `folder` defaults to Downloads. Reports progress; cancellable.

use crate::edge::{self, Print};
use crate::office::file_url;
use std::path::{Path, PathBuf};
use std::time::Duration;
use toolshed_kit::{bail, err, json, opt_bool, opt_str, paths, Ctx, CustomUi, Field, FilesUi, Opts, Result, Ui, Value};

pub fn web_ui() -> Ui {
    CustomUi::new("webpage-to-pdf").ui()
}

/// The link as typed, made into an address: "example.com/a" gets "https://".
pub fn address(link: &str) -> Result<String> {
    let text = link.trim();
    if text.is_empty() {
        bail!("That isn't a valid link.");
    }
    let text = if text.contains("://") { text.to_string() } else { format!("https://{text}") };
    let lower = text.to_ascii_lowercase();
    let known = ["https://", "http://", "file://"].iter().any(|s| lower.starts_with(s) && text.len() > s.len());
    if !known || text.chars().any(|c| c.is_whitespace() || c.is_control()) {
        bail!("That isn't a valid link.");
    }
    Ok(text)
}

/// A page title as a file name.
pub fn file_name(title: &str) -> String {
    let safe: String = title
        .chars()
        .map(|c| match c {
            '/' | '\\' => '-',
            ':' | '<' | '>' | '"' | '|' | '?' | '*' => ' ',
            c if c.is_control() => ' ',
            c => c,
        })
        .take(120)
        .collect();
    let safe = safe.trim().trim_end_matches(['.', ' ']).to_string();
    let base = safe.split('.').next().unwrap_or("").trim_end().to_ascii_uppercase();
    let device = matches!(base.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (base.len() == 4 && (base.starts_with("COM") || base.starts_with("LPT")) && base.ends_with(|c: char| c.is_ascii_digit()));
    if safe.is_empty() {
        "Web Page".into()
    } else if device {
        format!("_{safe}")
    } else {
        safe
    }
}

/// Loads the page and saves it into `folder`, named after its title.
pub fn save_page(ctx: &Ctx, link: &str, paginate: bool, folder: &Path) -> Result<(PathBuf, String)> {
    let url = address(link)?;
    let printed = edge::print(ctx, &Print { url, paginate, scripts: true, styled_for_print: false, settle: Duration::from_millis(1500) })?;
    ctx.check()?;
    std::fs::create_dir_all(folder).map_err(|e| err!("Couldn't use that folder: {e}"))?;
    let out = paths::named(&file_name(&printed.title), folder, "pdf");
    std::fs::write(&out, &printed.pdf).map_err(|e| err!("Couldn't save the PDF: {e}"))?;
    Ok((out, printed.title))
}

pub fn call(ctx: &Ctx, action: &str, args: &Value) -> Result<Value> {
    if action != "save" {
        bail!("Web Page to PDF has no action called {action}.");
    }
    let link = args.get("link").and_then(Value::as_str).unwrap_or("");
    let paginate = args.get("paginate").is_none() || opt_bool(args, "paginate");
    let folder = args.get("folder").and_then(Value::as_str).filter(|f| !f.is_empty()).map(PathBuf::from).unwrap_or_else(|| paths::user_folder("Downloads"));
    let (path, title) = save_page(ctx, link, paginate, &folder)?;
    Ok(json!({ "path": path.to_string_lossy(), "title": title }))
}

pub fn markdown_ui() -> Ui {
    FilesUi::new(&["md", "markdown", "txt", "text"], "Make PDF")
        .options(vec![Field::segmented("style", "Style", &[("Clean", "Clean"), ("Serif", "Serif"), ("GitHub", "GitHub")], "Clean")])
        .ui()
}

/// UTF-8, or UTF-16 when the file says so (PowerShell 5.1 writes that).
fn read_text(path: &Path) -> Result<String> {
    let bytes = std::fs::read(path).map_err(|e| err!("Couldn't read {}: {e}", paths::name(path)))?;
    let wide = |rest: &[u8], big: bool| {
        let units: Vec<u16> = rest.chunks_exact(2).map(|c| if big { u16::from_be_bytes([c[0], c[1]]) } else { u16::from_le_bytes([c[0], c[1]]) }).collect();
        String::from_utf16(&units).ok()
    };
    let text = match bytes.as_slice() {
        [0xef, 0xbb, 0xbf, rest @ ..] => std::str::from_utf8(rest).ok().map(str::to_string),
        [0xff, 0xfe, rest @ ..] => wide(rest, false),
        [0xfe, 0xff, rest @ ..] => wide(rest, true),
        _ => String::from_utf8(bytes).ok(),
    };
    text.ok_or_else(|| err!("{} isn't a UTF-8 text file.", paths::name(path)))
}

pub fn markdown_each(ctx: &Ctx, input: &Path, opts: &Opts) -> Result<PathBuf> {
    let markdown = read_text(input)?;
    let title = input.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    // Relative pictures are found beside the Markdown file.
    let folder = input.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let folder = std::path::absolute(folder)?;
    let base = format!("{}/", file_url(&folder).trim_end_matches('/'));
    let html = crate::markdown::html(&markdown, &title, opt_str(opts, "style"), Some(&base));

    let work = paths::temp_dir()?;
    let page = work.join("page.html");
    let result = (|| {
        std::fs::write(&page, html)?;
        let printed = edge::print(
            ctx,
            &Print { url: file_url(&page), paginate: true, scripts: false, styled_for_print: true, settle: Duration::from_millis(300) },
        )?;
        ctx.check()?;
        let out = paths::beside(input, "", Some("pdf"));
        std::fs::write(&out, &printed.pdf).map_err(|e| err!("Couldn't save the PDF: {e}"))?;
        Ok(out)
    })();
    let _ = std::fs::remove_dir_all(&work);
    result
}

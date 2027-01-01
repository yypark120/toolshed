//! Fill & Flatten Forms.

use super::viewer;
use crate::forms::{self, Field};
use crate::pdf;
use crate::render::Renderer;
use lopdf::{Document, Object, ObjectId};
use std::collections::HashSet;
use std::path::Path;
use toolshed_kit::{bail, json, paths, CustomUi, Ctx, Result, ToolDef, Ui, Value};

pub fn def() -> ToolDef {
    ToolDef::new("fill-forms", ui).call(call)
}

fn ui() -> Ui {
    CustomUi::new("fill-forms").accepts(&["pdf"]).ui()
}

fn describe(f: &Field) -> Value {
    let value = match f.kind {
        forms::Kind::Checkbox => json!(!f.value.is_empty() && f.value != "Off"),
        forms::Kind::Choice if f.multi_select() => json!(f.value.lines().collect::<Vec<_>>()),
        forms::Kind::Radio if f.value == "Off" => json!(""),
        _ => json!(f.value),
    };
    json!({
        "name": f.name,
        "type": f.kind.name(),
        "value": value,
        "options": f.options.iter().map(|(v, l)| json!({ "value": v, "label": l })).collect::<Vec<_>>(),
        "multiline": f.multiline(),
        "multiple": f.multi_select(),
        "readonly": f.read_only(),
        "max_length": f.max_len,
        "widgets": f.widgets.iter().map(|w| json!({ "page": w.page, "rect": w.rect, "on": w.on })).collect::<Vec<_>>(),
    })
}

fn values(args: &Value) -> serde_json::Map<String, Value> {
    args.get("values").and_then(Value::as_object).cloned().unwrap_or_default()
}

/// A copy in memory with the values filled in, without its form widgets if `hide` (the view then
/// draws live controls in their places).
fn preview(path: &Path, args: &Value, hide: bool) -> Result<Renderer> {
    let mut doc = pdf::open(path)?;
    let values = values(args);
    if values.is_empty() {
        forms::draw_appearances(&mut doc, |_| false)?;
    } else {
        forms::fill(&mut doc, &values)?;
    }
    if hide {
        remove_editable_widgets(&mut doc);
    }
    let mut bytes = Vec::new();
    doc.save_to(&mut bytes)?;
    Renderer::open_bytes(&bytes)
}

/// Takes out the widgets the view puts its own controls over. Signatures, buttons and read-only
/// fields stay in the picture.
fn remove_editable_widgets(doc: &mut Document) {
    forms::indirect_annotations(doc);
    let editable: HashSet<ObjectId> = forms::fields(doc)
        .into_iter()
        .filter(|f| !f.read_only() && !matches!(f.kind, forms::Kind::Button | forms::Kind::Signature))
        .flat_map(|f| f.widgets.into_iter().map(|w| w.id))
        .collect();
    let pages: Vec<_> = doc.get_pages().into_values().collect();
    for page in pages {
        let left: Vec<Object> = forms::annotations(doc, page).into_iter().filter(|a| !editable.contains(a)).map(Object::Reference).collect();
        if let Ok(node) = doc.get_dictionary_mut(page) {
            node.set("Annots", left);
        }
    }
}

/// Writes a filled copy, flattened if asked.
pub fn save(input: &Path, values: &serde_json::Map<String, Value>, flatten: bool) -> Result<std::path::PathBuf> {
    let mut doc = pdf::open(input)?;
    forms::fill(&mut doc, values)?;
    if flatten {
        forms::flatten(&mut doc)?;
    }
    let out = paths::beside(input, if flatten { " flattened" } else { " filled" }, None);
    pdf::save(&mut doc, &out)?;
    Ok(out)
}

fn call(_: &Ctx, action: &str, args: &Value) -> Result<Value> {
    let path = viewer::input(args)?;
    match action {
        "open" => {
            let mut doc = pdf::open(&path)?;
            forms::indirect_annotations(&mut doc);
            let fields: Vec<Value> = forms::fields(&doc).iter().map(describe).collect();
            Ok(json!({ "pages": viewer::pages(&path)?, "fields": fields }))
        }
        "render_page" => {
            let hide = args.get("hide_fields").and_then(Value::as_bool).unwrap_or(false);
            viewer::render(&preview(&path, args, hide)?, args)
        }
        "save" => {
            let flatten = args.get("flatten").and_then(Value::as_bool).unwrap_or(false);
            let out = save(&path, &values(args), flatten)?;
            Ok(json!({ "path": out.to_string_lossy() }))
        }
        other => bail!("Unknown action “{other}”."),
    }
}

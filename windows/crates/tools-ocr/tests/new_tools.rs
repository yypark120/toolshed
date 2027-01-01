//! PDF to CSV and Compare PDFs, run through their registered `ToolDef`s on PDFs made here.

mod common;

use common::scratch;
use lopdf::{dictionary, Document, Object, Stream};
use std::path::{Path, PathBuf};
use toolshed_kit::{json, Ctx, ToolDef, Value};

fn tool(id: &str) -> ToolDef {
    toolshed_tools_ocr::tools().into_iter().find(|t| t.id == id).unwrap_or_else(|| panic!("no tool {id}"))
}

/// A letter-size PDF with one content stream per page; `/F` is Helvetica.
fn pdf(path: &Path, pages: &[String]) {
    let mut doc = Document::with_version("1.5");
    let tree = doc.new_object_id();
    let font = doc.add_object(dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica", "Encoding" => "WinAnsiEncoding" });
    let kids: Vec<Object> = pages
        .iter()
        .map(|content| {
            let content = doc.add_object(Stream::new(dictionary! {}, content.clone().into_bytes()));
            doc.add_object(dictionary! {
                "Type" => "Page", "Parent" => tree, "Contents" => content,
                "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
                "Resources" => dictionary! { "Font" => dictionary! { "F" => font } },
            })
            .into()
        })
        .collect();
    let count = kids.len() as i64;
    doc.objects.insert(tree, Object::Dictionary(dictionary! { "Type" => "Pages", "Kids" => kids, "Count" => count }));
    let catalog = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => tree });
    doc.trailer.set("Root", catalog);
    doc.save(path).unwrap();
}

fn text(x: f64, y: f64, value: &str) -> String {
    format!("BT /F 11 Tf {x} {y} Td ({value}) Tj ET\n")
}

fn line(x0: f64, y0: f64, x1: f64, y1: f64) -> String {
    format!("0.75 w {x0} {y0} m {x1} {y1} l S\n")
}

fn rows(x: &[f64], top: f64, step: f64, cells: &[&[&str]]) -> String {
    let mut out = String::new();
    for (r, row) in cells.iter().enumerate() {
        for (c, value) in row.iter().enumerate() {
            if !value.is_empty() {
                out.push_str(&text(x[c], top - r as f64 * step, value));
            }
        }
    }
    out
}

fn csv_of(file: &Path) -> Result<(PathBuf, String), String> {
    let run = tool("pdf-to-csv").each.unwrap();
    let out = run(&Ctx::silent(), file, &json!({})).map_err(|e| e.message)?;
    let text = std::fs::read_to_string(&out).unwrap();
    Ok((out, text))
}

#[test]
fn csv_from_a_ruled_and_an_unruled_table() {
    let dir = scratch("csv");
    // Ruled, with an empty cell, a formula, a comma and a quote.
    let mut first = text(72.0, 740.0, "Sales by region, which is not part of any table.");
    first.push_str(&rows(&[78.0, 198.0, 318.0], 700.0, 20.0, &[&["Region", "Q1", "Note"], &["North", "1,200", "=A1"], &["South, East", "", "Said \"fine\""]]));
    for y in [714.0, 694.0, 674.0, 654.0] {
        first.push_str(&line(72.0, y, 432.0, y));
    }
    for x in [72.0, 192.0, 312.0, 432.0] {
        first.push_str(&line(x, 654.0, x, 714.0));
    }
    // No lines at all, numbers that are negative.
    let second = rows(&[72.0, 250.0, 420.0], 700.0, 18.0, &[&["Date", "Description", "Amount"], &["01/02", "Deposit", "500.00"], &["01/05", "Coffee", "-4.75"]]);
    let file = dir.join("tables.pdf");
    pdf(&file, &[first, second]);

    let (out, csv) = csv_of(&file).unwrap();
    assert_eq!(out.file_name().unwrap(), "tables.csv");
    assert_eq!(
        csv,
        "\u{FEFF}Region,Q1,Note\r\nNorth,\"1,200\",'=A1\r\n\"South, East\",,\"Said \"\"fine\"\"\"\r\n\r\nDate,Description,Amount\r\n01/02,Deposit,500.00\r\n01/05,Coffee,-4.75\r\n"
    );
    // A second run doesn't overwrite the first.
    assert_eq!(csv_of(&file).unwrap().0.file_name().unwrap(), "tables 2.csv");
}

#[test]
fn csv_says_when_there_are_no_tables() {
    let dir = scratch("csv-none");
    let file = dir.join("letter.pdf");
    pdf(&file, &[rows(&[72.0], 700.0, 14.0, &[&["Dear reader, this is an ordinary letter."], &["It has two lines and no table in it."]])]);
    assert_eq!(csv_of(&file).unwrap_err(), "No tables were found.");
    assert!(!dir.join("letter.csv").exists());
}

fn compare(old: &Path, new: &Path) -> Result<Value, String> {
    (tool("compare-pdfs").call.unwrap())(&Ctx::silent(), "compare", &json!({ "old": old, "new": new })).map_err(|e| e.message)
}

#[test]
fn compare_finds_changed_and_added_pages() {
    let dir = scratch("compare");
    let same = text(72.0, 700.0, "This page does not change.");
    let old = dir.join("old.pdf");
    let new = dir.join("new.pdf");
    pdf(&old, &[same.clone(), text(72.0, 700.0, "The total is 980.")]);
    pdf(&new, &[same.clone(), text(72.0, 700.0, "The total is 930."), same]);
    let found = compare(&old, &new).unwrap();
    let pages = found["pages"].as_array().unwrap();
    let changed: Vec<bool> = pages.iter().map(|p| p["changed"].as_bool().unwrap()).collect();
    assert_eq!(changed, [false, true, true]);
    assert!(pages[2]["old"].is_null() && pages[2]["new"].is_string());

    // The changed page is tinted on the newer picture only.
    let reddish = |key: &str| {
        let png = std::fs::read(pages[1][key].as_str().unwrap()).unwrap();
        let image = toolshed_tools_ocr::bitmap::Bitmap::from_png(&png).unwrap();
        image.data.chunks_exact(4).filter(|p| p[2] > 240 && p[1] < 200 && p[0] < 200).count()
    };
    assert_eq!(reddish("old"), 0);
    assert!(reddish("new") > 20);
}

#[test]
fn compare_refuses_very_long_files() {
    let dir = scratch("compare-long");
    let file = dir.join("long.pdf");
    pdf(&file, &vec![String::new(); 301]);
    assert_eq!(compare(&file, &file).unwrap_err(), "These are too long to compare (over 300 pages).");
}

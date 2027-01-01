//! Developer tools: formatters, encoders, generators, converters, the diff and regex testers and
//! the coordinate picker. Every function here is plain text or bytes in, text out; none of it
//! touches the window.

pub mod chars;
pub mod color;
pub mod contrast;
pub mod coords;
pub mod csv;
pub mod diff;
pub mod encode;
pub mod generate;
pub mod hash;
pub mod json;
pub mod jwt;
pub mod links;
pub mod regex;
pub mod time;
pub mod unicode;
pub mod units;

use toolshed_kit::ToolDef;

/// Every tool this crate implements, by catalog id.
pub fn tools() -> Vec<ToolDef> {
    vec![
        ToolDef::new("json-formatter", json::ui).text(json::run),
        ToolDef::new("base64", encode::base64_ui).text(encode::base64_run),
        ToolDef::new("hash-generator", hash::ui).text(hash::run).inspect(hash::inspect).call(hash::call),
        ToolDef::new("uuid-generator", generate::uuid_ui).text(generate::uuid_run),
        ToolDef::new("jwt-decoder", jwt::ui).text(jwt::run),
        ToolDef::new("timestamp-converter", time::ui).text(time::run),
        ToolDef::new("diff-checker", diff::ui).call(diff::call),
        ToolDef::new("regex-tester", regex::ui).text(regex::run),
        ToolDef::new("clean-links", links::ui).text(links::run),
        ToolDef::new("coordinate-picker", coords::ui).call(coords::call),
        ToolDef::new("unicode-inspector", unicode::ui).text(unicode::run),
        ToolDef::new("lorem-ipsum", generate::lorem_ui).text(generate::lorem_run),
        ToolDef::new("password-generator", generate::password_ui).text(generate::password_run),
        ToolDef::new("csv-json", csv::ui).text(csv::run),
        ToolDef::new("color-converter", color::ui).text(color::run),
        ToolDef::new("unit-converter", units::ui).text(units::run).call(units::call),
        ToolDef::new("color-contrast", contrast::ui).text(contrast::run),
        ToolDef::new("url-encode", encode::url_ui).text(encode::url_run),
    ]
}

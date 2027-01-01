//! `toolshed`: Toolshed's tools from a terminal, and its MCP server (`toolshed --mcp`).
//!
//! The named commands are the Mac app's MCP actions with the same names and options (CLI.swift,
//! MCPServer.swift), so an agent set up for one works with the other. `toolshed run <tool>` goes
//! further and runs any file or text tool with the options its page shows.
//!
//! File tools write new files next to the originals and never overwrite or delete. Results go to
//! stdout and errors to stderr; the exit status is 1 if any file failed and 2 for a usage mistake.

mod actions;
mod mcp;

use actions::{Action, Kind, Line};
use serde_json::{json, Map, Value};
use std::path::PathBuf;
use toolshed_kit::{FieldKind, Ui};
use toolshed_registry as registry;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    std::process::exit(match args.first().map(String::as_str) {
        Some("--mcp") => mcp::serve(),
        Some("--version" | "-V") => {
            println!("toolshed {}", env!("CARGO_PKG_VERSION"));
            0
        }
        None | Some("--help" | "-h" | "help") => {
            println!("{}", overview());
            0
        }
        Some("tools") => list_tools(args.get(1).map(String::as_str)),
        Some("run") => run_generic(&args[1..]),
        Some("get") => get_package(args.get(1).map(String::as_str)),
        Some(command) => run_named(command, &args[1..]),
    });
}

/// `toolshed get ffmpeg`: the download the app's Setup page does, from a terminal.
fn get_package(id: Option<&str>) -> i32 {
    use std::io::Write;
    use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
    let Some(id) = id.filter(|id| toolshed_kit::get::download_size(id).is_some()) else {
        complain("Usage: toolshed get ffmpeg\n\nDownloads FFmpeg (100 MB, GPL version 3, built by gyan.dev) into %APPDATA%\\Toolshed\\bin.");
        return 2;
    };
    if let Some(found) = toolshed_kit::pkg::find(id) {
        println!("Already installed: {}", found.display());
        return 0;
    }
    let shown = AtomicI64::new(-1);
    let ctx = toolshed_kit::Ctx::new(
        move |f| {
            let percent = (f * 100.0) as i64;
            if shown.swap(percent, Ordering::Relaxed) != percent {
                eprint!("\r{percent:>3}%");
                let _ = std::io::stderr().flush();
            }
        },
        |_, _| {},
        std::sync::Arc::new(AtomicBool::new(false)),
        Vec::new(),
    );
    let result = toolshed_kit::get::download(&ctx, id);
    eprintln!();
    match result {
        Ok(path) => {
            println!("{}", path.display());
            0
        }
        Err(e) => {
            complain(&e.message);
            1
        }
    }
}

fn complain(text: &str) {
    eprintln!("{text}");
}

fn hyphenated(name: &str) -> String {
    name.replace('_', "-")
}

fn print_lines(lines: &[Line]) -> i32 {
    for line in lines {
        if line.failed {
            complain(&line.text);
        } else {
            println!("{}", line.text);
        }
    }
    i32::from(lines.iter().any(|l| l.failed))
}

/// Relative paths are against the current directory; `~` is the user's folder.
fn full_path(word: &str) -> String {
    let expanded = match word.strip_prefix("~/").or_else(|| word.strip_prefix("~\\")) {
        Some(rest) => std::env::var_os("USERPROFILE").map(|home| PathBuf::from(home).join(rest)).unwrap_or_else(|| PathBuf::from(word)),
        None => PathBuf::from(word),
    };
    std::path::absolute(&expanded).unwrap_or(expanded).to_string_lossy().into_owned()
}

// MARK: The named commands

fn run_named(command: &str, rest: &[String]) -> i32 {
    let Some(action) = actions::ACTIONS.iter().find(|a| hyphenated(a.name) == command) else {
        complain(&format!("Unknown command “{command}”. Run “toolshed --help” for the list."));
        return 2;
    };
    if rest.iter().take_while(|w| *w != "--").any(|w| w == "--help" || w == "-h") {
        println!("{}", action_help(action));
        return 0;
    }
    let parsed = match parse_named(rest, action) {
        Ok(parsed) => parsed,
        Err(message) => {
            complain(&format!("{message}\nRun “toolshed {command} --help” for usage."));
            return 2;
        }
    };
    match (action.run)(&parsed) {
        Ok(lines) => print_lines(&lines),
        Err(message) => {
            complain(&message);
            1
        }
    }
}

/// The command line as the arguments an MCP client would send.
fn parse_named(words: &[String], action: &Action) -> Result<Map<String, Value>, String> {
    let mut values = Map::new();
    let mut files = Vec::new();
    let mut options_done = false;
    let mut rest = words.iter();
    while let Some(word) = rest.next() {
        if options_done || !word.starts_with('-') || word == "-" {
            files.push(word.clone());
        } else if word == "--" {
            options_done = true;
        } else {
            let (option, inline) = match word.split_once('=') {
                Some((option, value)) => (option, Some(value.to_string())),
                None => (word.as_str(), None),
            };
            let Some(param) = action.params.iter().find(|p| format!("--{}", hyphenated(p.key)) == option) else {
                return Err(format!("Unknown option “{option}”."));
            };
            if values.contains_key(param.key) {
                return Err(format!("“{option}” is given twice."));
            }
            let Some(value) = inline.or_else(|| rest.next().cloned()) else { return Err(format!("“{option}” needs a value.")) };
            values.insert(param.key.into(), typed(&param.kind, option, &value)?);
        }
    }
    if !action.paths {
        if let Some(extra) = files.first() {
            return Err(format!("Unexpected “{extra}”."));
        }
    } else if files.is_empty() {
        return Err("Give at least one file.".into());
    } else {
        values.insert("paths".into(), json!(files.iter().map(|f| full_path(f)).collect::<Vec<_>>()));
    }
    for param in action.params.iter().filter(|p| p.required) {
        if !values.contains_key(param.key) {
            return Err(format!("Missing “--{}”.", hyphenated(param.key)));
        }
    }
    Ok(values)
}

fn typed(kind: &Kind, option: &str, value: &str) -> Result<Value, String> {
    match kind {
        Kind::Number => match value.parse::<f64>() {
            Ok(number) if number.is_finite() => Ok(json!(number)),
            _ => Err(format!("“{option}” needs a number, not “{value}”.")),
        },
        Kind::Choice(choices) => match choices.iter().find(|c| **c == value.to_lowercase()) {
            Some(choice) => Ok(json!(choice)),
            None => Err(format!("“{option}” must be one of: {}.", choices.join(", "))),
        },
        Kind::Text => Ok(json!(value)),
    }
}

/// An action's description, with other commands named the way they're typed here.
fn described(action: &Action) -> String {
    actions::ACTIONS.iter().fold(action.description.to_string(), |text, other| text.replace(other.name, &hyphenated(other.name)))
}

fn overview() -> String {
    let width = actions::ACTIONS.iter().map(|a| a.name.len()).max().unwrap_or(0) + 2;
    let mut out = String::from("Usage: toolshed <command> [--option value] files…\n\nCommands:\n");
    for action in actions::ACTIONS {
        out += &format!("  {:<width$}{}\n", hyphenated(action.name), described(action));
    }
    out += &format!("  {:<width$}{}\n", "tools [words]", "List every tool, or the ones matching some words.");
    out += &format!("  {:<width$}{}\n", "run <tool>", "Run any file or text tool by its id, with the options its page has.");
    out += &format!("  {:<width$}{}\n", "get ffmpeg", "Download FFmpeg, which the video and audio tools run (100 MB).");
    out += "\n“toolshed <command> --help” lists a command's options. “toolshed --mcp” runs the MCP server.";
    out
}

fn action_help(action: &Action) -> String {
    let mut usage = format!("Usage: toolshed {}", hyphenated(action.name));
    let mut lines = Vec::new();
    for param in action.params {
        let value = match &param.kind {
            Kind::Choice(choices) => choices.join("|"),
            Kind::Number => "number".into(),
            Kind::Text => "text".into(),
        };
        let option = format!("--{} <{value}>", hyphenated(param.key));
        usage += &if param.required { format!(" {option}") } else { format!(" [{option}]") };
        lines.push(format!("  {option}  {}{}", param.description, if param.required { " (required)" } else { "" }));
    }
    if action.paths {
        usage += " files…";
    }
    let mut out = format!("{usage}\n\n{}", described(action));
    if !lines.is_empty() {
        out += &format!("\n\nOptions:\n{}", lines.join("\n"));
    }
    out
}

// MARK: Every tool

fn list_tools(query: Option<&str>) -> i32 {
    let catalog = registry::catalog();
    let tools: Vec<toolshed_core::Tool> = match query {
        Some(query) if !query.is_empty() => registry::engine().search(query, &[], 20).into_iter().map(|r| r.tool).collect(),
        _ => catalog.tools.clone(),
    };
    if tools.is_empty() {
        println!("No matching tool.");
        return 0;
    }
    let width = tools.iter().map(|t| t.id.len()).max().unwrap_or(0) + 2;
    for tool in tools {
        let kind = match registry::find(&tool.id).map(|def| (def.ui)()) {
            Some(Ui::Files(_)) => "files",
            Some(Ui::Text(_)) => "text",
            Some(Ui::Custom(_)) => "app",
            None => "-",
        };
        println!("{:<width$}{:<7}{}. {}", tool.id, kind, tool.name, tool.summary);
    }
    println!("\n“files” and “text” tools run here with “toolshed run <tool>”; “app” tools open in the app (“toolshed open-tool --id <tool>”).");
    0
}

fn run_generic(rest: &[String]) -> i32 {
    let Some(id) = rest.first().filter(|w| !w.starts_with('-')) else {
        println!("Usage: toolshed run <tool> [--option value] files…\n\n“toolshed tools” lists the tools. “toolshed run <tool> --help” lists a tool's options.\nA text tool reads its input from --text, or from standard input.");
        return if rest.is_empty() { 2 } else { 0 };
    };
    let Some(def) = registry::find(id) else {
        complain(&format!("No tool “{id}” runs here. “toolshed tools” lists them."));
        return 2;
    };
    let ui = (def.ui)();
    let words = &rest[1..];
    if words.iter().take_while(|w| *w != "--").any(|w| w == "--help" || w == "-h") {
        println!("{}", actions::describe_tool(id, &ui));
        return 0;
    }
    if matches!(ui, Ui::Custom(_)) {
        complain(&format!("“{id}” has its own page and runs in the app: toolshed open-tool --id {id}"));
        return 2;
    }
    // Options are the page's fields: --kebab-case value. A toggle may stand alone (--flag).
    let mut opts = Map::new();
    let mut files = Vec::new();
    let mut text: Option<String> = None;
    let mut options_done = false;
    let mut rest = words.iter().peekable();
    while let Some(word) = rest.next() {
        if options_done || !word.starts_with('-') || word == "-" {
            files.push(PathBuf::from(full_path(word)));
            continue;
        }
        if word == "--" {
            options_done = true;
            continue;
        }
        let (option, inline) = match word.split_once('=') {
            Some((option, value)) => (option, Some(value.to_string())),
            None => (word.as_str(), None),
        };
        if option == "--text" && matches!(ui, Ui::Text(_)) {
            match inline.or_else(|| rest.next().cloned()) {
                Some(value) => text = Some(value),
                None => {
                    complain("“--text” needs a value.");
                    return 2;
                }
            }
            continue;
        }
        let Some(field) = ui.options().iter().find(|f| !f.id.is_empty() && format!("--{}", hyphenated(&f.id)) == option) else {
            complain(&format!("Unknown option “{option}”. Run “toolshed run {id} --help” for the list."));
            return 2;
        };
        let value = if matches!(field.kind, FieldKind::Toggle { .. }) {
            // `--flag`, `--flag=false`, or `--flag off`.
            let word = inline.or_else(|| rest.next_if(|next| matches!(next.as_str(), "true" | "false" | "on" | "off" | "yes" | "no")).cloned());
            json!(!matches!(word.as_deref(), Some("false" | "off" | "no")))
        } else {
            match inline.or_else(|| rest.next().cloned()) {
                Some(value) => match actions::field_value(field, &value) {
                    Ok(value) => value,
                    Err(message) => {
                        complain(&message);
                        return 2;
                    }
                },
                None => {
                    complain(&format!("“{option}” needs a value."));
                    return 2;
                }
            }
        };
        opts.insert(field.id.clone(), value);
    }
    let result = match &ui {
        Ui::Text(page) => {
            if let Some(extra) = files.first() {
                complain(&format!("Unexpected “{}”. A text tool reads --text or standard input.", extra.display()));
                return 2;
            }
            let input = match text {
                Some(text) => text,
                None if page.generator => String::new(),
                None => {
                    let mut input = String::new();
                    if std::io::Read::read_to_string(&mut std::io::stdin(), &mut input).is_err() {
                        complain("Standard input isn't text.");
                        return 1;
                    }
                    input
                }
            };
            actions::run_text(id, &Value::Object(opts), &input)
        }
        _ => {
            if files.is_empty() {
                complain("Give at least one file.");
                return 2;
            }
            actions::run_files(id, Value::Object(opts), &files, None)
        }
    };
    match result {
        Ok(lines) => print_lines(&lines),
        Err(message) => {
            complain(&message);
            1
        }
    }
}

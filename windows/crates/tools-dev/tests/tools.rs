//! The Windows counterpart of the developer-tool checks in the Mac app's Tests/ToolChecks, plus
//! a run of every tool with default and changed options.

use std::path::PathBuf;
use toolshed_kit::{json, Ctx, Opts, TextOut, Ui, Value};
use toolshed_tools_dev::color::{verdict, Rgba};
use toolshed_tools_dev::diff::{changed_lines, diff, Line};
use toolshed_tools_dev::encode::{base64_convert, url_convert, url_parts, url_parts_of, UrlMode};
use toolshed_tools_dev::{chars, coords, csv, generate, hash, json as jsonf, jwt, links, regex, time, unicode};

/// Runs a text tool the way the page does: defaults first, then the changes.
fn run(id: &str, input: &str, changes: Value) -> TextOut {
    let tool = toolshed_tools_dev::tools().into_iter().find(|t| t.id == id).unwrap_or_else(|| panic!("no tool {id}"));
    let mut opts: Opts = (tool.ui)().default_opts();
    for (k, v) in changes.as_object().cloned().unwrap_or_default() {
        opts[k] = v;
    }
    (tool.text.expect("a text tool"))(input, &opts)
}

fn call(id: &str, action: &str, args: Value) -> toolshed_kit::Result<Value> {
    let tool = toolshed_tools_dev::tools().into_iter().find(|t| t.id == id).unwrap();
    (tool.call.expect("a custom tool"))(&Ctx::silent(), action, &args)
}

fn row<'a>(out: &'a TextOut, label: &str) -> &'a str {
    out.rows.iter().find(|r| r.label == label).map(|r| r.value.as_str()).unwrap_or_else(|| panic!("no row {label}: {out:?}"))
}

fn scratch(name: &str) -> PathBuf {
    let dir = toolshed_kit::paths::temp_dir().unwrap();
    dir.join(name)
}

#[test]
fn every_id_is_registered_once() {
    let mut ids: Vec<&str> = toolshed_tools_dev::tools().iter().map(|t| t.id).collect();
    ids.sort_unstable();
    let mut want = [
        "json-formatter", "base64", "hash-generator", "uuid-generator", "jwt-decoder", "timestamp-converter", "diff-checker",
        "regex-tester", "clean-links", "coordinate-picker", "unicode-inspector", "lorem-ipsum", "password-generator", "csv-json",
        "color-converter", "color-contrast", "unit-converter", "url-encode",
    ];
    want.sort_unstable();
    assert_eq!(ids, want);
}

/// Text tools run on every keystroke, so odd input must never panic.
#[test]
fn odd_input_never_panics() {
    let long = "a".repeat(100_000);
    let deep = "[".repeat(100_000);
    let inputs = [
        "", " ", "\n\n", "\0", "%", "%%%", "{", "}", "\"", "\\", "'", "1e999", "-1e999", "nan", "inf", "9999999999999999999999",
        "eyJ.eyJ.x", "a.b.c", "#", "rgb(", "oklch(", "color(", "Color.FromArgb(1,2)", "http://", "https://?", "://", "é€👩‍👩‍👧",
        "\u{202E}\u{FEFF}", "{\"a\":\"\\ud800\"}", "[\"\\", "0x", "+", ".", "-", "/*", "//", "a,\"b", "\"\"\"", long.as_str(), deep.as_str(),
    ];
    for tool in toolshed_tools_dev::tools() {
        let Some(text) = tool.text else { continue };
        let opts = (tool.ui)().default_opts();
        for input in inputs {
            text(input, &opts);
        }
        for input in inputs {
            // Every option switched, and junk where a number or choice is expected.
            text(input, &json!({ "mode": "decode", "direction": "decode", "version": "v7", "count": "junk", "length": -5, "words": 1e30,
                "paragraphs": -1, "pattern": "(", "replacement": "$99", "verify": "x", "_nonce": -3 }));
        }
    }
}

// MARK: JSON

#[test]
fn json_formatter() {
    assert_eq!(jsonf::format("{ \"a\" : [1, 2] }", false, false).0, "{\"a\":[1,2]}");
    assert!(jsonf::format("{a:", true, false).1, "invalid is flagged");
    assert!(jsonf::format("{\"a\": NaN}", true, false).1 && jsonf::format("Infinity", true, false).1);
    assert_eq!(jsonf::format("{\"a\":0.1,\"b\":[2.5,-3]}", false, true).0, "{\"a\":0.1,\"b\":[2.5,-3]}");
    // The Mac's pretty layout.
    assert_eq!(jsonf::format("{\"b\":{},\"a\":[]}", true, false).0, "{\n  \"b\" : {\n\n  },\n  \"a\" : [\n\n  ]\n}");
    assert_eq!(jsonf::format("[1,{\"x\":\"a/b\\u0001é\"}]", true, false).0, "[\n  1,\n  {\n    \"x\" : \"a/b\\u0001é\"\n  }\n]");
    // Sorted keys compare numbers as numbers and ignore case, as on the Mac.
    assert_eq!(jsonf::format("{\"a10\":1,\"B\":2,\"a2\":3,\"a\":4}", false, true).0, "{\"a\":4,\"a2\":3,\"a10\":1,\"B\":2}");
    // JSON5 input, as the Mac accepts.
    assert_eq!(jsonf::format("// c\n{a:'x', b:.5, c:0x1F, d:[1,], /* e */}", false, false).0, "{\"a\":\"x\",\"b\":0.5,\"c\":31,\"d\":[1]}");
    assert_eq!(jsonf::format("[1.0, 2.50, 1e3, -0.0, 12345678901234567890123]", false, false).0, "[1,2.5,1000,-0,12345678901234567890123]");
    assert_eq!(jsonf::format("[1e300]", false, false).0, "[1e+300]");
    assert_eq!(jsonf::format("  ", true, false), (String::new(), false));
    assert!(jsonf::format("[1] x", true, false).0.contains("line 1"));
    assert!(jsonf::format(&"[".repeat(100_000), true, false).1);
    assert_eq!(run("json-formatter", "[1]", json!({ "mode": "minify" })).output, "[1]");
    assert_eq!(run("json-formatter", "[1]", json!({})).output, "[\n  1\n]");
}

// MARK: CSV

#[test]
fn csv_json() {
    let (out, error) = csv::csv_to_json("name,note,v\nAda,\"hi, there\",nan\nBob,\"say \"\"yo\"\"\",3");
    assert!(!error && out.contains("hi, there") && out.contains("\"nan\""), "{out}");
    assert_eq!(csv::json_to_csv("[{\"a\":1,\"b\":\"x,y\"}]").0, "a,b\n1,\"x,y\"");
    let typed = csv::csv_to_json("zip,phone,id,n,x\n02134,007,12345678901234567,-5,0.1").0;
    for part in ["\"02134\"", "\"007\"", "\"12345678901234567\"", "\"n\" : -5", "\"x\" : 0.1\n"] {
        // The Mac check looks for "x" : 0.1, — x is last but one in sorted order.
        if part == "\"x\" : 0.1\n" {
            assert!(typed.contains("\"x\" : 0.1,"), "{typed}");
        } else {
            assert!(typed.contains(part), "{typed}");
        }
    }
    assert_eq!(csv::json_to_csv("[{\"a\":true,\"b\":false,\"c\":1}]").0, "a,b,c\ntrue,false,1");
    assert_eq!(csv::json_to_csv("[{\"b\":null,\"a\":{\"u\":\"x/y\"}},{\"c\":2.5}]").0, "a,b,c\n\"{\"\"u\"\":\"\"x\\/y\"\"}\",,\n,,2.5");
    assert_eq!(csv::json_to_csv("[1]"), ("Expected an array of objects.".into(), true));
    assert_eq!(csv::json_to_csv("[]"), ("Expected an array of objects.".into(), true));
    assert_eq!(csv::json_to_csv("[{"), ("Invalid JSON.".into(), true));
    assert_eq!(csv::csv_to_json("a,b\r\n1,2\r\n").0, "[\n  {\n    \"a\" : 1,\n    \"b\" : 2\n  }\n]");
    assert_eq!(csv::csv_to_json("a,b").0, "[\n\n]");
    assert_eq!(csv::parse_csv("a,\"b\nc\",\"\""), vec![vec!["a".to_string(), "b\nc".into(), "".into()]]);
    let out = run("csv-json", "name,age\nAda,36", json!({}));
    assert_eq!(row(&out, "Converted"), "CSV → JSON");
    assert_eq!(run("csv-json", "{\"a\":1}", json!({})).output, "a\n1");
}

// MARK: Base64 and URLs

#[test]
fn base64_tool() {
    let encoded = base64_convert("héllo?", false, true).unwrap();
    assert_eq!(base64_convert(&encoded, true, true).as_deref(), Some("héllo?"));
    assert_eq!(run("base64", "hi?>", json!({})).output, "aGk/Pg==");
    assert_eq!(run("base64", "hi?>", json!({ "url_safe": true })).output, "aGk_Pg");
    assert_eq!(run("base64", " aGk_\nPg", json!({ "direction": "decode" })).output, "hi?>");
    assert_eq!(run("base64", "/w==", json!({ "direction": "decode" })).output, "(1 bytes of binary data)");
    let bad = run("base64", "a*b", json!({ "direction": "decode" }));
    assert!(bad.error && bad.output == "Not valid Base64");
    assert_eq!(base64_convert("", true, false).as_deref(), Some(""));
}

#[test]
fn url_tool() {
    assert_eq!(url_convert("a b&c/é", UrlMode::Encode, false).as_deref(), Some("a%20b%26c%2F%C3%A9"));
    assert_eq!(url_convert("https://x.com/a b?q=1 2", UrlMode::EncodeUrl, false).as_deref(), Some("https://x.com/a%20b?q=1%202"));
    assert_eq!(url_convert("a+b%20c", UrlMode::Decode, true).as_deref(), Some("a b c"));
    assert_eq!(url_convert("%zz", UrlMode::Decode, false), None);
    assert_eq!(url_convert("https://x.com/100% free%20", UrlMode::EncodeUrl, false).as_deref(), Some("https://x.com/100%25%20free%20"));
    let has = |rows: &[(String, String)], k: &str, v: &str| rows.iter().any(|(a, b)| a == k && b == v);
    let parts = url_parts("https://x.com:8080/p?a=1&b=two%20words#f");
    assert!(has(&parts, "Port", "8080") && has(&parts, "2. b", "two words") && has(&parts, "Fragment", "f"), "{parts:?}");
    let encoded = url_parts_of("https://x.com/?q=a%26b%3Dc+d", UrlMode::Decode, true);
    assert!(has(&encoded, "1. q", "a&b=c d"), "{encoded:?}");
    assert!(has(&url_parts_of("https%3A%2F%2Fx.com%2Fp", UrlMode::Decode, false), "Host", "x.com"));
    assert!(url_parts("mailto:a@b.com").is_empty() && url_parts("just words").is_empty());
    assert!(has(&url_parts("http://[::1]:80/"), "Host", "[::1]"));
    let out = run("url-encode", "a%20b+c", json!({ "mode": "decode", "plus_is_space": false }));
    assert_eq!(out.output, "a b+c");
    assert_eq!(run("url-encode", "a b", json!({})).output, "a%20b");
    assert!(run("url-encode", "%zz", json!({ "mode": "decode" })).error);
}

// MARK: Hashes

const ABC_SHA256: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

#[test]
fn hashes() {
    let list = hash::hashes(b"abc");
    assert_eq!(list[0].1, "900150983cd24fb0d6963f7d28e17f72");
    assert_eq!(list[1].1, "a9993e364706816aba3e25717850c26c9cd0d89d");
    assert_eq!(list[2].1, ABC_SHA256);
    assert!(list[3].1.starts_with("ddaf35a193617aba") && list[3].1.len() == 128);
    assert_eq!(hash::matching(&list, &format!("  {}  ", ABC_SHA256.to_uppercase())), Some("SHA-256"));
    assert_eq!(run("hash-generator", "abc", json!({ "verify": "nope" })).output, "No match");
    assert_eq!(row(&run("hash-generator", "abc", json!({})), "SHA-256"), ABC_SHA256);
}

#[test]
fn hashes_large_files_with_progress() {
    use std::sync::{Arc, Mutex};
    let path = scratch("big.bin");
    let data: Vec<u8> = (0..5_000_000u32).map(|i| (i * 31 % 251) as u8).collect();
    std::fs::write(&path, &data).unwrap();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let record = seen.clone();
    let ctx = Ctx::new(move |f| record.lock().unwrap().push(f), |_, _| {}, Default::default(), Vec::new());
    assert_eq!(hash::hash_file(&ctx, &path).unwrap(), hash::hashes(&data));
    let seen = seen.lock().unwrap();
    assert!(seen.len() >= 5 && seen.windows(2).all(|w| w[0] <= w[1]) && *seen.last().unwrap() == 1.0, "{seen:?}");

    let expected = hash::hashes(&data)[2].1.clone();
    let out = call("hash-generator", "file", json!({ "path": path.to_str().unwrap(), "verify": expected })).unwrap();
    assert_eq!(out["verify"]["text"], "Matches SHA-256");
    assert_eq!(out["name"], "big.bin");
    let again = call("hash-generator", "verify", json!({ "rows": out["rows"], "verify": "00" })).unwrap();
    assert_eq!(again["ok"], false);
    let text = call("hash-generator", "text", json!({ "text": "abc" })).unwrap();
    assert_eq!(text["rows"][2]["value"], ABC_SHA256);

    let cancel = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let cancelled = Ctx::new(|_| {}, |_, _| {}, cancel, Vec::new());
    assert!(hash::hash_file(&cancelled, &path).unwrap_err().cancelled);
    assert!(hash::hash_file(&Ctx::silent(), path.parent().unwrap()).is_err());
    assert!(hash::hash_file(&Ctx::silent(), &path.with_extension("missing")).is_err());

    let inspect = toolshed_tools_dev::tools().into_iter().find(|t| t.id == "hash-generator").unwrap().inspect.unwrap();
    let report = inspect(&Ctx::silent(), &path, &json!({ "verify": expected })).unwrap();
    assert_eq!((report.rows.len(), report.text.as_str()), (4, "Matches SHA-256"));
    std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
}

// MARK: Generators

#[test]
fn uuids() {
    let v7 = generate::uuid(true, false).unwrap();
    assert_eq!(v7.as_bytes()[14], b'7');
    let v4 = generate::uuid(false, true).unwrap();
    assert!(v4.as_bytes()[14] == b'4' && "89AB".contains(v4.as_bytes()[19] as char) && v4 == v4.to_uppercase() && v4.len() == 36);
    let list = run("uuid-generator", "", json!({})).output;
    assert_eq!(list.lines().count(), 5);
    let many = run("uuid-generator", "", json!({ "count": 500, "version": "v7", "uppercase": true })).output;
    let unique: std::collections::HashSet<&str> = many.lines().collect();
    assert_eq!(unique.len(), 500);
}

#[test]
fn lorem() {
    let text = run("lorem-ipsum", "", json!({})).output;
    assert!(text.starts_with("Lorem ipsum dolor sit amet consectetur adipiscing elit. "), "{text}");
    assert_eq!(text.split("\n\n").count(), 3);
    assert_eq!(text, generate::lorem(3, 0), "the same seed gives the same text");
    assert_ne!(text, run("lorem-ipsum", "", json!({ "_nonce": 1 })).output);
    assert_eq!(run("lorem-ipsum", "", json!({ "paragraphs": 50 })).output.split("\n\n").count(), 50);
    for paragraph in text.split("\n\n") {
        let sentences = paragraph.matches('.').count();
        assert!((4..=7).contains(&sentences), "{paragraph}");
    }
}

#[test]
fn passwords() {
    let words = generate::passphrase_words();
    let unique: std::collections::HashSet<&&str> = words.iter().collect();
    assert!(words.len() > 2000 && unique.len() == words.len(), "{}", words.len());

    let out = run("password-generator", "", json!({}));
    let first = &out.rows[0];
    assert!(first.secret && out.output.is_empty() && first.value.len() == 20);
    assert!(!first.value.contains(['0', 'O', '1', 'l', 'I']));
    let long = run("password-generator", "", json!({ "length": 64, "digits": false, "symbols": false })).rows[0].value.clone();
    assert!(long.len() == 64 && long.chars().all(|c| c.is_ascii_alphabetic()), "{long}");
    let phrase = run("password-generator", "", json!({ "mode": "passphrase" })).rows[0].value.clone();
    let parts: Vec<&str> = phrase.split('-').collect();
    assert_eq!(parts.len(), 6, "{phrase}");
    assert!(parts[..5].iter().all(|w| words.contains(w)) && (10..=99).contains(&parts[5].parse::<u32>().unwrap()));
    assert_ne!(phrase, run("password-generator", "", json!({ "mode": "passphrase" })).rows[0].value);
}

// MARK: JWT and timestamps

fn token(payload: &str) -> String {
    let part = |s: &str| base64_convert(s, false, true).unwrap();
    format!("{}.{}.sig", part("{\"typ\":\"JWT\",\"alg\":\"HS256\"}"), part(payload))
}

#[test]
fn jwt_decoder() {
    let out = run("jwt-decoder", &format!("  Bearer {}\n", token("{\"sub\":\"a/b\",\"iat\":1700000000,\"exp\":1700000100}")), json!({}));
    assert!(!out.error, "{out:?}");
    assert!(out.output.starts_with("Header\n{\n  \"alg\" : \"HS256\",\n  \"typ\" : \"JWT\"\n}\n\nPayload\n"), "{}", out.output);
    assert!(out.output.contains("\"sub\" : \"a/b\""));
    assert!(row(&out, "exp").ends_with("(expired)") && row(&out, "iat").contains("2023"), "{:?}", out.rows);
    let future = run("jwt-decoder", &token("{\"exp\":4000000000}"), json!({}));
    assert!(row(&future, "exp").ends_with("(valid)"));
    let bad = run("jwt-decoder", "nope", json!({}));
    assert!(bad.error && bad.output.starts_with("That doesn't look like a JWT"));
    assert!(jwt::decode("!!!").is_none());
    assert_eq!(run("jwt-decoder", "", json!({})).output, "");
}

#[test]
fn timestamps() {
    assert_eq!(time::parse("1700000000"), Some(1_700_000_000.0));
    assert_eq!(time::parse("1700000000000"), Some(1_700_000_000.0));
    assert_eq!(time::parse("1700000000000000"), Some(1_700_000_000.0));
    assert!(time::parse("1e30").is_none() && time::parse("-1e30").is_none() && time::parse("nan").is_none());
    assert_eq!(time::parse("2023-11-14T22:13:20Z"), Some(1_700_000_000.0));
    assert_eq!(time::parse("2023-11-15T07:13:20+09:00"), Some(1_700_000_000.0));
    let midnight = time::parse("2025-01-31").unwrap();
    assert_eq!(time::parse("01/31/2025"), Some(midnight));
    assert_eq!(time::parse("2025-01-31 00:00:00"), Some(midnight));
    assert_eq!(time::parse("2025-01-31T00:00:00"), Some(midnight));
    assert!(time::parse("yesterday").is_none() && time::parse("").is_none());
    let out = run("timestamp-converter", "1700000000", json!({}));
    assert_eq!(row(&out, "Unix (s)"), "1700000000");
    assert_eq!(row(&out, "Unix (ms)"), "1700000000000");
    assert_eq!(row(&out, "ISO 8601"), "2023-11-14T22:13:20Z");
    assert!(row(&out, "Local").contains("November") && row(&out, "Relative").ends_with("ago"), "{:?}", out.rows);
    println!("local: {}", row(&out, "Local"));
    // Far outside what Windows keeps time zone rules for.
    for extreme in ["-2999999999999", "2999999999999", "-100000000000", "99999999999"] {
        run("timestamp-converter", extreme, json!({}));
    }
    assert!(run("timestamp-converter", "x", json!({})).error);
    assert!(!run("timestamp-converter", "now", json!({})).error);
    let Ui::Text(ui) = (toolshed_tools_dev::tools().into_iter().find(|t| t.id == "timestamp-converter").unwrap().ui)() else { panic!() };
    assert!(ui.sample.parse::<i64>().unwrap() > 1_700_000_000);

    let at = |s: &str| chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S").unwrap();
    let now = at("2027-01-15 12:00:00");
    for (when, want) in [
        ("2027-01-15 12:00:00", "now"),
        ("2027-01-14 12:00:00", "yesterday"),
        ("2027-01-16 12:00:00", "tomorrow"),
        ("2027-01-18 12:00:00", "in 3 days"),
        ("2027-01-08 12:00:00", "last week"),
        ("2026-12-15 12:00:00", "last month"),
        ("2025-01-15 12:00:00", "2 years ago"),
        ("2028-01-15 12:00:00", "next year"),
        ("2027-01-15 11:00:00", "1 hour ago"),
        ("2027-01-15 12:00:30", "in 30 seconds"),
    ] {
        assert_eq!(time::relative(at(when), now), want, "{when}");
    }
}

// MARK: Diff

#[test]
fn diff_checker() {
    let ctx = Ctx::silent();
    let s = |x: &str| x.to_string();
    assert_eq!(
        diff(&ctx, "a\nb\nc", "a\nB\nc\nd", false).unwrap(),
        vec![Line::Same(s("a")), Line::Removed(s("b")), Line::Added(s("B")), Line::Same(s("c")), Line::Added(s("d"))]
    );
    // The line numbering and no-common-line shortcut must not change which lines are picked.
    let mut rng = chars::SeededRandom::new(7);
    for round in 0..3000 {
        let alphabet = if round % 3 == 0 { 2 } else { 8 };
        let mut text = |tag: &str| -> Vec<String> { (0..rng.below(31)).map(|_| format!("{tag}{}", rng.below(alphabet))).collect() };
        let old = text("a");
        let new = text(if round % 5 == 0 { "b" } else { "a" });
        let a: Vec<&str> = old.iter().map(String::as_str).collect();
        let b: Vec<&str> = new.iter().map(String::as_str).collect();
        let direct = changed_lines(&ctx, &a, &b, usize::MAX).unwrap();
        assert_eq!(changed_lines(&ctx, &a, &b, 0).unwrap(), direct, "{a:?} {b:?}");
        // The changes turn one text into the other.
        let kept = |v: &[&str], gone: &std::collections::HashSet<usize>| -> Vec<String> {
            v.iter().enumerate().filter(|(i, _)| !gone.contains(i)).map(|(_, l)| l.to_string()).collect()
        };
        assert_eq!(kept(&a, &direct.removed), kept(&b, &direct.inserted), "{a:?} {b:?}");
    }
    let spaced = diff(&ctx, "a  b\t c", "a b c", true).unwrap();
    assert_eq!(spaced, vec![Line::Same(s("a b c"))]);
    // Big unrelated texts finish quickly.
    let left: Vec<String> = (0..60_000).map(|i| format!("l{i}")).collect();
    let right: Vec<String> = (0..60_000).map(|i| format!("r{i}")).collect();
    assert_eq!(diff(&ctx, &left.join("\n"), &right.join("\n"), false).unwrap().len(), 120_000);
    // Big texts with one line in common stop at the edit limit instead of using gigabytes.
    let mixed = format!("same\n{}", right.join("\n"));
    let out = diff(&ctx, &format!("{}\nsame", left.join("\n")), &mixed, false).unwrap();
    assert!(out.len() >= 120_000);

    let out = call("diff-checker", "diff", json!({ "left": "x\ny", "right": "x\nz", "ignore_whitespace": false })).unwrap();
    assert_eq!((out["added"].as_i64(), out["removed"].as_i64(), out["identical"].as_bool()), (Some(1), Some(1), Some(false)));
    assert_eq!(out["lines"][1]["kind"], "del");
    let same = call("diff-checker", "diff", json!({ "left": "x", "right": "x" })).unwrap();
    assert_eq!(same["identical"], true);

    let path = scratch("notes.txt");
    std::fs::write(&path, b"\xEF\xBB\xBFone\r\ntwo").unwrap();
    assert_eq!(call("diff-checker", "load", json!({ "path": path.to_str().unwrap() })).unwrap()["text"], "one\ntwo");
    std::fs::write(&path, [0xFF, 0xFE, b'h', 0, b'i', 0]).unwrap();
    assert_eq!(call("diff-checker", "load", json!({ "path": path.to_str().unwrap() })).unwrap()["text"], "hi");
    std::fs::write(&path, [0, 1, 2]).unwrap();
    assert!(call("diff-checker", "load", json!({ "path": path.to_str().unwrap() })).is_err());
    std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
}

// MARK: Regex

#[test]
fn regex_tester() {
    let out = run("regex-tester", "Contact ada@example.com or linus@kernel.com for details.", json!({}));
    assert!(out.output.starts_with("2 matches\n\n1. ada@example.com\n   group 1: ada\n   group 2: example"), "{}", out.output);
    let html = out.html.unwrap();
    assert!(html.contains("<span class=\"hl\">linus@kernel.com</span>"), "{html}");
    let out = run("regex-tester", "a@b.com <x>", json!({ "replacement": "$2 at $1 \\$5 $9${1}" }));
    assert_eq!(out.output, "b at a $5 a <x>");
    assert!(out.html.unwrap().contains("&lt;x&gt;"), "input is escaped");
    assert!(run("regex-tester", "x", json!({ "pattern": "(" })).error);
    assert_eq!(run("regex-tester", "x", json!({ "pattern": "" })).output, "0 matches");
    assert_eq!(run("regex-tester", "AB\nab", json!({ "pattern": "^ab$" })).output.lines().next(), Some("1 match"));
    assert_eq!(run("regex-tester", "AB\nab", json!({ "pattern": "^ab$", "case_insensitive": true })).output.lines().next(), Some("2 matches"));
    assert_eq!(run("regex-tester", "AB\nab", json!({ "pattern": "^ab$", "multiline": false })).output, "0 matches");
    // Syntax ICU has that the plain `regex` crate lacks.
    for (pattern, text) in [(r"(?<=\$)\d+", "$42"), (r"(\w)\1", "aa"), (r"a++b", "aab"), (r"(?>a|b)c", "ac"), (r"(?<year>\d{4})", "2027"), (r"\p{L}+", "é")] {
        let r = regex::compile(pattern, false, true).unwrap_or_else(|| panic!("{pattern}"));
        assert_eq!(regex::search(&r, text, "").count, 1, "{pattern}");
    }
    let named = regex::compile(r"(?<year>\d{4})", false, true).unwrap();
    assert_eq!(regex::search(&named, "in 2027", "y${year}").replaced.as_deref(), Some("in y2027"));
    // A pattern that would backtrack for ever stops with a message.
    let runaway = regex::compile(r"(a*)*\1b", false, true).unwrap();
    let found = regex::search(&runaway, &format!("{}!", "a".repeat(5000)), "");
    assert!(found.stopped.is_some() || found.count == 0);
}

// MARK: Links

#[test]
fn clean_links() {
    assert_eq!(links::clean("see https://example.com/p?utm_source=x&id=5&fbclid=a ok"), "see https://example.com/p?id=5 ok");
    assert_eq!(links::clean("https://x.com/?q=a%2Bb&utm_source=z"), "https://x.com/?q=a%2Bb");
    assert_eq!(
        links::clean("ada@example.com, example.com and example.com/?utm_source=z&a=1"),
        "ada@example.com, example.com and example.com/?a=1"
    );
    assert_eq!(links::clean("(https://x.com/?gclid=1)."), "(https://x.com/).");
    assert_eq!(links::clean("https://x.com/?UTM_Medium=1&trkCampaign=2&%75tm_x=3#top"), "https://x.com/#top");
    assert_eq!(
        links::clean("https://www.amazon.com/Some-Thing/dp/B08N5WRWNW/ref=sr_1?tag=x&th=1"),
        "https://www.amazon.com/dp/B08N5WRWNW"
    );
    assert_eq!(links::clean("ftp://x.com/?utm_source=1"), "ftp://x.com/?utm_source=1");
    let untouched = "Nothing here: file.txt, https://x.com/a?b=1&c=2, é https://x.com/é";
    assert_eq!(links::clean(untouched), untouched);
    assert_eq!(run("clean-links", "https://youtu.be/abc?si=123", json!({})).output, "https://youtu.be/abc");
}

// MARK: Unicode

#[test]
fn unicode_inspector() {
    let out = run("unicode-inspector", "Hello 👋🏽\u{200B}!", json!({}));
    assert!(out.output.starts_with("10 code points in 9 characters\n"), "{}", out.output);
    assert!(out.output.contains("H\tU+0048\tLATIN CAPITAL LETTER H\t48"));
    assert!(out.output.contains("␣\tU+200B\tZERO WIDTH SPACE\tE2 80 8B"), "{}", out.output);
    assert!(out.output.contains("U+1F44B\tWAVING HAND SIGN\tF0 9F 91 8B"));
    assert!(out.output.contains("EMOJI MODIFIER FITZPATRICK TYPE-4"));
    assert_eq!(unicode::entry('\n').name, "–");
    assert_eq!(unicode::entry('中').name, "CJK UNIFIED IDEOGRAPH-4E2D");
    let html = run("unicode-inspector", "<", json!({})).html.unwrap();
    assert!(html.contains("&lt;") && !html.contains("<td><</td>"));
    let many = run("unicode-inspector", &"a".repeat(1000), json!({}));
    assert_eq!(many.output.lines().count(), 401);
}

// MARK: Color

fn hex(css: &str) -> Option<String> {
    Rgba::parse(css).map(|c| c.hex())
}

#[test]
fn colors() {
    assert_eq!(hex("#0A84FF").as_deref(), Some("#0A84FF"));
    assert_eq!(hex("0a84ff").as_deref(), Some("#0A84FF"));
    assert_eq!(hex("rgb(255, 136, 0)").as_deref(), Some("#FF8800"));
    assert_eq!(hex("rgb(100% 53.3% 0%)").as_deref(), Some("#FF8800"));
    assert_eq!(hex("hsl(32 100% 50%)").as_deref(), Some("#FF8800"));
    assert_eq!(hex("Coral").as_deref(), Some("#FF7F50"));
    assert_eq!(hex("Color(red: 1, green: 0.5, blue: 0)").as_deref(), Some("#FF8000"));
    assert_eq!(hex("#fff8").as_deref(), Some("#FFFFFF88"));
    assert_eq!(Rgba::parse("rgba(0, 0, 0, 0.5)").unwrap().a, 0.5);
    let c = Rgba::parse("#3366CC").unwrap();
    for text in [c.oklch(), c.hsb(), c.hsl(), c.css(), c.winui(), c.rgb()] {
        assert_eq!(hex(&text).as_deref(), Some("#3366CC"), "{text}");
    }
    let vivid = Rgba::parse("oklch(0.6 0.37 265)").unwrap();
    let (l, _, h) = vivid.oklch_values();
    assert_eq!(vivid.hex(), "#3E73FF", "{}", vivid.oklch());
    assert!((l - 0.6).abs() < 0.001 && (h - 265.0).abs() < 0.1);
    // Expected sRGB values and tolerances from the browsers' shared tests.
    for (css, want, tolerance) in [
        ("oklch(90% 0.35 0)", [255.0, 205.0, 220.0], 6.0),
        ("oklch(80% 0.35 30)", [255.0, 159.0, 142.0], 8.0),
        ("oklch(80% 0.35 300)", [202.0, 170.0, 255.0], 4.0),
        ("oklch(90% 0.2 240)", [185.0, 228.0, 255.0], 11.0),
        ("oklch(40% 0.35 210)", [0.0, 82.0, 94.0], 5.0),
        ("oklch(60% 0.35 60)", [190.0, 102.0, 0.0], 7.0),
        ("oklch(40% 0.35 90)", [90.0, 69.0, 0.0], 4.0),
        ("oklch(1.54% 0.90 275.02)", [0.0, 0.0, 0.0], 6.0),
        ("oklch(0.9999999999990905 0.4 105.5)", [255.0, 255.0, 255.0], 2.0),
    ] {
        let c = Rgba::parse(css).unwrap();
        for (got, want) in [c.r, c.g, c.b].iter().zip(want) {
            assert!((got * 255.0 - want).abs() <= tolerance, "{css} → {}", c.rgb());
        }
    }
    for h in ["#0000FF", "#0000E1", "#FF0000", "#00FF00", "#FFFF00", "#00FFFF", "#FF00FF", "#FFFFFF", "#000000"] {
        let a = Rgba::parse(h).unwrap();
        let b = Rgba::parse(&a.oklch()).unwrap_or_else(|| panic!("{h}: {}", a.oklch()));
        assert!([(a.r, b.r), (a.g, b.g), (a.b, b.b)].iter().all(|(x, y)| (x - y).abs() * 255.0 <= 3.0), "{h} → {}", b.hex());
    }
    for (css, same) in [
        ("oklch(60% 25% 265deg)", "oklch(0.6 0.1 265)"),
        ("OKLCH(.6 .1 265.0DEG)", "oklch(0.6 0.1 265)"),
        ("oklch(\n0.6\t0.1 265\n)", "oklch(0.6 0.1 265)"),
        ("oklch(0.6 0.1 0.25turn)", "oklch(0.6 0.1 90)"),
        ("oklch(0.6 0.1 100grad)", "oklch(0.6 0.1 90)"),
        ("oklch(0.6 0.1 1.5707963268rad)", "oklch(0.6 0.1 90)"),
        ("oklch(0.6 0.1 -340)", "oklch(0.6 0.1 20)"),
        ("oklch(0.6 0.1 740deg)", "oklch(0.6 0.1 20)"),
        ("oklch(0.6 -0.2 20)", "oklch(0.6 0 0)"),
        ("oklch(0.6 none none)", "oklch(0.6 0 0)"),
        ("oklch(none 0.1 20)", "#000000"),
        ("oklch(150% 0.1 20)", "#FFFFFF"),
        ("oklch(0.6 0.1 20/50%)", "oklch(0.6 0.1 20 / 0.5)"),
        ("oklch(0.6 0.1 20 / none)", "oklch(0.6 0.1 20 / 0)"),
        ("oklch(0.6 0.1 20 / 110%)", "oklch(0.6 0.1 20)"),
    ] {
        assert!(hex(css).is_some() && hex(css) == hex(same), "{css:?} → {:?}", hex(css));
    }
    for bad in ["oklch(0.6 0.1)", "oklch(0.6 0.1 20foo)", "oklch(nan 0.1 20)", "oklch(0.6 1e999 20)", "rgb(none 0 0)", "not a color", "#12345", "rgb(1, 2)"] {
        assert!(Rgba::parse(bad).is_none(), "{bad}");
    }
    assert!((Rgba::BLACK.contrast(&Rgba::WHITE) - 21.0).abs() < 0.01);
    assert_eq!((verdict(21.0), verdict(4.6), verdict(3.2), verdict(1.0)), ("AAA", "AA", "AA large text only", "Fails"));
    // Code strings use a decimal point and three decimals.
    let half = Rgba::parse("rgba(10, 132, 255, 0.5)").unwrap();
    assert_eq!(half.css(), "color(srgb 0.039 0.518 1 / 0.5)");
    assert_eq!(half.winui(), "Color.FromArgb(128, 10, 132, 255)");
    assert_eq!(half.xaml(), "#800A84FF");

    let out = run("color-converter", "#0A84FF", json!({}));
    assert_eq!(row(&out, "RGB"), "rgb(10, 132, 255)");
    assert_eq!(row(&out, "HSL"), "hsl(210, 100%, 52%)");
    assert_eq!(row(&out, "HSB / HSV"), "hsb(210, 96%, 100%)");
    assert_eq!(row(&out, "CMYK"), "cmyk(96%, 48%, 0%, 0%)");
    assert_eq!(row(&out, "XAML"), "#FF0A84FF");
    assert_eq!(row(&out, "On white"), "3.65:1 · AA large text only");
    assert!(out.html.unwrap().contains("rgba(10,132,255,1)"));
    assert!(run("color-converter", "zzz", json!({})).error);
    assert!(!run("color-converter", "", json!({})).error);
}

// MARK: Coordinates

#[test]
fn coordinate_picker() {
    call("coordinate-picker", "clear", json!({})).unwrap();
    let out = call("coordinate-picker", "add", json!({ "x": 10, "y": 20 })).unwrap();
    assert_eq!(out["rows"][0]["value"], "10, 20");
    assert!(out["copy"].is_null() && out["rows"][0]["label"].as_str().unwrap().starts_with("Display"), "{out}");
    let drag = call("coordinate-picker", "add", json!({ "x": 5, "y": 6, "width": 300, "height": 40 })).unwrap();
    assert_eq!(drag["copy"], "300 × 40 px");
    assert_eq!(drag["rows"][0]["value"], "5, 6");
    for i in 0..30 {
        call("coordinate-picker", "add", json!({ "x": i, "y": i })).unwrap();
    }
    assert_eq!(call("coordinate-picker", "list", json!({})).unwrap()["rows"].as_array().unwrap().len(), 20);
    assert!(call("coordinate-picker", "add", json!({})).is_err());
    assert_eq!(coords::measure((0, 0), (3, 4)), (3, 4, 5.0));
    let m = call("coordinate-picker", "measure", json!({ "from": { "x": 10, "y": 10 }, "to": { "x": 7, "y": 6 } })).unwrap();
    assert_eq!((m["width"].as_i64(), m["height"].as_i64(), m["distance"].as_f64()), (Some(3), Some(4), Some(5.0)));
    match call("coordinate-picker", "cursor", json!({})) {
        Ok(at) => println!("pointer at {at}"),
        // A locked or remote desktop has no pointer to read.
        Err(e) => println!("no pointer: {}", e.message),
    }
}

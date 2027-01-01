//! Word Counter, Change Case, Sort Lines and the parts of Translate that need no model.
//! Counterpart of the Mac's `Tests/ToolChecks/main.swift`.

use toolshed_kit::{json, Ctx, Opts, TextOut, Ui};
use toolshed_tools_text::case::{self, convert, Style};
use toolshed_tools_text::sort::{self, process, Options, Order};
use toolshed_tools_text::{count, translate};

fn row(out: &TextOut, label: &str) -> String {
    out.rows.iter().find(|r| r.label == label).map(|r| r.value.clone()).unwrap_or_default()
}

fn options(order: Order, dedupe: bool, ignore_case: bool) -> Options {
    Options { order, dedupe, ignore_case, trim: true, drop_empty: true }
}

#[test]
fn every_id_is_registered_once() {
    let ids: Vec<String> = toolshed_tools_text::tools().iter().map(|t| t.id.to_string()).collect();
    assert_eq!(ids, ["word-counter", "change-case", "sort-lines", "translate", "text-to-speech"]);
    for tool in toolshed_tools_text::tools() {
        // Builds each page description, so a bad option definition fails here.
        let _: Ui = (tool.ui)();
    }
}

#[test]
fn word_counter() {
    let text = "Hello world. It's 3.5 km away!\n\nSecond paragraph?";
    let out = count::run(text, &Opts::Null);
    assert_eq!(row(&out, "Words"), "8");
    assert_eq!(row(&out, "Sentences"), "3");
    assert_eq!(row(&out, "Paragraphs"), "2");
    assert_eq!(row(&out, "Reading time"), "<1 min");
    // An emoji with a skin tone is one character, as on the Mac.
    assert_eq!(count::count("👍🏽 ok").characters, 4);
    assert_eq!(row(&count::run(&"word ".repeat(2000), &Opts::Null), "Words"), "2,000");
    assert_eq!(count::reading_time(2000), "8 min");
    assert_eq!(count::count(""), count::Counts { words: 0, characters: 0, no_spaces: 0, sentences: 0, paragraphs: 0 });
}

#[test]
fn change_case() {
    assert_eq!(convert("parseHTMLFile v2", Style::Snake), "parse_html_file_v2");
    assert_eq!(convert("hello world-foo", Style::Camel), "helloWorldFoo");
    assert_eq!(convert("max retry count\nuser id", Style::Constant), "MAX_RETRY_COUNT\nUSER_ID");
    assert_eq!(convert("the lord of the rings on my iPhone", Style::Title), "The Lord of the Rings on My iPhone");
    assert_eq!(convert("HELLO THERE. i AM here", Style::Sentence), "Hello there. I am here");
    assert_eq!(convert("THE LORD OF THE RINGS", Style::Title), "The Lord of the Rings");
    assert_eq!(convert("NASA", Style::Title), "NASA");
    assert_eq!(
        convert("it costs 3.5 dollars. open file.txt, i.e. this one! ok", Style::Sentence),
        "It costs 3.5 dollars. Open file.txt, i.e. this one! Ok"
    );
    assert_eq!(case::run("hello world", &Opts::Null).output, "Hello World");
    assert_eq!(case::run("Hello World", &json!({ "style": "kebab" })).output, "hello-world");
    assert_eq!(case::run("Hello World", &json!({ "style": "upper" })).output, "HELLO WORLD");
}

#[test]
fn sort_lines() {
    assert_eq!(process(&["b", "a", "B", " a", ""], options(Order::Az, true, true), 0), ["a", "b"]);
    assert_eq!(process(&["10", "9", "1"], options(Order::Natural, false, false), 0), ["1", "9", "10"]);
    let numbers: Vec<String> = (1..=20).map(|n| n.to_string()).collect();
    let lines: Vec<&str> = numbers.iter().map(String::as_str).collect();
    let shuffled = process(&lines, options(Order::Shuffle, true, false), 42);
    assert_eq!(shuffled, process(&lines, options(Order::Shuffle, true, false), 42));
    assert_ne!(shuffled, lines);
    let mut back = shuffled.clone();
    back.sort_by_key(|s| s.parse::<u32>().unwrap());
    assert_eq!(back, lines);

    let out = sort::run("pear\napple\n\napple\nfig", &Opts::Null);
    assert_eq!(out.output, "apple\nfig\npear");
    assert_eq!(row(&out, "Lines"), "5 → 3 lines");
    let out = sort::run("b\na\nb", &json!({ "order": "reverse", "dedupe": false }));
    assert_eq!(out.output, "b\na\nb");
    let shuffle = |n| sort::run("1\n2\n3\n4\n5\n6\n7\n8", &json!({ "order": "shuffle", "shuffle": n })).output;
    assert_eq!(shuffle(3), shuffle(3));
    assert_ne!(shuffle(3), shuffle(4));
    // The page's "Shuffle again" only changes the nonce.
    let again = |n| sort::run("1\n2\n3\n4\n5\n6\n7\n8", &json!({ "order": "shuffle", "_nonce": n })).output;
    assert_ne!(again(1), again(2));
}

/// Nothing here downloads: an empty data folder means nothing is installed.
#[test]
fn translate_without_models() {
    let empty = std::env::temp_dir().join(format!("toolshed-no-models-{}", std::process::id()));
    std::env::set_var("TOOLSHED_DATA", &empty);
    let call = |action: &str, args| translate::call(&Ctx::silent(), action, &args);
    let languages = call("languages", json!({})).unwrap();
    assert!(languages.to_string().contains("\"ko\""), "{languages}");
    let check = call("check", json!({ "from": "en", "to": "es", "text": "Hello" })).unwrap();
    assert_eq!(check["ready"], false, "{check}");
    assert!(check["bytes"].as_u64().unwrap() > 100_000_000, "{check}");
    // Two direct models through English, then the all-languages model where there is none.
    let through = call("check", json!({ "from": "fr", "to": "de", "text": "Bonjour" })).unwrap();
    assert_eq!(through["downloads"].as_array().map(Vec::len), Some(3), "{through}");
    let many = call("check", json!({ "from": "en", "to": "ko", "text": "Hello" })).unwrap();
    assert!(many["downloads"].to_string().contains("M2M100"), "{many}");
    let waiting = call("translate", json!({ "from": "en", "to": "es", "text": "Hello" })).unwrap();
    assert_eq!(waiting["ready"], false, "translate must not download: {waiting}");
    assert!(!empty.join("models").exists());

    // Removing a language pack or a neural voice deletes its files.
    let config = empty.join("models").join("opus-mt-en-es").join("config.json");
    std::fs::create_dir_all(config.parent().unwrap()).unwrap();
    std::fs::write(&config, "{}").unwrap();
    call("remove", json!({ "pack": "en-es" })).unwrap();
    assert!(!config.exists());
    assert!(call("remove", json!({ "pack": "../x" })).is_err());
    let voice = empty.join("voices").join("piper").join("en_US-kristin-medium.onnx");
    std::fs::create_dir_all(voice.parent().unwrap()).unwrap();
    std::fs::write(&voice, "x").unwrap();
    toolshed_tools_text::speech::call(&Ctx::silent(), "remove", &json!({ "voice": "piper:en_US-kristin-medium" })).unwrap();
    assert!(!voice.exists());
    let _ = std::fs::remove_dir_all(&empty);
    for bad in [json!({}), json!({ "from": "xx", "to": "yy", "text": "hi" }), json!({ "from": 3, "text": null })] {
        let _ = call("check", bad.clone());
        let _ = call("translate", bad);
    }
    let _ = translate::run("", &Opts::Null);
    let _ = translate::run("Hello", &json!({ "from": "en", "to": "es" }));
}

#[test]
fn odd_input_never_panics() {
    for text in ["", " ", "\n\n", "\u{0}", "👨‍👩‍👧", "a\u{301}", "ß İ ﬁ", "...!?", "__--__", "\r\n\r", "١٢٣ 漢字"] {
        count::run(text, &Opts::Null);
        for style in ["upper", "lower", "title", "sentence", "camel", "pascal", "snake", "kebab", "constant", "?"] {
            case::run(text, &json!({ "style": style }));
        }
        for order in ["keep", "az", "za", "natural", "length", "reverse", "shuffle", "?"] {
            sort::run(text, &json!({ "order": order, "ignore_case": true, "trim": false, "drop_empty": false }));
        }
    }
}

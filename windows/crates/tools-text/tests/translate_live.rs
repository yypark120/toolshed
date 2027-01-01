//! Runs real translations. Needs the engine and models, so it is skipped unless
//! `TOOLSHED_TEST_DATA` names a folder to keep them in; with `TOOLSHED_TEST_DOWNLOAD=1` it
//! downloads what is missing (about 1.4 GB for every pair below).

use std::time::Instant;
use toolshed_kit::{json, Ctx, Value};

fn call(action: &str, args: Value) -> toolshed_kit::Result<Value> {
    toolshed_tools_text::translate::call(&Ctx::silent(), action, &args)
}

#[test]
fn translates_offline() {
    let Some(data) = std::env::var_os("TOOLSHED_TEST_DATA") else {
        println!("skipped: set TOOLSHED_TEST_DATA to run real translations");
        return;
    };
    std::env::set_var("TOOLSHED_DATA", data);
    let download = std::env::var_os("TOOLSHED_TEST_DOWNLOAD").is_some();

    let cases: &[(&str, &str, &str, &[&str])] = &[
        ("en", "es", "The meeting was moved to Friday. Please bring your laptop.", &["viernes", "port"]),
        ("es", "en", "¿Dónde está la estación de tren más cercana?", &["station"]),
        ("ko", "en", "내일 오후 세 시에 도서관 앞에서 만나요.", &["library"]),
        ("en", "ko", "I would like a cup of coffee, please.", &["커피"]),
        ("en", "ja", "The weather is very nice today.", &["天気"]),
        ("en", "zh", "Thank you very much for your help.", &["谢"]),
        ("en", "ar", "Where is the hospital?", &["المستشفى", "مستشفى"]),
        ("en", "pt", "My brother works in a school.", &["irmão", "escola"]),
        ("en", "fr", "Hello!\n\nSee you tomorrow.", &["demain"]),
        ("en", "de", "The house is small.", &["Haus"]),
        ("fr", "de", "Je ne comprends pas.", &["verstehe"]),
        ("en", "tr", "The book is on the table.", &["kitap", "Kitap"]),
    ];
    for (from, to, text, expected) in cases {
        let args = json!({ "from": from, "to": to, "text": text });
        let mut check = call("check", args.clone()).unwrap();
        if check["ready"] != true {
            if !download {
                println!("{from}→{to}: skipped, not downloaded ({})", check["size"]);
                continue;
            }
            let start = Instant::now();
            check = call("download", args.clone()).unwrap();
            println!("{from}→{to}: downloaded in {:?}", start.elapsed());
            assert_eq!(check["ready"], true, "{check}");
        }
        let start = Instant::now();
        let first = call("translate", args.clone()).unwrap();
        let loaded = start.elapsed();
        let start = Instant::now();
        call("translate", args).unwrap();
        let out = first["text"].as_str().unwrap().to_string();
        println!("{from}→{to}: {text:?} → {out:?} (first {loaded:?}, again {:?})", start.elapsed());
        assert!(expected.iter().any(|w| out.contains(w)), "{from}→{to} gave {out:?}");
        assert_eq!(out.matches('\n').count(), text.matches('\n').count());
    }

    // Detection picks the source language.
    let detected = call("check", json!({ "to": "en", "text": "Guten Morgen, wie geht es dir heute?" })).unwrap();
    assert_eq!((detected["from"].as_str(), detected["detected"].as_bool()), (Some("de"), Some(true)));
    println!("installed: {}", call("installed", json!({})).unwrap()["packs"]);
}

//! The two engines on the same pictures, against known text: small print, two columns, several
//! languages, a receipt, dark-mode screen text and a degraded scan.
//! Prints a table; run with `--nocapture`. Accurate-engine rows need `TOOLSHED_OCR_MODELS`.

mod common;
use common::*;
use std::time::Instant;
use toolshed_kit::Ctx;
use toolshed_tools_ocr::bitmap::Bitmap;
use toolshed_tools_ocr::engine::{Choice, Engine};

struct Case {
    name: &'static str,
    image: Bitmap,
    expected: Vec<&'static str>,
    /// The least the accurate engine must read.
    at_least: f64,
}

const PARAGRAPH: [&str; 8] = [
    "This agreement is made on the 14th day of March between the landlord and the tenant.",
    "The tenant shall pay a monthly rent of $1,245.00 on or before the first business day.",
    "A security deposit of $2,490.00 is held in escrow account number 00-4417-9920-118.",
    "Either party may terminate this lease with sixty (60) days of written notice.",
    "Late payments incur a fee of 5% after a grace period of five (5) calendar days.",
    "Utilities, including water, gas & electricity, are the responsibility of the tenant.",
    "Pets are permitted only with prior written consent; see Addendum B, section 3.2(a).",
    "Questions? Write to leasing@example.com or call (734) 555-0199 between 9am and 5pm.",
];

fn cases() -> Vec<Case> {
    let arial = font("arial.ttf");
    let times = font("times.ttf");
    let mono = font("consola.ttf");
    let segoe = font("segoeui.ttf");
    let yahei = font("msyh.ttc");
    let gothic = font("YuGothR.ttc");
    let malgun = font("malgun.ttf");
    let mut out = Vec::new();

    // 7.5 pt print scanned at 100 dpi: about 10 px letters.
    let mut small = canvas(850, 300, 255);
    for (i, line) in PARAGRAPH.iter().enumerate() {
        text(&mut small, &times, 11.0, 40.0, 30.0 + i as f32 * 16.0, line, 20);
    }
    out.push(Case { name: "small print (11 px)", image: small, expected: PARAGRAPH.to_vec(), at_least: 0.9 });

    let left = ["Renewable sources supplied", "about a third of the world's", "electricity last year, up from",
        "a quarter a decade earlier.", "Solar grew fastest of all,", "doubling in under four years."];
    let right = ["Demand for storage follows:", "batteries now shift midday", "output into the evening peak",
        "in several large markets,", "cutting the use of gas plants", "that used to fill that gap."];
    let mut columns = canvas(1200, 520, 255);
    text(&mut columns, &arial, 44.0, 60.0, 40.0, "The Energy Report, Spring 2027", 0);
    for i in 0..6 {
        text(&mut columns, &times, 24.0, 60.0, 150.0 + i as f32 * 36.0, left[i], 10);
        text(&mut columns, &times, 24.0, 640.0, 150.0 + i as f32 * 36.0, right[i], 10);
    }
    let mut expected = vec!["The Energy Report, Spring 2027"];
    expected.extend(left);
    expected.extend(right);
    out.push(Case { name: "two columns", image: columns, expected, at_least: 0.95 });

    let mixed: [(&str, &ab_glyph::FontVec); 7] = [
        ("The museum opens daily at 10:30 except Tuesdays.", &arial),
        ("Le musée ouvre tous les jours, même à Noël.", &arial),
        ("Die Öffnungszeiten ändern sich im März.", &arial),
        ("博物馆每天上午十点半开门，星期二除外。", &yahei),
        ("美術館は火曜日を除き毎日開館しています。", &gothic),
        ("박물관은 화요일을 제외하고 매일 문을 엽니다.", &malgun),
        ("Toolshed 2.0 支持中文和 English 混排", &yahei),
    ];
    let mut languages = canvas(1100, 520, 255);
    for (i, (line, f)) in mixed.iter().enumerate() {
        text(&mut languages, f, 30.0, 50.0, 40.0 + i as f32 * 64.0, line, 10);
    }
    out.push(Case { name: "mixed languages", image: languages, expected: mixed.iter().map(|m| m.0).collect(), at_least: 0.85 });

    let receipt = ["CORNER MARKET #0412", "2 x Oat milk 1L        7.98", "Sourdough loaf         5.49", "Coffee beans 340g     13.75",
        "Subtotal              27.22", "Tax 6%                 1.63", "TOTAL USD             28.85", "VISA **** **** **** 4417", "Auth 083921  Ref 7Q2K9"];
    let mut paper = canvas(520, 460, 250);
    for (i, line) in receipt.iter().enumerate() {
        text(&mut paper, &mono, 20.0, 40.0, 30.0 + i as f32 * 44.0, line, 40);
    }
    out.push(Case { name: "receipt", image: paper, expected: receipt.to_vec(), at_least: 0.9 });

    let ui = ["File  Edit  Selection  View  Go  Run  Terminal  Help", "error[E0277]: `NonNull<c_void>` cannot be shared",
        "--> crates\\tools-ocr\\src\\render.rs:14:12", "warning: 3 unused imports (run with --verbose)", "Save changes to \"report final (2).docx\"?",
        "Last synced 5 minutes ago - 1,024 items"];
    let mut screen = canvas(620, 210, 30);
    for (i, line) in ui.iter().enumerate() {
        text(&mut screen, &segoe, 15.0, 16.0, 14.0 + i as f32 * 30.0, line, 220);
    }
    out.push(Case { name: "dark screen text (15 px)", image: screen, expected: ui.to_vec(), at_least: 0.9 });

    let mut page = canvas(1100, 520, 255);
    for (i, line) in PARAGRAPH.iter().enumerate() {
        text(&mut page, &times, 22.0, 60.0, 60.0 + i as f32 * 48.0, line, 30);
    }
    out.push(Case { name: "tilted noisy scan", image: degrade(&page, 2.2), expected: PARAGRAPH.to_vec(), at_least: 0.9 });
    out
}

#[test]
fn compare_engines() {
    let accurate = environment();
    let dir = scratch("compare");
    let ctx = Ctx::silent();
    if !accurate {
        println!("SKIPPED accurate engine: its models aren't in TOOLSHED_OCR_MODELS");
    }
    println!("{:<26} {:>16} {:>16}", "case", "Accurate", "Windows");
    let mut failures = Vec::new();
    for (n, case) in cases().into_iter().enumerate() {
        case.image.write_png(&dir.join(format!("{n}.png"))).unwrap();
        let mut cells = Vec::new();
        for engine in [Choice::default(), Choice { engine: Engine::Windows, language: "auto".into() }] {
            if engine.engine != Engine::Windows && !accurate {
                cells.push("-".to_string());
                continue;
            }
            engine.prepare(&ctx).unwrap();
            let start = Instant::now();
            let found = engine.read(&ctx, &case.image).unwrap();
            let time = start.elapsed().as_millis();
            let score = accuracy(&case.expected, &found.text());
            cells.push(format!("{:.1}% {time} ms", score * 100.0));
            std::fs::write(dir.join(format!("{n}-{}.txt", if engine.engine == Engine::Windows { "windows" } else { "accurate" })), found.text()).unwrap();
            if engine.engine != Engine::Windows && score < case.at_least {
                failures.push(format!("{}: {:.3}\n{}", case.name, score, found.text()));
            }
        }
        println!("{:<26} {:>16} {:>16}", case.name, cells[0], cells[1]);
    }
    println!("pictures and what was read: {}", dir.display());
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}

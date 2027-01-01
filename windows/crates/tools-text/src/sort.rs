//! Sort & Dedupe Lines.

use std::collections::HashSet;
use std::sync::OnceLock;
use toolshed_kit::{opt_bool, opt_i64, opt_str, Field, Opts, TextOut, TextUi, Ui};
use toolshed_tools_dev::chars::{self, mac_compare, SeededRandom};
use unicode_normalization::UnicodeNormalization;

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Order {
    Keep,
    #[default]
    Az,
    Za,
    Natural,
    Length,
    Reverse,
    Shuffle,
}

const ORDERS: [(&str, &str, Order); 7] = [
    ("keep", "Keep order", Order::Keep),
    ("az", "A → Z", Order::Az),
    ("za", "Z → A", Order::Za),
    ("natural", "Numbers in order", Order::Natural),
    ("length", "Shortest first", Order::Length),
    ("reverse", "Reverse", Order::Reverse),
    ("shuffle", "Shuffle", Order::Shuffle),
];

#[derive(Debug, Clone, Copy)]
pub struct Options {
    pub order: Order,
    pub dedupe: bool,
    pub ignore_case: bool,
    pub trim: bool,
    pub drop_empty: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options { order: Order::Az, dedupe: true, ignore_case: false, trim: true, drop_empty: true }
    }
}

pub fn process<'a>(lines: &[&'a str], o: Options, seed: u64) -> Vec<&'a str> {
    let mut out: Vec<&str> = lines.iter().map(|l| if o.trim { chars::trim_spaces(l) } else { *l }).collect();
    if o.drop_empty {
        out.retain(|l| !chars::trim_spaces(l).is_empty());
    }
    if o.dedupe {
        let mut seen = HashSet::new();
        // Composed and decomposed spellings of a character are the same line.
        out.retain(|l| {
            let key: String = l.nfc().collect();
            seen.insert(if o.ignore_case { key.to_lowercase() } else { key })
        });
    }
    let compare = |a: &str, b: &str, numeric: bool| mac_compare(a, b, o.ignore_case, numeric, false);
    match o.order {
        Order::Keep => {}
        Order::Az => out.sort_by(|a, b| compare(a, b, false)),
        Order::Za => out.sort_by(|a, b| compare(b, a, false)),
        Order::Natural => out.sort_by(|a, b| compare(a, b, true)),
        Order::Length => out.sort_by_cached_key(|l| chars::count(l)),
        Order::Reverse => out.reverse(),
        Order::Shuffle => {
            let mut rng = SeededRandom::new(seed);
            let n = out.len();
            for i in 0..n.saturating_sub(1) {
                out.swap(i, i + rng.below((n - i) as u64) as usize);
            }
        }
    }
    out
}

/// One shuffle per run of the app, so it doesn't reshuffle on every keystroke; the "Shuffle number"
/// option picks another.
fn seed(number: i64) -> u64 {
    static SESSION: OnceLock<u64> = OnceLock::new();
    let session = *SESSION.get_or_init(|| {
        let mut bytes = [0u8; 8];
        let _ = chars::random_bytes(&mut bytes);
        u64::from_le_bytes(bytes)
    });
    session.wrapping_add(number as u64)
}

pub fn ui() -> Ui {
    let choices: Vec<(&str, &str)> = ORDERS.iter().map(|(v, l, _)| (*v, *l)).collect();
    TextUi::new()
        .accepts(&["txt", "csv", "md"])
        // The page adds "Shuffle again", and leaves out the number the command line uses.
        .own_view()
        .options(vec![
            Field::select("order", "Order", &choices, "az"),
            Field::number("shuffle", "Shuffle number", 1.0, 1_000_000.0, 1.0, 1.0, "").when("order", &["shuffle"]),
            Field::toggle("dedupe", "Remove duplicates", true),
            Field::toggle("ignore_case", "Ignore case", false),
            Field::toggle("trim", "Trim spaces", true),
            Field::toggle("drop_empty", "Remove empty lines", true),
        ])
        .ui()
}

pub fn run(input: &str, opts: &Opts) -> TextOut {
    let on = |key: &str| opts.get(key).is_none() || opt_bool(opts, key);
    let options = Options {
        order: ORDERS.iter().find(|o| o.0 == opt_str(opts, "order")).map_or(Order::Az, |o| o.2),
        dedupe: on("dedupe"),
        ignore_case: opt_bool(opts, "ignore_case"),
        trim: on("trim"),
        drop_empty: on("drop_empty"),
    };
    if input.is_empty() {
        return TextOut::default();
    }
    let lines: Vec<&str> = input.split('\n').collect();
    let result = process(&lines, options, seed(opt_i64(opts, "shuffle", 1).wrapping_add(opt_i64(opts, "_nonce", 0))));
    let summary = format!("{} → {} lines", lines.len(), result.len());
    TextOut::text(result.join("\n")).with_row("Lines", summary)
}

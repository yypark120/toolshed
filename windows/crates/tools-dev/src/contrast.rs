//! Color Contrast Checker: WCAG 2's contrast ratio for text on a background, as the Mac's
//! ColorContrastTool (MoreTools.swift) shows it. The input is the text color.

use crate::color::Rgba;
use toolshed_kit::{opt_str, Field, Opts, TextOut, TextUi, Ui};

/// The Mac opens on dark gray text on white.
const TEXT: &str = "#333333";
const BACKGROUND: &str = "#ffffff";

/// (label, ratio needed)
const LEVELS: &[(&str, f64)] = &[("Body text, AA", 4.5), ("Body text, AAA", 7.0), ("Large text, AA", 3.0), ("Large text, AAA", 4.5)];

pub fn ui() -> Ui {
    TextUi::new()
        .labels("Text color", "Contrast")
        .placeholder(TEXT)
        .sample(TEXT)
        .options(vec![Field::color("background", "Background", BACKGROUND)])
        .own_view()
        .ui()
}

/// "4.47 : 1", rounded down so a ratio that just misses never reads as passing.
pub fn shown(ratio: f64) -> String {
    format!("{:.2} : 1", (ratio * 100.0).floor() / 100.0)
}

fn opaque(color: &str) -> Option<Rgba> {
    Rgba::parse(color).map(|c| Rgba { a: 1.0, ..c })
}

pub fn run(input: &str, opts: &Opts) -> TextOut {
    let text = if input.trim().is_empty() { TEXT } else { input };
    let background = match opt_str(opts, "background") {
        "" => BACKGROUND,
        other => other,
    };
    let (Some(text), Some(background)) = (opaque(text), opaque(background)) else {
        return TextOut::error("Type both colors in any format: hex, rgb, hsl, hsb, oklch, or a CSS name.");
    };
    let ratio = text.contrast(&background);
    let mut out = TextOut::text(shown(ratio));
    for &(label, needs) in LEVELS {
        let verdict = if ratio >= needs { "Passes".to_string() } else { format!("Needs {needs} : 1") };
        out = out.with_row(label, verdict);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use toolshed_kit::json;

    fn check(text: &str, background: &str) -> (String, Vec<String>) {
        let out = run(text, &json!({ "background": background }));
        (out.output, out.rows.into_iter().map(|r| r.value).collect())
    }

    #[test]
    fn black_on_white_passes_everything() {
        assert_eq!(check("#000", "#fff"), ("21.00 : 1".into(), vec!["Passes".into(); 4]));
        assert_eq!(check("white", "black").0, "21.00 : 1");
        assert_eq!(check("#fff", "#fff").0, "1.00 : 1");
    }

    #[test]
    fn a_near_miss_is_not_rounded_up() {
        // #777 on white is 4.478…: under 4.5, and shown as 4.47, not 4.48.
        let (ratio, levels) = check("#777777", "#ffffff");
        assert_eq!(ratio, "4.47 : 1");
        assert_eq!(levels, ["Needs 4.5 : 1", "Needs 7 : 1", "Passes", "Needs 4.5 : 1"]);
        // #767676 is the lightest gray that passes AA.
        assert_eq!(check("#767676", "#ffffff").0, "4.54 : 1");
        assert_eq!(check("#767676", "#ffffff").1[0], "Passes");
    }

    #[test]
    fn opens_on_the_macs_colors() {
        let out = run("", &json!({}));
        assert_eq!(out.output, "12.63 : 1");
        assert!(run("nonsense", &json!({})).error);
        // Opacity doesn't take part, as in the Mac's pickers.
        assert_eq!(check("#00000080", "#fff").0, "21.00 : 1");
    }
}

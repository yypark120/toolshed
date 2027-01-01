//! Unit Converter: the units, factors and number formatting of the Mac's UnitConverterTool.swift.
//! Each unit is a multiple of its category's first unit, except temperature.

use toolshed_kit::{bail, json, opt_str, Ctx, Field, Opts, Result, TextOut, TextUi, Ui, Value};

pub struct Unit {
    pub id: &'static str,
    pub name: &'static str,
    factor: f64,
    /// Added after scaling, for the temperature scales that don't start at zero together.
    offset: f64,
}

pub struct Category {
    pub id: &'static str,
    pub name: &'static str,
    /// What it opens on: the pair people most often look up.
    pub usual: (&'static str, &'static str),
    pub units: &'static [Unit],
}

const fn unit(id: &'static str, name: &'static str, factor: f64) -> Unit {
    Unit { id, name, factor, offset: 0.0 }
}

pub const CATEGORIES: &[Category] = &[
    Category { id: "length", name: "Length", usual: ("ft", "m"), units: &[
        unit("m", "Meters", 1.0), unit("km", "Kilometers", 1000.0), unit("cm", "Centimeters", 0.01), unit("mm", "Millimeters", 0.001),
        unit("in", "Inches", 0.0254), unit("ft", "Feet", 0.3048), unit("yd", "Yards", 0.9144), unit("mi", "Miles", 1609.344),
    ] },
    Category { id: "weight", name: "Weight", usual: ("lb", "kg"), units: &[
        unit("kg", "Kilograms", 1.0), unit("g", "Grams", 0.001), unit("lb", "Pounds", 0.45359237), unit("oz", "Ounces", 0.028349523125),
        unit("st", "Stone", 6.35029318), unit("t", "Metric tons", 1000.0),
    ] },
    Category { id: "temperature", name: "Temperature", usual: ("°F", "°C"), units: &[
        unit("°C", "Celsius", 1.0),
        Unit { id: "°F", name: "Fahrenheit", factor: 5.0 / 9.0, offset: -160.0 / 9.0 },
        Unit { id: "K", name: "Kelvin", factor: 1.0, offset: -273.15 },
    ] },
    Category { id: "volume", name: "Volume", usual: ("cup", "mL"), units: &[
        unit("L", "Liters", 1.0), unit("mL", "Milliliters", 0.001), unit("tsp", "Teaspoons (US)", 0.00492892159375),
        unit("tbsp", "Tablespoons (US)", 0.01478676478125), unit("fl oz", "Fluid ounces (US)", 0.0295735295625),
        unit("cup", "Cups (US)", 0.2365882365), unit("pt", "Pints (US)", 0.473176473), unit("gal", "Gallons (US)", 3.785411784),
    ] },
    Category { id: "area", name: "Area", usual: ("ft²", "m²"), units: &[
        unit("m²", "Square meters", 1.0), unit("km²", "Square kilometers", 1_000_000.0), unit("ft²", "Square feet", 0.09290304),
        unit("ac", "Acres", 4046.8564224), unit("ha", "Hectares", 10_000.0), unit("mi²", "Square miles", 2_589_988.110336),
    ] },
    Category { id: "speed", name: "Speed", usual: ("mph", "km/h"), units: &[
        unit("km/h", "Kilometers per hour", 1.0), unit("mph", "Miles per hour", 1.609344), unit("m/s", "Meters per second", 3.6),
        unit("kn", "Knots", 1.852),
    ] },
    Category { id: "time", name: "Time", usual: ("h", "min"), units: &[
        unit("s", "Seconds", 1.0), unit("min", "Minutes", 60.0), unit("h", "Hours", 3600.0), unit("d", "Days", 86400.0),
        unit("wk", "Weeks", 604_800.0), unit("yr", "Years (365 days)", 31_536_000.0),
    ] },
    Category { id: "data", name: "Data", usual: ("GB", "MB"), units: &[
        unit("MB", "Megabytes", 1.0), unit("KB", "Kilobytes", 0.001), unit("GB", "Gigabytes", 1000.0), unit("TB", "Terabytes", 1_000_000.0),
        unit("MiB", "Mebibytes", 1.048576), unit("GiB", "Gibibytes", 1073.741824), unit("Mbit", "Megabits", 0.125),
    ] },
];

pub fn convert(value: f64, from: &Unit, to: &Unit) -> f64 {
    (value * from.factor + from.offset - to.offset) / to.factor
}

/// The first `digits` significant digits of a positive number and its power of ten, rounded half
/// to even on the shortest decimal form of the number, as the Mac's formatter rounds.
fn significant(value: f64, digits: usize) -> (Vec<u8>, i32) {
    let shortest = format!("{value:e}");
    let (mantissa, exponent) = shortest.split_once('e').unwrap_or((&shortest, "0"));
    let mut exponent: i32 = exponent.parse().unwrap_or(0);
    let mut all: Vec<u8> = mantissa.bytes().filter(u8::is_ascii_digit).map(|b| b - b'0').collect();
    if all.len() > digits {
        let rest = all.split_off(digits);
        let up = rest[0] > 5 || (rest[0] == 5 && (rest[1..].iter().any(|&d| d != 0) || all[digits - 1] % 2 == 1));
        if up {
            let mut i = digits;
            loop {
                if i == 0 {
                    all.insert(0, 1);
                    all.pop();
                    exponent += 1;
                    break;
                }
                i -= 1;
                if all[i] == 9 {
                    all[i] = 0;
                } else {
                    all[i] += 1;
                    break;
                }
            }
        }
    }
    while all.len() > 1 && all.last() == Some(&0) {
        all.pop();
    }
    (all, exponent)
}

/// Enough digits to be useful, without the noise at the end of a floating-point number: up to 8
/// significant digits with grouped thousands, or scientific notation for the very large and small.
pub fn text(value: f64) -> String {
    if value == 0.0 {
        return "0".into();
    }
    if !value.is_finite() {
        return if value.is_nan() { "NaN".into() } else if value > 0.0 { "∞".into() } else { "-∞".into() };
    }
    let size = value.abs();
    let scientific = !(1e-6..1e12).contains(&size);
    let (digits, exponent) = significant(size, if scientific { 6 } else { 8 });
    let digit = |i: usize| (b'0' + digits.get(i).copied().unwrap_or(0)) as char;
    let mut out = String::from(if value < 0.0 { "-" } else { "" });
    if scientific {
        out.push(digit(0));
        if digits.len() > 1 {
            out.push('.');
            out.extend((1..digits.len()).map(digit));
        }
        out += &format!("E{exponent}");
    } else if exponent < 0 {
        out += "0.";
        out.extend((1..-exponent).map(|_| '0'));
        out.extend((0..digits.len()).map(digit));
    } else {
        let whole = exponent as usize + 1;
        for i in 0..whole {
            if i > 0 && (whole - i) % 3 == 0 {
                out.push(',');
            }
            out.push(digit(i));
        }
        if digits.len() > whole {
            out.push('.');
            out.extend((whole..digits.len()).map(digit));
        }
    }
    out
}

/// A typed number: "1234.5", "1,234.5", "1e6", or "1,5" with a decimal comma.
pub fn number(input: &str) -> Option<f64> {
    let typed = input.trim();
    let parse = |s: &str| s.parse::<f64>().ok().filter(|v| v.is_finite());
    if !typed.contains(',') {
        return parse(typed);
    }
    let whole = typed.split('.').next().unwrap_or(typed).trim_start_matches(['-', '+']);
    let mut groups = whole.split(',');
    let leading = groups.next().unwrap_or("");
    let grouped = (1..=3).contains(&leading.len()) && leading != "0" && groups.all(|g| g.len() == 3);
    if grouped {
        parse(&typed.replace(',', ""))
    } else if typed.matches(',').count() == 1 && !typed.contains('.') {
        parse(&typed.replace(',', "."))
    } else {
        None
    }
}

pub fn ui() -> Ui {
    let categories: Vec<(&str, &str)> = CATEGORIES.iter().map(|c| (c.id, c.name)).collect();
    TextUi::new()
        .labels("Value", "Result")
        .placeholder("1")
        .sample("1")
        .options(vec![
            Field::select("category", "Measure", &categories, "length"),
            Field::text("from", "From unit (such as ft, lb, °F, cup)", "", ""),
            Field::text("to", "To unit (such as m, kg, °C, mL)", "", ""),
        ])
        .own_view()
        .ui()
}

fn category(id: &str) -> &'static Category {
    CATEGORIES.iter().find(|c| c.id == id).unwrap_or(&CATEGORIES[0])
}

/// The unit named by its symbol or its name; `usual` when none is named.
fn find(category: &'static Category, wanted: &str, usual: &str) -> Option<&'static Unit> {
    let wanted = if wanted.trim().is_empty() { usual } else { wanted.trim() };
    let units = category.units;
    units
        .iter()
        .find(|u| u.id == wanted)
        .or_else(|| units.iter().find(|u| u.id.eq_ignore_ascii_case(wanted) || u.name.eq_ignore_ascii_case(wanted) || u.id.replace('°', "").eq_ignore_ascii_case(wanted) || u.id.replace('²', "2").eq_ignore_ascii_case(wanted)))
}

/// The output is the value in the "to" unit; the rows are the value in every other unit.
pub fn run(input: &str, opts: &Opts) -> TextOut {
    let category = category(opt_str(opts, "category"));
    let (Some(from), Some(to)) = (find(category, opt_str(opts, "from"), category.usual.0), find(category, opt_str(opts, "to"), category.usual.1)) else {
        let ids: Vec<&str> = category.units.iter().map(|u| u.id).collect();
        return TextOut::error(format!("{} units are: {}.", category.name, ids.join(", ")));
    };
    let Some(value) = number(input) else {
        let message = "Type a number to convert it.";
        return if input.trim().is_empty() { TextOut::text(message) } else { TextOut::error(message) };
    };
    let mut out = TextOut::text(format!("{} {}", text(convert(value, from, to)), to.id));
    for other in category.units.iter().filter(|u| u.id != from.id) {
        out = out.with_row(other.name, format!("{} {}", text(convert(value, from, other)), other.id));
    }
    out
}

/// Action `units` → the categories with their units and usual pair, for the page's drop-downs.
pub fn call(_ctx: &Ctx, action: &str, _args: &Value) -> Result<Value> {
    if action != "units" {
        bail!("Unknown action {action}.");
    }
    Ok(json!(CATEGORIES
        .iter()
        .map(|c| json!({
            "id": c.id, "name": c.name, "from": c.usual.0, "to": c.usual.1,
            "units": c.units.iter().map(|u| json!({ "id": u.id, "name": u.name })).collect::<Vec<_>>(),
        }))
        .collect::<Vec<_>>()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run_in(category: &str, value: &str, from: &str, to: &str) -> String {
        run(value, &json!({ "category": category, "from": from, "to": to })).output
    }

    #[test]
    fn converts_with_the_mac_factors() {
        assert_eq!(run_in("length", "1", "ft", "m"), "0.3048 m");
        assert_eq!(run_in("length", "1", "mi", "km"), "1.609344 km");
        assert_eq!(run_in("weight", "1", "lb", "kg"), "0.45359237 kg");
        assert_eq!(run_in("weight", "1", "st", "lb"), "14 lb");
        assert_eq!(run_in("temperature", "212", "°F", "°C"), "100 °C");
        assert_eq!(run_in("temperature", "32", "°F", "°C"), "0 °C");
        assert_eq!(run_in("temperature", "-40", "°C", "°F"), "-40 °F");
        assert_eq!(run_in("temperature", "0", "°C", "K"), "273.15 K");
        assert_eq!(run_in("volume", "1", "cup", "mL"), "236.58824 mL");
        assert_eq!(run_in("area", "1", "ac", "ft²"), "43,560 ft²");
        assert_eq!(run_in("speed", "60", "mph", "km/h"), "96.56064 km/h");
        assert_eq!(run_in("time", "1", "yr", "d"), "365 d");
        assert_eq!(run_in("data", "1", "GiB", "MB"), "1,073.7418 MB");
        assert_eq!(run_in("data", "8", "Mbit", "MB"), "1 MB");
    }

    #[test]
    fn opens_on_the_usual_pair_and_lists_every_other_unit() {
        let out = run("1", &json!({}));
        assert_eq!(out.output, "0.3048 m");
        assert_eq!(out.rows.len(), 7);
        assert!(out.rows.iter().all(|r| r.label != "Feet"));
        assert_eq!(run("1", &json!({ "category": "temperature" })).output, "-17.222222 °C");
        assert_eq!(run("5", &json!({ "category": "temperature", "from": "c", "to": "f" })).output, "41 °F");
        assert!(run("1", &json!({ "from": "parsec" })).error);
    }

    #[test]
    fn writes_numbers_like_the_mac() {
        assert_eq!(text(0.0), "0");
        assert_eq!(text(3280.839895013123), "3,280.8399");
        assert_eq!(text(1_000_000.0), "1,000,000");
        assert_eq!(text(999_999_999_999.0), "1,000,000,000,000"); // under 1e12 before rounding
        assert_eq!(text(1e12), "1E12");
        assert_eq!(text(31_536_000_000_000.0), "3.1536E13");
        assert_eq!(text(0.000001), "0.000001");
        assert_eq!(text(5e-7), "5E-7");
        assert_eq!(text(-2.5), "-2.5");
        assert_eq!(text(99.9999999999), "100");
    }

    #[test]
    fn reads_typed_numbers() {
        assert_eq!(number(" 1,234.5 "), Some(1234.5));
        assert_eq!(number("1,5"), Some(1.5));
        assert_eq!(number("0,125"), Some(0.125));
        assert_eq!(number("1e3"), Some(1000.0));
        assert_eq!(number(""), None);
        assert_eq!(number("ten"), None);
        assert_eq!(number("inf"), None);
        assert!(run("abc", &json!({})).error);
        assert!(!run("", &json!({})).error);
    }
}

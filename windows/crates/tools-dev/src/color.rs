//! Color Converter: sRGB, HSL, HSB, OKLCH and CMYK, plus CSS and WinUI code and WCAG contrast.

use toolshed_kit::{Opts, TextOut, TextUi, Ui};

/// An sRGB color, components 0…1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rgba {
    pub r: f64,
    pub g: f64,
    pub b: f64,
    pub a: f64,
}

const NAMED: &[(&str, &str)] = &[
    ("black", "000000"), ("white", "ffffff"), ("red", "ff0000"), ("green", "008000"), ("lime", "00ff00"), ("blue", "0000ff"),
    ("yellow", "ffff00"), ("cyan", "00ffff"), ("aqua", "00ffff"), ("magenta", "ff00ff"), ("fuchsia", "ff00ff"), ("gray", "808080"),
    ("grey", "808080"), ("silver", "c0c0c0"), ("maroon", "800000"), ("olive", "808000"), ("navy", "000080"), ("purple", "800080"),
    ("teal", "008080"), ("orange", "ffa500"), ("pink", "ffc0cb"), ("brown", "a52a2a"), ("gold", "ffd700"), ("indigo", "4b0082"),
    ("violet", "ee82ee"), ("coral", "ff7f50"), ("salmon", "fa8072"), ("tomato", "ff6347"), ("crimson", "dc143c"), ("khaki", "f0e68c"),
    ("beige", "f5f5dc"), ("ivory", "fffff0"), ("lavender", "e6e6fa"), ("turquoise", "40e0d0"), ("tan", "d2b48c"), ("chocolate", "d2691e"),
    ("skyblue", "87ceeb"), ("steelblue", "4682b4"), ("royalblue", "4169e1"), ("slategray", "708090"), ("hotpink", "ff69b4"),
    ("rebeccapurple", "663399"), ("transparent", "00000000"),
];

fn from_hex(h: &str) -> Option<Rgba> {
    if ![3, 4, 6, 8].contains(&h.len()) || !h.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let full: String = if h.len() <= 4 { h.chars().flat_map(|c| [c, c]).collect() } else { h.to_string() };
    let v = u64::from_str_radix(&full, 16).ok()?;
    let with_alpha = full.len() == 8;
    let byte = |shift: u32| ((v >> shift) & 0xff) as f64 / 255.0;
    Some(if with_alpha {
        Rgba { r: byte(24), g: byte(16), b: byte(8), a: byte(0) }
    } else {
        Rgba { r: byte(16), g: byte(8), b: byte(0), a: 1.0 }
    })
}

fn gamma(x: f64) -> f64 {
    if x <= 0.0031308 {
        12.92 * x
    } else {
        1.055 * x.powf(1.0 / 2.4) - 0.055
    }
}

fn linear(x: f64) -> f64 {
    if x <= 0.04045 {
        x / 12.92
    } else {
        ((x + 0.055) / 1.055).powf(2.4)
    }
}

/// Up to `digits` decimals, without trailing zeros.
fn trimmed(v: f64, digits: usize) -> String {
    let s = format!("{v:.digits$}");
    let s = if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.') } else { s.as_str() };
    s.to_string()
}

impl Rgba {
    pub const WHITE: Rgba = Rgba { r: 1.0, g: 1.0, b: 1.0, a: 1.0 };
    pub const BLACK: Rgba = Rgba { r: 0.0, g: 0.0, b: 0.0, a: 1.0 };

    pub fn clamped(self) -> Rgba {
        Rgba { r: self.r.clamp(0.0, 1.0), g: self.g.clamp(0.0, 1.0), b: self.b.clamp(0.0, 1.0), a: self.a.clamp(0.0, 1.0) }
    }

    /// Reads hex, rgb(), hsl(), hsb()/hsv(), oklch(), color(srgb), CSS color names, "0xRRGGBB",
    /// "r, g, b", WinUI's Color.FromArgb and SwiftUI/UIKit `red: green: blue:` initializers.
    pub fn parse(input: &str) -> Option<Rgba> {
        let lower = input.trim().to_lowercase().replace(';', "");
        let s = lower.as_str();
        if s.is_empty() {
            return None;
        }
        let name: String = s.chars().filter(|&c| c != ' ').collect();
        if let Some((_, hex)) = NAMED.iter().find(|(n, _)| *n == name) {
            return from_hex(hex);
        }
        if let Some(c) = from_hex(s.strip_prefix("0x").or_else(|| s.strip_prefix('#')).unwrap_or(s)) {
            return Some(c);
        }
        if let Some(args) = name.strip_prefix("color.fromargb(").and_then(|r| r.strip_suffix(')')) {
            let v: Vec<u8> = args
                .split(',')
                .filter_map(|p| p.strip_prefix("0x").map_or_else(|| p.parse().ok(), |h| u8::from_str_radix(h, 16).ok()))
                .collect();
            let [a, r, g, b] = v[..] else { return None };
            let unit = |x: u8| f64::from(x) / 255.0;
            return Some(Rgba { r: unit(r), g: unit(g), b: unit(b), a: unit(a) });
        }
        if s.contains("red:") && s.contains("green:") && s.contains("blue:") {
            let value = |key: &str| -> Option<f64> {
                let at = s.find(&format!("{key}:"))? + key.len() + 1;
                let number: String =
                    s[at..].trim_start_matches(' ').chars().take_while(|c| c.is_numeric() || *c == '.' || *c == '-').collect();
                number.parse().ok()
            };
            let (r, g, b) = (value("red")?, value("green")?, value("blue")?);
            let a = value("alpha").or_else(|| value("opacity")).unwrap_or(1.0);
            return Some(Rgba { r, g, b, a }.clamped());
        }
        let mut function: String = s.chars().take_while(|c| c.is_alphabetic()).collect();
        let mut body = s.trim_start_matches(|c: char| c.is_alphabetic()).trim_matches(['(', ')', ' ']);
        if function == "color" {
            body = body.trim_start().strip_prefix("srgb")?;
            function = "srgb".into();
        }
        // "1 2 3 / 50%", "1, 2, 3, 0.5" → numbers, with percent flags.
        let spaced = body.replace(['/', ','], " ");
        let tokens: Vec<&str> = spaced.split_whitespace().collect();
        // Angles become degrees, and "none" counts as 0.
        let values: Vec<(f64, bool)> = tokens
            .iter()
            .filter_map(|t| {
                if *t == "none" && function == "oklch" {
                    return Some((0.0, false));
                }
                let number = t.trim_end_matches(|c: char| c.is_alphabetic() || c == '%');
                let unit = &t[number.len()..];
                let scale = match unit {
                    "" | "%" | "deg" => 1.0,
                    "grad" => 0.9,
                    "rad" => 180.0 / std::f64::consts::PI,
                    "turn" => 360.0,
                    _ => return None,
                };
                let n: f64 = number.parse().ok()?;
                n.is_finite().then_some((n * scale, unit == "%"))
            })
            .collect();
        if values.len() != tokens.len() || values.len() < 3 {
            return None;
        }
        let alpha = values.get(3).map_or(1.0, |&(v, percent)| if percent { v / 100.0 } else { v });
        let unit = |v: (f64, bool), max: f64| if v.1 { v.0 / 100.0 } else { v.0 / max };
        match function.as_str() {
            "rgb" | "rgba" | "" => Some(
                Rgba { r: unit(values[0], 255.0), g: unit(values[1], 255.0), b: unit(values[2], 255.0), a: alpha }.clamped(),
            ),
            "srgb" => Some(Rgba { r: unit(values[0], 1.0), g: unit(values[1], 1.0), b: unit(values[2], 1.0), a: alpha }.clamped()),
            "hsl" | "hsla" => Some(Rgba::from_hsl(values[0].0, unit(values[1], 100.0), unit(values[2], 100.0), alpha)),
            "hsb" | "hsv" => Some(Rgba::from_hsb(values[0].0, unit(values[1], 100.0), unit(values[2], 100.0), alpha)),
            "oklch" => {
                let l = unit(values[0], 1.0);
                let c = if values[1].1 { values[1].0 / 100.0 * 0.4 } else { values[1].0 };
                Some(Rgba::from_oklch(l, c, values[2].0, alpha))
            }
            _ => None,
        }
    }

    fn from_hsl(h: f64, s: f64, l: f64, a: f64) -> Rgba {
        let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
        Rgba::from_hue(h, c, l - c / 2.0, a)
    }

    fn from_hsb(h: f64, s: f64, b: f64, a: f64) -> Rgba {
        let c = b * s;
        Rgba::from_hue(h, c, b - c, a)
    }

    fn from_hue(h: f64, c: f64, m: f64, a: f64) -> Rgba {
        let hp = (h % 360.0 + 360.0) % 360.0 / 60.0;
        let x = c * (1.0 - (hp % 2.0 - 1.0).abs());
        let (r, g, b) = match hp as i64 {
            0 => (c, x, 0.0),
            1 => (x, c, 0.0),
            2 => (0.0, c, x),
            3 => (0.0, x, c),
            4 => (x, 0.0, c),
            _ => (c, 0.0, x),
        };
        Rgba { r: r + m, g: g + m, b: b + m, a }.clamped()
    }

    /// A color sRGB can't show keeps its lightness and hue and loses only as much chroma as it has
    /// to. Clipping red, green and blue separately would shift all three.
    pub fn from_oklch(l: f64, c: f64, h: f64, a: f64) -> Rgba {
        if l <= 0.0 {
            return Rgba { r: 0.0, g: 0.0, b: 0.0, a }.clamped();
        }
        if l >= 1.0 {
            return Rgba { r: 1.0, g: 1.0, b: 1.0, a }.clamped();
        }
        // No sRGB color reaches a chroma of 0.4 (the most is about 0.32).
        let c = c.clamp(0.0, 0.4);
        // Clipping is fine when it barely moves the color. Without this, rounded values such as our
        // own OKLCH text for pure blue land just outside sRGB and come back visibly duller.
        let clipped = Rgba::unclamped_oklch(l, c, h, a).clamped();
        let (cl, cc, ch) = clipped.oklch_values();
        let moved = ((cl - l).powi(2) + cc * cc + c * c - 2.0 * cc * c * ((ch - h) * std::f64::consts::PI / 180.0).cos()).max(0.0).sqrt();
        if moved < 0.002 {
            return clipped;
        }
        let (mut low, mut high) = (0.0, c);
        for _ in 0..20 {
            let middle = (low + high) / 2.0;
            let color = Rgba::unclamped_oklch(l, middle, h, 1.0);
            if color == color.clamped() {
                low = middle;
            } else {
                high = middle;
            }
        }
        Rgba::unclamped_oklch(l, low, h, a).clamped()
    }

    fn unclamped_oklch(l: f64, c: f64, h: f64, a: f64) -> Rgba {
        let hr = h * std::f64::consts::PI / 180.0;
        let (big_a, big_b) = (c * hr.cos(), c * hr.sin());
        let l_ = l + 0.3963377774 * big_a + 0.2158037573 * big_b;
        let m_ = l - 0.1055613458 * big_a - 0.0638541728 * big_b;
        let s_ = l - 0.0894841775 * big_a - 1.2914855480 * big_b;
        let (lc, mc, sc) = (l_ * l_ * l_, m_ * m_ * m_, s_ * s_ * s_);
        let r = 4.0767416621 * lc - 3.3077115913 * mc + 0.2309699292 * sc;
        let g = -1.2684380046 * lc + 2.6097574011 * mc - 0.3413193965 * sc;
        let b = -0.0041960863 * lc - 0.7034186147 * mc + 1.7076147010 * sc;
        Rgba { r: gamma(r), g: gamma(g), b: gamma(b), a }
    }

    // MARK: Writing

    fn bytes(&self) -> (u8, u8, u8, u8) {
        let byte = |v: f64| (v * 255.0).round() as u8;
        (byte(self.r), byte(self.g), byte(self.b), byte(self.a))
    }

    pub fn hex(&self) -> String {
        let (r, g, b, a) = self.bytes();
        if a < 255 {
            format!("#{r:02X}{g:02X}{b:02X}{a:02X}")
        } else {
            format!("#{r:02X}{g:02X}{b:02X}")
        }
    }

    pub fn rgb(&self) -> String {
        let (r, g, b, _) = self.bytes();
        if self.a < 1.0 {
            format!("rgb({r} {g} {b} / {})", trimmed(self.a, 2))
        } else {
            format!("rgb({r}, {g}, {b})")
        }
    }

    fn hue(&self, max: f64, d: f64) -> f64 {
        if d <= 0.0 {
            return 0.0;
        }
        let h = if max == self.r {
            ((self.g - self.b) / d) % 6.0
        } else if max == self.g {
            (self.b - self.r) / d + 2.0
        } else {
            (self.r - self.g) / d + 4.0
        };
        (h * 60.0 + 360.0) % 360.0
    }

    pub fn hsl(&self) -> String {
        let (max, min) = (self.r.max(self.g).max(self.b), self.r.min(self.g).min(self.b));
        let (l, d) = ((max + min) / 2.0, max - min);
        let s = if d == 0.0 { 0.0 } else { d / (1.0 - (2.0 * l - 1.0).abs()) };
        format!("hsl({}, {}%, {}%)", self.hue(max, d).round(), (s * 100.0).round(), (l * 100.0).round())
    }

    pub fn hsb(&self) -> String {
        let max = self.r.max(self.g).max(self.b);
        let d = max - self.r.min(self.g).min(self.b);
        let s = if max == 0.0 { 0.0 } else { d / max };
        format!("hsb({}, {}%, {}%)", self.hue(max, d).round(), (s * 100.0).round(), (max * 100.0).round())
    }

    pub fn oklch_values(&self) -> (f64, f64, f64) {
        let (lr, lg, lb) = (linear(self.r), linear(self.g), linear(self.b));
        let l = (0.4122214708 * lr + 0.5363325363 * lg + 0.0514459929 * lb).cbrt();
        let m = (0.2119034982 * lr + 0.6806995451 * lg + 0.1073969566 * lb).cbrt();
        let s = (0.0883024619 * lr + 0.2817188376 * lg + 0.6299787005 * lb).cbrt();
        let big_l = 0.2104542553 * l + 0.7936177850 * m - 0.0040720468 * s;
        let a = 1.9779984951 * l - 2.4285922050 * m + 0.4505937099 * s;
        let b = 0.0259040371 * l + 0.7827717662 * m - 0.8086757660 * s;
        let c = (a * a + b * b).sqrt();
        let h = if c < 0.0001 { 0.0 } else { (b.atan2(a) * 180.0 / std::f64::consts::PI + 360.0) % 360.0 };
        (big_l, c, h)
    }

    pub fn oklch(&self) -> String {
        let (l, c, h) = self.oklch_values();
        let alpha = if self.a < 1.0 { format!(" / {}", trimmed(self.a, 2)) } else { String::new() };
        format!("oklch({}% {} {}{alpha})", trimmed(l * 100.0, 1), trimmed(c, 3), trimmed(h, 1))
    }

    pub fn cmyk(&self) -> String {
        let k = 1.0 - self.r.max(self.g).max(self.b);
        if k >= 1.0 {
            return "cmyk(0%, 0%, 0%, 100%)".into();
        }
        let p = |v: f64| ((1.0 - v - k) / (1.0 - k) * 100.0).round();
        format!("cmyk({}%, {}%, {}%, {}%)", p(self.r), p(self.g), p(self.b), (k * 100.0).round())
    }

    /// CSS Color 4 `color()`, the code form that keeps three decimals.
    pub fn css(&self) -> String {
        let alpha = if self.a < 1.0 { format!(" / {}", trimmed(self.a, 3)) } else { String::new() };
        format!("color(srgb {} {} {}{alpha})", trimmed(self.r, 3), trimmed(self.g, 3), trimmed(self.b, 3))
    }

    pub fn winui(&self) -> String {
        let (r, g, b, a) = self.bytes();
        format!("Color.FromArgb({a}, {r}, {g}, {b})")
    }

    /// XAML puts alpha first.
    pub fn xaml(&self) -> String {
        let (r, g, b, a) = self.bytes();
        format!("#{a:02X}{r:02X}{g:02X}{b:02X}")
    }

    /// WCAG relative luminance.
    pub fn luminance(&self) -> f64 {
        0.2126 * linear(self.r) + 0.7152 * linear(self.g) + 0.0722 * linear(self.b)
    }

    pub fn contrast(&self, other: &Rgba) -> f64 {
        let (x, y) = (self.luminance(), other.luminance());
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    }
}

pub fn verdict(ratio: f64) -> &'static str {
    if ratio >= 7.0 {
        "AAA"
    } else if ratio >= 4.5 {
        "AA"
    } else if ratio >= 3.0 {
        "AA large text only"
    } else {
        "Fails"
    }
}

pub fn ui() -> Ui {
    TextUi::new()
        .labels("Color", "Formats")
        .placeholder("#FF8800, rgb(255 136 0), hsl(32 100% 50%), oklch(…), coral")
        .sample("#0A84FF")
        .own_view()
        .ui()
}

/// The swatch and the two "Aa" contrast samples. Every value in it is a number we computed.
fn swatch(c: &Rgba) -> String {
    let (r, g, b, _) = c.bytes();
    let color = format!("rgba({r},{g},{b},{})", trimmed(c.a, 3));
    let sample = |background: &str| {
        format!(
            "<span style=\"display:inline-block;width:64px;height:48px;line-height:48px;text-align:center;border-radius:8px;\
             border:1px solid #8886;font-size:22px;font-weight:700;color:{color};background:{background}\">Aa</span>"
        )
    };
    format!(
        "<div style=\"display:flex;gap:12px\"><span style=\"display:inline-block;width:64px;height:48px;border-radius:8px;\
         border:1px solid #8886;background:{color}\"></span>{}{}</div>",
        sample("#fff"),
        sample("#000")
    )
}

pub fn run(input: &str, _opts: &Opts) -> TextOut {
    let Some(c) = Rgba::parse(input) else {
        let help = "Type a color in any format: hex, rgb, hsl, hsb, oklch, or a CSS name.";
        return if input.trim().is_empty() { TextOut::text(help) } else { TextOut::error(help) };
    };
    let mut out = TextOut::rows(vec![
        ("HEX", c.hex()),
        ("RGB", c.rgb()),
        ("HSL", c.hsl()),
        ("HSB / HSV", c.hsb()),
        ("OKLCH", c.oklch()),
        ("CMYK", c.cmyk()),
        ("CSS", c.css()),
        ("WinUI", c.winui()),
        ("XAML", c.xaml()),
    ]);
    for (label, background) in [("On white", Rgba::WHITE), ("On black", Rgba::BLACK)] {
        let ratio = c.contrast(&background);
        out = out.with_row(label, format!("{ratio:.2}:1 · {}", verdict(ratio)));
    }
    out.output = c.hex();
    out.with_html(swatch(&c))
}

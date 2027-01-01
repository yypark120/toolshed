//! Character rules shared by the tools, matching what the Mac app gets from Swift's `Character`
//! and Foundation's `CharacterSet`, so counts and splits come out the same on both systems.

use std::cmp::Ordering;
use unicode_properties::{GeneralCategory, UnicodeGeneralCategory};
use unicode_segmentation::UnicodeSegmentation;

/// The text as Swift `Character`s (extended grapheme clusters).
pub fn graphemes(s: &str) -> impl Iterator<Item = &str> {
    s.graphemes(true)
}

pub fn count(s: &str) -> usize {
    s.graphemes(true).count()
}

/// `CharacterSet.whitespaces`: the space separators and tab, but no line breaks.
pub fn is_space(c: char) -> bool {
    c == '\t' || c.general_category() == GeneralCategory::SpaceSeparator
}

/// `trimmingCharacters(in: .whitespaces)`.
pub fn trim_spaces(s: &str) -> &str {
    s.trim_matches(is_space)
}

/// `CharacterSet.newlines`.
pub fn is_newline(c: char) -> bool {
    matches!(c, '\u{A}'..='\u{D}' | '\u{85}' | '\u{2028}' | '\u{2029}')
}

/// `trimmingCharacters(in: .whitespacesAndNewlines)`.
pub fn trim_all(s: &str) -> &str {
    s.trim_matches(|c| is_space(c) || is_newline(c))
}

/// Thousands separators the way `Int.formatted()` writes them in English.
pub fn grouped(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// `NSString.compare(_:options:)` for the options the Mac app uses: digits compared as numbers,
/// case ignored, and a tie between strings that differ only in case broken by their code points.
pub fn mac_compare(a: &str, b: &str, ignore_case: bool, numeric: bool, forced: bool) -> Ordering {
    use unicode_normalization::UnicodeNormalization;
    let fold = |s: &str| -> Vec<char> {
        if ignore_case {
            s.nfd().flat_map(char::to_lowercase).collect()
        } else {
            s.nfd().collect()
        }
    };
    let (x, y) = (fold(a), fold(b));
    let (mut i, mut j) = (0, 0);
    while i < x.len() && j < y.len() {
        if numeric && x[i].is_ascii_digit() && y[j].is_ascii_digit() {
            let (si, sj) = (i, j);
            while i < x.len() && x[i].is_ascii_digit() {
                i += 1;
            }
            while j < y.len() && y[j].is_ascii_digit() {
                j += 1;
            }
            let strip = |run: &[char]| -> Vec<char> {
                let zeros = run.iter().take_while(|c| **c == '0').count();
                run[zeros.min(run.len().saturating_sub(1))..].to_vec()
            };
            let (p, q) = (strip(&x[si..i]), strip(&y[sj..j]));
            let order = p.len().cmp(&q.len()).then_with(|| p.cmp(&q));
            if order != Ordering::Equal {
                return order;
            }
            continue;
        }
        if x[i] != y[j] {
            return x[i].cmp(&y[j]);
        }
        i += 1;
        j += 1;
    }
    let rest = (x.len() - i).cmp(&(y.len() - j));
    if rest != Ordering::Equal || !forced {
        return rest;
    }
    a.cmp(b)
}

/// The system's secure random bytes.
pub fn random_bytes(buf: &mut [u8]) -> Result<(), String> {
    getrandom::fill(buf).map_err(|_| "Couldn't get secure random numbers from Windows.".to_string())
}

/// A uniform secure random number below `bound` (which must not be 0).
pub fn random_below(bound: u64) -> Result<u64, String> {
    // Reject the few values that would make some results more likely than others.
    let zone = u64::MAX - (u64::MAX % bound + 1) % bound;
    loop {
        let mut buf = [0u8; 8];
        random_bytes(&mut buf)?;
        let n = u64::from_le_bytes(buf);
        if n <= zone {
            return Ok(n % bound);
        }
    }
}

/// SplitMix64, the Mac app's repeatable random source, with the Swift standard library's way of
/// drawing a number below a bound, so a seed gives the same sequence on both systems.
pub struct SeededRandom {
    state: u64,
}

impl SeededRandom {
    pub fn new(seed: u64) -> Self {
        SeededRandom { state: seed }
    }

    pub fn next(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// `RandomNumberGenerator.next(upperBound:)` (Lemire's method).
    pub fn below(&mut self, bound: u64) -> u64 {
        if bound == 0 {
            return 0;
        }
        let mut m = (self.next() as u128) * (bound as u128);
        if (m as u64) < bound {
            let t = bound.wrapping_neg() % bound;
            while (m as u64) < t {
                m = (self.next() as u128) * (bound as u128);
            }
        }
        (m >> 64) as u64
    }

    /// `Int.random(in: low...high, using:)`.
    pub fn between(&mut self, low: u64, high: u64) -> u64 {
        low + self.below(high - low + 1)
    }
}

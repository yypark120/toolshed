//! Timestamp Converter, and the date formats it shares with the JWT Decoder.

use chrono::{DateTime, Datelike, FixedOffset, Months, NaiveDate, NaiveDateTime, Offset, TimeZone, Utc};
use std::time::{SystemTime, UNIX_EPOCH};
use toolshed_kit::{Opts, TextOut, TextUi, Ui};

pub fn now_seconds() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

fn utc(seconds: f64) -> Option<DateTime<Utc>> {
    let whole = seconds.floor();
    DateTime::from_timestamp(whole as i64, ((seconds - whole) * 1e9).min(999_999_999.0) as u32)
}

/// The PC's UTC offset at that moment. Windows only keeps time zone rules for some years; outside
/// them the offset of January 2000 is used.
fn offset_at(moment: NaiveDateTime) -> FixedOffset {
    let usable = if (1601..=9999).contains(&moment.year()) {
        moment
    } else {
        NaiveDate::from_ymd_opt(2000, 1, 1).and_then(|d| d.and_hms_opt(12, 0, 0)).unwrap_or(moment)
    };
    chrono::Local.offset_from_utc_datetime(&usable).fix()
}

fn local(seconds: f64) -> Option<NaiveDateTime> {
    let moment = utc(seconds)?.naive_utc();
    moment.checked_add_offset(offset_at(moment))
}

/// The moment a wall-clock time on this PC happened. Times skipped by daylight saving count as the
/// hour before.
fn from_local(wall: NaiveDateTime) -> Option<f64> {
    let guess = offset_at(wall);
    let moment = wall.checked_sub_offset(guess)?;
    let moment = wall.checked_sub_offset(offset_at(moment))?;
    Some(moment.and_utc().timestamp() as f64)
}

/// Reads a Unix time (seconds, milliseconds or microseconds, by size), an ISO 8601 date, a few
/// common local formats, or "now". Returns Unix seconds.
pub fn parse(text: &str) -> Option<f64> {
    let t = text.trim_matches(crate::chars::is_space);
    if t.eq_ignore_ascii_case("now") {
        return Some(now_seconds().floor());
    }
    if let Ok(n) = t.parse::<f64>() {
        // Guess the unit from the size: s, ms, µs.
        let seconds = if n > 1e14 {
            n / 1e6
        } else if n > 1e11 {
            n / 1000.0
        } else {
            n
        };
        // Beyond ±100,000 years the date can't be shown.
        return (seconds.is_finite() && seconds.abs() < 3e12).then_some(seconds);
    }
    let with_zone = DateTime::parse_from_rfc3339(t).or_else(|_| DateTime::parse_from_str(t, "%Y-%m-%dT%H:%M:%S%z"));
    if let Ok(d) = with_zone {
        return Some(d.timestamp() as f64 + f64::from(d.timestamp_subsec_millis()) / 1000.0);
    }
    for format in ["%Y-%m-%d %H:%M:%S", "%Y-%m-%dT%H:%M:%S"] {
        if let Ok(d) = NaiveDateTime::parse_from_str(t, format) {
            return from_local(d);
        }
    }
    for format in ["%Y-%m-%d", "%m/%d/%Y"] {
        if let Ok(d) = NaiveDate::parse_from_str(t, format) {
            return from_local(d.and_hms_opt(0, 0, 0)?);
        }
    }
    None
}

/// "EST" for the US zones (as the Mac writes them), "GMT+9" elsewhere.
fn zone_name(seconds: f64) -> String {
    let Some(moment) = utc(seconds).map(|d| d.naive_utc()) else { return String::new() };
    let offset = offset_at(moment).local_minus_utc();
    let jan = NaiveDate::from_ymd_opt(moment.year(), 1, 1).and_then(|d| d.and_hms_opt(12, 0, 0));
    let jul = NaiveDate::from_ymd_opt(moment.year(), 7, 1).and_then(|d| d.and_hms_opt(12, 0, 0));
    let standard = match (jan, jul) {
        (Some(a), Some(b)) => offset_at(a).local_minus_utc().min(offset_at(b).local_minus_utc()),
        _ => offset,
    };
    let daylight = offset > standard;
    let zone = standard_zone_name();
    for (windows, letter) in [
        ("Eastern Standard Time", "E"),
        ("US Eastern Standard Time", "E"),
        ("Central Standard Time", "C"),
        ("Mountain Standard Time", "M"),
        ("US Mountain Standard Time", "M"),
        ("Pacific Standard Time", "P"),
        ("Alaskan Standard Time", "AK"),
        ("Hawaiian Standard Time", "H"),
    ] {
        if zone == windows {
            return format!("{letter}{}", if daylight { "DT" } else { "ST" });
        }
    }
    if offset == 0 {
        return "GMT".into();
    }
    let (sign, abs) = (if offset < 0 { '-' } else { '+' }, offset.unsigned_abs());
    match (abs % 3600) / 60 {
        0 => format!("GMT{sign}{}", abs / 3600),
        m => format!("GMT{sign}{}:{m:02}", abs / 3600),
    }
}

/// The Windows key name of the PC's time zone, e.g. "Eastern Standard Time".
#[cfg(windows)]
fn standard_zone_name() -> String {
    use windows::Win32::System::Time::{GetDynamicTimeZoneInformation, DYNAMIC_TIME_ZONE_INFORMATION};
    let mut info = DYNAMIC_TIME_ZONE_INFORMATION::default();
    unsafe { GetDynamicTimeZoneInformation(&mut info) };
    let len = info.TimeZoneKeyName.iter().position(|&c| c == 0).unwrap_or(info.TimeZoneKeyName.len());
    String::from_utf16_lossy(&info.TimeZoneKeyName[..len])
}

#[cfg(not(windows))]
fn standard_zone_name() -> String {
    String::new()
}

/// "Jan 1, 2027 at 12:00:00 PM"
pub fn medium(seconds: f64) -> Option<String> {
    local(seconds).map(|d| d.format("%b %-d, %Y at %-I:%M:%S %p").to_string())
}

/// "Friday, January 1, 2027 at 12:00:00 PM EST"
pub fn complete(seconds: f64) -> Option<String> {
    local(seconds).map(|d| format!("{} {}", d.format("%A, %B %-d, %Y at %-I:%M:%S %p"), zone_name(seconds)))
}

/// "in 3 days", "yesterday", "2 years ago": the largest calendar unit between two wall-clock times.
pub fn relative(target: NaiveDateTime, now: NaiveDateTime) -> String {
    let future = target > now;
    let (from, to) = if future { (now, target) } else { (target, now) };
    let mut months = (to.year() as i64 - from.year() as i64) * 12 + to.month() as i64 - from.month() as i64;
    if months > 0 && from.checked_add_months(Months::new(months as u32)).is_none_or(|d| d > to) {
        months -= 1;
    }
    let seconds = (to - from).num_seconds();
    let (value, unit) = if months >= 12 {
        (months / 12, "year")
    } else if months > 0 {
        (months, "month")
    } else if seconds >= 7 * 86_400 {
        (seconds / (7 * 86_400), "week")
    } else if seconds >= 86_400 {
        (seconds / 86_400, "day")
    } else if seconds >= 3600 {
        (seconds / 3600, "hour")
    } else if seconds >= 60 {
        (seconds / 60, "minute")
    } else {
        (seconds, "second")
    };
    match (value, unit) {
        (0, _) => "now".into(),
        (1, "day") => if future { "tomorrow" } else { "yesterday" }.into(),
        (1, "year" | "month" | "week") => format!("{} {unit}", if future { "next" } else { "last" }),
        _ => {
            let plural = if value == 1 { "" } else { "s" };
            if future {
                format!("in {value} {unit}{plural}")
            } else {
                format!("{value} {unit}{plural} ago")
            }
        }
    }
}

pub fn ui() -> Ui {
    TextUi::new()
        .labels("Timestamp or date", "Conversions")
        .placeholder("1700000000, 1700000000000, 2025-01-31T12:00:00Z, or now")
        .sample(&(now_seconds() as i64).to_string())
        .own_view()
        .ui()
}

pub fn run(input: &str, _opts: &Opts) -> TextOut {
    let unreadable = || TextOut::error("Can't read that as a timestamp or date.");
    let Some(seconds) = parse(input) else { return unreadable() };
    let (Some(moment), Some(wall)) = (utc(seconds), local(seconds)) else { return unreadable() };
    let mut out = TextOut::rows(vec![
        ("Unix (s)", (seconds.trunc() as i64).to_string()),
        ("Unix (ms)", ((seconds * 1000.0).trunc() as i64).to_string()),
        ("ISO 8601", moment.format("%Y-%m-%dT%H:%M:%SZ").to_string()),
    ]);
    if let Some(s) = complete(seconds) {
        out = out.with_row("Local", s);
    }
    if let Some(now) = local(now_seconds().floor()) {
        out = out.with_row("Relative", relative(wall, now));
    }
    out
}

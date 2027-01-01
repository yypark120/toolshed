//! Clean Links: strips tracking parameters from web links found anywhere in the text. Only the
//! query is rewritten, so everything else stays exactly as it was typed.

use linkify::{LinkFinder, LinkKind};
use toolshed_kit::{Opts, TextOut, TextUi, Ui};

const TRACKERS: &[&str] = &[
    "fbclid", "gclid", "gclsrc", "dclid", "msclkid", "mc_cid", "mc_eid", "igshid", "igsh", "si", "yclid", "_hsenc", "_hsmi",
    "mkt_tok", "oly_anon_id", "oly_enc_id", "vero_id", "wickedid", "twclid", "ttclid", "ref_src", "ref_url", "spm", "share_id",
    "trk", "trkCampaign", "sc_campaign", "s_cid", "_ga", "_gl", "ved", "ei",
];

fn is_tracker(raw_name: &str) -> bool {
    let mut bytes = Vec::with_capacity(raw_name.len());
    let raw = raw_name.as_bytes();
    let mut i = 0;
    while i < raw.len() {
        let hex = raw.get(i + 1..i + 3).and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok());
        match hex {
            Some(b) if raw[i] == b'%' => {
                bytes.push(b);
                i += 3;
            }
            _ => {
                bytes.push(raw[i]);
                i += 1;
            }
        }
    }
    let exact = String::from_utf8_lossy(&bytes);
    let lower = exact.to_lowercase();
    lower.starts_with("utm_") || TRACKERS.contains(&exact.as_ref()) || TRACKERS.contains(&lower.as_str())
}

/// The `/dp/ASIN` part of an Amazon product path, which is all such a link needs.
fn asin(path: &str) -> Option<&str> {
    path.match_indices("/dp/").find_map(|(i, _)| {
        let id = path.as_bytes().get(i + 4..i + 14)?;
        id.iter().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit()).then(|| &path[i..i + 14])
    })
}

/// The cleaned link, or `None` if there's nothing to remove (or it isn't a web link).
fn clean_url(url: &str) -> Option<String> {
    let after_scheme = match url.split_once("://") {
        Some((scheme, _)) if scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https") => scheme.len() + 3,
        Some(_) => return None,
        None => 0,
    };
    let (rest, fragment) = url.split_at(url.find('#').unwrap_or(url.len()));
    let (before_query, query) = match rest.split_once('?') {
        Some((a, b)) => (a, Some(b)),
        None => (rest, None),
    };
    let path_at = before_query.get(after_scheme..)?.find('/').map_or(before_query.len(), |i| i + after_scheme);
    let (origin, path) = before_query.split_at(path_at);
    let host = origin[after_scheme..].rsplit('@').next().unwrap_or("").to_ascii_lowercase();

    let kept: Option<Vec<&str>> = query.map(|q| q.split('&').filter(|item| !is_tracker(item.split('=').next().unwrap_or(item))).collect());
    let mut new_path = path;
    let mut new_query = kept.filter(|k| !k.is_empty()).map(|k| k.join("&"));
    if host.contains("amazon.") {
        if let Some(short) = asin(path) {
            new_path = short;
            new_query = None;
        }
    }
    if new_path == path && new_query.as_deref() == query {
        return None;
    }
    let mut out = format!("{origin}{new_path}");
    if let Some(q) = new_query {
        out.push('?');
        out.push_str(&q);
    }
    out.push_str(fragment);
    Some(out)
}

pub fn clean(text: &str) -> String {
    let mut finder = LinkFinder::new();
    finder.kinds(&[LinkKind::Url]).url_must_have_scheme(false);
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    for link in finder.links(text) {
        // The domain of an email address isn't a link.
        if !link.as_str().contains("://") && text[..link.start()].ends_with('@') {
            continue;
        }
        if let Some(cleaned) = clean_url(link.as_str()) {
            out.push_str(&text[last..link.start()]);
            out.push_str(&cleaned);
            last = link.end();
        }
    }
    out.push_str(&text[last..]);
    out
}

pub fn ui() -> Ui {
    TextUi::new().labels("Text or links", "Cleaned").accepts(&["txt", "md"]).ui()
}

pub fn run(input: &str, _opts: &Opts) -> TextOut {
    TextOut::text(clean(input))
}

//! Search-quality regression tests. Run: cargo run -p toolshed-core --bin searchcheck
//! Add a query to see how it scores: cargo run -p toolshed-core --bin searchcheck "shrink my vid"

use std::collections::HashSet;
use std::time::Instant;
use toolshed_core::{uti, Catalog, IntentSearch};

/// (query, expected tool id, must be within top N). The same cases as the Mac app's searchcheck,
/// minus the Mac category. A case whose tool isn't in the Windows catalog is skipped.
const CASES: &[(&str, &str, usize)] = &[
    // Phrasings not copied verbatim from the catalog.
    ("I need to make this video smaller so I can email it", "compress-video", 1),
    ("shrink my vid", "compress-video", 1),
    ("compress pdf", "compress-pdf", 1),
    ("compress photos for my blog", "compress-images", 1),
    ("my pdf is huge", "compress-pdf", 3),
    ("zip up a folder", "zip-unzip", 1),
    ("open a .rar", "zip-unzip", 1),
    ("heic to jpg", "convert-images", 1),
    ("convert my iphone pics to jpeg", "convert-images", 1),
    ("mov to mp4", "convert-video", 1),
    ("mp4 to mp3", "extract-audio", 1),
    ("wav to mp3", "convert-audio", 1),
    ("get rid of the background in this photo", "remove-background", 1),
    ("remove background noise", "clean-audio", 1),
    ("take the sound off a video", "mute-video", 1),
    ("put music behind my video", "replace-audio", 1),
    ("combine pdfs", "merge-pdfs", 1),
    ("stitch together a few clips", "merge-videos", 1),
    ("cut the first 5 seconds off my video", "trim-video", 1),
    ("trim a song", "trim-audio", 1),
    ("make a gif", "video-to-gif", 1),
    ("speed up a clip 2x", "change-speed", 1),
    ("rotate a sideways photo", "rotate-images", 1),
    ("rotate a video", "crop-rotate-video", 1),
    ("youtube download", "download-video", 1),
    ("save a tiktok", "download-video", 1),
    ("record my screen", "record-screen", 1),
    ("record a voice memo", "record-audio", 1),
    ("transcribe my lecture recording", "transcribe", 1),
    ("copy text from a screenshot", "extract-text", 1),
    ("copy text off my screen", "capture-text", 1),
    ("translate to english", "translate", 1),
    ("read this out loud", "text-to-speech", 1),
    ("how many words", "word-counter", 1),
    ("strip gps from pictures", "remove-metadata", 1),
    ("blur faces", "blur-faces", 1),
    ("eyedropper", "color-picker", 1),
    ("what's the hex of a color on screen", "color-picker", 1),
    ("make my screenshot pretty", "beautify-screenshot", 1),
    ("scan a receipt", "scan-document", 1),
    ("sign a contract", "sign-pdf", 1),
    ("fill out a form", "fill-forms", 1),
    ("ocr a scanned pdf", "ocr-pdf", 1),
    ("split pdf into pages", "split-pdf", 1),
    ("reorder pages", "organize-pdf", 1),
    ("delete a page from a pdf", "delete-pages", 1),
    ("pdf to jpg", "pdf-to-images", 1),
    ("jpg to pdf", "images-to-pdf", 1),
    ("docx to pdf", "word-to-pdf", 1),
    ("convert my slides to pdf", "powerpoint-to-pdf", 1),
    ("excel to pdf", "excel-to-pdf", 1),
    ("save website as pdf", "webpage-to-pdf", 1),
    ("markdown to pdf", "markdown-to-pdf", 1),
    ("password protect a pdf", "add-password", 1),
    ("unlock pdf", "remove-password", 1),
    ("make a qr code for my site", "qr-code", 1),
    ("rename 200 photos", "batch-rename", 1),
    ("find duplicate photos", "find-duplicates", 1),
    ("clean my downloads folder", "organize-downloads", 1),
    ("prettify json", "json-formatter", 1),
    ("base64 decode", "base64", 1),
    ("sha256 checksum", "hash-generator", 1),
    ("generate uuid", "uuid-generator", 1),
    ("decode jwt", "jwt-decoder", 1),
    ("epoch to date", "timestamp-converter", 1),
    ("compare two texts", "diff-checker", 1),
    ("test regex", "regex-tester", 1),
    ("remove utm from link", "clean-links", 1),
    ("lorem ipsum", "lorem-ipsum", 1),
    ("generate a strong password", "password-generator", 1),
    ("csv to json", "csv-json", 1),
    ("weird invisible character", "unicode-inspector", 1),
    ("mouse coordinates on screen", "coordinate-picker", 1),
    ("grab frames from a video", "extract-frames", 1),
    ("change resolution to 1080p", "resize-video", 1),
    ("what codec is this", "media-info", 1),
    ("resize images to 800px", "resize-images", 1),
    // Newer tools, phrased differently from their catalog phrases.
    ("crop my picture to a square", "crop-images", 1),
    ("crop a screenshot", "crop-images", 1),
    ("crop image 16:9", "crop-images", 1),
    ("get rid of the white border around my image", "crop-images", 3),
    ("stitch my screenshots into one long picture", "stitch-images", 1),
    ("two photos side by side", "stitch-images", 1),
    ("what is 70 fahrenheit in celsius", "unit-converter", 1),
    ("lbs to kg", "unit-converter", 1),
    ("put a watermark on my photos", "watermark", 1),
    ("add my logo to a pdf", "watermark", 1),
    ("stamp DRAFT across every page", "watermark-pdf", 1),
    ("number pages in a pdf", "page-numbers", 1),
    ("add page numbers", "page-numbers", 1),
    ("page x of y footer", "page-numbers", 3),
    ("redact", "redact-pdf", 1),
    ("black out my bank account number in a pdf", "redact-pdf", 1),
    ("hide an email address in a document", "redact-pdf", 1),
    ("caption my video", "add-subtitles", 1),
    ("subtitles", "add-subtitles", 1),
    ("put subtitles on a youtube video I made", "add-subtitles", 1),
    ("burn in captions", "add-subtitles", 1),
    ("shaky video", "stabilize-video", 1),
    ("stabilise footage", "stabilize-video", 1),
    ("reverse clip", "reverse-video", 1),
    ("play backwards", "reverse-video", 1),
    ("boomerang", "reverse-video", 1),
    ("normalise volume", "even-loudness", 1),
    ("audio too quiet", "even-loudness", 1),
    ("same volume for all my episodes", "even-loudness", 1),
    ("lufs", "even-loudness", 1),
    ("make text all caps", "change-case", 1),
    ("uppercase", "change-case", 1),
    ("camelcase to snake_case", "change-case", 1),
    ("title case a headline", "change-case", 1),
    ("alphabetise my list", "sort-lines", 1),
    ("remove duplicate lines", "sort-lines", 1),
    ("dedupe a list", "sort-lines", 1),
    ("randomize a list of names", "sort-lines", 1),
    ("find and replace", "find-replace-files", 1),
    ("replace text in all files in a folder", "find-replace-files", 1),
    ("search and replace in my code", "find-replace-files", 1),
    ("hex to rgb", "color-converter", 1),
    ("convert colour to hsl", "color-converter", 1),
    ("contrast checker", "color-contrast", 1),
    ("rgb to oklch", "color-converter", 1),
    ("url encode", "url-encode", 1),
    ("urldecode", "url-encode", 1),
    ("decode %20 in a link", "url-encode", 1),
    // The new tools mustn't steal the old ones' searches.
    ("crop a pdf", "crop-pdf", 1),
    ("crop a video", "crop-rotate-video", 1),
    ("find duplicate files", "find-duplicates", 1),
    ("replace the audio in a video", "replace-audio", 1),
    ("blur faces in a photo", "blur-faces", 1),
    ("pick a color from the screen", "color-picker", 1),
    ("transcribe a video to text", "transcribe", 1),
    ("remove background noise from a podcast", "clean-audio", 1),
    // Typos.
    ("comprss vidoe", "compress-video", 1),
    ("mege pdfs", "merge-pdfs", 1),
    ("transcibe audio", "transcribe", 1),
    ("backgroud remover", "remove-background", 1),
    // Partial typing.
    ("remove backg", "remove-background", 1),
    ("compress vid", "compress-video", 1),
    // Excluded words and direction must not sink a tool's own phrases.
    ("clip part of a song", "trim-audio", 1),
    ("blur strangers in the background of a photo", "blur-faces", 1),
    ("make a pdf from photos", "images-to-pdf", 1),
    ("make an image from a pdf page", "pdf-to-images", 1),
    ("add numbers to pdf", "page-numbers", 1),
];

/// Cases for the Windows category (`windows/catalog/windows.json`).
const WINDOWS_CASES: &[(&str, &str, usize)] = &[
    ("is my internet slow", "speed-test", 1),
    ("how fast is my wifi", "speed-test", 1),
    ("check my ping", "speed-test", 1),
    ("how fast is my ssd", "disk-speed", 1),
    ("benchmark my usb drive", "disk-speed", 1),
    ("what did I copy earlier", "clipboard-history", 1),
    ("clipboard manager", "clipboard-history", 1),
    ("my pc is out of storage", "storage-explorer", 1),
    ("my c drive is full", "storage-explorer", 1),
    ("what's taking up space on my laptop", "storage-explorer", 1),
    ("what's my wifi password", "wifi-password", 1),
    ("qr code to join my wifi", "wifi-password", 1),
    ("battery cycle count", "battery-health", 1),
    ("is my laptop battery worn out", "battery-health", 1),
    ("keep pc awake", "keep-awake", 1),
    ("don't let my computer sleep", "keep-awake", 1),
    ("stop my laptop from hibernating", "keep-awake", 1),
    ("uninstall an app", "uninstall-app", 1),
    ("remove a program and its leftovers", "uninstall-app", 1),
    ("lock keyboard to clean it", "clean-keyboard", 1),
    ("eject all drives", "eject-disks", 1),
    ("safely remove hardware", "eject-disks", 1),
    ("app is damaged and can't be opened", "fix-damaged-app", 1),
    ("windows protected your pc", "fix-damaged-app", 1),
    ("unblock downloaded file", "fix-damaged-app", 1),
    ("reset camera permission", "reset-permissions", 1),
    ("app can't use my microphone", "reset-permissions", 1),
    ("show hidden files", "hidden-settings", 1),
    ("old right click menu", "hidden-settings", 1),
    ("taskbar on the left", "hidden-settings", 1),
    ("external monitor brightness", "display-control", 1),
    ("dim my monitor", "display-control", 1),
    ("reverse scroll on my mouse", "mouse-fixes", 1),
    ("turn off pointer precision", "mouse-fixes", 1),
    ("startup items", "login-items", 1),
    ("what launches at login", "login-items", 1),
    ("task manager startup", "login-items", 1),
    ("stop dropbox running in the background", "login-items", 1),
    ("launch at login", "login-items", 3),
];

fn main() {
    let catalog = Catalog::embedded();
    let engine = IntentSearch::new(&catalog);

    let args: Vec<String> = std::env::args().skip(1).collect();
    if !args.is_empty() {
        let query = args.join(" ");
        println!("stems: {:?}", engine.normalizer.stems(&query));
        for r in engine.search(&query, &[], 6) {
            println!("{:.3} {}", r.score, r.tool.id);
        }
        return;
    }

    let mut failures = 0;
    let mut skipped = 0;
    let mut checked = 0;
    for (query, expected, within) in CASES.iter().chain(WINDOWS_CASES) {
        if catalog.tool(expected).is_none() {
            skipped += 1;
            continue;
        }
        checked += 1;
        let results = engine.search(query, &[], 6);
        let rank = results.iter().position(|r| r.tool.id == *expected);
        if matches!(rank, Some(r) if r < *within) {
            continue;
        }
        failures += 1;
        let got: Vec<String> = results.iter().take(3).map(|r| format!("{} {:.2}", r.tool.id, r.score)).collect();
        println!("✗ \"{query}\" → expected {expected} in top {within}; got [{}]  stems={:?}", got.join(", "), engine.normalizer.stems(query));
    }

    // Ambiguous verbs should surface several tools, not a single guess.
    for (query, must) in [("compress", vec!["compress-video", "compress-images", "compress-pdf"]), ("merge", vec!["merge-pdfs", "merge-videos"])] {
        let ids: HashSet<String> = engine.search(query, &[], 6).into_iter().map(|r| r.tool.id).collect();
        if !must.iter().all(|m| ids.contains(*m)) {
            failures += 1;
            println!("✗ \"{query}\" should include {must:?}; got {ids:?}");
        }
    }

    // A dropped file should steer an ambiguous verb.
    let pdf = uti::types_of_extension("pdf");
    let mp4 = uti::types_of_extension("mp4");
    let top = |files: &[Vec<&str>]| engine.search("compress", files, 6).first().map(|r| r.tool.id.clone());
    if top(&[pdf.clone()]).as_deref() != Some("compress-pdf") {
        failures += 1;
        println!("✗ compress + dropped PDF → {:?}", top(&[pdf.clone()]));
    }
    if top(&[mp4.clone()]).as_deref() != Some("compress-video") {
        failures += 1;
        println!("✗ compress + dropped MP4 → {:?}", top(&[mp4.clone()]));
    }

    // "Send To" offers tools that fit the result, and leaves out ones that don't.
    let ids = |files: &[Vec<&str>]| -> HashSet<String> { catalog.tools_accepting(files).into_iter().map(|t| t.id.clone()).collect() };
    let for_video = ids(&[mp4.clone()]);
    if !["compress-video", "add-subtitles", "reverse-video", "transcribe"].iter().all(|i| for_video.contains(*i) || catalog.tool(i).is_none())
        || for_video.contains("compress-pdf")
        || for_video.contains("zip-unzip")
    {
        failures += 1;
        println!("✗ send-to targets for a video: {for_video:?}");
    }
    let for_pdf = ids(&[pdf.clone(), pdf.clone()]);
    if !["merge-pdfs", "watermark", "page-numbers", "extract-text"].iter().all(|i| for_pdf.contains(*i) || catalog.tool(i).is_none())
        || for_pdf.contains("compress-video")
    {
        failures += 1;
        println!("✗ send-to targets for PDFs: {for_pdf:?}");
    }
    if !catalog.tools_accepting(&[pdf, mp4]).is_empty() {
        failures += 1;
        println!("✗ no tool should take a PDF and a video together");
    }

    let total = checked + 7;
    let phrases: usize = catalog.tools.iter().map(|t| t.phrases.len()).sum();
    println!("{} tools, {phrases} phrases. {}/{total} checks passed ({skipped} skipped: tool not in the Windows catalog).", catalog.tools.len(), total - failures);

    // Timing: one keystroke's worth of search.
    let start = Instant::now();
    for _ in 0..50 {
        let _ = engine.search("make this video smaller to email", &[], 6);
    }
    println!("avg search time: {:.2} ms", start.elapsed().as_secs_f64() * 1000.0 / 50.0);
    std::process::exit(if failures == 0 { 0 } else { 1 });
}

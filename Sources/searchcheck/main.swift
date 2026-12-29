// Search-quality regression tests. Run: swift run searchcheck  (add a query to try it: swift run searchcheck "shrink my vid")
import Foundation
import ToolshedCore
import UniformTypeIdentifiers

let catalog = try Catalog.load(from: Catalog.defaultDirectory())
let engine = IntentSearch(catalog: catalog)

if CommandLine.arguments.count > 1 {
    let query = CommandLine.arguments.dropFirst().joined(separator: " ")
    print("stems:", engine.normalizer.stems(query))
    for r in engine.search(query) { print(String(format: "%.3f", r.score), r.tool.id) }
    exit(0)
}

// (query, expected tool id, must be within top N)
let cases: [(String, String, Int)] = [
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
    ("stitch my screenshots into one long picture", "stitch-images", 1),
    ("two photos side by side", "stitch-images", 1),
    ("what is 70 fahrenheit in celsius", "unit-converter", 1),
    ("lbs to kg", "unit-converter", 1),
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
    ("is my internet slow", "speed-test", 1),
    ("how fast is my ssd", "disk-speed", 1),
    ("what did I copy earlier", "clipboard-history", 1),
    ("my mac is out of storage", "storage-explorer", 1),
    ("what's my wifi password", "wifi-password", 1),
    ("battery cycle count", "battery-health", 1),
    ("keep mac awake", "keep-awake", 1),
    ("don't let my mac sleep", "keep-awake", 1),
    ("uninstall an app", "uninstall-app", 1),
    ("lock keyboard to clean it", "clean-keyboard", 1),
    ("eject all drives", "eject-disks", 1),
    ("app is damaged and can't be opened", "fix-damaged-app", 1),
    ("reset camera permission", "reset-permissions", 1),
    ("show hidden files", "hidden-settings", 1),
    ("external monitor brightness", "display-control", 1),
    ("reverse scroll on my mouse", "mouse-fixes", 1),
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
    ("startup items", "login-items", 1),
    ("what launches at login", "login-items", 1),
    ("launch agents", "login-items", 1),
    ("stop dropbox running in the background", "login-items", 1),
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
    ("launch at login", "login-items", 3),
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
]

var failures = 0
for (query, expected, within) in cases {
    let results = engine.search(query)
    let rank = results.firstIndex { $0.tool.id == expected }
    if let rank, rank < within { continue }
    failures += 1
    let got = results.prefix(3).map { "\($0.tool.id) \(String(format: "%.2f", $0.score))" }.joined(separator: ", ")
    print("✗ \"\(query)\" → expected \(expected) in top \(within); got [\(got)]  stems=\(engine.normalizer.stems(query))")
}

// Ambiguous verbs should surface several tools, not a single guess.
for (query, mustInclude) in [("compress", ["compress-video", "compress-images", "compress-pdf"]),
                             ("merge", ["merge-pdfs", "merge-videos"])] {
    let ids = Set(engine.search(query).map(\.tool.id))
    if !Set(mustInclude).isSubset(of: ids) {
        failures += 1
        print("✗ \"\(query)\" should include \(mustInclude); got \(ids.sorted())")
    }
}

// A dropped file should steer an ambiguous verb.
let droppedPDF = engine.search("compress", fileTypes: [.pdf]).first?.tool.id
if droppedPDF != "compress-pdf" { failures += 1; print("✗ compress + dropped PDF → \(droppedPDF ?? "nil")") }
let droppedMovie = engine.search("compress", fileTypes: [.mpeg4Movie]).first?.tool.id
if droppedMovie != "compress-video" { failures += 1; print("✗ compress + dropped MP4 → \(droppedMovie ?? "nil")") }

// "Send To" offers tools that fit the result, and leaves out ones that don't.
let forVideo = Set(catalog.tools(accepting: [.mpeg4Movie]).map(\.id))
if !forVideo.isSuperset(of: ["compress-video", "add-subtitles", "reverse-video", "transcribe"]) || forVideo.contains("compress-pdf")
    || forVideo.contains("zip-unzip") { failures += 1; print("✗ send-to targets for a video: \(forVideo.sorted())") }
let forPDF = Set(catalog.tools(accepting: [.pdf, .pdf]).map(\.id))
if !forPDF.isSuperset(of: ["merge-pdfs", "watermark", "page-numbers", "extract-text"]) || forPDF.contains("compress-video") {
    failures += 1; print("✗ send-to targets for PDFs: \(forPDF.sorted())")
}
if !catalog.tools(accepting: [.pdf, .mpeg4Movie]).isEmpty { failures += 1; print("✗ no tool should take a PDF and a video together") }

let total = cases.count + 7
let phraseCount = catalog.tools.reduce(0) { $0 + $1.phrases.count }
print("\(catalog.tools.count) tools, \(phraseCount) phrases. \(total - failures)/\(total) checks passed.")

// Timing: one keystroke's worth of search.
let start = Date()
for _ in 0..<50 { _ = engine.search("make this video smaller to email") }
print(String(format: "avg search time: %.2f ms", Date().timeIntervalSince(start) * 1000 / 50))
exit(failures == 0 ? 0 : 1)

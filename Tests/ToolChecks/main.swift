import ImageIO
// Headless checks for every tool's core logic. Run: ./check-tools.sh
// Compiled together with the app's Components/ and Tools/ sources; makes its own sample media.
import AppKit
import AVFoundation
import PDFKit
import CoreImage
import CoreText
import os

let work = URL(fileURLWithPath: CommandLine.arguments[1])
var fails = 0, passes = 0
func check(_ name: String, _ ok: Bool, _ detail: String = "") {
    if ok { passes += 1 } else { fails += 1; print("✗", name, detail) }
}
func f(_ n: String) -> URL { work.appendingPathComponent(n) }
func exists(_ u: URL?) -> Bool { u.map { FileManager.default.fileExists(atPath: $0.path) } ?? false }

// MARK: Sample media
let img = NSImage(size: NSSize(width: 400, height: 200), flipped: false) { _ in
    NSColor.red.setFill(); NSRect(x: 0, y: 0, width: 200, height: 200).fill()
    NSColor.blue.setFill(); NSRect(x: 200, y: 0, width: 200, height: 200).fill()
    ("Hello Toolshed 42" as NSString).draw(at: NSPoint(x: 20, y: 90), withAttributes: [.font: NSFont.boldSystemFont(ofSize: 30), .foregroundColor: NSColor.white])
    return true
}
try NSBitmapImageRep(data: img.tiffRepresentation!)!.representation(using: .png, properties: [:])!.write(to: f("test.png"))
let hasFFmpeg = FFmpeg.path != nil
if hasFFmpeg {
    try await FFmpeg.run(["-f", "lavfi", "-i", "testsrc=size=640x360:rate=30:duration=6", "-f", "lavfi", "-i", "sine=frequency=440:duration=6",
                          "-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac", "-shortest", f("clip.mp4").path])
    try await FFmpeg.run(["-f", "lavfi", "-i", "testsrc=size=320x240:rate=24:duration=3", "-c:v", "libx264", "-pix_fmt", "yuv420p", f("silent.mov").path])
    try await FFmpeg.run(["-f", "lavfi", "-i", "testsrc=size=640x280:rate=30:duration=4", "-vf", "pad=640:360:0:40:black",
                          "-c:v", "libx264", "-pix_fmt", "yuv420p", f("letterbox.mp4").path])
    try await FFmpeg.run(["-f", "lavfi", "-i", "anoisesrc=d=4:c=pink:a=0.2", "-f", "lavfi", "-i", "sine=f=300:d=4",
                          "-filter_complex", "amix=inputs=2", f("voice.wav").path])
}
func pixel(_ cg: CGImage, _ x: Int, _ y: Int) -> (Int, Int, Int) {
    let c = NSBitmapImageRep(cgImage: cg).colorAt(x: x, y: y)!.usingColorSpace(.sRGB)!
    return (Int(c.redComponent * 255), Int(c.greenComponent * 255), Int(c.blueComponent * 255))
}

// MARK: Images
do {
    let cg = try ImageFile.load(f("test.png"))
    let jpg = OutputPath.beside(f("test.png"), suffix: "", ext: "jpg")
    try ImageFile.write(cg, to: jpg, type: .jpeg, quality: 0.8)
    check("convert png → jpeg", ImageFile.type(of: jpg) == .jpeg)
    let small = try ResizeImagesTool.draw(cg, size: CGSize(width: 100, height: 50))
    check("resize", small.width == 100 && small.height == 50)
    let rot = CIContext().createCGImage(CIImage(cgImage: cg).oriented(RotateImagesTool.Turn.right.orientation), from: CGRect(x: 0, y: 0, width: 200, height: 400))!
    check("rotate 90° right puts left edge on top", pixel(rot, 100, 10).0 > 200 && pixel(rot, 100, 390).2 > 200)
    check("OCR reads text", try OCR.recognize(cg).contains("Toolshed"))
    try ImageFile.write(cg, to: f("gps.jpg"), type: .jpeg, quality: 0.9,
                        metadata: [kCGImagePropertyGPSDictionary: [kCGImagePropertyGPSLatitude: 42.28, kCGImagePropertyGPSLatitudeRef: "N"]])
    try ImageFile.write(try ImageFile.load(f("gps.jpg")), to: f("clean.jpg"), type: .jpeg, quality: 0.95)
    check("remove metadata strips GPS", ImageFile.metadata(f("gps.jpg"))[kCGImagePropertyGPSDictionary] != nil
          && ImageFile.metadata(f("clean.jpg"))[kCGImagePropertyGPSDictionary] == nil)
    // Lossless JPEG cleaning: orientation stays, everything identifying goes, odd files are left to re-encoding.
    try ImageFile.write(cg, to: f("tagged.jpg"), type: .jpeg, quality: 0.9, metadata: [
        kCGImagePropertyOrientation: 6,
        kCGImagePropertyGPSDictionary: [kCGImagePropertyGPSLatitude: 42.28, kCGImagePropertyGPSLatitudeRef: "N"],
        kCGImagePropertyExifDictionary: [kCGImagePropertyExifUserComment: "secretcomment"],
        kCGImagePropertyIPTCDictionary: [kCGImagePropertyIPTCByline: "secretauthor"]])
    let tagged = try Data(contentsOf: f("tagged.jpg")) + Data("secrettrailer".utf8)
    try tagged.write(to: f("tagged.jpg"))
    check("lossless clean accepts a camera-style JPEG", try JPEGMetadata.writeClean(f("tagged.jpg"), to: f("lossless.jpg")))
    let cleaned = (try? Data(contentsOf: f("lossless.jpg"))) ?? Data()
    check("lossless clean leaves no secrets", !cleaned.isEmpty && cleaned.range(of: Data("secret".utf8)) == nil
          && ImageFile.metadata(f("lossless.jpg"))[kCGImagePropertyGPSDictionary] == nil)
    check("lossless clean keeps orientation and pixels", try ImageFile.load(f("lossless.jpg")).width == 200
          && JPEGMetadata.samePixels(tagged, cleaned))
    let plain = try Data(contentsOf: f("clean.jpg"))
    let unknown = plain.prefix(2) + Data([0xFF, 0xE4, 0, 6, 1, 2, 3, 4]) + plain.dropFirst(2)
    let multiPicture = plain.prefix(2) + Data([0xFF, 0xE2, 0, 6]) + Data("MPF\0".utf8) + plain.dropFirst(2)
    for (name, bad) in [("truncated", plain.prefix(plain.count / 2)), ("empty", Data()), ("unknown segment", unknown),
                        ("multi-picture", multiPicture), ("stray bytes", plain.prefix(2) + Data([1, 2]) + plain.dropFirst(2))] {
        check("lossless clean refuses \(name)", JPEGMetadata.strip(Data(bad), orientation: 1) == nil)
    }
    let pretty = try BeautifyScreenshotTool.render(cg, background: 99, padding: 0.1, radius: 14, shadow: true)
    check("beautify pads and tolerates bad background index", pretty.width == 480)
    // Blur Faces: feathered ovals cover the face, leave everything else untouched.
    let face = CGRect(x: 0.3, y: 0.3, width: 0.25, height: 0.4)
    if let hard = BlurFacesTool.render(cg, faces: [face], style: .block, strength: 0.7, feather: 0),
       let soft = BlurFacesTool.render(cg, faces: [face], style: .block, strength: 0.7, feather: 0.9) {
        // Face center: x = (0.3 + 0.125) × 400 = 170, y = 100 (middle of the 200-px image).
        let center = pixel(hard, 170, 100), corner = pixel(hard, 390, 10), cornerOrig = pixel(cg, 390, 10)
        check("blur faces covers the face, leaves the rest untouched", center.0 < 40 && corner == cornerOrig)
        let probe = (170 + Int(0.25 * 400 * 0.72) + 4, 100)   // just outside the hard oval
        check("blur faces feathering softens the edge", pixel(hard, probe.0, probe.1) == pixel(cg, probe.0, probe.1)
              && pixel(soft, probe.0, probe.1) != pixel(cg, probe.0, probe.1))
    } else { check("blur faces render", false) }
    check("QR code renders", QRCodeTool.make("https://example.com", correction: "M") != nil)
} catch { check("image tools", false, "\(error)") }

// MARK: PDFs
do {
    let doc = PDFDocument()
    for _ in 0..<3 { doc.insert(PDFPage(image: img)!, at: doc.pageCount) }
    try PDFFile.save(doc, to: f("three.pdf"))
    let opened = try PDFFile.open(f("three.pdf"))
    check("page ranges", try PDFFile.parseRanges("1, 3", pageCount: 3) == [0, 2] && PDFFile.parseRanges("2-", pageCount: 3) == [1, 2])
    check("bad page ranges rejected", (try? PDFFile.parseRanges("5", pageCount: 3)) == nil && (try? PDFFile.parseRanges("3-1", pageCount: 3)) == nil
          && (try? PDFFile.parseRanges("99999999999999999999", pageCount: 3)) == nil)
    try PDFFile.write([opened.page(at: 0)!, opened.page(at: 2)!], of: [opened], to: f("extracted.pdf"))
    check("extract pages", PDFDocument(url: f("extracted.pdf"))?.pageCount == 2)
    try PDFFile.save(opened, to: f("locked.pdf"), options: [.userPasswordOption: "pw", .ownerPasswordOption: "pw"])
    check("add password", PDFDocument(url: f("locked.pdf"))!.isLocked)
    check("wrong password rejected", (try? PDFFile.open(f("locked.pdf"), password: "no")) == nil)
    let unlocked = try PDFFile.open(f("locked.pdf"), password: "pw")
    try PDFFile.write((0..<unlocked.pageCount).compactMap { unlocked.page(at: $0) }, of: [unlocked], to: f("unlocked.pdf"))
    check("remove password", !PDFDocument(url: f("unlocked.pdf"))!.isEncrypted)
    check("pdf → image", try PDFToImagesTool.render(opened.page(at: 0)!, dpi: 144).width == 800)
    let searchable = try OCRPDFTool.makeSearchable(f("three.pdf"))
    check("make PDF searchable", (PDFDocument(url: searchable)?.string ?? "").contains("Toolshed"))
    // A scan stored sideways, with a crop, a link to page 2 and nested bookmarks, built by CoreGraphics.
    var letter = CGRect(x: 0, y: 0, width: 612, height: 792), cropped = CGRect(x: 10, y: 20, width: 590, height: 700)
    let page = try PDFToImagesTool.render(opened.page(at: 0)!, dpi: 144)
    let scan = CGContext(f("flat.pdf") as CFURL, mediaBox: &letter, nil)!
    for i in 0..<2 {
        scan.beginPDFPage([kCGPDFContextCropBox: Data(bytes: &cropped, count: MemoryLayout<CGRect>.size)] as CFDictionary)
        scan.translateBy(x: 612, y: 0); scan.rotate(by: .pi / 2)
        scan.draw(page, in: CGRect(x: 0, y: 0, width: 792, height: 612))
        if i == 0 { scan.setDestination("two" as CFString, for: CGRect(x: 50, y: 50, width: 100, height: 30)) }
        else { scan.addDestination("two" as CFString, at: CGPoint(x: 0, y: 700)) }
        scan.endPDFPage()
    }
    CGPDFContextSetOutline(scan, [kCGPDFOutlineChildren: [[kCGPDFOutlineTitle: "Second", kCGPDFOutlineDestination: 2]]] as CFDictionary)
    scan.closePDF()
    // /Rotate is added by patching the page dictionaries, since rewriting with PDFKit would drop the link.
    var raw = try String(contentsOf: f("flat.pdf"), encoding: .isoLatin1)
    raw = raw.replacingOccurrences(of: "/Type /Page ", with: "/Type /Page /Rotate 90 ")
    try raw.write(to: f("sideways.pdf"), atomically: true, encoding: .isoLatin1)
    let marked = PDFDocument(url: f("sideways.pdf"))!
    check("sideways fixture is rotated", marked.page(at: 0)!.rotation == 90)
    let kept = PDFDocument(url: try OCRPDFTool.makeSearchable(f("sideways.pdf")))!
    let keptPage = kept.page(at: 0)!
    check("searchable keeps the page as displayed", keptPage.rotation == 0 && keptPage.bounds(for: .mediaBox).size == CGSize(width: 792, height: 612))
    check("searchable keeps the crop", keptPage.bounds(for: .cropBox) == CGRect(x: 20, y: 612 - 600, width: 700, height: 590), "\(keptPage.bounds(for: .cropBox))")
    let goTo = keptPage.annotations.first?.action as? PDFActionGoTo
    check("searchable keeps links", goTo?.destination.page.map(kept.index(for:)) == 1)
    check("searchable keeps bookmarks", kept.outlineRoot?.child(at: 0)?.destination?.page.map(kept.index(for:)) == 1,
          "in: \(marked.outlineRoot?.numberOfChildren ?? 0) out: \(kept.outlineRoot?.numberOfChildren ?? 0)")
    let hit = kept.findString("Toolshed", withOptions: .caseInsensitive).first
    check("searchable reads sideways pages", hit != nil)
    check("crop finds content", CropPDFTool.contentBounds(opened.page(at: 0)!) != nil)
} catch { check("pdf tools", false, "\(error)") }

// MARK: Text and developer tools (including inputs that used to crash)
let recognizerIDs = ["de-DE", "en-GB", "en-US", "fr-FR"]
check("speech language: system ID finds the recognizer's (pop-up was blank)",
      Speech.supported("en_US", among: recognizerIDs) == "en-US" && Speech.supported("fr_FR@rg=uszzzz", among: recognizerIDs) == "fr-FR")
check("speech language: unsupported region falls back",
      Speech.supported("en_KR", among: recognizerIDs) == "en-US" && Speech.supported("de_CH", among: recognizerIDs) == "de-DE"
      && Speech.supported("ko_KR", among: recognizerIDs) == "en-US" && Speech.supported("en-GB", among: recognizerIDs) == "en-GB")
check("timestamp normal", TimestampTool.parse("1700000000")?.timeIntervalSince1970 == 1700000000)
check("timestamp ms", TimestampTool.parse("1700000000000")?.timeIntervalSince1970 == 1700000000)
check("timestamp 1e30 rejected (was a crash)", TimestampTool.parse("1e30") == nil && TimestampTool.parse("-1e30") == nil)
check("JSON minify", JSONFormatterTool.format("{ \"a\" : [1, 2] }", mode: .minify, sortKeys: false).0 == "{\"a\":[1,2]}")
check("JSON invalid flagged", JSONFormatterTool.format("{a:", mode: .pretty, sortKeys: false).1)
check("JSON NaN/Infinity flagged (was a crash)", JSONFormatterTool.format("{\"a\": NaN}", mode: .pretty, sortKeys: false).1
      && JSONFormatterTool.format("Infinity", mode: .pretty, sortKeys: false).1)
let csv = CSVJSONTool.csvToJSON("name,note,v\nAda,\"hi, there\",nan\nBob,\"say \"\"yo\"\"\",3")
check("CSV → JSON quoting and nan as text (was a crash)", !csv.1 && csv.0.contains("hi, there") && csv.0.contains("\"nan\""))
check("JSON → CSV", CSVJSONTool.jsonToCSV("[{\"a\":1,\"b\":\"x,y\"}]").0 == "a,b\n1,\"x,y\"")
check("base64 round trip", Base64Tool.convert(Base64Tool.convert("héllo?", decode: false, urlSafe: true)!, decode: true, urlSafe: true) == "héllo?")
check("sha256", HashTool.hashes(Data("abc".utf8))[2].1 == "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")
check("uuid v7", UUIDTool.uuidV7().dropFirst(14).first == "7")
check("clean links", CleanLinksTool.clean("see https://example.com/p?utm_source=x&id=5&fbclid=a ok") == "see https://example.com/p?id=5 ok")
check("diff", DiffCheckerTool.diff("a\nb\nc", "a\nB\nc\nd", ignoreWhitespace: false)
      == [.same("a"), .removed("b"), .added("B"), .same("c"), .added("d")])
do {   // the line numbering and no-common-line shortcut must not change which lines the standard library picks
    var mismatches = 0
    for round in 0..<3000 {
        let alphabet = round % 3 == 0 ? 2 : 8
        func text(_ tag: String) -> [String] { (0..<Int.random(in: 0...30)).map { _ in "\(tag)\(Int.random(in: 0..<alphabet))" } }
        let old = text("a"), new = text(round % 5 == 0 ? "b" : "a")
        var removed = Set<Int>(), inserted = Set<Int>()
        for change in new.difference(from: old) {
            switch change { case .remove(let o, _, _): removed.insert(o); case .insert(let o, _, _): inserted.insert(o) }
        }
        if DiffCheckerTool.changedLines(old, new, directLimit: 0) != (removed, inserted) { mismatches += 1 }
    }
    check("diff matches the standard library", mismatches == 0, "\(mismatches) mismatches")
}
let html = Markdown.html("# T\n\n**b** `c` [l](https://x.y)\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n```\n1 < 2\n```", title: "T", style: "Clean")
check("markdown", html.contains("<h1>T</h1>") && html.contains("<strong>b</strong>") && html.contains("<td>2</td>") && html.contains("1 &lt; 2"))
check("timecode parse/format", Timecode.parse("1:05") == 65 && Timecode.format(65) == "1:05")
check("timecode absurd values safe (was a crash)", Timecode.parse("99999999999999999999") == nil && Timecode.format(1e300) == "0:00"
      && Timecode.parse("-5") == nil)
check("atempo chains", ChangeSpeedTool.atempo(4) == "atempo=2.0,atempo=2.0" && ChangeSpeedTool.atempo(0.25) == "atempo=0.5,atempo=0.5")

// MARK: Subtitle files
do {
    func texts(_ s: String) -> [String] { Subtitles.parse(s).map(\.text) }
    func line(_ s: String) -> String { texts("1\n00:00:01,000 --> 00:00:02,000\n\(s)\n").first ?? "" }
    func same(_ name: String, _ got: [String], _ want: [String]) { check("subtitles: " + name, got == want, "got \(got)") }
    for (raw, shown) in [
        (#"{\an8}Up here"#, "Up here"), (#"{\an8}{\fad(200,200)\i1}A{\i0}B"#, "AB"), ("{y:i}Slanted", "Slanted"), ("{sighs} {Not a code}", "{sighs} {Not a code}"),
        ("Tom &amp; Jerry", "Tom & Jerry"), ("&quot;Hi&quot; it&#39;s &#x266A;&nbsp;me&hellip;", "\"Hi\" it's ♪\u{A0}me…"),
        ("R&D, AT&T &1; &; &&", "R&D, AT&T &1; &; &&"), ("&amp;lt;", "&lt;"), ("&lt;i&gt;", "<i>"),
        ("<i>a</i> <FONT color=\"#fff\">b</FONT> < i >c</ i>", "a b c"), ("one<br/>two", "one\ntwo"),
        ("I <3 you, 1 < 2 > 0", "I <3 you, 1 < 2 > 0"), ("<v.loud Ann Lee>Hey</v> <c.yellow.bg>you</c><00:00:01.500> there", "Hey you there"),
        ("Open --> Save", "Open --> Save"),
    ] { same(raw, [line(raw)], [shown]) }
    same("codes with no text are skipped", texts("1\n00:00:01,000 --> 00:00:02,000\n{\\an8}<i>&nbsp;</i>\n"), [])
    let messy = "\u{FEFF}00:00:01,000 --> 00:00:02,000 X1:1 X2:2\nOne\n2\n00:00:03,000 --> 00:00:04,000\nTwo\n\nmore\n1984\n\n3\n00:00:0x,000 --> 00:00:06,000\nbroken\n\n4\n0:00:07.5-->0:00:08\nFour"
    same("SRT: missing and extra blank lines", texts(messy), ["One", "Two\nmore\n1984", "Four"])
    same("SRT: doubled carriage returns", texts("1\r\r\n00:00:01,000 --> 00:00:02,000\r\r\nA\r\r\nB\r\r\n\r\r\n2\r\r\n00:00:03,000 --> 00:00:04,000\r\r\nC"), ["A\nB", "C"])
    let vtt = "\u{FEFF}WEBVTT - Title\nKind: captions\n\nSTYLE\n::cue { color: red }\n\nREGION\nid:a\n\nNOTE hidden\n\nintro\n00:01.000\t-->\t01:00:02.000\talign:start line:0\n<v Ann>Hi\n\nNOTE\nalso hidden\n\n00:03.000 --> 00:04.000\nBye"
    check("subtitles: WebVTT headers, comments, names and settings", Subtitles.parse(vtt) == [.init(start: 1, end: 3602, text: "Hi"), .init(start: 3, end: 4, text: "Bye")])
    // From web-platform-tests, webvtt/parsing/file-parsing/tests/support/arrows.vtt
    let time = "00:00:00.000 --> 00:00:01.000"
    same("WebVTT stray arrows", texts("WEBVTT\n\n-->\n\(time)\ntext0\nfoo-->\n\(time)\ntext1\n-->foo\n\(time)\ntext2\n--->\n\(time)\ntext3\n-->-->\n\(time)\ntext4\n\(time)\ntext5\n\n00:00:00.000 -a -->\n\n00:00:00.000 -- -->\n"),
         (0...5).map { "text\($0)" })
    let korean = String.Encoding(rawValue: CFStringConvertEncodingToNSStringEncoding(CFStringEncoding(CFStringEncodings.dosKorean.rawValue)))
    for (name, encoding, text) in [("utf8", .utf8, "Où ça ?"), ("utf16", .utf16, "안녕하세요"), ("latin", .windowsCP1252, "Où ça ? C’est là, déjà"),
                                   ("korean", korean, "안녕하세요, 반갑습니다")] as [(String, String.Encoding, String)] {
        try "1\n00:00:01,000 --> 00:00:02,000\n\(text)\n".data(using: encoding)!.write(to: f("\(name).srt"))
        same("\(name) file", ((try? Subtitles.read(f("\(name).srt"))) ?? []).map(\.text), [text])
    }
}

extension Loudness {
    /// Integrated loudness in LUFS.
    static func integrated(_ url: URL) async throws -> Double {
        Double(try await measure(url, filter: chain(target: -16, evenOut: false))["input_i"] ?? "") ?? -.infinity
    }
}

// MARK: New tools and workspaces
do {
    let home = f("newtools")
    try FileManager.default.createDirectory(at: home, withIntermediateDirectories: true)
    let pic = home.appendingPathComponent("pic.png")
    try FileManager.default.copyItem(at: f("test.png"), to: pic)
    let source = try ImageFile.load(pic)
    let big = try ImageFile.load(try UpscaleImageTool.upscale(pic, factor: 2))
    check("upscale doubles both sides", big.width == source.width * 2 && big.height == source.height * 2)

    // A box in the top left corner must land there in the saved file too.
    let green = CGColor(red: 0, green: 1, blue: 0, alpha: 1)
    let box = AnnotateImageTool.Mark(shape: .box, start: CGPoint(x: 4, y: 4), end: CGPoint(x: 60, y: 40), color: green, width: 6)
    let marked = NSBitmapImageRep(cgImage: try ImageFile.load(try AnnotateImageTool.render(pic, marks: [box])))
    let edge = marked.colorAt(x: 4, y: 20)?.usingColorSpace(.sRGB)
    check("annotation lands where it was drawn", (edge?.greenComponent ?? 0) > 0.8 && (edge?.redComponent ?? 1) < 0.4)

    let one = try ImagesToPDFTool.make([pic])
    let other = home.appendingPathComponent("other.pdf")
    try FileManager.default.copyItem(at: try ImagesToPDFTool.make([try AnnotateImageTool.render(pic, marks: [box])]), to: other)
    check("compare finds no change in a copy", try ComparePDFsTool.compare(one, one).allSatisfy { !$0.changed })
    check("compare finds a change", try ComparePDFsTool.compare(one, other).contains { $0.changed })

    if hasFFmpeg {
        let joined = try await MergeAudioTool.merge([f("voice.wav"), f("voice.wav")])
        let seconds = try await AVURLAsset(url: joined).load(.duration).seconds
        check("merged audio is both lengths", abs(seconds - 8) < 0.3, "\(seconds)")
        try? FileManager.default.removeItem(at: joined)
    }

    var session = try WorkspaceSession(opening: one)
    let first = session.current
    session.apply(other) // outside the workspace: not an edit
    check("workspace ignores files made elsewhere", session.current == first && !session.unsaved)
    session.apply(try SplitPDFTool.split(first, every: 1).appendingPathComponent("\(first.deletingPathExtension().lastPathComponent) part 1.pdf"))
    check("workspace takes an edit", session.unsaved && session.current != first)
    let out = try session.save(into: home)
    check("workspace saves beside, never over", exists(out) && out.lastPathComponent.hasSuffix(" edited.pdf") && !session.unsaved && exists(one))
    session.undo()
    check("workspace undo goes back", session.current == first)
    session.redo()
    check("workspace redo brings it back", session.current != first && session.canUndo && !session.canRedo)

    // Another running copy's files stay; what a finished one left goes.
    let shots = WorkspaceFiles.mine.appendingPathComponent("\(UUID().uuidString)/frames")
    try FileManager.default.createDirectory(at: shots, withIntermediateDirectories: true)
    try Data("x".utf8).write(to: shots.appendingPathComponent("1.png"))
    let kept = f("exported"); try FileManager.default.createDirectory(at: kept, withIntermediateDirectories: true)
    let copy = try WorkspaceSession.export(shots, into: kept), again = try WorkspaceSession.export(shots, into: kept)
    check("workspace export copies a folder without overwriting",
          copy?.lastPathComponent == "frames" && again != nil && again != copy
              && FileManager.default.fileExists(atPath: copy!.appendingPathComponent("1.png").path))
    check("workspace export ignores files outside its copies", try WorkspaceSession.export(one, into: kept) == nil)
    check("every workspace tool has a short name",
          WorkspaceKind.allCases.allSatisfy { kind in kind.tools.allSatisfy { kind.shortName($0) != nil } })
    let theirs = WorkspaceFiles.root.appendingPathComponent("\(getppid())/\(UUID().uuidString)")
    let gone = WorkspaceFiles.root.appendingPathComponent("999999/\(UUID().uuidString)") // no process has this number
    for folder in [theirs, gone] { try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true) }
    WorkspaceFiles.sweep()
    check("a new copy of Toolshed leaves a running one's files", exists(theirs) && exists(session.current))
    check("files left by a finished copy are cleared", !exists(gone))
    try? FileManager.default.removeItem(at: theirs.deletingLastPathComponent())

    var history = History(0)
    history.visit(1); history.visit(2)
    check("back then forward returns", history.back() == 1 && history.forward() == 2 && history.forward() == nil)
    history.visit(1) // the toolbar's Back button
    check("arriving at the last page counts as back", history.current == 1 && history.future == [2])
    history.visit(3)
    check("a new page drops what was ahead", history.future.isEmpty && history.past == [0, 1])
}

// MARK: QR, tables, icons, contrast, splitting
do {
    let home = f("more")
    try FileManager.default.createDirectory(at: home, withIntermediateDirectories: true)

    let code = QRCodeTool.make("https://example.com/toolshed", correction: "M")!
    let cg = code.cgImage(forProposedRect: nil, context: nil, hints: nil)!
    check("reads back a QR code", try ReadQRTool.codes(in: cg) == ["https://example.com/toolshed"])
    check("only web links open", ReadQRTool.webLink("https://example.com") != nil && ReadQRTool.webLink("file:///etc/hosts") == nil)

    check("black on white is 21 to 1", abs(ColorContrastTool.ratio(.black, .white) - 21) < 0.01)
    check("a color on itself is 1 to 1", abs(ColorContrastTool.ratio(.red, .red) - 1) < 0.01)

    // A ruled table of three rows.
    let sheet = home.appendingPathComponent("table.pdf")
    var box = CGRect(x: 0, y: 0, width: 612, height: 792)
    let ctx = CGContext(sheet as CFURL, mediaBox: &box, nil)!
    ctx.beginPDFPage(nil)
    let rows = [["Item", "Quantity", "Price"], ["Apples", "12", "3.50"], ["Bananas", "7", "2.25"]]
    for y in 0...3 { ctx.move(to: CGPoint(x: 80, y: 660 - y * 40)); ctx.addLine(to: CGPoint(x: 530, y: 660 - y * 40)) }
    for x in 0...3 { ctx.move(to: CGPoint(x: 80 + x * 150, y: 660)); ctx.addLine(to: CGPoint(x: 80 + x * 150, y: 540)) }
    ctx.strokePath()
    for (r, row) in rows.enumerated() {
        for (c, cell) in row.enumerated() {
            let line = CTLineCreateWithAttributedString(NSAttributedString(string: cell, attributes: [.font: NSFont.systemFont(ofSize: 18)]))
            ctx.textPosition = CGPoint(x: 92 + c * 150, y: 634 - r * 40)
            CTLineDraw(line, ctx)
        }
    }
    ctx.endPDFPage()
    ctx.closePDF()
    do {
        let csv = try String(contentsOf: try await PDFToCSVTool.export(sheet), encoding: .utf8)
        check("pdf table becomes csv rows", csv.contains("Item,Quantity,Price") && csv.contains("Bananas,7,2.25"), csv)
    } catch { check("pdf table becomes csv rows", false, error.localizedDescription) }
    check("csv quotes commas and defuses formulas", PDFToCSVTool.csv([["a,b", "=1+1", "-5"]]) == "\"a,b\",'=1+1,-5\r\n")

    let pic = home.appendingPathComponent("logo.png")
    try FileManager.default.copyItem(at: f("test.png"), to: pic)
    let icons = try await AppIconTool.make(pic, rounded: true, background: .white)
    let all = ["AppIcon.icns", "favicon.ico", "apple-touch-icon.png", "icon-512.png", "AppIcon.appiconset/Contents.json",
               "AppIcon.appiconset/icon_512x512@2x.png", "AppIcon.appiconset/ios_1024.png"]
    check("app icons are all written", all.allSatisfy { exists(icons.appendingPathComponent($0)) })
    let mac = try ImageFile.load(icons.appendingPathComponent("AppIcon.appiconset/icon_512x512@2x.png"))
    check("mac icon has see-through corners", mac.width == 1024 && NSBitmapImageRep(cgImage: mac).colorAt(x: 2, y: 2)?.alphaComponent == 0)

    let stamped = try WatermarkPDFTool.apply(sheet, spec: WatermarkSpec(text: "DRAFT", logo: nil, position: .diagonal, size: 0.5, opacity: 0.3, dark: true))
    check("watermarks every page", PDFDocument(url: stamped)?.string?.contains("DRAFT") == true)

    if hasFFmpeg {
        let tone = home.appendingPathComponent("tone.wav")
        try await FFmpeg.run(["-f", "lavfi", "-i", "sine=d=3", "-f", "lavfi", "-i", "anullsrc=r=44100:cl=mono", "-f", "lavfi", "-i", "sine=d=3",
                              "-filter_complex", "[1:a]atrim=duration=2[gap];[0:a][gap][2:a]concat=n=3:v=0:a=1", tone.path])
        let halves = try await SplitMediaTool.split(tone, mode: .parts, parts: 4, minutes: 1)
        check("splits into equal parts", try FileManager.default.contentsOfDirectory(atPath: halves.path).count == 4)
        // One keyframe in the whole clip, so copying couldn't cut it.
        let film = home.appendingPathComponent("film.mp4")
        try await FFmpeg.run(["-f", "lavfi", "-i", "testsrc=d=6", "-c:v", "libx264", "-pix_fmt", "yuv420p", film.path])
        let cut = try await SplitMediaTool.split(film, mode: .parts, parts: 2, minutes: 1)
        let second = await FFmpeg.duration(cut.appendingPathComponent("film part 2.mp4"))
        check("video parts don't repeat footage", abs(second - 3) < 0.2, "\(second)")
        let middles = try await SplitMediaTool.silences(tone)
        check("finds the pause", middles.count == 1 && abs(middles[0] - 4) < 0.3, "\(middles)")
    }
}

// MARK: Several files at once
do {
    let home = f("batch")
    let inputs = (1...9).map { home.appendingPathComponent("batch \($0).png") }
    var running = 0, most = 0, last: [FileOutcome] = []
    let stopped = await FileBatch.each(inputs, atOnce: 3) { url in
        running += 1; most = max(most, running)
        try await Task.sleep(for: .milliseconds(url == inputs[0] ? 60 : 10))
        running -= 1
        if url == inputs[4] { throw ToolError("no") }
        return url
    } finished: { _, results in last = results }
    check("batch runs several at once", !stopped && most == 3, "\(most)")
    check("batch keeps the inputs' order", last.map(\.input) == inputs && last.filter { if case .failure = $0.result { true } else { false } }.count == 1)
    check("same names run one at a time", !FileBatch.distinctNames([home.appendingPathComponent("a.png"), home.appendingPathComponent("A.jpg")]))
}

// MARK: DJ tools
do {
    let home = f("dj")
    try FileManager.default.createDirectory(at: home, withIntermediateDirectories: true)
    let rate = 44_100.0
    /// Writes `seconds` of sound, one value per sample.
    func wav(_ name: String, seconds: Double, _ value: (Double) -> Float) throws -> URL {
        let url = home.appendingPathComponent(name)
        let format = AVAudioFormat(standardFormatWithSampleRate: rate, channels: 2)!
        let buffer = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: AVAudioFrameCount(seconds * rate))!
        buffer.frameLength = buffer.frameCapacity
        for i in 0..<Int(buffer.frameLength) {
            let v = value(Double(i) / rate)
            buffer.floatChannelData![0][i] = v
            buffer.floatChannelData![1][i] = v
        }
        let file = try AVAudioFile(forWriting: url, settings: [AVFormatIDKey: kAudioFormatLinearPCM, AVSampleRateKey: rate,
                                   AVNumberOfChannelsKey: 2, AVLinearPCMBitDepthKey: 16, AVLinearPCMIsFloatKey: false])
        try file.write(from: buffer)
        return url
    }
    // A kick every beat at 128 BPM under an A minor chord.
    let track = try wav("track.wav", seconds: 30) { t in
        let beat = t.truncatingRemainder(dividingBy: 60.0 / 128)
        let kick = beat < 0.12 ? sin(2 * Double.pi * 55 * beat) * exp(-beat * 35) : 0
        let chord = [220.0, 261.63, 329.63, 440].reduce(0) { $0 + sin(2 * Double.pi * $1 * t) }
        return Float(kick * 0.6 + chord * 0.06)
    }
    let found = try await TrackAnalysis.make(track)
    check("finds the tempo", abs(found.bpm - 128) < 0.6, "\(found.bpm)")
    check("finds the first beat", found.firstBeat < 0.06, "\(found.firstBeat)")
    check("finds the key", found.key == "A minor" && found.camelot == "8A", "\(found.key) \(found.camelot)")
    check("tempo is precise", abs(found.bpm - 128) < 0.15, "\(found.bpm)")
    for bpm in [87.0, 100, 140, 174] {
        let clicks = try wav("clicks \(Int(bpm)).wav", seconds: 30) { t in
            let beat = t.truncatingRemainder(dividingBy: 60.0 / bpm)
            return Float(beat < 0.1 ? sin(2 * Double.pi * 60 * beat) * exp(-beat * 40) : 0)
        }
        let got = try await TrackAnalysis.make(clicks).bpm
        // A slow click with nothing between the beats really is slow.
        check("tempo of a \(Int(bpm)) BPM click", abs(got - bpm) < 0.2, "\(got)")
    }
    let hats = try wav("hats.wav", seconds: 30) { t in
        let beat = 60.0 / 128, into = t.truncatingRemainder(dividingBy: beat)
        let kick = into < 0.12 ? sin(2 * Double.pi * 55 * into) * exp(-into * 35) : 0
        let off = (t + beat / 2).truncatingRemainder(dividingBy: beat)
        let hat = sin(t * 12.9898 * 44_100).truncatingRemainder(dividingBy: 1) * exp(-off * 40)
        return Float(kick * 0.6 + hat * 0.4)
    }
    let downbeat = try await TrackAnalysis.make(hats).firstBeat
    check("first beat follows the kick, not the off-beat hats", downbeat < 0.06, "\(downbeat)")
    check("camelot wheel", TrackAnalysis.camelot(root: 0, minor: false) == "8B" && TrackAnalysis.camelot(root: 7, minor: false) == "9B"
          && TrackAnalysis.camelot(root: 5, minor: false) == "7B" && TrackAnalysis.camelot(root: 4, minor: true) == "9A")

    check("cuts whole loops only", LoopCutter.starts(bpm: 120, bars: 4, firstBeat: 0, duration: 30).count == 3)
    let loops = try LoopCutter.export(track, bpm: 128, bars: 4, firstBeat: 0)
    let names = try FileManager.default.contentsOfDirectory(atPath: loops.path).sorted()
    let one = try AVAudioFile(forReading: loops.appendingPathComponent(names[0]))
    check("loops are exactly four bars", names.count == 4 && abs(Double(one.length) / rate - 7.5) < 0.001, "\(names.count) \(one.length)")

    let slow = home.appendingPathComponent("slow.wav")
    try TimePitch.render(track, speed: 0.8, semitones: 2, to: slow, settings: [AVFormatIDKey: kAudioFormatLinearPCM, AVSampleRateKey: rate,
                         AVNumberOfChannelsKey: 2, AVLinearPCMBitDepthKey: 16, AVLinearPCMIsFloatKey: false])
    let slowFile = try AVAudioFile(forReading: slow)
    check("tempo change sets the length", abs(Double(slowFile.length) / rate - 37.5) < 0.1, "\(Double(slowFile.length) / rate)")
    let slower = try await TrackAnalysis.make(slow)
    check("slowed track has the slower tempo", abs(slower.bpm - 102.4) < 1, "\(slower.bpm)")

    let profile = try await AudioProfile.make(track)
    let still = [Float](repeating: 0.5, count: AudioProfile.bandCount)
    let silent = [Float](repeating: 0, count: AudioProfile.bandCount)
    let calm = AudioProfile.smoothed(still + silent + silent)
    check("levels fall gradually", abs(calm[AudioProfile.bandCount] - 0.4) < 0.001 && calm[2 * AudioProfile.bandCount] > 0.3)
    let between = AudioProfile(peaks: [], levels: still + silent, duration: 1).bands(at: 0.5 / AudioProfile.framesPerSecond)
    check("levels blend between frames", between.count == AudioProfile.bandCount && abs(between[0] - 0.25) < 0.001)
    check("player profile covers the track", profile.peaks.count == 600 && abs(profile.duration - 30) < 0.1 && !profile.bands(at: 1).isEmpty)

    if hasFFmpeg {
        var seed: UInt64 = 7
        let noise = try wav("noise.wav", seconds: 5) { _ in
            seed = seed &* 6364136223846793005 &+ 1
            return Float(Double(seed >> 40) / Double(1 << 24)) * 0.5 - 0.25
        }
        let dull = home.appendingPathComponent("dull.wav")
        try await FFmpeg.run(["-i", noise.path, "-af", "lowpass=f=15000,lowpass=f=15000,lowpass=f=15000,lowpass=f=15000", dull.path])
        let full = try await AudioQuality.make(noise), cut = try await AudioQuality.make(dull)
        check("sees the full range", full.cutoff > 21_000, "\(full.cutoff)")
        check("sees a cut-off top end", cut.cutoff < 19_000 && cut.bandwidth.0 != .good, "\(cut.cutoff)")
        check("clean noise doesn't clip", full.clipped == 0)
        let square = try wav("loud.wav", seconds: 3) { sin(2 * Double.pi * 100 * $0) > 0 ? 1 : -1 }
        let loud = try await AudioQuality.make(square)
        check("counts clipping", loud.clipped > 500, "\(loud.clipped)")

        var tags = AudioTags()
        tags.title = "Night Drive"; tags.artist = "Someone"; tags.bpm = "128"; tags.key = "8A"
        for ext in ["mp3", "flac", "aiff"] {
            let song = home.appendingPathComponent("song.\(ext)")
            try await FFmpeg.run(["-i", track.path, "-t", "2", song.path])
            let out = try await AudioTags.write(tags, artwork: nil, to: song)
            let back = await AudioTags.read(out)
            check("\(ext) keeps tags, BPM and key", back.title == "Night Drive" && back.artist == "Someone" && back.bpm == "128" && back.key == "8A",
                  "\(back)")
        }
        let cover = home.appendingPathComponent("cover.png")
        try FileManager.default.copyItem(at: f("test.png"), to: cover)
        let covered = try await AudioTags.write(tags, artwork: cover, to: home.appendingPathComponent("song.mp3"))
        let streams = try await Shell.run(FFmpeg.probe!, ["-v", "error", "-show_entries", "stream=codec_type", "-of", "csv=p=0", covered.path])
        check("adds cover art", String(decoding: streams, as: UTF8.self).contains("video"))
    }
}

// MARK: Recipes
do {
    let home = f("recipes")
    try FileManager.default.createDirectory(at: home, withIntermediateDirectories: true)
    let a = home.appendingPathComponent("a.png"), b = home.appendingPathComponent("b.png"), note = home.appendingPathComponent("note.txt")
    try FileManager.default.copyItem(at: f("test.png"), to: a)
    try FileManager.default.copyItem(at: f("test.png"), to: b)
    try "hi".write(to: note, atomically: true, encoding: .utf8)
    var resize = Recipe.Step(.resizeImage); resize.number = 100
    let zipped = Recipe(name: "shrink", steps: [resize, Recipe.Step(.convertImage), Recipe.Step(.zip)])
    let one = await zipped.run([a, b, note])
    check("recipe saves only the final file", one.saved.count == 1 && one.saved.first?.pathExtension == "zip", "\(one.saved) \(one.failures)")
    check("recipe refuses the wrong kind of file", one.failures.count == 1)
    let left = try FileManager.default.contentsOfDirectory(atPath: home.path).sorted()
    check("recipe leaves no intermediates", left.count == 4 && left.contains("a.png") && left.contains("b.png"), "\(left)")
    let pdfs = Recipe(name: "pdf", steps: [Recipe.Step(.imagesToPDF), Recipe.Step(.splitPDF), Recipe.Step(.numberPages), Recipe.Step(.mergePDFs)])
    let two = await pdfs.run([a, b], into: home.appendingPathComponent("out"))
    check("recipe chains through a folder of files", two.saved.count == 1 && PDFDocument(url: two.saved[0])?.pageCount == 2, "\(two.saved) \(two.failures)")
    let inbox = home.appendingPathComponent("inbox")
    try FileManager.default.createDirectory(at: inbox, withIntermediateDirectories: true)
    try FileManager.default.copyItem(at: a, to: inbox.appendingPathComponent("old.png"))
    let watching = Recipe(name: "watch", steps: [resize], watchFolder: inbox.path)
    await MainActor.run { RecipeStore.shared.save(watching) }
    try FileManager.default.copyItem(at: a, to: inbox.appendingPathComponent("new.png"))
    for _ in 0..<3 { await MainActor.run { RecipeStore.shared.scanWatchedFolders() } }
    for _ in 0..<50 where await MainActor.run(body: { RecipeStore.shared.reports[watching.id] == nil }) {
        try await Task.sleep(for: .milliseconds(100))
    }
    for _ in 0..<3 { await MainActor.run { RecipeStore.shared.scanWatchedFolders() } }
    let made = (try? FileManager.default.contentsOfDirectory(atPath: inbox.appendingPathComponent("Processed").path)) ?? []
    check("watched folder runs new files once", made.count == 1 && made[0].hasPrefix("new"), "\(made)")
    await MainActor.run { RecipeStore.shared.delete(watching) }
    check("the example recipe is ready to run", Recipe.example.problem == nil
          && Recipe.example.steps.allSatisfy { $0.kind.choices.isEmpty || $0.kind.choices.contains($0.choice) })
    var building = Recipe()
    let first = building.suggestedKinds
    building.steps = [Recipe.Step(.imagesToPDF)]
    check("suggestions fit what the recipe makes", !first.isEmpty && !building.suggestedKinds.isEmpty
          && building.suggestedKinds.allSatisfy(building.nextKinds.contains))
    let shared = await Recipe.example.run([a, b], into: home.appendingPathComponent("example"))
    check("the example recipe makes one zip", shared.saved.count == 1 && shared.saved.first?.pathExtension == "zip", "\(shared.saved) \(shared.failures)")
    // Every step, run once on a sample of what it takes.
    let samples = home.appendingPathComponent("steps")
    try FileManager.default.createDirectory(at: samples, withIntermediateDirectories: true)
    func sample(_ name: String) -> URL { samples.appendingPathComponent(name) }
    try FileManager.default.copyItem(at: a, to: sample("p.png"))
    try FileManager.default.copyItem(at: two.saved[0], to: sample("d.pdf"))
    try "# Title\n\nhello world".write(to: sample("t.md"), atomically: true, encoding: .utf8)
    try "hello world".write(to: sample("w.txt"), atomically: true, encoding: .utf8)
    try await FFmpeg.run(["-f", "lavfi", "-i", "testsrc=size=320x240:rate=15:duration=3", "-f", "lavfi", "-i", "sine=duration=3",
                          "-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac", "-shortest", sample("v.mp4").path])
    try await FFmpeg.run(["-f", "lavfi", "-i", "sine=duration=8", sample("s.wav").path])
    try await FFmpeg.run(["-f", "lavfi", "-i", "sine=duration=8", sample("s.mp3").path])
    try FileManager.default.copyItem(at: try await ZipUnzipTool.zip([sample("t.md"), sample("w.txt")]), to: sample("z.zip"))
    let inputs: [Recipe.FileKind: String] = [.image: "p.png", .pdf: "d.pdf", .video: "v.mp4", .audio: "s.wav",
                                             .document: "w.txt", .text: "t.md", .archive: "z.zip", .any: "p.png"]
    // These need speech recognition, which a command-line check can't ask permission for.
    let asks: Set<Recipe.Kind> = [.transcribe, .addSubtitles]
    for kind in Recipe.Kind.allCases where !asks.contains(kind) {
        var step = Recipe.Step(kind)
        if kind == .batchRename { step.text = "new " }
        if kind == .findReplace { step.text = "hello"; step.text2 = "goodbye" }
        if kind == .tempoPitch { step.number = 110 }
        if kind == .trimVideo || kind == .trimAudio { step.text2 = "0:02" }
        if kind == .deletePages { step.text = "2" }
        let input = sample(kind == .tagTempo ? "s.mp3" : inputs[kind.inputs[0]]!)
        // Merging takes two files.
        var given = [input]
        if kind == .mergeVideos || kind == .mergeAudio || kind == .stitchImages {
            let second = sample("2 " + input.lastPathComponent)
            try FileManager.default.copyItem(at: input, to: second)
            given.append(second)
        }
        let out = await Recipe(name: "one", steps: [step]).run(given, into: home.appendingPathComponent("made/\(kind.rawValue)"))
        // The samples have no face, maybe no subject, no table, no margins, and nothing left to compress.
        let nothingToDo: [Recipe.Kind: String] = [.blurFaces: "No faces", .removeBackground: "subject", .pdfToCSV: "No tables",
                                                  .cropPDF: "no white margins", .compressVideo: "Already compact"]
        let expected = nothingToDo[kind].map { why in out.failures.contains { $0.contains(why) } } == true
            || [.convertDocuments, .wordToPDF, .powerpointToPDF, .excelToPDF].contains(kind) && LibreOffice.path == nil
        check("recipe step \(kind.rawValue)", !out.saved.isEmpty || expected, "\(out.failures)")
    }
    var chain = Recipe(steps: [Recipe.Step(.trimVideo), Recipe.Step(.extractAudio), Recipe.Step(.convertAudio)])
    chain.steps[0].text2 = "0:02"
    check("a chain across kinds is allowed", chain.problem == nil)
    check("a kept kind still counts", Recipe(steps: [Recipe.Step(.watermark), Recipe.Step(.mergePDFs)]).problem == nil
          && !Recipe(steps: [Recipe.Step(.watermark), Recipe.Step(.mergePDFs)]).accepts(sample("p.png")))
    check("recipe rejects steps that don't fit", Recipe(steps: [Recipe.Step(.mergePDFs), Recipe.Step(.resizeImage)]).problem != nil)
}

// MARK: Stitch and units
do {
    let sizes = [CGSize(width: 100, height: 50), CGSize(width: 200, height: 200)]
    let column = StitchImagesTool.arrange(sizes, layout: .column, gap: 10)
    check("stitch column takes the narrowest width", column.size == CGSize(width: 100, height: 160), "\(column.size)")
    let row = StitchImagesTool.arrange(sizes, layout: .row, gap: 0)
    check("stitch row takes the shortest height", row.size == CGSize(width: 150, height: 50), "\(row.size)")
    let grid = StitchImagesTool.arrange(sizes + sizes + [sizes[0]], layout: .grid, gap: 4)
    check("stitch grid has three columns for five", grid.size == CGSize(width: 308, height: 104), "\(grid.size)")
    let dir = f("stitch"); try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
    let a = dir.appendingPathComponent("a.png"), b = dir.appendingPathComponent("b.png")
    try FileManager.default.copyItem(at: f("test.png"), to: a)
    try FileManager.default.copyItem(at: f("test.png"), to: b)
    let one = try ImageFile.load(a)
    let made = try ImageFile.load(try StitchImagesTool.stitch([a, b], layout: .column, gap: 0))
    check("stitch writes one picture", made.width == one.width && made.height == one.height * 2, "\(made.width)×\(made.height)")
} catch { check("stitch", false, "\(error)") }
func converted(_ v: Double, _ category: Units.Category, _ from: String, _ to: String) -> String {
    Units.text(Units.convert(v, from: category.units.first { $0.id == from }!, to: category.units.first { $0.id == to }!))
}
check("freezing point", converted(32, .temperature, "°F", "°C") == "0" || abs(Double(converted(32, .temperature, "°F", "°C"))!) < 1e-6,
      converted(32, .temperature, "°F", "°C"))
check("body temperature", converted(37, .temperature, "°C", "°F") == "98.6", converted(37, .temperature, "°C", "°F"))
check("absolute zero", converted(0, .temperature, "K", "°C") == "-273.15")
check("a mile in kilometers", converted(1, .length, "mi", "km") == "1.609344")
check("pounds to kilograms", converted(10, .weight, "lb", "kg") == "4.5359237")
check("every category opens on two of its units", Units.Category.allCases.allSatisfy { c in
    let ids = c.units.map(\.id); return ids.contains(c.usual.from) && ids.contains(c.usual.to) && Set(ids).count == ids.count })

// MARK: Files and Mac
do {
    let dir = f("zipme"); try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
    try "x".write(to: dir.appendingPathComponent("one.txt"), atomically: true, encoding: .utf8)
    try "x".write(to: dir.appendingPathComponent("copy.txt"), atomically: true, encoding: .utf8)
    try "y".write(to: dir.appendingPathComponent("two.txt"), atomically: true, encoding: .utf8)
    let out = try await ZipUnzipTool.extract(try await ZipUnzipTool.zip([dir]))
    check("zip and extract", exists(out.appendingPathComponent("zipme/two.txt")))
    let lone = f("loneFile")
    try FileManager.default.createDirectory(at: lone, withIntermediateDirectories: true)
    try "z".write(to: lone.appendingPathComponent("only.txt"), atomically: true, encoding: .utf8)
    let single = try await ZipUnzipTool.extract(try await ZipUnzipTool.zip([lone.appendingPathComponent("only.txt")]))
    check("zip one file without its folder", exists(single.appendingPathComponent("only.txt")))
    let groups = FindDuplicatesTool.findDuplicates(in: dir) { _ in }
    check("find duplicates", groups.count == 1 && groups[0].files.count == 2)
    // Large files are sampled at both ends first; a difference only in the middle must still tell them apart.
    let big = f("bigdups"); try FileManager.default.createDirectory(at: big, withIntermediateDirectories: true)
    var bytes = Data(count: 33 << 20)
    for n in ["a", "b"] { try bytes.write(to: big.appendingPathComponent(n)) }
    bytes[16 << 20] = 1
    try bytes.write(to: big.appendingPathComponent("middle"))
    bytes[0] = 1
    try bytes.write(to: big.appendingPathComponent("head"))
    let sampled = FindDuplicatesTool.findDuplicates(in: big) { _ in }
    check("find duplicates in large files", sampled.map { Set($0.files.map(\.lastPathComponent)) } == [["a", "b"]])
    let (w, r) = try DiskSpeedTool.measure(in: work, bytes: 32 << 20)
    check("disk speed", w > 1 && r > 1)
} catch { check("file tools", false, "\(error)") }
check("organize kinds", OrganizeDownloadsTool.kind(.pdf) == "PDFs" && OrganizeDownloadsTool.kind(.mpeg4Movie) == "Videos")
check("wifi QR escaping", WifiPasswordTool.escape("a;b:c").count == 7)

// MARK: Video and audio (FFmpeg)
if hasFFmpeg {
    do {
        let a = try await TrimTool.trim(f("clip.mp4"), start: 1, end: 3, mode: .keep, fast: false, kind: .video)
        check("trim keep", abs(await FFmpeg.duration(a) - 2) < 0.25)
        let b = try await TrimTool.trim(f("clip.mp4"), start: 1, end: 3, mode: .remove, fast: false, kind: .video)
        check("trim cut out", abs(await FFmpeg.duration(b) - 4) < 0.3)
        let c = try await TrimTool.trim(f("clip.mp4"), start: 1, end: 999, mode: .keep, fast: false, kind: .video)
        check("trim end past the clip", abs(await FFmpeg.duration(c) - 5) < 0.3)
        let d = try await TrimTool.trim(f("silent.mov"), start: 1, end: 2, mode: .remove, fast: false, kind: .video)
        check("trim silent video", abs(await FFmpeg.duration(d) - 2) < 0.3)
        let e = try await TrimTool.trim(f("voice.wav"), start: 0.5, end: 2, mode: .keep, fast: false, kind: .audio)
        check("trim audio", abs(await FFmpeg.duration(e) - 1.5) < 0.1)
    } catch { check("trim", false, "\(error)") }
    check("identical clips merge by copy", await MergeVideosTool.allCompatible([f("clip.mp4"), f("clip.mp4")]))
    check("mixed clips need re-encode", !(await MergeVideosTool.allCompatible([f("clip.mp4"), f("silent.mov")])))
    do {
        let out = OutputPath.named("Merged", in: work, ext: "mp4")
        try await MergeVideosTool.reencode([f("clip.mp4"), f("silent.mov")], to: out)
        check("merge mixed clips", abs(await FFmpeg.duration(out) - 9) < 0.4)
    } catch { check("merge", false, "\(error)") }
    do { check("detect black bars", try await CropRotateVideoTool.detectBars(f("letterbox.mp4")).hasPrefix("crop=640:28")) }
    catch { check("detect black bars", false, "\(error)") }
    let clip = f("clip.mp4").path
    func ff(_ name: String, _ args: [String], _ out: String) async {
        do { try await FFmpeg.run(args + [f(out).path]); check(name, exists(f(out))) } catch { check(name, false, error.localizedDescription) }
    }
    await ff("compress video", ["-i", clip, "-c:v", "libx264", "-b:v", "300k", "-c:a", "aac"], "o-compress.mp4")
    for t in ConvertVideoTool.Target.allCases { await ff("convert video → \(t.rawValue)", ["-i", clip] + t.args, "o-conv-\(t.hashValue & 0xffff).\(t.ext)") }
    await ff("resize video", ["-i", clip, "-vf", "scale='if(gt(iw,ih),-2,240)':'if(gt(iw,ih),240,-2)'", "-c:v", "libx264", "-pix_fmt", "yuv420p"], "o-resize.mp4")
    await ff("crop and rotate", ["-i", clip, "-vf", "crop='trunc(min(iw,ih*9/16)/2)*2':'trunc(min(ih,iw/(9/16))/2)*2',transpose=1",
                                 "-c:v", "libx264", "-pix_fmt", "yuv420p"], "o-crop.mp4")
    await ff("video to GIF", ["-t", "2", "-i", clip, "-filter_complex",
                              "fps=15,scale=320:-1:flags=lanczos,split[a][b];[a]palettegen=stats_mode=diff[p];[b][p]paletteuse=dither=bayer:bayer_scale=5"], "o.gif")
    await ff("change speed", ["-i", clip, "-filter:v", "setpts=PTS/2.0", "-filter:a", ChangeSpeedTool.atempo(2), "-c:v", "libx264", "-pix_fmt", "yuv420p"], "o-speed.mp4")
    await ff("replace audio (mix, looped)", ["-i", clip, "-stream_loop", "-1", "-i", f("voice.wav").path, "-filter_complex",
                                             "[0:a]volume=0.3[a0];[1:a]volume=1.0[a1];[a0][a1]amix=inputs=2:duration=first:normalize=0[a]",
                                             "-map", "0:v", "-map", "[a]", "-c:v", "copy", "-c:a", "aac"], "o-mix.mp4")
    await ff("clean audio", ["-i", f("voice.wav").path, "-af", "highpass=f=80,afftdn=nr=18:nf=-30:tn=1,loudnorm=I=-16:TP=-1.5:LRA=11", "-ar", "48000"]
             + AudioCodec.args(for: "wav"), "o-clean.wav")
    for ext in ["mp3", "m4a", "flac", "aiff", "opus"] { await ff("convert audio → \(ext)", ["-i", f("voice.wav").path, "-vn"] + AudioCodec.args(for: ext), "o-audio.\(ext)") }
    final class Box: @unchecked Sendable { var v: [Double] = [] }
    let box = Box()
    try? await JobProgress.$report.withValue({ box.v.append($0) }) {
        try await FFmpeg.run(["-i", clip, "-c:v", "libx264", "-c:a", "aac", f("o-progress.mp4").path])
    }
    check("progress reported", (box.v.last ?? 0) > 0.9)
    let job = Task { try await JobProgress.$report.withValue({ _ in }) {
        try await FFmpeg.run(["-stream_loop", "20", "-i", clip, "-c:v", "libx264", "-preset", "veryslow", f("o-cancel.mp4").path]) } }
    try? await Task.sleep(for: .seconds(1)); job.cancel()
    if case .failure(let e) = await job.result { check("cancel stops FFmpeg and removes partial file", e is CancellationError && !exists(f("o-cancel.mp4"))) }
    else { check("cancel", false, "job finished instead of cancelling") }

    // Extract Frames seeks to sparse frames; the files must match a full decode byte for byte.
    try await FFmpeg.run(["-f", "lavfi", "-i", "testsrc2=size=320x240:rate=30000/1001:duration=40", "-c:v", "libx264", "-g", "30",
                          "-pix_fmt", "yuv420p", f("sparse.mp4").path])
    try await FFmpeg.run(["-i", f("sparse.mp4").path, "-c", "copy", "-output_ts_offset", "7.5", f("sparse.mkv").path])
    for (name, rate) in [("sparse.mp4", "fps=\(5.0 / 40.04)"), ("sparse.mkv", "fps=1/9.7")] {
        let full = try OutputPath.folder(beside: f(name), suffix: " full"), sought = try OutputPath.folder(beside: f(name), suffix: " seek")
        try await FFmpeg.run(["-i", f(name).path, "-vf", rate, full.appendingPathComponent("frame %04d.png").path])
        let used = try await FrameSeek.extract(f(name), into: sought, rate: rate, ext: "png", quality: [])
        let names = try FileManager.default.contentsOfDirectory(atPath: full.path)
        let count = try FileManager.default.contentsOfDirectory(atPath: sought.path).count
        check("sparse frames from \(name) are sought and match a full decode",
              used && names.count > 3 && names.count == count
              && names.allSatisfy { FileManager.default.contentsEqual(atPath: full.appendingPathComponent($0).path, andPath: sought.appendingPathComponent($0).path) })
    }
    let dense = await FrameSeek.plan(f("sparse.mp4"), rate: "fps=1/0.5")
    check("dense frames use a full decode", dense == nil)
    for (name, size) in [("small.ts", "320x240"), ("large.ts", "640x360")] {
        try await FFmpeg.run(["-f", "lavfi", "-i", "testsrc2=size=\(size):rate=30:duration=20", "-c:v", "libx264", "-pix_fmt", "yuv420p", f(name).path])
    }
    try await FFmpeg.run(["-i", "concat:\(f("small.ts").path)|\(f("large.ts").path)", "-c", "copy", f("resized.mp4").path])
    let resized = await FrameSeek.plan(f("resized.mp4"), rate: "fps=1/9.7", always: true)
    check("a video that changes size partway uses a full decode", resized == nil)
    for (name, options) in [("opengop.mp4", ["-c:v", "libx264", "-x264-params", "open-gop=1:keyint=60:bframes=8"]),
                            ("refresh.mp4", ["-c:v", "libx264", "-x264-params", "intra-refresh=1:keyint=60"]),
                            ("fields.mp4", ["-c:v", "libx264", "-flags", "+ildct+ilme", "-x264-params", "tff=1"])] {
        try await FFmpeg.run(["-f", "lavfi", "-i", "testsrc2=size=320x240:rate=30:duration=12"] + options + ["-pix_fmt", "yuv420p", f(name).path])
        let plan = await FrameSeek.plan(f(name), rate: "fps=1/5.0", always: true)
        check("\(name) uses a full decode", plan == nil)
    }
    let shown = OSAllocatedUnfairLock(initialState: [Double]())
    let rising = RisingProgress { value in shown.withLock { $0.append(value) } }
    rising.report?(0.4); rising.startOver(); rising.report?(0); rising.report?(0.5); rising.report?(1)
    check("progress doesn't restart after a fallback", shown.withLock { $0 } == [0.4, 0.4, 0.7, 1])
} else { print("(FFmpeg not installed: video/audio checks skipped)") }

if let gs = Brew.path("gs") {
    do { try await Shell.run(gs, ["-sDEVICE=pdfwrite", "-dPDFSETTINGS=/screen", "-dNOPAUSE", "-dBATCH", "-dQUIET", "-sOutputFile=\(f("small.pdf").path)", f("three.pdf").path])
         check("compress PDF (Ghostscript)", exists(f("small.pdf"))) } catch { check("ghostscript", false, "\(error)") }
}
if FileManager.default.fileExists(atPath: LibreOffice.path) {
    do {
        try "Hello from a document.".write(to: f("note.txt"), atomically: true, encoding: .utf8)
        let pdf = try await LibreOffice.convert(try await LibreOffice.convert(f("note.txt"), to: "docx", ext: "docx"), to: "pdf", ext: "pdf")
        check("LibreOffice txt → docx → pdf", (PDFDocument(url: pdf)?.string ?? "").contains("Hello"))
    } catch { check("LibreOffice", false, "\(error)") }
}

// MARK: Newer tools: crop, watermark, page numbers, redact
func blank(_ w: Int, _ h: Int, draw: ((CGContext) -> Void)? = nil) -> CGImage {
    let ctx = CGContext(data: nil, width: w, height: h, bitsPerComponent: 8, bytesPerRow: 0, space: CGColorSpace(name: CGColorSpace.sRGB)!,
                        bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)!
    ctx.setFillColor(.white); ctx.fill(CGRect(x: 0, y: 0, width: w, height: h))
    draw?(ctx)
    return ctx.makeImage()!
}
func darkPixels(_ cg: CGImage, rows: Range<Int>) -> Int {
    let rep = NSBitmapImageRep(cgImage: cg)
    var n = 0
    for y in rows where y >= 0 && y < cg.height { for x in stride(from: 0, to: cg.width, by: 2) {
        if let c = rep.colorAt(x: x, y: y)?.usingColorSpace(.sRGB), c.redComponent + c.greenComponent + c.blueComponent < 1.2 { n += 1 }
    } }
    return n
}
/// A one-page PDF with real (selectable) text lines.
func textPDF(_ lines: [String], to url: URL) {
    var box = CGRect(x: 0, y: 0, width: 612, height: 792)
    let ctx = CGContext(url as CFURL, mediaBox: &box, nil)!
    ctx.beginPDFPage(nil)
    for (i, s) in lines.enumerated() {
        let line = CTLineCreateWithAttributedString(NSAttributedString(string: s, attributes: [.font: NSFont.systemFont(ofSize: 18)]))
        ctx.textPosition = CGPoint(x: 72, y: 700 - CGFloat(i) * 40)
        CTLineDraw(line, ctx)
    }
    ctx.endPDFPage(); ctx.closePDF()
}
do {
    let size = CGSize(width: 400, height: 200)
    check("crop rect: middle square", CropImagesTool.cropRect(size: size, ratio: 1, anchor: .center, focus: nil) == CGRect(x: 100, y: 0, width: 200, height: 200))
    check("crop rect: start/end", CropImagesTool.cropRect(size: size, ratio: 1, anchor: .start, focus: nil).minX == 0
          && CropImagesTool.cropRect(size: size, ratio: 1, anchor: .end, focus: nil).minX == 200)
    check("crop rect: subject near the edge stays inside", CropImagesTool.cropRect(size: size, ratio: 1, anchor: .smart, focus: CGPoint(x: 0.95, y: 0.5)).maxX == 400)
    check("crop rect: tall shape from a wide image", CropImagesTool.cropRect(size: size, ratio: 9.0 / 16, anchor: .center, focus: nil).size == CGSize(width: 113, height: 200))
    let cg = try ImageFile.load(f("test.png"))
    let left = cg.cropping(to: CropImagesTool.cropRect(size: CGSize(width: cg.width, height: cg.height), ratio: 1, anchor: .start, focus: nil))
    check("crop keeps the chosen side", left.map { pixel($0, 10, 10).0 > 200 && pixel($0, 190, 190).2 < 60 } ?? false)
    let framed = blank(300, 200) { $0.setFillColor(.black); $0.fill(CGRect(x: 50, y: 100, width: 100, height: 60)) }
    // CG fills are y-up; the trim rect is top-left origin: y = 200 - 160 = 40.
    check("trim plain borders", CropImagesTool.trimRect(framed, tolerance: 12) == CGRect(x: 50, y: 40, width: 100, height: 60),
          "\(String(describing: CropImagesTool.trimRect(framed, tolerance: 12)))")
    check("trim: nothing to trim", CropImagesTool.trimRect(blank(50, 50), tolerance: 12) == nil)

    let spec = WatermarkSpec(text: "TOOLSHED", logo: nil, position: .center, size: 0.6, opacity: 1, dark: true)
    let marked = try spec.apply(to: blank(400, 200))
    check("watermark draws in the middle, not the edges", darkPixels(marked, rows: 90..<110) > 20 && darkPixels(marked, rows: 0..<20) == 0)
    let tiled = try WatermarkSpec(text: "T", logo: nil, position: .tiled, size: 0.05, opacity: 1, dark: true).apply(to: blank(400, 400))
    check("tiled watermark covers the whole image", darkPixels(tiled, rows: 0..<100) > 0 && darkPixels(tiled, rows: 300..<400) > 0)
    let corner = try WatermarkSpec(text: "©", logo: blank(40, 20) { $0.setFillColor(.black); $0.fill(CGRect(x: 0, y: 0, width: 40, height: 20)) },
                                   position: .bottomRight, size: 0.2, opacity: 1, dark: true).apply(to: blank(400, 200))
    check("logo watermark in the corner", pixel(corner, 360, 185).0 < 60 && pixel(corner, 20, 20).0 > 200)
    let wpdf = try WatermarkTool.watermark(f("three.pdf"), spec: WatermarkSpec(text: "SECRETMARK", logo: nil, position: .diagonal, size: 0.5, opacity: 0.3, dark: true))
    check("watermark a PDF (every page, as text)", (PDFDocument(url: wpdf)?.page(at: 2)?.string ?? "").contains("SECRETMARK"))

    // Sign PDF: the signature must be real ink where it was placed, not PDFKit's crossed box.
    textPDF(["Please sign below"], to: f("tosign.pdf"))
    if let signDoc = PDFDocument(url: f("tosign.pdf")), let signPage = signDoc.page(at: 0) {
        let ink = blank(200, 60) { $0.setFillColor(.black); $0.fill(CGRect(x: 0, y: 0, width: 200, height: 60)) }
        signPage.addAnnotation(ImageStampAnnotation(image: ink, bounds: CGRect(x: 206, y: 100, width: 200, height: 60)))
        let signedURL = try SignPDFTool.sign(signDoc, to: f("signed.pdf"))
        if let out = PDFDocument(url: signedURL)?.page(at: 0),
           let thumb = out.thumbnail(of: NSSize(width: 612, height: 792), for: .cropBox).cgImage(forProposedRect: nil, context: nil, hints: nil) {
            let scale = Double(thumb.height) / 792
            // Top-left rows in the thumbnail: the stamp spans y 100–160 up from the bottom.
            let top = Int((792 - 155) * scale), bottom = Int((792 - 105) * scale)
            let inside = darkPixels(thumb, rows: top..<bottom)
            check("sign PDF: signature is drawn where it was placed", inside > 60 * Int(scale * 100) / 2,
                  "dark \(inside)")
            check("sign PDF: no stamp annotation left to flatten", out.annotations.isEmpty)
            check("sign PDF: page text kept", (out.string ?? "").contains("Please sign below"))
        } else { check("sign PDF: saved file opens", false) }
        check("sign PDF: signatures stay on the open document for Undo", signPage.annotations.count == 1)
    }

    check("page number labels", PageNumbersTool.label(.pageOf, 2, of: 9) == "Page 2 of 9" && PageNumbersTool.label(.slash, 3, of: 4) == "3 / 4")
    let numbered = PDFDocument(url: try PageNumbersTool.apply(f("three.pdf"), spec: .init(style: .pageOf)))
    check("page numbers on every page", (numbered?.page(at: 1)?.string ?? "").contains("Page 2 of 3") && (numbered?.page(at: 2)?.string ?? "").contains("Page 3 of 3"))
    let skipped = PDFDocument(url: try PageNumbersTool.apply(f("three.pdf"), spec: .init(style: .pageOf, skipFirst: true)))
    check("page numbers skip the cover", !(skipped?.page(at: 0)?.string ?? "").contains("Page") && (skipped?.page(at: 1)?.string ?? "").contains("Page 1 of 2"))
    // A page turned 90°: the number must still land at the bottom of the page as it's seen.
    let turned = PDFDocument()
    let white = NSImage(size: NSSize(width: 400, height: 200), flipped: false) { NSColor.white.setFill(); $0.fill(); return true }
    let page = PDFPage(image: white)!; page.rotation = 90
    turned.insert(page, at: 0)
    try PDFFile.save(turned, to: f("turned.pdf"))
    let turnedOut = PDFDocument(url: try PageNumbersTool.apply(f("turned.pdf"), spec: .init(position: .bottomCenter, fontSize: 24)))
    if let out = turnedOut?.page(at: 0),
       let thumb = out.thumbnail(of: NSSize(width: 200, height: 400), for: .cropBox).cgImage(forProposedRect: nil, context: nil, hints: nil) {
        let h = thumb.height
        check("page numbers follow page rotation", darkPixels(thumb, rows: (h * 85 / 100)..<h) > 0 && darkPixels(thumb, rows: 0..<(h * 70 / 100)) == 0,
              "bottom \(darkPixels(thumb, rows: (h * 85 / 100)..<h)), rest \(darkPixels(thumb, rows: 0..<(h * 70 / 100)))")
    } else { check("page numbers on a rotated page", false) }

    textPDF(["Name: Jane Secretson", "Email: jane.doe@example.com", "SSN 123-45-6789", "Keep this line visible"], to: f("private.pdf"))
    let privateDoc = PDFDocument(url: f("private.pdf"))!
    let marks = RedactPDFTool.find(in: privateDoc, terms: ["secretson"], presets: [.emails, .ssn])
    check("redact finds names, emails and SSNs", marks.count == 3, "\(marks.count) marks")
    let redacted = PDFDocument(url: try RedactPDFTool.redact(f("private.pdf"), marks: marks, keepSearchable: true))?.string ?? ""
    check("redacted text is really gone", !redacted.contains("Secretson") && !redacted.contains("example.com") && !redacted.contains("6789"), redacted)
    check("redact keeps the rest searchable", redacted.contains("Keep"), redacted)
} catch { check("crop/watermark/page numbers/redact", false, "\(error)") }

// MARK: Newer tools: text, color, URL, login items, subtitles
check("case: snake from camel + acronym", ChangeCaseTool.convert("parseHTMLFile v2", to: .snake) == "parse_html_file_v2")
check("case: camel", ChangeCaseTool.convert("hello world-foo", to: .camel) == "helloWorldFoo")
check("case: constant per line", ChangeCaseTool.convert("max retry count\nuser id", to: .constant) == "MAX_RETRY_COUNT\nUSER_ID")
check("case: title keeps small words and iPhone", ChangeCaseTool.convert("the lord of the rings on my iPhone", to: .title) == "The Lord of the Rings on My iPhone",
      ChangeCaseTool.convert("the lord of the rings on my iPhone", to: .title))
check("case: sentence", ChangeCaseTool.convert("HELLO THERE. i AM here", to: .sentence) == "Hello there. I am here")
check("sort + dedupe ignoring case", SortLinesTool.process(["b", "a", "B", " a", ""], .init(order: .az, dedupe: true, ignoreCase: true)) == ["a", "b"])
check("sort numbers naturally", SortLinesTool.process(["10", "9", "1"], .init(order: .natural, dedupe: false)) == ["1", "9", "10"])
let shuffled = SortLinesTool.process((1...20).map(String.init), .init(order: .shuffle), seed: 42)
check("shuffle is repeatable and complete", shuffled == SortLinesTool.process((1...20).map(String.init), .init(order: .shuffle), seed: 42)
      && Set(shuffled).count == 20 && shuffled != (1...20).map(String.init))
do {
    let root = f("replace"); let sub = root.appendingPathComponent("sub")
    try FileManager.default.createDirectory(at: sub, withIntermediateDirectories: true)
    try "hello world\nHello again\nshellout".write(to: root.appendingPathComponent("a.txt"), atomically: true, encoding: .utf8)
    try "nothing here".write(to: sub.appendingPathComponent("b.md"), atomically: true, encoding: .utf8)
    try Data([104, 101, 108, 108, 111, 0, 1, 2]).write(to: root.appendingPathComponent("c.bin"))
    try "hello".write(to: root.appendingPathComponent(".hidden.txt"), atomically: true, encoding: .utf8)
    let list = FindReplace.textFiles(in: [root], extensions: [], includeHidden: false)
    check("find & replace skips binary and hidden files", list.map(\.lastPathComponent).sorted() == ["a.txt", "b.md"], "\(list.map(\.lastPathComponent))")
    let q = FindReplace.Query(find: "hello", replace: "bye", wholeWords: true)
    let found = try FindReplace.scan(list, q)
    check("find & replace counts whole-word matches", found.count == 1 && found[0].count == 2)
    let backup = f("replace-backup")
    check("find & replace changes files", try FindReplace.apply(found, q, backup: backup) == 1
          && (try String(contentsOf: root.appendingPathComponent("a.txt"), encoding: .utf8)) == "bye world\nbye again\nshellout")
    check("find & replace undo restores", try FindReplace.undo(backup) == 1
          && (try String(contentsOf: root.appendingPathComponent("a.txt"), encoding: .utf8)) == "hello world\nHello again\nshellout")
    let rx = FindReplace.Query(find: #"(\w+)@x\.com"#, replace: "$1 at x", regex: true)
    try "mail ann@x.com".write(to: root.appendingPathComponent("m.txt"), atomically: true, encoding: .utf8)
    _ = try FindReplace.apply(try FindReplace.scan([root.appendingPathComponent("m.txt")], rx), rx, backup: f("rx-backup"))
    check("find & replace regex groups", (try String(contentsOf: root.appendingPathComponent("m.txt"), encoding: .utf8)) == "mail ann at x")
    check("find & replace rejects a bad regex", (try? FindReplace.expression(.init(find: "(", replace: "", regex: true))) == nil)
} catch { check("find & replace", false, "\(error)") }

check("color: hex round trip", RGBA.parse("#0A84FF")?.hex == "#0A84FF" && RGBA.parse("0a84ff")?.hex == "#0A84FF")
check("color: rgb → hex", RGBA.parse("rgb(255, 136, 0)")?.hex == "#FF8800" && RGBA.parse("rgb(100% 53.3% 0%)")?.hex == "#FF8800")
check("color: hsl → hex", RGBA.parse("hsl(32 100% 50%)")?.hex == "#FF8800", RGBA.parse("hsl(32 100% 50%)")?.hex ?? "nil")
check("color: names and SwiftUI", RGBA.parse("Coral")?.hex == "#FF7F50" && RGBA.parse("Color(red: 1, green: 0.5, blue: 0)")?.hex == "#FF8000")
check("color: alpha", RGBA.parse("#fff8")?.hex == "#FFFFFF88" && RGBA.parse("rgba(0, 0, 0, 0.5)")?.a == 0.5)
if let c = RGBA.parse("#3366CC"), let back = RGBA.parse(c.oklch), let hsb = RGBA.parse(c.hsb), let hsl = RGBA.parse(c.hsl) {
    check("color: OKLCH, HSB and HSL round trip", back.hex == "#3366CC" && hsb.hex == "#3366CC" && hsl.hex == "#3366CC", "\(c.oklch) → \(back.hex)")
} else { check("color: round trips parse", false) }
if let c = RGBA.parse("oklch(0.6 0.37 265)") {
    let (l, _, h) = c.oklchValues
    check("color: vivid OKLCH keeps lightness and hue", c.hex == "#3E73FF" && abs(l - 0.6) < 0.001 && abs(h - 265) < 0.1, "\(c.hex) \(c.oklch)")
}
// Expected sRGB values and tolerances from the browsers' shared tests:
// https://github.com/web-platform-tests/wpt/blob/master/css/css-color/canvas-srgb-gamut-mapping.html
for (css, want, tolerance) in [
    ("oklch(90% 0.35 0)", [255, 205, 220], 6), ("oklch(80% 0.35 30)", [255, 159, 142], 8), ("oklch(80% 0.35 300)", [202, 170, 255], 4),
    ("oklch(90% 0.2 240)", [185, 228, 255], 11), ("oklch(40% 0.35 210)", [0, 82, 94], 5), ("oklch(60% 0.35 60)", [190, 102, 0], 7),
    ("oklch(40% 0.35 90)", [90, 69, 0], 4), ("oklch(1.54% 0.90 275.02)", [0, 0, 0], 6), ("oklch(0.9999999999990905 0.4 105.5)", [255, 255, 255], 2),
] as [(String, [Double], Double)] {
    let c = RGBA.parse(css)
    let got = c.map { [$0.r * 255, $0.g * 255, $0.b * 255] } ?? []
    check("color: \(css) fits sRGB", got.count == 3 && zip(got, want).allSatisfy { abs($0 - $1) <= tolerance }, c?.rgb ?? "nil")
}
for hex in ["#0000FF", "#0000E1", "#FF0000", "#00FF00", "#FFFF00", "#00FFFF", "#FF00FF", "#FFFFFF", "#000000"] {
    let back = RGBA.parse(RGBA.parse(hex)!.oklch)
    let near = back.map { b in RGBA.parse(hex).map { max(abs(b.r - $0.r), abs(b.g - $0.g), abs(b.b - $0.b)) * 255 <= 3 }! } ?? false
    check("color: \(hex) survives its own OKLCH text", near, back?.hex ?? "nil")
}
for (css, same) in [
    ("oklch(60% 25% 265deg)", "oklch(0.6 0.1 265)"), ("OKLCH(.6 .1 265.0DEG)", "oklch(0.6 0.1 265)"), ("oklch(\n0.6\t0.1 265\n)", "oklch(0.6 0.1 265)"),
    ("oklch(0.6 0.1 0.25turn)", "oklch(0.6 0.1 90)"), ("oklch(0.6 0.1 100grad)", "oklch(0.6 0.1 90)"), ("oklch(0.6 0.1 1.5707963268rad)", "oklch(0.6 0.1 90)"),
    ("oklch(0.6 0.1 -340)", "oklch(0.6 0.1 20)"), ("oklch(0.6 0.1 740deg)", "oklch(0.6 0.1 20)"), ("oklch(0.6 -0.2 20)", "oklch(0.6 0 0)"),
    ("oklch(0.6 none none)", "oklch(0.6 0 0)"), ("oklch(none 0.1 20)", "#000000"), ("oklch(150% 0.1 20)", "#FFFFFF"),
    ("oklch(0.6 0.1 20/50%)", "oklch(0.6 0.1 20 / 0.5)"), ("oklch(0.6 0.1 20 / none)", "oklch(0.6 0.1 20 / 0)"), ("oklch(0.6 0.1 20 / 110%)", "oklch(0.6 0.1 20)"),
] {
    let got = RGBA.parse(css)?.hex
    check("color: reads \(css.debugDescription)", got != nil && got == RGBA.parse(same)?.hex, got ?? "nil")
}
check("color: bad OKLCH rejected", ["oklch(0.6 0.1)", "oklch(0.6 0.1 20foo)", "oklch(nan 0.1 20)", "oklch(0.6 1e999 20)", "rgb(none 0 0)"].allSatisfy { RGBA.parse($0) == nil })
check("color: WCAG contrast", abs(RGBA(r: 0, g: 0, b: 0).contrast(with: RGBA(r: 1, g: 1, b: 1)) - 21) < 0.01)
check("color: junk rejected", RGBA.parse("not a color") == nil && RGBA.parse("#12345") == nil && RGBA.parse("rgb(1, 2)") == nil)
check("url encode a value", URLCodingTool.convert("a b&c/é", mode: .encode, plusIsSpace: false) == "a%20b%26c%2F%C3%A9")
check("url encode keeps URL structure", URLCodingTool.convert("https://x.com/a b?q=1 2", mode: .encodeURL, plusIsSpace: false) == "https://x.com/a%20b?q=1%202")
check("url decode (+ as space)", URLCodingTool.convert("a+b%20c", mode: .decode, plusIsSpace: true) == "a b c")
check("url decode rejects broken escapes", URLCodingTool.convert("%zz", mode: .decode, plusIsSpace: false) == nil)
let parts = URLCodingTool.parts("https://x.com:8080/p?a=1&b=two%20words#f")
check("url parts", parts.contains { $0 == ("Port", "8080") } && parts.contains { $0 == ("2. b", "two words") } && parts.contains { $0 == ("Fragment", "f") })

check("launchctl disabled list", LaunchItem.parseDisabled("\tdisabled services = {\n\t\t\"com.a.x\" => disabled\n\t\t\"com.b.y\" => enabled\n\t\t\"com.c.z\" => true\n\t}")
      == ["com.a.x": true, "com.b.y": false, "com.c.z": true])
check("launchctl list", LaunchItem.parseList("PID\tStatus\tLabel\n123\t0\tcom.a.x\n-\t0\tcom.b.y") == ["com.a.x": 123])
do {
    let plist = f("com.example.helper.plist")
    let dict: [String: Any] = ["Label": "com.example.helper", "ProgramArguments": ["/Applications/Foo.app/Contents/MacOS/helper", "--x"], "RunAtLoad": true]
    try PropertyListSerialization.data(fromPropertyList: dict, format: .xml, options: 0).write(to: plist)
    let item = LaunchItem.read(plist, scope: .userAgent)
    check("launch agent plist", item?.label == "com.example.helper" && item?.runAtLoad == true && item?.app?.lastPathComponent == "Foo.app")
    check("launch agent owner from its label", LaunchItem.owningApp(program: "/usr/libexec/x", label: "com.apple.Safari.helper")?.lastPathComponent == "Safari.app")
    let all = await LaunchItem.scan()
    check("login items scan has no Apple items", !all.contains { $0.label.hasPrefix("com.apple.") }, "\(all.count) items")
} catch { check("launch items", false, "\(error)") }

let srtText = "1\r\n00:00:01,000 --> 00:00:02,500\r\n<i>Hello</i> there\r\n\r\n2\r\n00:00:03,000 --> 00:00:04,000\r\nTwo\r\nlines\r\n"
check("parse SRT", Subtitles.parse(srtText) == [.init(start: 1, end: 2.5, text: "Hello there"), .init(start: 3, end: 4, text: "Two\nlines")])
check("parse WebVTT", Subtitles.parse("WEBVTT\n\n00:01.000 --> 00:02.500 align:start\nHi") == [.init(start: 1, end: 2.5, text: "Hi")])
let someCues = [Subtitles.Cue(start: 0.5, end: 2, text: "One"), .init(start: 61.25, end: 3725.5, text: "Two")]
check("SRT round trip", Subtitles.parse(Subtitles.srt(someCues)) == someCues)
check("words group into cues", Subtitles.cues((0..<10).map { (Double($0) * 0.3, 0.25, "w\($0)") }).count == 2)

if hasFFmpeg {
    func frame(_ url: URL, at seconds: String, fromEnd: Bool = false, _ name: String) async throws -> CGImage {
        try await FFmpeg.run((fromEnd ? ["-sseof", seconds] : ["-ss", seconds]) + ["-i", url.path, "-frames:v", "1", f(name).path])
        return try ImageFile.load(f(name))
    }
    func difference(_ a: CGImage, _ b: CGImage) -> Double {
        let small = CGSize(width: 64, height: 36)
        let x = try! ResizeImagesTool.draw(a, size: small), y = try! ResizeImagesTool.draw(b, size: small)
        var total = 0.0
        for i in stride(from: 0, to: 64, by: 4) { for j in stride(from: 0, to: 36, by: 4) {
            let p = pixel(x, i, j), q = pixel(y, i, j)
            total += Double(abs(p.0 - q.0) + abs(p.1 - q.1) + abs(p.2 - q.2))
        } }
        return total / Double(16 * 9 * 3)
    }
    let clipURL = f("clip.mp4")
    do {
        try await Subtitles.burn([.init(start: 0, end: 6, text: "HELLO SUBTITLES")], into: clipURL, to: f("o-subs.mp4"), textScale: 1.3)
        let shot = try await frame(f("o-subs.mp4"), at: "1", "o-subs.png")
        check("burned-in subtitles show in the picture", try OCR.recognize(shot).uppercased().contains("HELLO"))
    } catch { check("burn subtitles", false, "\(error)") }
    do {
        try await Subtitles.embed([.init(start: 0, end: 3, text: "Soft")], into: clipURL, to: f("o-soft.mp4"))
        let streams = String(decoding: try await Shell.run(FFmpeg.probe!, ["-v", "error", "-select_streams", "s", "-show_entries", "stream=codec_name",
                                                                        "-of", "csv=p=0", f("o-soft.mp4").path]), as: UTF8.self)
        check("switchable subtitle track", streams.contains("mov_text"), streams)
    } catch { check("embed subtitles", false, "\(error)") }
    do {
        try await FFmpeg.run(["-f", "lavfi", "-i", "sine=frequency=330:duration=4", "-af", "volume=0.02", f("quiet.wav").path])
        let before = try await Loudness.integrated(f("quiet.wav"))
        try await Loudness.normalize(f("quiet.wav"), to: f("o-level.wav"), target: -16, evenOut: false, isVideo: false)
        let afterLevel = try await Loudness.integrated(f("o-level.wav"))
        check("even out loudness hits the target", before < -30 && abs(afterLevel + 16) < 1.5, "\(before) → \(afterLevel) LUFS")
        try await Loudness.normalize(clipURL, to: f("o-level.mp4"), target: -16, evenOut: true, isVideo: true)
        check("even out loudness in a video keeps the picture", abs(await FFmpeg.duration(f("o-level.mp4")) - 6) < 0.3)
    } catch { check("loudness", false, "\(error)") }
    do {
        try await StabilizeVideoTool.stabilize(clipURL, to: f("o-stab.mp4"), strength: .medium)
        check("stabilize keeps the length", abs(await FFmpeg.duration(f("o-stab.mp4")) - 6) < 0.3)
    } catch { check("stabilize", false, "\(error)") }
    do {
        try await ReverseVideoTool.reverse(clipURL, to: f("o-rev.mp4"), keepAudio: true, chunk: 2.5)
        let revLength = await FFmpeg.duration(f("o-rev.mp4")), revSound = await FFmpeg.hasAudio(f("o-rev.mp4"))
        check("reverse keeps the length and sound", abs(revLength - 6) < 0.35 && revSound, "\(revLength)s")
        let first = try await frame(clipURL, at: "0", "f-first.png"), last = try await frame(clipURL, at: "-0.1", fromEnd: true, "f-last.png")
        let revFirst = try await frame(f("o-rev.mp4"), at: "0", "f-rev.png")
        check("reversed video starts where the original ends", difference(revFirst, last) < 1 && difference(revFirst, first) > 2 * difference(revFirst, last),
              "to last \(difference(revFirst, last)), to first \(difference(revFirst, first))")
        try await ReverseVideoTool.reverse(clipURL, to: f("o-boom.mp4"), keepAudio: false, boomerang: true)
        check("boomerang plays forward then back", abs(await FFmpeg.duration(f("o-boom.mp4")) - 12) < 0.5)
    } catch { check("reverse", false, "\(error)") }
}

// MARK: Audit fixes
check("color: code strings use a decimal point", RGBA.parse("rgba(10, 132, 255, 0.5)")!.swiftUI == "Color(red: 0.039, green: 0.518, blue: 1, opacity: 0.5)",
      RGBA.parse("rgba(10, 132, 255, 0.5)")!.swiftUI)
let encodedParts = URLCodingTool.parts(of: "https://x.com/?q=a%26b%3Dc+d", mode: .decode, plusIsSpace: true)
check("url parts keep encoded & and = in their value", encodedParts.contains { $0 == ("1. q", "a&b=c d") })
check("url parts of a wholly encoded URL", URLCodingTool.parts(of: "https%3A%2F%2Fx.com%2Fp", mode: .decode, plusIsSpace: false).contains { $0 == ("Host", "x.com") })
check("url encode a literal percent sign", URLCodingTool.convert("https://x.com/100% free%20", mode: .encodeURL, plusIsSpace: false) == "https://x.com/100%25%20free%20")
check("JSON keeps decimals as written", JSONFormatterTool.format("{\"a\":0.1,\"b\":[2.5,-3]}", mode: .minify, sortKeys: true).0 == "{\"a\":0.1,\"b\":[2.5,-3]}",
      JSONFormatterTool.format("{\"a\":0.1,\"b\":[2.5,-3]}", mode: .minify, sortKeys: true).0)
let typed = CSVJSONTool.csvToJSON("zip,phone,id,n,x\n02134,007,12345678901234567,-5,0.1").0
check("CSV → JSON keeps leading zeros and long IDs", typed.contains("\"02134\"") && typed.contains("\"007\"") && typed.contains("\"12345678901234567\"")
      && typed.contains("\"n\" : -5") && typed.contains("\"x\" : 0.1,"), typed)
check("JSON → CSV keeps booleans", CSVJSONTool.jsonToCSV("[{\"a\":true,\"b\":false,\"c\":1}]").0 == "a,b,c\ntrue,false,1")
check("clean links keeps encoded values", CleanLinksTool.clean("https://x.com/?q=a%2Bb&utm_source=z") == "https://x.com/?q=a%2Bb",
      CleanLinksTool.clean("https://x.com/?q=a%2Bb&utm_source=z"))
check("clean links leaves emails and bare domains", CleanLinksTool.clean("ada@example.com, example.com and example.com/?utm_source=z&a=1")
      == "ada@example.com, example.com and example.com/?a=1", CleanLinksTool.clean("ada@example.com, example.com and example.com/?utm_source=z&a=1"))
check("passphrase words are plentiful and distinct", PassphraseWords.all.count > 2000 && Set(PassphraseWords.all).count == PassphraseWords.all.count)
check("case: title on all caps", ChangeCaseTool.convert("THE LORD OF THE RINGS", to: .title) == "The Lord of the Rings" && ChangeCaseTool.convert("NASA", to: .title) == "NASA")
let sentences = ChangeCaseTool.convert("it costs 3.5 dollars. open file.txt, i.e. this one! ok", to: .sentence)
check("case: sentence ignores dots inside words", sentences == "It costs 3.5 dollars. Open file.txt, i.e. this one! Ok", sentences)
do {
    let dir = f("audit-replace"); let locked = dir.appendingPathComponent("z-locked")
    try FileManager.default.createDirectory(at: locked, withIntermediateDirectories: true)
    let first = dir.appendingPathComponent("a.md"), second = locked.appendingPathComponent("b.md")
    try "- one\n- two".write(to: first, atomically: true, encoding: .utf8)
    try "- three".write(to: second, atomically: true, encoding: .utf8)
    let q = FindReplace.Query(find: "^- ", replace: "* ", regex: true)
    let found = try FindReplace.scan([first, second], q)
    check("find & replace: ^ matches every line", found.first?.count == 2)
    try FileManager.default.setAttributes([.posixPermissions: 0o555], ofItemAtPath: locked.path)
    defer { try? FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: locked.path) }
    let backup = f("audit-backup")
    var changed = -1
    do { _ = try FindReplace.apply(found, q, backup: backup) } catch { changed = (error as? FindReplace.PartialReplace)?.changed ?? -1 }
    let undone = try FindReplace.undo(backup)
    check("find & replace: a partial failure can be undone", try changed == 1 && undone == 1
          && (try String(contentsOf: first, encoding: .utf8)) == "- one\n- two", "changed \(changed), undone \(undone)")
} catch { check("audit find & replace", false, "\(error)") }
do {
    let app = f("Stub.app")
    try FileManager.default.createDirectory(at: app.appendingPathComponent("Contents"), withIntermediateDirectories: true)
    try PropertyListSerialization.data(fromPropertyList: ["CFBundleIdentifier": "com.example.stub"], format: .xml, options: 0)
        .write(to: app.appendingPathComponent("Contents/Info.plist"))
    let library = f("Library"), caches = library.appendingPathComponent("Caches")
    for n in ["com.example.stub", "com.example.stub.plist", "TEAM.com.example.stub", "com.example.stub.helper", "com.example.stub.canary",
              "com.example.stubborn", "xcom.example.stub"] {
        try FileManager.default.createDirectory(at: caches.appendingPathComponent(n), withIntermediateDirectories: true)
    }
    let found = UninstallAppTool.findLeftovers(app, library: library) { $0 == "com.example.stub.canary" ? URL(fileURLWithPath: "/Applications/Canary.app") : nil }
    let names = Dictionary(uniqueKeysWithValues: found.map { ($0.url.lastPathComponent, $0.selected) })
    check("uninstaller leaves sibling apps' data", names == ["com.example.stub": true, "com.example.stub.plist": true, "TEAM.com.example.stub": true,
                                                             "com.example.stub.helper": false], "\(names)")
} catch { check("audit uninstaller", false, "\(error)") }
let spoken: [(Double, Double, String)] = [(0, 1, "the"), (1, 1, "cat"), (2, 1, "sat")]
func retimed(_ s: String) -> String { TranscribeTool.retimed(spoken, to: s).map { "\($0.0):\($0.2)" }.joined(separator: " ") }
check("edited transcript keeps timings", retimed("The dog sat.") == "0.0:The 1.0:dog 2.0:sat." && retimed("the sat") == "0.0:the 2.0:sat"
      && retimed("") == "", retimed("The dog sat."))
let voices = "Anna                de_DE    # Hallo!\nEddy (German (Germany)) de_DE    # Hallo!\nEddy (English (UK)) en_GB    # Hello!"
check("speech is saved in the picked voice", TextToSpeechTool.sayName("Eddy", language: "de-DE", in: voices) == "Eddy (German (Germany))"
      && TextToSpeechTool.sayName("Anna", language: "de-DE", in: voices) == "Anna")
do {
    let names = try await LoginItemsTool.lines(of: "{\"Acme, Inc. Helper\", \"Other\"}")
    check("login item names with commas stay whole", names == ["Acme, Inc. Helper", "Other"], "\(names)")
    let none = try await LoginItemsTool.lines(of: "{}")
    check("no login items", none.isEmpty, "\(none)")
} catch { check("login item names", false, "\(error)") }
if hasFFmpeg {
    let odd = f("50% off.mp4")
    let job = Task { try await FFmpeg.run(["-stream_loop", "20", "-i", f("clip.mp4").path, "-c:v", "libx264", "-preset", "veryslow", odd.path]) }
    try? await Task.sleep(for: .seconds(1)); job.cancel()
    _ = await job.result
    check("cancel removes a partial file with % in its name", !exists(odd))
    final class Seen: @unchecked Sendable { var v: [Double] = [] }
    let seen = Seen()
    try? await JobProgress.$report.withValue({ seen.v.append($0) }) {
        try await MergeVideosTool.reencode([f("clip.mp4"), f("clip.mp4"), f("clip.mp4")], to: f("o-join.mp4"))
    }
    check("join progress covers all inputs", seen.v.last.map { $0 > 0.9 } == true && seen.v.filter { $0 >= 0.999 }.count <= 2, "\(seen.v)")
}

// MARK: Tools that talk to macOS
await MainActor.run { KeepAwake.shared.start(for: 60) }
let assertions = String(decoding: (try? await Shell.run("/usr/bin/pmset", ["-g", "assertions"])) ?? Data(), as: UTF8.self)
// Only this process's assertion counts: the installed app may be holding its own.
func keepsAwake(_ list: String) -> Bool {
    list.split(separator: "\n").contains { $0.contains("pid \(getpid())(") && $0.contains("Toolshed Keep Awake") }
}
check("Keep Awake registers with macOS", keepsAwake(assertions))
await MainActor.run { KeepAwake.shared.stop() }
let after = String(decoding: (try? await Shell.run("/usr/bin/pmset", ["-g", "assertions"])) ?? Data(), as: UTF8.self)
check("Keep Awake releases when stopped", !keepsAwake(after))
do {
    let (data, _) = try await WebPDFRenderer().render(html: Markdown.html("# Report\n\n" + String(repeating: "Line of text.\n\n", count: 200), title: "R", style: "Clean"),
                                                      baseURL: nil, paginate: true)
    let pdf = PDFDocument(data: data)
    check("Markdown/Web → PDF renders and paginates", (pdf?.pageCount ?? 0) > 1 && (pdf?.string ?? "").contains("Report"), "\(pdf?.pageCount ?? 0) pages")
} catch { check("Markdown/Web → PDF", false, "\(error)") }
do {
    let dl = f("downloads"); try FileManager.default.createDirectory(at: dl, withIntermediateDirectories: true)
    for n in ["a.pdf", "b.png", "c.mp4", "d.zip", "e.txt"] { try Data("x".utf8).write(to: dl.appendingPathComponent(n)) }
    let plan = OrganizeDownloadsTool.makePlan(dl, mode: .type)
    let groups = Set(plan.map(\.1))
    check("Organize Downloads plans by kind", plan.count == 5 && groups.isSuperset(of: ["PDFs", "Images", "Videos", "Documents"]), "\(groups.sorted())")
}
if let battery = BatteryHealthTool.read() {
    let design = BatteryHealthTool.int(battery, "DesignCapacity") ?? 0
    let full = BatteryHealthTool.int(battery, "AppleRawMaxCapacity") ?? BatteryHealthTool.int(battery, "FullChargeCapacity") ?? 0
    check("Battery Health finds capacities (was 0%)", design > 0 && full > 0, "design \(design), full \(full)")
    let report = await BatteryHealthTool.systemReport()
    check("Battery Health reads macOS's own figure", (report?.maxCapacity ?? 0) > 0, "\(report?.maxCapacity.map { "\($0)%" } ?? "none"), \(report?.condition ?? "?")")
}

// MARK: Audit fixes: PDF links and bookmarks, files, Markdown, media
import UniformTypeIdentifiers
do {
    /// Three pages: page 1 links to page 2 and to the web; page 2 holds the secret email; bookmarks name it too.
    func linkedPDF(_ url: URL) {
        var box = CGRect(x: 0, y: 0, width: 612, height: 792)
        let ctx = CGContext(url as CFURL, mediaBox: &box, [kCGPDFContextTitle: "Linked"] as CFDictionary)!
        for (i, text) in ["Contents", "jane.doe@example.com", "Appendix"].enumerated() {
            ctx.beginPDFPage(nil)
            ctx.textPosition = CGPoint(x: 72, y: 700)
            CTLineDraw(CTLineCreateWithAttributedString(NSAttributedString(string: text, attributes: [.font: NSFont.systemFont(ofSize: 18)])), ctx)
            if i == 0 {
                ctx.setDestination("two" as CFString, for: CGRect(x: 72, y: 500, width: 100, height: 30))
                ctx.setURL(URL(string: "mailto:jane.doe@example.com")! as CFURL, for: CGRect(x: 72, y: 450, width: 100, height: 30))
                ctx.setURL(URL(string: "https://ok.test/page")! as CFURL, for: CGRect(x: 72, y: 400, width: 100, height: 30))
            }
            if i == 1 { ctx.addDestination("two" as CFString, at: CGPoint(x: 0, y: 700)) }
            ctx.endPDFPage()
        }
        CGPDFContextSetOutline(ctx, [kCGPDFOutlineChildren: [[kCGPDFOutlineTitle: "jane.doe@example.com", kCGPDFOutlineDestination: 2],
                                                             [kCGPDFOutlineTitle: "Appendix", kCGPDFOutlineDestination: 3]]] as CFDictionary)
        ctx.closePDF()
    }
    // Targets are read from a fresh copy each time: reading one spoils a document for saving with PDFKit.
    func linkTargets(_ url: URL, page: Int = 0) -> [Int?] {
        let doc = PDFDocument(url: url)!
        return doc.page(at: page)!.annotations.filter { $0.type == "Link" && $0.url == nil }
            .map { (($0.action as? PDFActionGoTo)?.destination.page ?? $0.destination?.page).map(doc.index(for:)) }
    }
    func marks(_ url: URL) -> [Int?] {
        let doc = PDFDocument(url: url)!
        guard let root = doc.outlineRoot else { return [] }
        return (0..<root.numberOfChildren).map { root.child(at: $0)?.destination?.page.map(doc.index(for:)) }
    }
    linkedPDF(f("linked.pdf"))
    check("linked fixture", linkTargets(f("linked.pdf")) == [1] && marks(f("linked.pdf")) == [1, 2])

    let merged = try MergePDFsTool.merge([f("linked.pdf"), f("linked.pdf")])
    check("merge keeps links and bookmarks in both halves", linkTargets(merged) == [1] && linkTargets(merged, page: 3) == [4]
          && marks(merged) == [1, 2, 4, 5], "\(linkTargets(merged)) \(linkTargets(merged, page: 3)) \(marks(merged))")
    let source = try PDFFile.open(f("linked.pdf"))
    try PDFFile.write([source.page(at: 2)!, source.page(at: 0)!, source.page(at: 1)!], turning: [90, 0, 0], of: [source], to: f("reordered.pdf"))
    check("reorder keeps links, bookmarks, rotation and title", linkTargets(f("reordered.pdf"), page: 1) == [2] && marks(f("reordered.pdf")) == [2, 0]
          && PDFDocument(url: f("reordered.pdf"))?.page(at: 0)?.rotation == 90
          && PDFDocument(url: f("reordered.pdf"))?.documentAttributes?[PDFDocumentAttribute.titleAttribute] as? String == "Linked",
          "\(linkTargets(f("reordered.pdf"), page: 1)) \(marks(f("reordered.pdf")))")
    let part = try PDFFile.open(f("linked.pdf"))
    try PDFFile.write([part.page(at: 0)!], of: [part], to: f("first.pdf"))
    check("extract drops links and bookmarks to removed pages", linkTargets(f("first.pdf")).isEmpty && marks(f("first.pdf")).isEmpty
          && !(PDFDocument(url: f("first.pdf"))?.string ?? "").contains("jane"))
    // Bookmarks alone: the pages are copied as they are, and the bookmarks and title still come along.
    let plainSource = try PDFFile.open(f("linked.pdf"))
    try PDFFile.write([plainSource.page(at: 1)!, plainSource.page(at: 2)!], of: [plainSource], to: f("tail.pdf"))
    check("extract keeps bookmarks and title", marks(f("tail.pdf")) == [0, 1]
          && PDFDocument(url: f("tail.pdf"))?.documentAttributes?[PDFDocumentAttribute.titleAttribute] as? String == "Linked", "\(marks(f("tail.pdf")))")

    try PDFFile.save(PDFFile.open(f("linked.pdf")), to: f("linked-locked.pdf"), options: [.userPasswordOption: "pw", .ownerPasswordOption: "pw"])
    let opened = try PDFFile.open(f("linked-locked.pdf"), password: "pw")
    try PDFFile.write((0..<3).map { opened.page(at: $0)! }, of: [opened], to: f("linked-unlocked.pdf"))
    let free = PDFDocument(url: f("linked-unlocked.pdf"))!
    check("remove password keeps text, links and bookmarks", !free.isEncrypted && (free.string ?? "").contains("Appendix")
          && linkTargets(f("linked-unlocked.pdf")) == [1] && marks(f("linked-unlocked.pdf")) == [1, 2],
          "\(linkTargets(f("linked-unlocked.pdf"))) \(marks(f("linked-unlocked.pdf")))")

    let stamped = try PageNumbersTool.apply(f("linked.pdf"), spec: .init(style: .pageOf))
    check("page numbers keep links and bookmarks", linkTargets(stamped) == [1] && marks(stamped) == [1, 2]
          && PDFDocument(url: stamped)?.page(at: 0)?.annotations.filter { $0.url != nil }.count == 2, "\(linkTargets(stamped)) \(marks(stamped))")

    // A form field survives being redrawn alongside links, and flattening keeps the links.
    let formDoc = try PDFFile.open(f("linked.pdf"))
    let field = PDFAnnotation(bounds: CGRect(x: 72, y: 200, width: 200, height: 30), forType: .widget, withProperties: nil)
    field.widgetFieldType = .text
    field.fieldName = "name"
    field.widgetStringValue = "FILLEDVALUE"
    formDoc.page(at: 0)!.addAnnotation(field)
    let box = PDFAnnotation(bounds: CGRect(x: 72, y: 150, width: 20, height: 20), forType: .widget, withProperties: nil)
    box.widgetFieldType = .button
    box.widgetControlType = .checkBoxControl
    box.fieldName = "agree"
    box.buttonWidgetState = .onState
    formDoc.page(at: 0)!.addAnnotation(box)
    try PDFFile.save(formDoc, to: f("form.pdf"))
    let formSource = try PDFFile.open(f("form.pdf"))
    try PDFFile.write((0..<3).map { formSource.page(at: $0)! }, of: [formSource], to: f("form-copy.pdf"))
    let widget = PDFDocument(url: f("form-copy.pdf"))?.page(at: 0)?.annotations.first { $0.type == "Widget" }
    let tick = PDFDocument(url: f("form-copy.pdf"))?.page(at: 0)?.annotations.first { $0.fieldName == "agree" }
    check("redrawn pages keep form fields", widget?.widgetStringValue == "FILLEDVALUE" && widget?.fieldName == "name"
          && tick?.buttonWidgetState == .onState && linkTargets(f("form-copy.pdf")) == [1],
          "\(widget?.fieldName ?? "-")=\(widget?.widgetStringValue ?? "-") \(tick?.buttonWidgetState.rawValue ?? -9)")
    let live = try PDFFile.open(f("form.pdf"))
    try FillFormsTool.flatten(live, source: f("form.pdf"), to: f("flattened.pdf"))
    let flat = PDFDocument(url: f("flattened.pdf"))!
    let flatImage = try PDFToImagesTool.render(flat.page(at: 0)!, dpi: 72)
    check("flatten bakes the answer and keeps links", !flat.page(at: 0)!.annotations.contains { $0.type == "Widget" }
          && linkTargets(f("flattened.pdf")) == [1] && darkPixels(flatImage, rows: (792 - 230)..<(792 - 200)) > 20)
    try PDFFile.save(live, to: f("after-flatten.pdf"))
    check("saving after flattening still keeps links", linkTargets(f("after-flatten.pdf")) == [1])

    // Redact the email on page 2: nothing that repeats it may survive anywhere in the file.
    let find = RedactPDFTool.find(in: PDFDocument(url: f("linked.pdf"))!, terms: [], presets: [.emails])
    let clean = try RedactPDFTool.redact(f("linked.pdf"), marks: find, keepSearchable: false)
    let raw = String(decoding: try Data(contentsOf: clean), as: UTF8.self)
    let urls = PDFDocument(url: clean)!.page(at: 0)!.annotations.compactMap(\.url?.absoluteString)
    check("redact leaves nothing in links or bookmarks", !raw.contains("jane") && marks(clean).isEmpty && urls == ["https://ok.test/page"], "\(urls)")
    check("redact keeps links to the redacted page", linkTargets(clean) == [1])

    // Filled fields and stamps on a redacted page show in the picture; the box still wins.
    let marked = PDFDocument(url: f("linked.pdf"))!
    let square = PDFAnnotation(bounds: CGRect(x: 300, y: 100, width: 100, height: 100), forType: .square, withProperties: nil)
    square.color = .black
    square.interiorColor = .black
    marked.page(at: 2)!.addAnnotation(square)
    try PDFFile.save(marked, to: f("stamped.pdf"))
    let kept = try RedactPDFTool.redact(f("stamped.pdf"), marks: [.init(page: 2, rect: CGRect(x: 60, y: 690, width: 200, height: 30))], keepSearchable: false)
    let shot = try PDFToImagesTool.render(PDFDocument(url: kept)!.page(at: 2)!, dpi: 72)
    check("redact keeps stamps on a marked page", pixel(shot, 350, 792 - 150).0 < 60)

    // Crop: blank pages keep their size; nothing to crop is an error.
    textPDF([], to: f("blank.pdf"))
    let blankDoc = try PDFFile.open(f("blank.pdf"))
    check("crop: a blank page isn't cut by the hidden fixed margin",
          (try? CropPDFTool.crop(blankDoc, url: f("blank.pdf"), mode: .auto, padding: 12, margin: 36)) == nil
          && blankDoc.page(at: 0)!.bounds(for: .cropBox).size == CGSize(width: 612, height: 792))
    check("crop: margins bigger than the page are reported",
          (try? CropPDFTool.crop(blankDoc, url: f("blank.pdf"), mode: .fixed, padding: 12, margin: 400)) == nil)
} catch { check("PDF links and bookmarks", false, "\(error)") }

do {
    let dir = f("audit"); try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
    let folder = dir.appendingPathComponent("site v1.2")
    try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
    check("folder collision numbers the whole name", OutputPath.unique(folder).lastPathComponent == "site v1.2 2")
    let photo = dir.appendingPathComponent("Photo.JPG"), lower = dir.appendingPathComponent("photo.JPG")
    try Data("x".utf8).write(to: photo)
    try BatchRenameTool.rename(photo, to: lower)
    check("case-only rename", try FileManager.default.contentsOfDirectory(atPath: dir.path).contains("photo.JPG"))
    try Data("y".utf8).write(to: dir.appendingPathComponent("other.JPG"))
    check("rename never overwrites", (try? BatchRenameTool.rename(dir.appendingPathComponent("other.JPG"), to: lower)) == nil)
} catch { check("audit file fixes", false, "\(error)") }
check("organize: source code and JSON are Code", ["swift", "py", "json", "yaml"].allSatisfy { OrganizeDownloadsTool.kind(UTType(filenameExtension: $0)) == "Code" }
      && OrganizeDownloadsTool.kind(.plainText) == "Documents")
check("markdown table without a separator keeps every row",
      Markdown.html("| a | b |\n| 1 | 2 |\n| 3 | 4 |", title: "T", style: "Clean").contains("<td>2</td>"))
check("markdown leaves code and link addresses alone",
      Markdown.inline("`__init__` [x](https://a.com/_foo_/bar) __b__")
      == "<code>__init__</code> <a href=\"https://a.com/_foo_/bar\">x</a> <strong>b</strong>", Markdown.inline("`__init__` [x](https://a.com/_foo_/bar) __b__"))
check("opus bitrate above 192 is honoured", AudioCodec.args(for: "opus", kbps: 256).last == "256k")
check("SRT separator lines with spaces", Subtitles.parse("1\n00:00:01,000 --> 00:00:02,000\nA\n \n2\n00:00:03,000 --> 00:00:04,000\nB").map(\.text) == ["A", "B"])
do {
    let gray = CGContext(data: nil, width: 100, height: 100, bitsPerComponent: 8, bytesPerRow: 0, space: CGColorSpaceCreateDeviceGray(), bitmapInfo: 0)!
    check("hide faces works on grayscale", BlurFacesTool.render(gray.makeImage()!, faces: [CGRect(x: 0.3, y: 0.3, width: 0.3, height: 0.3)],
                                                                style: .blur, strength: 0.5, feather: 0.5) != nil)
}
if hasFFmpeg, let probe = FFmpeg.probe {
    func streams(_ url: URL, _ entries: String) async -> String {
        String(decoding: (try? await Shell.run(probe, ["-v", "error", "-show_entries", entries, "-of", "csv=p=0", url.path])) ?? Data(), as: UTF8.self)
            .trimmingCharacters(in: .whitespacesAndNewlines)
    }
    func source(_ name: String, _ size: String, _ args: [String], seconds: String = "2") async throws -> URL {
        try await FFmpeg.run(["-f", "lavfi", "-i", "testsrc=size=\(size):rate=24:duration=\(seconds)"] + args + [f(name).path])
        return f(name)
    }
    do {
        let prores = try await source("prores.mov", "320x240", ["-c:v", "prores_ks"])
        let fast = try await TrimTool.trim(prores, start: 0, end: 1, mode: .keep, fast: true, kind: .video)
        check("fast trim of ProRes", fast.pathExtension == "mov" && exists(fast))

        let flat = try await source("flat-phone.mp4", "320x240", ["-c:v", "libx264", "-pix_fmt", "yuv420p"])
        try await FFmpeg.run(["-display_rotation", "90", "-i", flat.path, "-c", "copy", f("phone.mp4").path])
        try await MergeVideosTool.reencode([f("phone.mp4"), f("silent.mov")], to: f("portrait.mp4"))
        let portrait = await streams(f("portrait.mp4"), "stream=width,height")
        check("merge follows the first clip's rotation", portrait.hasPrefix("240,320"), portrait)
        check("rotation makes clips incompatible for stream copy", !(await MergeVideosTool.allCompatible([flat, f("phone.mp4")])))

        let odd = try await source("odd.mp4", "321x241", ["-c:v", "libx264", "-pix_fmt", "yuv444p"])
        try await MergeVideosTool.reencode([odd, f("silent.mov")], to: f("odd-merged.mp4"))
        check("merge with an odd-sized first clip", exists(f("odd-merged.mp4")))
        try await ReverseVideoTool.reverse(odd, to: f("odd-rev.mp4"), keepAudio: false, boomerang: true)
        check("reverse an odd-sized video", exists(f("odd-rev.mp4")))

        try await FFmpeg.run(["-f", "lavfi", "-i", "testsrc=size=320x240:rate=24:duration=2", "-f", "lavfi", "-i", "sine=duration=2.1",
                              "-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac", f("tail.mp4").path])
        try await ReverseVideoTool.reverse(f("tail.mp4"), to: f("tail-rev.mp4"), keepAudio: true, chunk: 2)
        let tail = await streams(f("tail-rev.mp4"), "stream=codec_type")
        check("reverse keeps the picture when sound runs long", tail.contains("video"), tail)

        let webm = try await source("vp8.webm", "320x240", ["-c:v", "libvpx"])
        try await FFmpeg.run(["-i", webm.path, "-f", "lavfi", "-i", "sine=duration=2", "-c:v", "copy", "-c:a", "libopus", "-shortest", f("av.webm").path])
        try await Loudness.normalize(f("av.webm"), to: f("leveled.webm"), target: -16, evenOut: false, isVideo: true)
        try await Subtitles.embed([.init(start: 0, end: 1, text: "Hi")], into: f("av.webm"), to: f("subbed.webm"))
        check("WebM: loudness and switchable subtitles", exists(f("leveled.webm")) && exists(f("subbed.webm")))
        // A plain "<" or "&" has to come back out of the finished video unchanged.
        let literal = [Subtitles.Cue(start: 0, end: 1, text: "{hm} R&D <3 <i> &lt;\n2nd")]
        for (input, name) in [(f("av.webm"), "literal.webm"), (f("clip.mp4"), "literal.mp4")] {
            try await Subtitles.embed(literal, into: input, to: f(name))
            try await FFmpeg.run(["-i", f(name).path, "-map", "0:s", "-c", "copy", "-f", "data", f(name + ".txt").path])
            let track = String(decoding: try Data(contentsOf: f(name + ".txt")), as: UTF8.self).replacingOccurrences(of: "\u{2060}", with: "")
            let want = name.hasSuffix("webm") ? "{hm} R&amp;D &lt;3 &lt;i&gt; &amp;lt;\n2nd" : literal[0].text
            check("switchable subtitles keep < and & (\(name))", track.contains(want), track)
        }

        let percent = f("50% off"); try FileManager.default.createDirectory(at: percent, withIntermediateDirectories: true)
        try await FFmpeg.run(["-i", flat.path, "-vf", "fps=1", percent.appendingPathComponent("frame %04d.png").path])
        check("frames into a folder with % in its name", exists(percent.appendingPathComponent("frame 0002.png")))
        try await FFmpeg.run(["-i", flat.path, "-frames:v", "1", percent.appendingPathComponent("50% 0-00.png").path])
        check("single frame with % in its name", exists(percent.appendingPathComponent("50% 0-00.png")))
    } catch { check("audit media fixes", false, "\(error)") }
}

// Color Picker: an image's main colors, largest area first.
let twoTone = f("two-tone.png")
let toneContext = CGContext(data: nil, width: 90, height: 60, bitsPerComponent: 8, bytesPerRow: 0,
                            space: CGColorSpace(name: CGColorSpace.sRGB)!, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)!
toneContext.setFillColor(CGColor(srgbRed: 1, green: 0, blue: 0, alpha: 1)); toneContext.fill(CGRect(x: 0, y: 0, width: 60, height: 60))
toneContext.setFillColor(CGColor(srgbRed: 0, green: 0, blue: 1, alpha: 1)); toneContext.fill(CGRect(x: 60, y: 0, width: 30, height: 60))
let toneFile = CGImageDestinationCreateWithURL(twoTone as CFURL, "public.png" as CFString, 1, nil)!
CGImageDestinationAddImage(toneFile, toneContext.makeImage()!, nil); CGImageDestinationFinalize(toneFile)
let tones = ColorPickerTool.mainColors(of: twoTone).map(ColorPickerTool.hex)
check("color picker finds an image's main colors", tones.first == "#FF0000" && tones.contains("#0000FF"), "\(tones)")
check("color picker returns nothing for a non-image", ColorPickerTool.mainColors(of: f("missing.png")).isEmpty)

print(fails == 0 ? "All \(passes) tool checks passed." : "\(fails) of \(passes + fails) tool checks FAILED.")
exit(fails == 0 ? 0 : 1)

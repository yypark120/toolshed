// Headless checks for every tool's core logic. Run: ./check-tools.sh
// Compiled together with the app's Components/ and Tools/ sources; makes its own sample media.
import AppKit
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
    check("extract pages", PDFFile.copy(pages: [0, 2], of: opened).pageCount == 2)
    try PDFFile.save(opened, to: f("locked.pdf"), options: [.userPasswordOption: "pw", .ownerPasswordOption: "pw"])
    check("add password", PDFDocument(url: f("locked.pdf"))!.isLocked)
    check("wrong password rejected", (try? PDFFile.open(f("locked.pdf"), password: "no")) == nil)
    let unlocked = try PDFFile.open(f("locked.pdf"), password: "pw")
    try PDFFile.save(PDFFile.copy(pages: Array(0..<unlocked.pageCount), of: unlocked), to: f("unlocked.pdf"))
    check("remove password", !PDFDocument(url: f("unlocked.pdf"))!.isEncrypted)
    check("pdf → image", try PDFToImagesTool.render(opened.page(at: 0)!, dpi: 144).width == 800)
    let searchable = try OCRPDFTool.makeSearchable(f("three.pdf"))
    check("make PDF searchable", (PDFDocument(url: searchable)?.string ?? "").contains("Toolshed"))
    check("crop finds content", CropPDFTool.contentBounds(opened.page(at: 0)!) != nil)
} catch { check("pdf tools", false, "\(error)") }

// MARK: Text and developer tools (including inputs that used to crash)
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
let html = Markdown.html("# T\n\n**b** `c` [l](https://x.y)\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n```\n1 < 2\n```", title: "T", style: "Clean")
check("markdown", html.contains("<h1>T</h1>") && html.contains("<strong>b</strong>") && html.contains("<td>2</td>") && html.contains("1 &lt; 2"))
check("timecode parse/format", Timecode.parse("1:05") == 65 && Timecode.format(65) == "1:05")
check("timecode absurd values safe (was a crash)", Timecode.parse("99999999999999999999") == nil && Timecode.format(1e300) == "0:00"
      && Timecode.parse("-5") == nil)
check("atempo chains", ChangeSpeedTool.atempo(4) == "atempo=2.0,atempo=2.0" && ChangeSpeedTool.atempo(0.25) == "atempo=0.5,atempo=0.5")

// MARK: Files and Mac
do {
    let dir = f("zipme"); try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
    try "x".write(to: dir.appendingPathComponent("one.txt"), atomically: true, encoding: .utf8)
    try "x".write(to: dir.appendingPathComponent("copy.txt"), atomically: true, encoding: .utf8)
    try "y".write(to: dir.appendingPathComponent("two.txt"), atomically: true, encoding: .utf8)
    let out = try await ZipUnzipTool.extract(try await ZipUnzipTool.zip([dir]))
    check("zip and extract", exists(out.appendingPathComponent("zipme/two.txt")))
    let groups = FindDuplicatesTool.findDuplicates(in: dir) { _ in }
    check("find duplicates", groups.count == 1 && groups[0].files.count == 2)
    let (w, r) = try DiskSpeedTool.measure(in: work, bytes: 32 << 20)
    check("disk speed", w > 1 && r > 1)
} catch { check("file tools", false, "\(error)") }
check("organize kinds", OrganizeDownloadsTool.kind(.pdf) == "PDFs" && OrganizeDownloadsTool.kind(.mpeg4Movie) == "Videos")
check("wifi QR escaping", WifiPasswordTool.escape("a;b:c").count == 7)

// MARK: Video and audio (FFmpeg)
if hasFFmpeg {
    func dur(_ u: URL?) async -> Double { guard let u else { return -1 }; return await FFmpeg.duration(u) }
    do {
        let a = try await TrimTool.trim(f("clip.mp4"), start: 1, end: 3, mode: .keep, fast: false, kind: .video)
        check("trim keep", abs(await dur(a) - 2) < 0.25)
        let b = try await TrimTool.trim(f("clip.mp4"), start: 1, end: 3, mode: .remove, fast: false, kind: .video)
        check("trim cut out", abs(await dur(b) - 4) < 0.3)
        let c = try await TrimTool.trim(f("clip.mp4"), start: 1, end: 999, mode: .keep, fast: false, kind: .video)
        check("trim end past the clip", abs(await dur(c) - 5) < 0.3)
        let d = try await TrimTool.trim(f("silent.mov"), start: 1, end: 2, mode: .remove, fast: false, kind: .video)
        check("trim silent video", abs(await dur(d) - 2) < 0.3)
        let e = try await TrimTool.trim(f("voice.wav"), start: 0.5, end: 2, mode: .keep, fast: false, kind: .audio)
        check("trim audio", abs(await dur(e) - 1.5) < 0.1)
    } catch { check("trim", false, "\(error)") }
    check("identical clips merge by copy", await MergeVideosTool.allCompatible([f("clip.mp4"), f("clip.mp4")]))
    check("mixed clips need re-encode", !(await MergeVideosTool.allCompatible([f("clip.mp4"), f("silent.mov")])))
    do {
        let out = OutputPath.named("Merged", in: work, ext: "mp4")
        try await MergeVideosTool.reencode([f("clip.mp4"), f("silent.mov")], to: out)
        check("merge mixed clips", abs(await dur(out) - 9) < 0.4)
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
    // Progress and cancel.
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
    if let left = cg.cropping(to: CropImagesTool.cropRect(size: CGSize(width: cg.width, height: cg.height), ratio: 1, anchor: .start, focus: nil)) {
        check("crop keeps the chosen side", pixel(left, 10, 10).0 > 200 && pixel(left, 190, 190).2 < 60)
    }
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

// MARK: Tools that talk to macOS
await MainActor.run { KeepAwake.shared.start(for: 60) }
let assertions = String(decoding: (try? await Shell.run("/usr/bin/pmset", ["-g", "assertions"])) ?? Data(), as: UTF8.self)
check("Keep Awake registers with macOS", assertions.contains("Toolshed Keep Awake"))
await MainActor.run { KeepAwake.shared.stop() }
let after = String(decoding: (try? await Shell.run("/usr/bin/pmset", ["-g", "assertions"])) ?? Data(), as: UTF8.self)
check("Keep Awake releases when stopped", !after.contains("Toolshed Keep Awake"))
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
check("Wi-Fi: networksetup is available", (try? await Shell.run("/usr/sbin/networksetup", ["-listallhardwareports"])) != nil)
if let m1 = Brew.path("m1ddc") { check("Display Control: m1ddc runs", (try? await Shell.capture(m1, ["display", "list"], allowFailure: true)) != nil) }

print(fails == 0 ? "All \(passes) tool checks passed." : "\(fails) of \(passes + fails) tool checks FAILED.")
exit(fails == 0 ? 0 : 1)

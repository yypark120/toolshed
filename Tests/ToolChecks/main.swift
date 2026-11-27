// Headless checks for every tool's core logic. Run: ./check-tools.sh
// Compiled together with the app's Components/ and Tools/ sources; makes its own sample media.
import AppKit
import PDFKit
import CoreImage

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

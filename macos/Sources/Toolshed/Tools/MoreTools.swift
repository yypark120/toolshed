import SwiftUI
import AppKit
import PDFKit
import Vision
import UniformTypeIdentifiers

// MARK: - Watermark PDF

struct WatermarkPDFTool: View {
    @State var files: [URL]
    @AppStorage("WatermarkPDFTool.text") private var text = "CONFIDENTIAL"
    @AppStorage("WatermarkPDFTool.position") private var position: WatermarkSpec.Position = .diagonal
    @AppStorage("WatermarkPDFTool.size") private var size = 0.5
    @AppStorage("WatermarkPDFTool.opacity") private var opacity = 0.2
    @AppStorage("WatermarkPDFTool.dark") private var dark = true

    var body: some View {
        FileBatchView(accepted: [.pdf], actionTitle: "Add Watermark", files: $files) {
            TextField("Text", text: $text)
            Picker("Position", selection: $position) { ForEach(WatermarkSpec.Position.allCases) { Text($0.rawValue).tag($0) } }
            Slider(value: $size, in: 0.1...0.9) { Text("Size \(Int(size * 100))%") }
            Slider(value: $opacity, in: 0.05...1) { Text("Opacity \(Int(opacity * 100))%") }
            Picker("Color", selection: $dark) { Text("Dark").tag(true); Text("White").tag(false) }.pickerStyle(.segmented)
        } process: { [text, position, size, opacity, dark] url in
            let spec = WatermarkSpec(text: text, logo: nil, position: position, size: size, opacity: opacity, dark: dark)
            return try await offMain { try Self.apply(url, spec: spec) }
        }
    }

    nonisolated static func apply(_ url: URL, spec: WatermarkSpec) throws -> URL {
        guard !spec.text.trimmingCharacters(in: .whitespaces).isEmpty else { throw ToolError("Type the watermark text first.") }
        let doc = try PDFFile.open(url)
        let out = OutputPath.beside(url, suffix: " watermarked")
        try PageOverlay.render(doc, to: out) { context, canvas, _, _ in spec.draw(in: context, canvas: canvas) }
        return out
    }
}

// MARK: - Read QR Code

struct ReadQRTool: View {
    @State var files: [URL]
    @State private var image: CGImage?
    @State private var name: URL?
    @State private var found: [String] = []
    @State private var message: String?

    var body: some View {
        ToolLayout(onDrop: { open($0) }) {
            if let image {
                VStack(spacing: 12) {
                    Image(decorative: image, scale: 1).resizable().scaledToFit().frame(maxHeight: 280)
                    ForEach(found, id: \.self) { code in
                        GroupBox {
                            VStack(alignment: .leading, spacing: 8) {
                                Text(code).textSelection(.enabled).frame(maxWidth: .infinity, alignment: .leading)
                                HStack {
                                    CopyButton(text: code)
                                    // Only web links: other schemes can start apps or actions.
                                    if let link = Self.webLink(code) { Button("Open Link") { NSWorkspace.shared.open(link) } }
                                }
                            }
                            .padding(4)
                        }
                    }
                    if found.isEmpty { Text("No QR code or barcode in this picture.").foregroundStyle(.secondary) }
                }
                .frame(maxWidth: 560, maxHeight: .infinity)
                .padding(16)
            } else {
                EmptyStage(title: "Drop a Picture of a Code", symbol: "qrcode.viewfinder") {
                    Button("Choose Image…") { open(ChosenItem.panel([.image])) }
                }
            }
        } controls: {
            ChosenItem(url: name, prompt: "No image chosen") { open(ChosenItem.panel([.image])) }
            Button("Paste Image", systemImage: "doc.on.clipboard") { paste() }
            if let message { Text(message).foregroundStyle(.red) }
        }
        .onAppear { if image == nil { open(files) } }
    }

    private func open(_ urls: [URL]) {
        guard let url = urls.first else { return }
        do { try read(ImageFile.load(url, maxPixel: 4000)); name = url }
        catch { message = error.localizedDescription }
    }

    private func paste() {
        guard let picture = NSImage(pasteboard: .general),
              let cg = picture.cgImage(forProposedRect: nil, context: nil, hints: nil) else {
            message = "There's no picture on the clipboard."
            return
        }
        do { try read(cg); name = nil } catch { message = error.localizedDescription }
    }

    private func read(_ picture: CGImage) throws {
        found = try Self.codes(in: picture)
        image = picture
        message = nil
    }

    nonisolated static func codes(in picture: CGImage) throws -> [String] {
        let request = VNDetectBarcodesRequest()
        try VNImageRequestHandler(cgImage: picture).perform([request])
        var seen = Set<String>()
        return (request.results ?? []).compactMap(\.payloadStringValue).filter { seen.insert($0).inserted }
    }

    nonisolated static func webLink(_ text: String) -> URL? {
        guard let url = URL(string: text), ["http", "https"].contains(url.scheme?.lowercased()), url.host() != nil else { return nil }
        return url
    }
}

// MARK: - Split Audio or Video

struct SplitMediaTool: View {
    enum Mode: String, CaseIterable { case parts = "Equal parts", length = "Every few minutes", silence = "At silences" }

    @State var files: [URL]
    @AppStorage("SplitMediaTool.mode") private var mode = Mode.parts
    @AppStorage("SplitMediaTool.parts") private var parts = 2
    @AppStorage("SplitMediaTool.minutes") private var minutes = 10.0

    var body: some View {
        Requires(tool: "ffmpeg") {
            FileBatchView(accepted: [.movie, .audio], actionTitle: "Split", files: $files) {
                Picker("Split", selection: $mode) { ForEach(Mode.allCases, id: \.self) { Text($0.rawValue).tag($0) } }
                switch mode {
                case .parts: Stepper("\(parts) parts", value: $parts, in: 2...100)
                case .length:
                    TextField("Minutes per file", value: $minutes, format: .number)
                case .silence: Text("Cuts in the middle of each pause of a second or more.").font(.caption).foregroundStyle(.secondary)
                }
            } process: { [mode, parts, minutes] url in
                try await Self.split(url, mode: mode, parts: parts, minutes: minutes)
            }
            .note("Audio is cut without re-encoding. Video is re-encoded so each part starts exactly on the cut, which takes longer.")
        }
    }

    static func split(_ url: URL, mode: Mode, parts: Int, minutes: Double) async throws -> URL {
        let total = await FFmpeg.duration(url)
        guard total > 0 else { throw ToolError("Couldn't tell how long this is.") }
        let cuts: [Double]
        switch mode {
        case .parts: cuts = (1..<max(2, parts)).map { total * Double($0) / Double(max(2, parts)) }
        case .length:
            let step = minutes * 60
            guard step >= 1 else { throw ToolError("Each file needs to be at least a second long.") }
            guard total > step else { throw ToolError("It's already shorter than that.") }
            guard total / step <= 500 else { throw ToolError("That would make more than 500 files.") }
            cuts = Array(stride(from: step, to: total - 0.5, by: step))
        case .silence:
            cuts = try await silences(url).filter { $0 > 1 && $0 < total - 1 }
            guard !cuts.isEmpty else { throw ToolError("There are no pauses to cut at.") }
        }
        // Copying video can only cut on keyframes, which would repeat footage between parts.
        let isVideo = UTType(filenameExtension: url.pathExtension)?.conforms(to: .audio) != true
        let codec = isVideo ? ["-c:v", "libx264", "-preset", "veryfast", "-crf", "18", "-pix_fmt", "yuv420p", "-c:a", "aac", "-b:a", "192k"] : ["-c", "copy"]
        let kept = ["mp4", "mov", "mkv", "m4v"].contains(url.pathExtension.lowercased())
        let ext = isVideo && !kept ? "mp4" : url.pathExtension
        let folder = try OutputPath.folder(beside: url, suffix: " parts")
        do {
            let edges = [0] + cuts + [total]
            let base = url.deletingPathExtension().lastPathComponent
            for i in 0..<edges.count - 1 {
                let out = folder.appendingPathComponent("\(base) part \(i + 1)").appendingPathExtension(ext)
                try await FFmpeg.run(["-ss", String(edges[i]), "-i", url.path, "-t", String(edges[i + 1] - edges[i]),
                                      "-map", "0:v:0?", "-map", "0:a?"] + codec + [out.path])
                JobProgress.report?(Double(i + 1) / Double(edges.count - 1))
            }
        } catch {
            try? FileManager.default.removeItem(at: folder) // ours, made above
            throw error
        }
        return folder
    }

    /// The middle of each pause, in seconds.
    static func silences(_ url: URL) async throws -> [Double] {
        guard let ffmpeg = FFmpeg.path else { throw ToolError("FFmpeg isn't installed: brew install ffmpeg") }
        let data = try await Shell.run(ffmpeg, ["-hide_banner", "-loglevel", "error", "-nostdin", "-i", url.path, "-vn",
                                                "-af", "silencedetect=noise=-35dB:d=1,ametadata=print:file=-", "-f", "null", "-"])
        var start: Double?, middles: [Double] = []
        for line in String(decoding: data, as: UTF8.self).split(separator: "\n") {
            if let value = line.split(separator: "=").last.flatMap({ Double($0) }) {
                if line.hasPrefix("lavfi.silence_start=") { start = value }
                if line.hasPrefix("lavfi.silence_end="), let begun = start { middles.append((begun + value) / 2); start = nil }
            }
        }
        return middles
    }
}

// MARK: - Color Contrast

struct ColorContrastTool: View {
    @State private var text = Color(red: 0.2, green: 0.2, blue: 0.2)
    @State private var background = Color.white

    private var ratio: Double { Self.ratio(NSColor(text), NSColor(background)) }

    var body: some View {
        PaneStage(width: 520) {
            GroupBox {
                VStack(spacing: 12) {
                    ColorPicker("Text", selection: $text, supportsOpacity: false)
                    ColorPicker("Background", selection: $background, supportsOpacity: false)
                    Button("Swap", systemImage: "arrow.up.arrow.down") { (text, background) = (background, text) }
                }
                .padding(8)
            }
            VStack(spacing: 8) {
                Text("Large text looks like this").font(.title.bold())
                Text("Body text looks like this, at the size most people read.")
            }
            .foregroundStyle(text)
            .frame(maxWidth: .infinity)
            .padding(24)
            .background(background, in: .rect(cornerRadius: 12))
            GroupBox {
                VStack(spacing: 8) {
                    // Rounded down, so a ratio that just misses never reads as passing.
                    Text(String(format: "%.2f : 1", (ratio * 100).rounded(.down) / 100)).font(.largeTitle.bold()).monospacedDigit()
                    row("Body text, AA", needs: 4.5)
                    row("Body text, AAA", needs: 7)
                    row("Large text, AA", needs: 3)
                    row("Large text, AAA", needs: 4.5)
                }
                .padding(8)
            }
        }
    }

    private func row(_ title: String, needs: Double) -> some View {
        LabeledContent(title) {
            Label(ratio >= needs ? "Passes" : "Needs \(needs.formatted()) : 1",
                  systemImage: ratio >= needs ? "checkmark.circle.fill" : "xmark.circle.fill")
                .foregroundStyle(ratio >= needs ? .green : .red)
        }
    }

    /// WCAG 2's contrast ratio, from 1 (the same) to 21 (black on white).
    nonisolated static func ratio(_ a: NSColor, _ b: NSColor) -> Double {
        func luminance(_ color: NSColor) -> Double {
            guard let c = color.usingColorSpace(.sRGB) else { return 0 }
            func linear(_ v: CGFloat) -> Double { v <= 0.04045 ? Double(v) / 12.92 : pow((Double(v) + 0.055) / 1.055, 2.4) }
            return 0.2126 * linear(c.redComponent) + 0.7152 * linear(c.greenComponent) + 0.0722 * linear(c.blueComponent)
        }
        let x = luminance(a), y = luminance(b)
        return (max(x, y) + 0.05) / (min(x, y) + 0.05)
    }
}

// MARK: - PDF to CSV

struct PDFToCSVTool: View {
    @State var files: [URL]

    var body: some View {
        FileBatchView(accepted: [.pdf], actionTitle: "Export Tables", files: $files) {
        } process: { try await Self.export($0) }
        .note("Finds the tables on each page, scanned pages included. Check the numbers before you rely on them.")
    }

    static func export(_ url: URL) async throws -> URL {
        let doc = try PDFFile.open(url)
        var tables: [[[String]]] = []
        for i in 0..<doc.pageCount {
            try Task.checkCancellation()
            guard let page = doc.page(at: i) else { continue }
            let image = try PDFToImagesTool.render(page, dpi: 200)
            for observation in try await RecognizeDocumentsRequest().perform(on: image) {
                tables += observation.document.tables.map { table in
                    table.rows.map { row in row.map { $0.content.text.transcript } }
                }
            }
            JobProgress.report?(Double(i + 1) / Double(doc.pageCount))
        }
        guard !tables.isEmpty else { throw ToolError("No tables were found.") }
        let out = OutputPath.beside(url, suffix: "", ext: "csv")
        // One file, with a blank line between tables. The marker at the start is how Excel knows it's UTF-8.
        try ("\u{FEFF}" + tables.map(csv).joined(separator: "\r\n")).write(to: out, atomically: true, encoding: .utf8)
        return out
    }

    nonisolated static func csv(_ rows: [[String]]) -> String {
        rows.map { row in
            row.map { cell in
                var value = cell.replacingOccurrences(of: "\n", with: " ")
                // A spreadsheet would run a cell starting like this as a formula; plain numbers are left alone.
                if let first = value.first, "=+-@".contains(first), Double(value.replacingOccurrences(of: ",", with: "")) == nil {
                    value = "'" + value
                }
                return value.contains(where: { ",\"\r".contains($0) })
                    ? "\"" + value.replacingOccurrences(of: "\"", with: "\"\"") + "\"" : value
            }.joined(separator: ",") + "\r\n"
        }.joined()
    }
}

// MARK: - App Icon

struct AppIconTool: View {
    @State var files: [URL]
    @AppStorage("AppIconTool.rounded") private var rounded = true
    @State private var background = Color.white

    var body: some View {
        FileBatchView(accepted: [.image], actionTitle: "Make Icons", files: $files) {
            Toggle("Rounded shape on the Mac icon", isOn: $rounded)
            ColorPicker("Behind transparent parts", selection: $background, supportsOpacity: false)
        } process: { [rounded, background = NSColor(background).cgColor] url in
            try await Self.make(url, rounded: rounded, background: background)
        }
        .note("Start from a square picture, 1024 pixels or larger. You get an Xcode icon set, a .icns file and website icons.")
    }

    static func make(_ url: URL, rounded: Bool, background: CGColor) async throws -> URL {
        let source = try ImageFile.load(url, maxPixel: 2048)
        let folder = try OutputPath.folder(beside: url, suffix: " icons")
        do {
            let set = folder.appendingPathComponent("AppIcon.appiconset", isDirectory: true)
            let iconset = folder.appendingPathComponent("AppIcon.iconset", isDirectory: true)
            for dir in [set, iconset] { try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true) }

            var images: [[String: String]] = []
            for points in [16, 32, 128, 256, 512] {
                for scale in [1, 2] {
                    let name = "icon_\(points)x\(points)\(scale == 2 ? "@2x" : "").png"
                    let image = try draw(source, side: points * scale, rounded: rounded, background: background)
                    try ImageFile.write(image, to: set.appendingPathComponent(name), type: .png)
                    try ImageFile.write(image, to: iconset.appendingPathComponent(name), type: .png)
                    images.append(["idiom": "mac", "size": "\(points)x\(points)", "scale": "\(scale)x", "filename": name])
                }
            }
            // iPhone and iPad round the corners themselves and want the full square.
            try ImageFile.write(try draw(source, side: 1024, rounded: false, background: background),
                                to: set.appendingPathComponent("ios_1024.png"), type: .png)
            images.append(["idiom": "universal", "platform": "ios", "size": "1024x1024", "filename": "ios_1024.png"])
            let contents: [String: Any] = ["images": images, "info": ["author": "toolshed", "version": 1]]
            try JSONSerialization.data(withJSONObject: contents, options: [.prettyPrinted, .sortedKeys])
                .write(to: set.appendingPathComponent("Contents.json"))

            try await Shell.run("/usr/bin/iconutil", ["-c", "icns", iconset.path, "-o", folder.appendingPathComponent("AppIcon.icns").path])
            try FileManager.default.removeItem(at: iconset)

            for (name, side) in [("apple-touch-icon.png", 180), ("icon-192.png", 192), ("icon-512.png", 512)] {
                try ImageFile.write(try draw(source, side: side, rounded: false, background: background),
                                    to: folder.appendingPathComponent(name), type: .png)
            }
            try ImageFile.write(try draw(source, side: 48, rounded: false, background: background),
                                to: folder.appendingPathComponent("favicon.ico"), type: .ico)
        } catch {
            try? FileManager.default.removeItem(at: folder) // ours, made above
            throw error
        }
        return folder
    }

    /// The picture fitted into a square. Rounded leaves the margin and corners a Mac icon has.
    nonisolated static func draw(_ source: CGImage, side: Int, rounded: Bool, background: CGColor) throws -> CGImage {
        guard let context = CGContext(data: nil, width: side, height: side, bitsPerComponent: 8, bytesPerRow: 0,
                                      space: CGColorSpace(name: CGColorSpace.sRGB)!,
                                      bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue) else {
            throw ToolError("Couldn't draw the icon.")
        }
        context.interpolationQuality = .high
        var tile = CGRect(x: 0, y: 0, width: side, height: side)
        if rounded {
            tile = tile.insetBy(dx: Double(side) * 100 / 1024, dy: Double(side) * 100 / 1024)
            let radius = tile.width * 0.225
            context.addPath(CGPath(roundedRect: tile, cornerWidth: radius, cornerHeight: radius, transform: nil))
            context.clip()
        }
        context.setFillColor(background)
        context.fill(tile)
        let scale = min(tile.width / Double(source.width), tile.height / Double(source.height))
        let size = CGSize(width: Double(source.width) * scale, height: Double(source.height) * scale)
        context.draw(source, in: CGRect(x: tile.midX - size.width / 2, y: tile.midY - size.height / 2,
                                        width: size.width, height: size.height))
        guard let image = context.makeImage() else { throw ToolError("Couldn't draw the icon.") }
        return image
    }
}

import SwiftUI
import AppKit
import PDFKit
import CoreImage
import UniformTypeIdentifiers

// MARK: - Merge Audio

struct MergeAudioTool: View {
    @State var files: [URL]

    var body: some View {
        Requires(tool: "ffmpeg") {
            FileBatchView(accepted: [.audio], mode: .combine, actionTitle: "Merge", files: $files,
                          combine: { try await Self.merge($0) })
                .note("Joins the recordings in the order shown, as one M4A file.")
        }
    }

    static func merge(_ urls: [URL]) async throws -> URL {
        guard urls.count >= 2 else { throw ToolError("Add at least two audio files.") }
        let out = OutputPath.named("Merged", in: urls[0].deletingLastPathComponent(), ext: "m4a")
        // Brought to one rate and layout first: the join needs them to match.
        let each = urls.indices.map { "[\($0):a:0]aformat=sample_rates=48000:channel_layouts=stereo[a\($0)]" }
        let joined = urls.indices.map { "[a\($0)]" }.joined() + "concat=n=\(urls.count):v=0:a=1[out]"
        try await FFmpeg.run(urls.flatMap { ["-i", $0.path] }
            + ["-filter_complex", (each + [joined]).joined(separator: ";"), "-map", "[out]", "-c:a", "aac", "-b:a", "192k", out.path])
        return out
    }
}

// MARK: - Upscale Image

struct UpscaleImageTool: View {
    @State var files: [URL]
    @AppStorage("UpscaleImageTool.factor") private var factor = 2

    var body: some View {
        FileBatchView(accepted: [.image], actionTitle: "Upscale", files: $files) {
            Picker("Size", selection: $factor) { Text("2×").tag(2); Text("4×").tag(4) }.pickerStyle(.segmented)
        } process: { [factor] url in
            try await offMain { try Self.upscale(url, factor: factor) }
        }
        .note("Enlarges and sharpens. It can't bring back detail the picture never had.")
    }

    nonisolated static func upscale(_ url: URL, factor: Int) throws -> URL {
        let image = try ImageFile.load(url)
        let width = image.width * factor, height = image.height * factor
        guard max(width, height) <= 20_000 else { throw ToolError("That would be \(width) × \(height) pixels, which is too large.") }
        // Edges are extended first, so the filters don't fade them toward transparency.
        let scaled = CIImage(cgImage: image).clampedToExtent()
            .applyingFilter("CILanczosScaleTransform", parameters: [kCIInputScaleKey: Double(factor)])
            .applyingFilter("CISharpenLuminance", parameters: [kCIInputSharpnessKey: 0.4])
            .cropped(to: CGRect(x: 0, y: 0, width: width, height: height))
        let space = image.colorSpace.flatMap { $0.model == .rgb ? $0 : nil } ?? CGColorSpace(name: CGColorSpace.sRGB)!
        guard let result = CIContext().createCGImage(scaled, from: scaled.extent, format: .RGBA8, colorSpace: space) else {
            throw ToolError("Couldn't enlarge this image.")
        }
        let own = ImageFile.type(of: url)
        let type: UTType = [UTType.jpeg, .png, .heic, .tiff].first(where: { $0 == own }) ?? UTType.png
        let out = OutputPath.beside(url, suffix: " \(factor)x", ext: type.preferredFilenameExtension ?? "png")
        try ImageFile.write(result, to: out, type: type, quality: 0.92, metadata: ImageFile.metadata(url))
        return out
    }
}

// MARK: - Annotate Image

struct AnnotateImageTool: View {
    enum Shape: String, CaseIterable, Identifiable {
        case arrow = "Arrow", box = "Box", highlight = "Highlight", text = "Text"
        var id: String { rawValue }
    }
    /// One thing drawn on the picture, in its pixels with the origin at the top left.
    struct Mark: Equatable {
        var shape: Shape
        var start: CGPoint
        var end: CGPoint
        var color: CGColor
        var width: CGFloat
        var text = ""
    }

    @State var files: [URL]
    @State private var url: URL?
    @State private var image: CGImage?
    @State private var marks: [Mark] = []
    @State private var live: Mark?
    @State private var shape = Shape.arrow
    @State private var color = Color.red
    @AppStorage("AnnotateImageTool.thickness") private var thickness = 1.0
    @State private var text = ""
    @State private var saved: URL?
    @State private var message: String?

    var body: some View {
        ToolLayout(onDrop: { open($0) }) {
            if let image {
                VStack(spacing: 8) {
                    SavedResult(url: $saved, originals: url?.deletingLastPathComponent(), preview: false)
                    canvas(image)
                }
                .padding(16)
            } else {
                EmptyStage(title: "Drop an Image Here", symbol: "pencil.tip.crop.circle") {
                    Button("Choose Image…") { open(ChosenItem.panel([.image])) }
                }
            }
        } controls: {
            ChosenItem(url: url, prompt: "No image chosen") { open(ChosenItem.panel([.image])) }
            if image != nil {
                Picker("Draw", selection: $shape) { ForEach(Shape.allCases) { Text($0.rawValue).tag($0) } }
                    .pickerStyle(.segmented)
                if shape == .text {
                    TextField("Text", text: $text, prompt: Text("Type, then click the picture"))
                }
                ColorPicker("Color", selection: $color, supportsOpacity: false)
                Slider(value: $thickness, in: 0.5...3) { Text("Thickness") }
                HStack {
                    Button("Undo Mark") { _ = marks.popLast(); saved = nil }.disabled(marks.isEmpty)
                    Button("Clear") { marks = []; saved = nil }.disabled(marks.isEmpty)
                }
            }
            if let message { Text(message).foregroundStyle(.red) }
        } actions: {
            Button("Save Copy") { save() }.buttonStyle(.glassProminent)
                .keyboardShortcut(.return, modifiers: .command).disabled(marks.isEmpty)
        }
        .onAppear { if url == nil { open(files) } }
    }

    private func open(_ urls: [URL]) {
        guard let picked = urls.first, picked != url, picked != saved else { return }
        if !marks.isEmpty, saved == nil {
            let alert = NSAlert()
            alert.messageText = "Open “\(picked.lastPathComponent)” instead?"
            alert.informativeText = "Marks you haven't saved will be lost."
            alert.addButton(withTitle: "Open")
            alert.addButton(withTitle: "Cancel")
            guard alert.runModal() == .alertFirstButtonReturn else { return }
        }
        do {
            image = try ImageFile.load(picked)
            url = picked; marks = []; saved = nil; message = nil
        } catch { message = error.localizedDescription }
    }

    private func canvas(_ image: CGImage) -> some View {
        let size = CGSize(width: image.width, height: image.height)
        return Canvas { context, shown in
            let scale = shown.width / size.width
            context.draw(Image(decorative: image, scale: 1), in: CGRect(origin: .zero, size: shown))
            context.withCGContext { cg in
                cg.scaleBy(x: scale, y: scale)
                Self.draw(marks + (live.map { [$0] } ?? []), in: cg)
            }
        }
        .aspectRatio(size, contentMode: .fit)
        .overlay {
            GeometryReader { geometry in
                let scale = size.width / max(1, geometry.size.width)
                Color.clear.contentShape(.rect)
                    .gesture(DragGesture(minimumDistance: 0)
                        .onChanged { drag in
                            live = mark(from: drag.startLocation, to: drag.location, scale: scale, size: size)
                        }
                        .onEnded { drag in
                            let made = mark(from: drag.startLocation, to: drag.location, scale: scale, size: size)
                            live = nil
                            // A click places text; the shapes need a drag.
                            let dragged = hypot(drag.translation.width, drag.translation.height) > 3
                            if made.shape == .text ? !made.text.isEmpty : dragged { marks.append(made); saved = nil }
                        })
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    private func mark(from: CGPoint, to: CGPoint, scale: CGFloat, size: CGSize) -> Mark {
        let unit = max(2, max(size.width, size.height) / 250)
        return Mark(shape: shape, start: CGPoint(x: from.x * scale, y: from.y * scale),
                    end: CGPoint(x: to.x * scale, y: to.y * scale),
                    color: NSColor(color).cgColor, width: unit * thickness, text: text)
    }

    /// Draws into a context whose origin is at the top left, for the screen and for the saved file alike.
    nonisolated static func draw(_ marks: [Mark], in context: CGContext) {
        for mark in marks {
            context.saveGState()
            context.setStrokeColor(mark.color)
            context.setFillColor(mark.color)
            context.setLineWidth(mark.width)
            context.setLineCap(.round)
            context.setLineJoin(.round)
            let rect = CGRect(x: min(mark.start.x, mark.end.x), y: min(mark.start.y, mark.end.y),
                              width: abs(mark.end.x - mark.start.x), height: abs(mark.end.y - mark.start.y))
            switch mark.shape {
            case .box:
                context.stroke(rect)
            case .highlight:
                context.setBlendMode(.multiply)
                context.setAlpha(0.4)
                context.fill(rect)
            case .arrow:
                let angle = atan2(mark.end.y - mark.start.y, mark.end.x - mark.start.x)
                let head = mark.width * 4
                func back(_ turn: CGFloat, _ length: CGFloat) -> CGPoint {
                    CGPoint(x: mark.end.x - length * cos(angle + turn), y: mark.end.y - length * sin(angle + turn))
                }
                context.move(to: mark.start)
                context.addLine(to: back(0, head * 0.7)) // stops inside the head, so the tip stays sharp
                context.strokePath()
                context.move(to: mark.end)
                context.addLine(to: back(.pi / 7, head))
                context.addLine(to: back(-.pi / 7, head))
                context.closePath()
                context.fillPath()
            case .text:
                NSGraphicsContext.saveGraphicsState()
                NSGraphicsContext.current = NSGraphicsContext(cgContext: context, flipped: true)
                (mark.text as NSString).draw(at: mark.end, withAttributes: [
                    .font: NSFont.boldSystemFont(ofSize: mark.width * 6),
                    .foregroundColor: NSColor(cgColor: mark.color) ?? .red])
                NSGraphicsContext.restoreGraphicsState()
            }
            context.restoreGState()
        }
    }

    /// The picture with the marks on it, as a new PNG beside it.
    nonisolated static func render(_ url: URL, marks: [Mark]) throws -> URL {
        let image = try ImageFile.load(url)
        let space = image.colorSpace.flatMap { $0.model == .rgb ? $0 : nil } ?? CGColorSpace(name: CGColorSpace.sRGB)!
        guard let context = CGContext(data: nil, width: image.width, height: image.height, bitsPerComponent: 8, bytesPerRow: 0,
                                      space: space, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue) else {
            throw ToolError("Couldn't draw on this image.")
        }
        context.draw(image, in: CGRect(x: 0, y: 0, width: image.width, height: image.height))
        context.translateBy(x: 0, y: CGFloat(image.height))
        context.scaleBy(x: 1, y: -1)
        draw(marks, in: context)
        guard let result = context.makeImage() else { throw ToolError("Couldn't draw on this image.") }
        let out = OutputPath.beside(url, suffix: " annotated", ext: "png")
        try ImageFile.write(result, to: out, type: .png)
        return out
    }

    private func save() {
        guard let url else { return }
        do {
            let started = Date()
            let out = try SaveLocation.move(try Self.render(url, marks: marks), to: SaveLocation.defaultChoice)
            SaveUndo.shared.record([out], since: started)
            saved = out
            message = nil
        } catch { message = error.localizedDescription }
    }
}

// MARK: - Compare PDFs

struct ComparePDFsTool: View {
    /// One page of each file, the newer one with its changes tinted.
    struct PagePair: Identifiable, @unchecked Sendable {
        let id: Int
        let old: CGImage?
        let new: CGImage?
        let changed: Bool
    }

    @State var files: [URL]
    @State private var old: URL?
    @State private var new: URL?
    @State private var pages: [PagePair] = []
    @State private var onlyChanged = true
    @State private var comparing = false
    @State private var message: String?

    private var changed: Int { pages.filter(\.changed).count }

    var body: some View {
        ToolLayout(onDrop: { take($0) }) {
            if comparing {
                ProgressView("Comparing…")
            } else if pages.isEmpty {
                EmptyStage(title: "Choose Two PDFs", symbol: "doc.on.doc",
                           message: "Drop both here, or choose the older and newer one.")
            } else {
                ScrollView {
                    LazyVStack(spacing: 16) {
                        ForEach(pages.filter { !onlyChanged || $0.changed }) { row($0) }
                        if onlyChanged, changed == 0 { Text("The pages look the same.").foregroundStyle(.secondary) }
                    }
                    .padding(16)
                }
            }
        } controls: {
            Text("Older").font(.headline)
            ChosenItem(url: old, prompt: "No PDF chosen") { if let url = ChosenItem.panel([.pdf]).first { old = url; pages = [] } }
            Text("Newer").font(.headline)
            ChosenItem(url: new, prompt: "No PDF chosen") { if let url = ChosenItem.panel([.pdf]).first { new = url; pages = [] } }
            Button("Swap") { (old, new) = (new, old); pages = [] }.disabled(old == nil && new == nil)
            if !pages.isEmpty {
                Divider()
                Text("\(changed) of \(pages.count) page\(pages.count == 1 ? "" : "s") differ\(changed == 1 ? "s" : "")")
                Toggle("Show changed pages only", isOn: $onlyChanged)
            }
            if let message { Text(message).foregroundStyle(.red) }
        } actions: {
            Button("Compare") { Task { await run() } }.buttonStyle(.glassProminent)
                .keyboardShortcut(.return, modifiers: .command).disabled(old == nil || new == nil || comparing)
        }
        .onAppear { if old == nil { take(files) } }
    }

    private func row(_ pair: PagePair) -> some View {
        VStack(spacing: 6) {
            Text("Page \(pair.id + 1)\(pair.changed ? "" : " · same")").font(.headline)
            HStack(alignment: .top, spacing: 12) {
                page(pair.old)
                page(pair.new)
            }
        }
    }

    @ViewBuilder private func page(_ image: CGImage?) -> some View {
        if let image {
            Image(decorative: image, scale: 1).resizable().scaledToFit().border(.quaternary)
        } else {
            Text("No such page").foregroundStyle(.secondary).frame(maxWidth: .infinity, minHeight: 120).background(.quinary)
        }
    }

    /// The first PDF dropped fills the older slot, the next the newer.
    private func take(_ urls: [URL]) {
        for url in urls where url.pathExtension.lowercased() == "pdf" {
            if old == nil { old = url } else { new = url }
            pages = []
        }
    }

    private func run() async {
        guard let old, let new else { return }
        comparing = true; defer { comparing = false }
        message = nil
        do { pages = try await offMain { try Self.compare(old, new) } }
        catch { message = error.localizedDescription }
    }

    nonisolated static func compare(_ older: URL, _ newer: URL) throws -> [PagePair] {
        let a = try PDFFile.open(older), b = try PDFFile.open(newer)
        let count = max(a.pageCount, b.pageCount)
        guard count <= 300 else { throw ToolError("These are too long to compare (over 300 pages).") }
        return try (0..<count).map { i in
            try Task.checkCancellation()
            let left = i < a.pageCount ? try a.page(at: i).map { try PDFToImagesTool.render($0, dpi: 80) } : nil
            let right = i < b.pageCount ? try b.page(at: i).map { try PDFToImagesTool.render($0, dpi: 80) } : nil
            guard let left, let right else { return PagePair(id: i, old: left, new: right, changed: true) }
            let (tinted, changed) = try difference(left, right)
            return PagePair(id: i, old: left, new: tinted, changed: changed)
        }
    }

    /// `new`, with the blocks that differ from `old` tinted red, and whether there were any.
    nonisolated static func difference(_ old: CGImage, _ new: CGImage) throws -> (CGImage, Bool) {
        let width = max(old.width, new.width), height = max(old.height, new.height), row = width * 4
        func canvas(_ image: CGImage) throws -> CGContext {
            guard let context = CGContext(data: nil, width: width, height: height, bitsPerComponent: 8, bytesPerRow: row,
                                          space: CGColorSpace(name: CGColorSpace.sRGB)!,
                                          bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue) else {
                throw ToolError("Couldn't compare these pages.")
            }
            context.setFillColor(CGColor(red: 1, green: 1, blue: 1, alpha: 1))
            context.fill(CGRect(x: 0, y: 0, width: width, height: height))
            context.draw(image, in: CGRect(x: 0, y: height - image.height, width: image.width, height: image.height))
            return context
        }
        let a = try canvas(old), b = try canvas(new)
        guard let left = a.data?.assumingMemoryBound(to: UInt8.self),
              let right = b.data?.assumingMemoryBound(to: UInt8.self) else { throw ToolError("Couldn't compare these pages.") }
        let block = 8
        var blocks: [(x: Int, y: Int)] = []
        for top in stride(from: 0, to: height, by: block) {
            for x in stride(from: 0, to: width, by: block) {
                let differs = (top..<min(top + block, height)).contains { y in
                    (x * 4..<min(x + block, width) * 4).contains { abs(Int(left[y * row + $0]) - Int(right[y * row + $0])) > 40 }
                }
                if differs { blocks.append((x, top)) }
            }
        }
        b.setFillColor(CGColor(red: 1, green: 0.1, blue: 0.1, alpha: 0.3))
        // Memory runs from the top row down, drawing from the bottom up.
        for spot in blocks { b.fill(CGRect(x: spot.x, y: height - spot.y - block, width: block, height: block)) }
        guard let result = b.makeImage() else { throw ToolError("Couldn't compare these pages.") }
        return (result, !blocks.isEmpty)
    }
}

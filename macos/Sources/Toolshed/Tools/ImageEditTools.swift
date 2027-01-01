import SwiftUI
import PDFKit
import Vision
import CoreText
import UniformTypeIdentifiers

// MARK: - Crop images

struct CropImagesTool: View {
    enum Mode: String, CaseIterable { case ratio = "Aspect ratio", trim = "Trim plain borders" }
    enum Ratio: String, CaseIterable, Identifiable {
        case square = "1:1", r45 = "4:5", r34 = "3:4", r23 = "2:3", r32 = "3:2", r43 = "4:3", r169 = "16:9", r916 = "9:16"
        var id: String { rawValue }
        var value: CGFloat {
            let p = rawValue.split(separator: ":").compactMap { Double($0) }
            return CGFloat(p[0] / p[1])
        }
    }
    enum Anchor: String, CaseIterable, Identifiable {
        case smart = "Keep the subject", center = "Middle", start = "Top or left", end = "Bottom or right"
        var id: String { rawValue }
    }

    @State var files: [URL]
    @AppStorage("CropImagesTool.mode") private var mode: Mode = .ratio
    @AppStorage("CropImagesTool.ratio") private var ratio: Ratio = .square
    @AppStorage("CropImagesTool.anchor") private var anchor: Anchor = .smart
    @AppStorage("CropImagesTool.width") private var exactWidth = 0
    @AppStorage("CropImagesTool.tolerance") private var tolerance = 12.0

    static func crop(_ url: URL, mode: Mode, ratio: Ratio, anchor: Anchor, exactWidth: Int, tolerance: Double) async throws -> URL {
        try await offMain {
            let image = try ImageFile.load(url)
            let size = CGSize(width: image.width, height: image.height)
            let rect: CGRect
            if mode == .trim {
                guard let r = Self.trimRect(image, tolerance: Int(tolerance)) else { throw ToolError("No plain border to trim.") }
                rect = r
            } else {
                let focus = anchor == .smart ? Self.subjectCenter(image) : nil
                rect = Self.cropRect(size: size, ratio: ratio.value, anchor: anchor, focus: focus)
            }
            guard var out = image.cropping(to: rect.integral) else { throw ToolError("Couldn't crop.") }
            if mode == .ratio, exactWidth > 0, exactWidth != out.width {
                let w = CGFloat(exactWidth)
                out = try ResizeImagesTool.draw(out, size: CGSize(width: w, height: (w / ratio.value).rounded()))
            }
            let type = ImageFile.outputType(for: url)
            let path = OutputPath.beside(url, suffix: " cropped", ext: type.preferredFilenameExtension)
            try ImageFile.write(out, to: path, type: type, quality: 0.92, metadata: ImageFile.metadata(url))
            return path
        }
    }

    var body: some View {
        FileBatchView(accepted: [.image], actionTitle: "Crop", files: $files) {
            Picker("Mode", selection: $mode) { ForEach(Mode.allCases, id: \.self) { Text($0.rawValue) } }.labelsHidden()
                .pickerStyle(.segmented).labelsHidden()
            if mode == .ratio {
                Picker("Shape", selection: $ratio) { ForEach(Ratio.allCases) { Text($0.rawValue).tag($0) } }
                Picker("Keep", selection: $anchor) { ForEach(Anchor.allCases) { Text($0.rawValue).tag($0) } }
                HStack {
                    Text("Width")
                    TextField("Original", value: $exactWidth, format: .number.grouping(.never))
                        .textFieldStyle(.roundedBorder).frame(width: 90)
                    Text(exactWidth > 0 ? "px (height follows the shape)" : "px · leave at 0 to keep full resolution")
                        .foregroundStyle(.secondary)
                }
                if anchor == .smart {
                    Text("Finds what draws the eye (a face, a product) and keeps it in the frame.")
                        .font(.caption).foregroundStyle(.secondary)
                }
            } else {
                Slider(value: $tolerance, in: 0...60) { Text("Tolerance \(Int(tolerance))") }
                Text("Cuts away solid-color edges: white margins, black bars, a scanner's border.")
                    .font(.caption).foregroundStyle(.secondary)
            }
        } process: { [mode, ratio, anchor, exactWidth, tolerance] url in
            try await Self.crop(url, mode: mode, ratio: ratio, anchor: anchor, exactWidth: exactWidth, tolerance: tolerance)
        }
        .parallel()
    }

    /// The largest rect of the given shape inside `size` (top-left origin, pixels), placed by `anchor`.
    /// `focus` (0…1, top-left origin) centers the crop on a point when the anchor is `.smart`.
    nonisolated static func cropRect(size: CGSize, ratio: CGFloat, anchor: Anchor, focus: CGPoint?) -> CGRect {
        var w = size.width, h = size.height
        if w / h > ratio { w = (h * ratio).rounded() } else { h = (w / ratio).rounded() }
        /// `ideal` is where the crop would start if centered on the focus point.
        func place(_ free: CGFloat, _ ideal: CGFloat?) -> CGFloat {
            switch anchor {
            case .start: 0
            case .end: free
            case .center: (free / 2).rounded()
            case .smart: ideal.map { min(max($0.rounded(), 0), free) } ?? (free / 2).rounded()
            }
        }
        let x = place(size.width - w, focus.map { $0.x * size.width - w / 2 })
        let y = place(size.height - h, focus.map { $0.y * size.height - h / 2 })
        return CGRect(x: x, y: y, width: w, height: h)
    }

    /// Center of the most eye-catching region (Vision attention saliency), top-left origin, 0…1.
    nonisolated static func subjectCenter(_ image: CGImage) -> CGPoint? {
        let request = VNGenerateAttentionBasedSaliencyImageRequest()
        try? VNImageRequestHandler(cgImage: image).perform([request])
        guard let objects = request.results?.first?.salientObjects, !objects.isEmpty else { return nil }
        let box = objects.map(\.boundingBox).reduce(CGRect.null) { $0.union($1) }
        return CGPoint(x: box.midX, y: 1 - box.midY)   // Vision is bottom-left origin
    }

    /// Bounds of everything that differs from the corner color (top-left origin, pixels).
    nonisolated static func trimRect(_ image: CGImage, tolerance: Int) -> CGRect? {
        let w = image.width, h = image.height
        guard let ctx = CGContext(data: nil, width: w, height: h, bitsPerComponent: 8, bytesPerRow: w * 4,
                                  space: CGColorSpace(name: CGColorSpace.sRGB)!,
                                  bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue),
              let data = ctx.data?.assumingMemoryBound(to: UInt8.self) else { return nil }
        ctx.draw(image, in: CGRect(x: 0, y: 0, width: w, height: h))
        // Memory rows run top-down here, matching CGImage.cropping's coordinates.
        let bg = (Int(data[0]), Int(data[1]), Int(data[2]), Int(data[3]))
        func differs(_ x: Int, _ y: Int) -> Bool {
            let i = (y * w + x) * 4
            return abs(Int(data[i]) - bg.0) > tolerance || abs(Int(data[i + 1]) - bg.1) > tolerance
                || abs(Int(data[i + 2]) - bg.2) > tolerance || abs(Int(data[i + 3]) - bg.3) > tolerance
        }
        var minX = w, minY = h, maxX = -1, maxY = -1
        for y in 0..<h { for x in 0..<w where differs(x, y) {
            if x < minX { minX = x }; if x > maxX { maxX = x }
            if y < minY { minY = y }; if y > maxY { maxY = y }
        } }
        guard maxX >= minX else { return nil }
        let rect = CGRect(x: minX, y: minY, width: maxX - minX + 1, height: maxY - minY + 1)
        return rect.size == CGSize(width: w, height: h) ? nil : rect
    }
}

// MARK: - Watermark (images and PDFs)

struct WatermarkSpec: @unchecked Sendable {
    enum Position: String, CaseIterable, Identifiable, Sendable {
        case diagonal = "Diagonal", tiled = "Tiled", center = "Center",
             bottomRight = "Bottom right", bottomLeft = "Bottom left", topRight = "Top right", topLeft = "Top left"
        var id: String { rawValue }
    }
    var text: String
    var logo: CGImage?
    var position: Position
    /// Width of the mark as a fraction of the page or image width.
    var size: Double
    var opacity: Double
    var dark: Bool

    /// Draws the mark on a canvas of `canvas` size with a y-up coordinate system.
    func draw(in ctx: CGContext, canvas: CGSize) {
        let markWidth = canvas.width * size
        ctx.saveGState()
        ctx.setAlpha(opacity)
        let margin = min(canvas.width, canvas.height) * 0.04
        let line: CTLine?
        var markSize: CGSize
        var descent: CGFloat = 0
        if let logo {
            line = nil
            markSize = CGSize(width: markWidth, height: markWidth * CGFloat(logo.height) / CGFloat(max(logo.width, 1)))
        } else {
            let probe = Self.line(text, fontSize: 100, dark: dark)
            let probeWidth = max(CTLineGetTypographicBounds(probe, nil, nil, nil), 1)
            let fontSize = max(4, 100 * markWidth / probeWidth)
            line = Self.line(text, fontSize: fontSize, dark: dark)
            var ascent: CGFloat = 0
            let w = CTLineGetTypographicBounds(line!, &ascent, &descent, nil)
            markSize = CGSize(width: w, height: ascent + descent)
        }
        func stamp(center: CGPoint, angle: CGFloat) {
            ctx.saveGState()
            ctx.translateBy(x: center.x, y: center.y)
            ctx.rotate(by: angle)
            let origin = CGPoint(x: -markSize.width / 2, y: -markSize.height / 2)
            if let logo {
                ctx.draw(logo, in: CGRect(origin: origin, size: markSize))
            } else if let line {
                ctx.textPosition = CGPoint(x: origin.x, y: origin.y + descent)
                CTLineDraw(line, ctx)
            }
            ctx.restoreGState()
        }
        let mid = CGPoint(x: canvas.width / 2, y: canvas.height / 2)
        let half = CGSize(width: markSize.width / 2 + margin, height: markSize.height / 2 + margin)
        switch position {
        case .center: stamp(center: mid, angle: 0)
        case .diagonal: stamp(center: mid, angle: atan2(canvas.height, canvas.width))
        case .bottomRight: stamp(center: CGPoint(x: canvas.width - half.width, y: half.height), angle: 0)
        case .bottomLeft: stamp(center: CGPoint(x: half.width, y: half.height), angle: 0)
        case .topRight: stamp(center: CGPoint(x: canvas.width - half.width, y: canvas.height - half.height), angle: 0)
        case .topLeft: stamp(center: CGPoint(x: half.width, y: canvas.height - half.height), angle: 0)
        case .tiled:
            let stepX = markSize.width * 1.6 + margin, stepY = max(markSize.height * 4, markSize.width * 0.6)
            var row = 0
            var y = -stepY
            while y < canvas.height + stepY {
                var x = (row % 2 == 0 ? 0 : stepX / 2) - stepX
                while x < canvas.width + stepX { stamp(center: CGPoint(x: x, y: y), angle: .pi / 6); x += stepX }
                y += stepY; row += 1
            }
        }
        ctx.restoreGState()
    }

    static func line(_ text: String, fontSize: CGFloat, dark: Bool) -> CTLine {
        let font = CTFontCreateWithName("Helvetica-Bold" as CFString, fontSize, nil)
        let color = dark ? CGColor(gray: 0, alpha: 1) : CGColor(gray: 1, alpha: 1)
        let attributed = NSAttributedString(string: text, attributes: [
            NSAttributedString.Key(kCTFontAttributeName as String): font,
            NSAttributedString.Key(kCTForegroundColorAttributeName as String): color,
        ])
        return CTLineCreateWithAttributedString(attributed)
    }

    /// A copy of the image with the mark drawn on it.
    func apply(to image: CGImage) throws -> CGImage {
        let w = image.width, h = image.height
        guard let ctx = CGContext(data: nil, width: w, height: h, bitsPerComponent: 8, bytesPerRow: 0,
                                  space: CGColorSpace(name: CGColorSpace.sRGB)!,
                                  bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue) else { throw ToolError("Out of memory.") }
        let canvas = CGSize(width: w, height: h)
        ctx.draw(image, in: CGRect(origin: .zero, size: canvas))
        draw(in: ctx, canvas: canvas)
        guard let out = ctx.makeImage() else { throw ToolError("Couldn't draw the watermark.") }
        return out
    }
}

struct WatermarkTool: View {
    enum Kind: String, CaseIterable { case text = "Text", logo = "Logo image" }
    @State var files: [URL]
    @AppStorage("WatermarkTool.kind") private var kind: Kind = .text
    @AppStorage("WatermarkTool.text") private var text = "CONFIDENTIAL"
    @AppStorage("WatermarkTool.logo") private var logoPath = ""
    @AppStorage("WatermarkTool.position") private var position: WatermarkSpec.Position = .diagonal
    @AppStorage("WatermarkTool.size") private var size = 0.5
    @AppStorage("WatermarkTool.opacity") private var opacity = 0.25
    @AppStorage("WatermarkTool.dark") private var dark = true

    var body: some View {
        FileBatchView(accepted: [.image, .pdf], actionTitle: "Add Watermark", files: $files) {
            Picker("Kind", selection: $kind) { ForEach(Kind.allCases, id: \.self) { Text($0.rawValue) } }.labelsHidden()
                .pickerStyle(.segmented).labelsHidden().frame(width: 240)
            if kind == .text {
                TextField("Watermark text", text: $text).textFieldStyle(.roundedBorder)
                Picker("Color", selection: $dark) { Text("Dark").tag(true); Text("Light").tag(false) }
                    .pickerStyle(.segmented).frame(width: 220)
            } else {
                HStack {
                    Text(logoPath.isEmpty ? "No logo chosen" : URL(fileURLWithPath: logoPath).lastPathComponent)
                        .lineLimit(1).truncationMode(.middle)
                    Button("Choose Logo…") {
                        let panel = NSOpenPanel()
                        panel.allowedContentTypes = [.image]
                        if panel.runModal() == .OK, let url = panel.url { logoPath = url.path }
                    }.buttonStyle(.bordered)
                }
                Text("A PNG with a transparent background looks best.").font(.caption).foregroundStyle(.secondary)
            }
            Picker("Position", selection: $position) { ForEach(WatermarkSpec.Position.allCases) { Text($0.rawValue).tag($0) } }
            Slider(value: $size, in: 0.05...0.9) { Text("Size \(Int(size * 100))% of the width") }
            Slider(value: $opacity, in: 0.05...1) { Text("Opacity \(Int(opacity * 100))%") }
        } process: { [kind, text, logoPath, position, size, opacity, dark] url in
            if kind == .logo, logoPath.isEmpty { throw ToolError("Choose a logo image first.") }
            let logo: CGImage? = kind == .logo ? try ImageFile.load(URL(fileURLWithPath: logoPath)) : nil
            if kind == .text, text.trimmingCharacters(in: .whitespaces).isEmpty { throw ToolError("Type the watermark text first.") }
            let spec = WatermarkSpec(text: text, logo: logo, position: position, size: size, opacity: opacity, dark: dark)
            return try await offMain { try Self.watermark(url, spec: spec) }
        }
    }

    nonisolated static func watermark(_ url: URL, spec: WatermarkSpec) throws -> URL {
        if ImageFile.type(of: url)?.conforms(to: .pdf) == true || url.pathExtension.lowercased() == "pdf" {
            let out = OutputPath.beside(url, suffix: " watermarked")
            try PageOverlay.render(try PDFFile.open(url), to: out) { ctx, canvas, _, _ in spec.draw(in: ctx, canvas: canvas) }
            return out
        }
        let image = try ImageFile.load(url)
        let type = ImageFile.outputType(for: url)
        let out = OutputPath.beside(url, suffix: " watermarked", ext: type.preferredFilenameExtension)
        try ImageFile.write(try spec.apply(to: image), to: out, type: type, quality: 0.92, metadata: ImageFile.metadata(url))
        return out
    }
}

// MARK: - Drawing on PDF pages

enum PageOverlay {
    /// Draws on top of a page, in the page's visible space (after crop and rotation, y up), so text
    /// reads upright however the page is turned. Arguments: context, visible size, page index, page count.
    typealias Draw = (CGContext, CGSize, Int, Int) -> Void

    /// Writes a copy of `doc` with `draw` painted onto each chosen (0-based) page as real vector content.
    /// PDFKit's "burn in annotations" doesn't run custom drawing code, so the pages are rebuilt: original
    /// content first, then the overlay. Rotation, links, form fields and bookmarks are carried over.
    static func render(_ doc: PDFDocument, pages: Set<Int>? = nil, to out: URL, draw: Draw) throws {
        let all = (0..<doc.pageCount).compactMap { doc.page(at: $0) }
        try write(all, outlines: [doc], attributes: doc.documentAttributes, to: out) { ctx, page, i in
            guard pages?.contains(i) ?? true else { return }
            let toVisible = page.transform(for: .cropBox)
            let visible = page.bounds(for: .cropBox).applying(toVisible).standardized
            ctx.saveGState()
            ctx.concatenate(toVisible.inverted())
            ctx.translateBy(x: visible.minX, y: visible.minY)
            draw(ctx, visible.size, i, all.count)
            ctx.restoreGState()
        }
    }

    /// Redraws `pages`, in order, into a new PDF. Links and bookmarks are written by CoreGraphics (see
    /// `PDFNavigation`); form fields, comments and other annotations are then copied back with PDFKit.
    /// - rotations: each page's rotation in the output, if not its own.
    /// - replacing: pages whose content is drawn from something else, without their annotations.
    /// - outlines: documents whose bookmarks to carry.
    /// - linksFrom: where to read links, when `pages` must stay safe to save with PDFKit.
    /// - overlay: drawn on top of each page, in page space.
    static func write(_ pages: [PDFPage], rotations: [Int]? = nil, replacing: [Int: CGPDFPage] = [:],
                      outlines: [PDFDocument] = [], attributes: [AnyHashable: Any]? = nil, linksFrom: [PDFPage]? = nil,
                      keepLink: (Int, CGRect, URL?) -> Bool = { _, _, _ in true },
                      copyingAnnotations: Bool = true, to out: URL,
                      overlay: (CGContext, PDFPage, Int) -> Void = { _, _, _ in }) throws {
        let data = NSMutableData()
        var first = pages.first?.bounds(for: .mediaBox) ?? CGRect(x: 0, y: 0, width: 612, height: 792)
        guard let consumer = CGDataConsumer(data: data as CFMutableData),
              let ctx = CGContext(consumer: consumer, mediaBox: &first, nil) else { throw ToolError("Couldn't create the PDF.") }
        let navigation = PDFNavigation(pages: linksFrom ?? pages, keep: keepLink)
        for (i, page) in pages.enumerated() {
            guard let ref = replacing[i] ?? page.pageRef else { throw ToolError("Couldn't rebuild the PDF.") }
            var media = page.bounds(for: .mediaBox), crop = page.bounds(for: .cropBox)
            let info: [String: Any] = [kCGPDFContextMediaBox as String: Data(bytes: &media, count: MemoryLayout<CGRect>.size),
                                       kCGPDFContextCropBox as String: Data(bytes: &crop, count: MemoryLayout<CGRect>.size)]
            ctx.beginPDFPage(info as CFDictionary)
            ctx.saveGState()
            ctx.drawPDFPage(ref)
            ctx.restoreGState()
            overlay(ctx, page, i)
            navigation.write(page: i, into: ctx)
            ctx.endPDFPage()
        }
        if let outline = navigation.outline(of: outlines) { CGPDFContextSetOutline(ctx, outline) }
        ctx.closePDF()
        guard let rebuilt = PDFDocument(data: data as Data), rebuilt.pageCount == pages.count else {
            throw ToolError("Couldn't rebuild the PDF.")
        }
        for (i, old) in pages.enumerated() {
            guard let new = rebuilt.page(at: i) else { continue }
            new.rotation = rotations?[i] ?? old.rotation
            guard copyingAnnotations, replacing[i] == nil else { continue }
            for a in old.annotations where a.type != "Link" {
                guard let copy = a.copy() as? PDFAnnotation else { continue }
                new.addAnnotation(copy)
                // PDFKit's copy of a form field loses its name and answer unless they're set again.
                guard a.type == "Widget" else { continue }
                if let name = a.fieldName { copy.fieldName = name }
                if a.widgetFieldType == .button {
                    copy.buttonWidgetStateString = a.buttonWidgetStateString
                    copy.buttonWidgetState = a.buttonWidgetState
                } else {
                    if a.widgetFieldType == .choice { copy.choices = a.choices }
                    copy.widgetStringValue = a.widgetStringValue
                }
            }
        }
        if let attributes { rebuilt.documentAttributes = attributes }
        try PDFFile.save(rebuilt, to: out)
    }
}

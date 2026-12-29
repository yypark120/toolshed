import SwiftUI
import AppKit
import CoreImage
import ImageIO
import UniformTypeIdentifiers
import Vision

// MARK: - Shared ImageIO helpers

enum ImageFile {
    /// Decodes an image with its EXIF orientation applied, optionally downscaled.
    static func load(_ url: URL, maxPixel: Int? = nil) throws -> CGImage {
        guard let src = CGImageSourceCreateWithURL(url as CFURL, nil) else { throw ToolError("Can't read this image.") }
        let props = CGImageSourceCopyPropertiesAtIndex(src, 0, nil) as? [CFString: Any] ?? [:]
        let w = props[kCGImagePropertyPixelWidth] as? Int ?? 0
        let h = props[kCGImagePropertyPixelHeight] as? Int ?? 0
        let opts: [CFString: Any] = [
            kCGImageSourceCreateThumbnailFromImageAlways: true,
            kCGImageSourceCreateThumbnailWithTransform: true,
            kCGImageSourceShouldCacheImmediately: true,
            kCGImageSourceThumbnailMaxPixelSize: maxPixel ?? max(w, h, 1),
        ]
        guard let image = CGImageSourceCreateThumbnailAtIndex(src, 0, opts as CFDictionary) else {
            throw ToolError("Can't decode this image.")
        }
        return image
    }

    static func type(of url: URL) -> UTType? {
        guard let src = CGImageSourceCreateWithURL(url as CFURL, nil), let id = CGImageSourceGetType(src) else { return nil }
        return UTType(id as String)
    }

    /// Metadata with orientation reset (pixels are already upright after `load`).
    static func metadata(_ url: URL) -> [CFString: Any] {
        guard let src = CGImageSourceCreateWithURL(url as CFURL, nil),
              var props = CGImageSourceCopyPropertiesAtIndex(src, 0, nil) as? [CFString: Any] else { return [:] }
        props[kCGImagePropertyOrientation] = 1
        if var tiff = props[kCGImagePropertyTIFFDictionary] as? [CFString: Any] {
            tiff[kCGImagePropertyTIFFOrientation] = 1
            props[kCGImagePropertyTIFFDictionary] = tiff
        }
        return props
    }

    static func write(_ image: CGImage, to url: URL, type: UTType, quality: Double? = nil,
                      metadata: [CFString: Any] = [:]) throws {
        guard let dest = CGImageDestinationCreateWithURL(url as CFURL, type.identifier as CFString, 1, nil) else {
            throw ToolError("This Mac can't write \(type.preferredFilenameExtension ?? "that format").")
        }
        var props = metadata
        if let quality { props[kCGImageDestinationLossyCompressionQuality] = quality }
        CGImageDestinationAddImage(dest, image, props as CFDictionary)
        guard CGImageDestinationFinalize(dest) else { throw ToolError("Couldn't save the image.") }
    }

    static let writable: [UTType] = [.jpeg, .png, .heic, .tiff]

    /// Same format as the input if we can write it, else PNG.
    static func outputType(for url: URL) -> UTType {
        let t = type(of: url) ?? .png
        return writable.first { t.conforms(to: $0) } ?? .png
    }
}

enum ImageFormat: String, CaseIterable, Identifiable {
    case jpeg = "JPEG", png = "PNG", heic = "HEIC", tiff = "TIFF"
    var id: String { rawValue }
    var type: UTType { switch self { case .jpeg: .jpeg; case .png: .png; case .heic: .heic; case .tiff: .tiff } }
    var lossy: Bool { self == .jpeg || self == .heic }
}

/// Runs CPU-heavy work off the main thread.
func offMain<T: Sendable>(_ work: @escaping @Sendable () throws -> T) async throws -> T {
    try await Task.detached(priority: .userInitiated) { try work() }.value
}

// MARK: - Convert

struct ConvertImagesTool: View {
    @State var files: [URL]
    @AppStorage("ConvertImagesTool.format") private var format: ImageFormat = .jpeg
    @AppStorage("ConvertImagesTool.quality") private var quality = 0.85
    @AppStorage("ConvertImagesTool.keepMetadata") private var keepMetadata = true

    nonisolated static func convert(_ url: URL, to format: ImageFormat, quality: Double, keepMetadata: Bool) throws -> URL {
        let image = try ImageFile.load(url)
        let out = OutputPath.beside(url, suffix: "", ext: format.type.preferredFilenameExtension)
        try ImageFile.write(image, to: out, type: format.type, quality: format.lossy ? quality : nil,
                            metadata: keepMetadata ? ImageFile.metadata(url) : [:])
        return out
    }

    var body: some View {
        FileBatchView(accepted: [.image], actionTitle: "Convert", files: $files) {
            Picker("Format", selection: $format) { ForEach(ImageFormat.allCases) { Text($0.rawValue).tag($0) } }
                .pickerStyle(.segmented)
            if format.lossy { Slider(value: $quality, in: 0.3...1) { Text("Quality \(Int(quality * 100))%") } }
            Toggle("Keep metadata (date, camera, location)", isOn: $keepMetadata)
        } process: { [format, quality, keepMetadata] url in
            try await offMain {
                try Self.convert(url, to: format, quality: quality, keepMetadata: keepMetadata)
            }
        }
        .parallel()
    }
}

// MARK: - Compress

struct CompressImagesTool: View {
    @State var files: [URL]
    @AppStorage("CompressImagesTool.quality") private var quality = 0.7
    @AppStorage("CompressImagesTool.format") private var format: ImageFormat = .jpeg
    @AppStorage("CompressImagesTool.limitSize") private var limitSize = false
    @AppStorage("CompressImagesTool.maxSide") private var maxSide = 2560.0

    nonisolated static func compress(_ url: URL, quality: Double, format: ImageFormat, maxSide: Int?) throws -> URL {
        let image = try ImageFile.load(url, maxPixel: maxSide)
        let out = OutputPath.beside(url, suffix: " compressed", ext: format.type.preferredFilenameExtension)
        try ImageFile.write(image, to: out, type: format.type, quality: quality)
        return out
    }

    var body: some View {
        FileBatchView(accepted: [.image], actionTitle: "Compress", files: $files) {
            Slider(value: $quality, in: 0.2...0.95) { Text("Quality \(Int(quality * 100))%") }
            Picker("Save as", selection: $format) {
                Text("JPEG (works everywhere)").tag(ImageFormat.jpeg)
                Text("HEIC (smaller, Apple devices)").tag(ImageFormat.heic)
            }
            Toggle(isOn: $limitSize) { Text("Also limit the longest side to \(Int(maxSide)) px") }
            if limitSize { Slider(value: $maxSide, in: 640...4096, step: 64) }
        } process: { [quality, format, limitSize, maxSide] url in
            try await offMain {
                try Self.compress(url, quality: quality, format: format, maxSide: limitSize ? Int(maxSide) : nil)
            }
        }
        .parallel()
    }
}

// MARK: - Resize

struct ResizeImagesTool: View {
    enum Mode: String, CaseIterable { case longest = "Longest side", percent = "Percent", width = "Width" }
    @State var files: [URL]
    @AppStorage("ResizeImagesTool.mode") private var mode: Mode = .longest
    @AppStorage("ResizeImagesTool.pixels") private var pixels = 1920
    @AppStorage("ResizeImagesTool.percent") private var percent = 50.0

    nonisolated static func resize(_ url: URL, mode: Mode, pixels: Int, percent: Double) throws -> URL {
        guard (1...30_000).contains(pixels) || mode == .percent else { throw ToolError("Enter a size between 1 and 30,000 pixels.") }
        let original = try ImageFile.load(url)
        let w = Double(original.width), h = Double(original.height)
        let scale: Double = switch mode {
        case .longest: Double(pixels) / max(w, h)
        case .percent: percent / 100
        case .width: Double(pixels) / w
        }
        let size = CGSize(width: max(1, (w * scale).rounded()), height: max(1, (h * scale).rounded()))
        let resized = try Self.draw(original, size: size)
        let type = ImageFile.outputType(for: url)
        let out = OutputPath.beside(url, suffix: " \(Int(size.width))x\(Int(size.height))",
                                    ext: type.preferredFilenameExtension)
        try ImageFile.write(resized, to: out, type: type, quality: 0.9, metadata: ImageFile.metadata(url))
        return out
    }

    var body: some View {
        FileBatchView(accepted: [.image], actionTitle: "Resize", files: $files) {
            Picker("Resize by", selection: $mode) { ForEach(Mode.allCases, id: \.self) { Text($0.rawValue) } }
                .pickerStyle(.menu)
            if mode == .percent {
                Slider(value: $percent, in: 5...200, step: 5) { Text("\(Int(percent))%") }
            } else {
                TextField("Pixels", value: $pixels, format: .number).frame(width: 120)
            }
            Text("Aspect ratio is always kept.").font(.caption).foregroundStyle(.secondary)
        } process: { [mode, pixels, percent] url in
            try await offMain {
                try Self.resize(url, mode: mode, pixels: pixels, percent: percent)
            }
        }
        .parallel()
    }

    nonisolated static func draw(_ image: CGImage, size: CGSize) throws -> CGImage {
        guard let ctx = CGContext(data: nil, width: Int(size.width), height: Int(size.height), bitsPerComponent: 8,
                                  bytesPerRow: 0, space: image.colorSpace ?? CGColorSpace(name: CGColorSpace.sRGB)!,
                                  bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue) else {
            throw ToolError("Couldn't resize.")
        }
        ctx.interpolationQuality = .high
        ctx.draw(image, in: CGRect(origin: .zero, size: size))
        guard let out = ctx.makeImage() else { throw ToolError("Couldn't resize.") }
        return out
    }
}

// MARK: - Rotate

struct RotateImagesTool: View {
    enum Turn: String, CaseIterable, Identifiable {
        case right = "90° right", left = "90° left", half = "180°", flipH = "Flip horizontal", flipV = "Flip vertical"
        var id: String { rawValue }
        var orientation: CGImagePropertyOrientation {
            switch self { case .right: .right; case .left: .left; case .half: .down; case .flipH: .upMirrored; case .flipV: .downMirrored }
        }
    }
    @State var files: [URL]
    @AppStorage("RotateImagesTool.turn") private var turn: Turn = .right

    static func rotate(_ url: URL, turn: Turn) async throws -> URL {
        try await offMain {
            let ci = CIImage(cgImage: try ImageFile.load(url)).oriented(turn.orientation)
            guard let cg = CIContext().createCGImage(ci, from: ci.extent) else { throw ToolError("Couldn't rotate.") }
            let type = ImageFile.outputType(for: url)
            let out = OutputPath.beside(url, suffix: " rotated", ext: type.preferredFilenameExtension)
            try ImageFile.write(cg, to: out, type: type, quality: 0.92, metadata: ImageFile.metadata(url))
            return out
        }
    }

    var body: some View {
        FileBatchView(accepted: [.image], actionTitle: "Rotate", files: $files) {
            Picker("Rotate", selection: $turn) { ForEach(Turn.allCases) { Text($0.rawValue).tag($0) } }
                .pickerStyle(.menu)
        } process: { [turn] url in
            try await Self.rotate(url, turn: turn)
        }
        .parallel()
    }
}

// MARK: - Remove metadata

struct RemoveMetadataTool: View {
    @State var files: [URL]

    nonisolated static func clean(_ url: URL) throws -> URL {
        let type = ImageFile.outputType(for: url)
        let out = OutputPath.beside(url, suffix: " clean", ext: type.preferredFilenameExtension)
        // JPEGs lose their metadata without being re-encoded, when that can be done and verified.
        if type == .jpeg, try JPEGMetadata.writeClean(url, to: out) { return out }
        try ImageFile.write(try ImageFile.load(url), to: out, type: type, quality: 0.95)
        return out
    }

    var body: some View {
        FileBatchView(accepted: [.image], actionTitle: "Remove Metadata", files: $files) { url in
            try await offMain {
                try Self.clean(url)
            }
        }
        .parallel()
        .note("Saves a clean copy with no EXIF, GPS location, camera or date info. The original is untouched.")
    }
}

// MARK: - Remove background (Vision subject lifting)

struct RemoveBackgroundTool: View {
    @State var files: [URL]

    nonisolated static func cutOut(_ url: URL) throws -> URL {
        let image = try ImageFile.load(url)
        let request = VNGenerateForegroundInstanceMaskRequest()
        let handler = VNImageRequestHandler(cgImage: image)
        try handler.perform([request])
        guard let result = request.results?.first, !result.allInstances.isEmpty else {
            throw ToolError("Couldn't find a clear subject in this photo.")
        }
        let buffer = try result.generateMaskedImage(ofInstances: result.allInstances, from: handler,
                                                    croppedToInstancesExtent: false)
        let ci = CIImage(cvPixelBuffer: buffer)
        guard let cg = CIContext().createCGImage(ci, from: ci.extent) else { throw ToolError("Couldn't render.") }
        let out = OutputPath.beside(url, suffix: " cutout", ext: "png")
        try ImageFile.write(cg, to: out, type: .png)
        return out
    }

    var body: some View {
        FileBatchView(accepted: [.image], actionTitle: "Remove Background", files: $files) { url in
            try await offMain {
                try Self.cutOut(url)
            }
        }
    }
}

// MARK: - Blur faces (Vision face detection, feathered masks, live preview)

struct BlurFacesTool: View {
    enum Style: String, CaseIterable { case pixelate = "Pixelate", blur = "Blur", block = "Solid" }
    enum Phase { case idle, scanning, found, applied }
    @State var files: [URL]
    @AppStorage("BlurFacesTool.style") private var style: Style = .blur
    @AppStorage("BlurFacesTool.strength") private var strength = 0.6
    @AppStorage("BlurFacesTool.feather") private var feather = 0.6
    @State private var source: CGImage?          // downscaled copy of the first image, for the preview
    @State private var faces: [CGRect] = []       // normalized, bottom-left origin (Vision)
    @State private var rendered: CGImage?
    @State private var phase: Phase = .idle
    @State private var showOriginal = false
    /// The scan and the reveal appear at once, with nothing moving.
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    private func motion(_ animation: Animation) -> Animation? { reduceMotion ? nil : animation }

    private func facePreview(_ source: CGImage) -> some View {
        VStack(spacing: 10) {
            HStack {
                Text(statusText).foregroundStyle(.secondary).contentTransition(.numericText())
                Spacer()
                Toggle("Show original", isOn: $showOriginal).toggleStyle(.button)
                    .disabled(phase != .applied)
            }
            FacePreview(image: showOriginal ? source : (phase == .applied ? (rendered ?? source) : source),
                        faces: faces, phase: phase)
                .frame(maxHeight: .infinity)
        }
    }

    static func hideFaces(_ url: URL, style: Style, strength: Double, feather: Double) async throws -> URL {
        try await offMain {
            let image = try ImageFile.load(url)
            let faces = try Self.detectFaces(image)
            guard !faces.isEmpty else { throw ToolError("No faces found.") }
            guard let cg = Self.render(image, faces: faces, style: style, strength: strength, feather: feather) else {
                throw ToolError("Couldn't render.")
            }
            let type = ImageFile.outputType(for: url)
            let out = OutputPath.beside(url, suffix: " faces hidden", ext: type.preferredFilenameExtension)
            try ImageFile.write(cg, to: out, type: type, quality: 0.92)
            return out
        }
    }

    var body: some View {
            FileBatchView(accepted: [.image], actionTitle: "Hide Faces", files: $files, preview: .resultOnly) {
                Picker("Style", selection: $style) { ForEach(Style.allCases, id: \.self) { Text($0.rawValue) } }
                    .pickerStyle(.segmented)
                Slider(value: $strength, in: 0.1...1) { Text("Strength") }
                Slider(value: $feather, in: 0...1) { Text("Soft edges") }
                Text("The preview updates as you change these. Faces are covered with soft-edged ovals.")
                    .font(.caption).foregroundStyle(.secondary)
            } process: { [style, strength, feather] url in
            try await Self.hideFaces(url, style: style, strength: strength, feather: feather)
        }
            .stage(key: "\(style)\(strength)\(feather)", files.isEmpty ? nil : Group {
                // The face layout from the start, so the page doesn't swap layouts when the photo arrives.
                if let source { facePreview(source).transition(.opacity) } else { Color.clear }
            })
        // New image: scan, outline each face, then fade the effect in.
        .task(id: files.first) {
            guard let url = files.first, let image = try? await offMain({ try ImageFile.load(url, maxPixel: 1400) }) else {
                source = nil; faces = []; phase = .idle; return
            }
            withAnimation(motion(.easeOut(duration: 0.2))) { source = image }; faces = []; rendered = nil
            withAnimation(motion(.easeInOut(duration: 0.3))) { phase = .scanning }
            let found = (try? await offMain { try Self.detectFaces(image) }) ?? []
            try? await Task.sleep(for: .seconds(0.9))     // let the scan read as a scan
            guard !Task.isCancelled else { return }       // another photo's scan has taken over
            withAnimation(motion(.smooth(duration: 0.45))) { faces = found; phase = .found }
            let preview = await renderPreview()
            guard !Task.isCancelled else { return }
            rendered = preview
            try? await Task.sleep(for: .seconds(0.7))
            guard !Task.isCancelled else { return }
            withAnimation(motion(.easeInOut(duration: 0.6))) { phase = found.isEmpty ? .found : .applied }
        }
        .task(id: "\(style.rawValue)|\(strength)|\(feather)") {
            guard phase == .applied || phase == .found else { return }
            rendered = await renderPreview()
        }
    }

    private var statusText: String {
        switch phase {
        case .idle: ""
        case .scanning: "Looking for faces…"
        case .found, .applied: faces.isEmpty ? "No faces found" : "\(faces.count) face\(faces.count == 1 ? "" : "s") found"
        }
    }

    private func renderPreview() async -> CGImage? {
        guard let source, !faces.isEmpty else { return nil }
        let (s, st, fe, f) = (style, strength, feather, faces)
        return await offMainNoThrow { Self.render(source, faces: f, style: s, strength: st, feather: fe) }
    }

    nonisolated static func detectFaces(_ image: CGImage) throws -> [CGRect] {
        let request = VNDetectFaceRectanglesRequest()
        try VNImageRequestHandler(cgImage: image).perform([request])
        return (request.results ?? []).map(\.boundingBox)
    }

    /// Covers each face with an oval whose edge fades out over `feather` (0 = hard edge).
    nonisolated static func render(_ image: CGImage, faces: [CGRect], style: Style, strength: Double, feather: Double) -> CGImage? {
        let base = CIImage(cgImage: image)
        let extent = base.extent
        let longest = max(extent.width, extent.height)
        let effect: CIImage = switch style {
        case .pixelate:
            base.applyingFilter("CIPixellate", parameters: [kCIInputScaleKey: longest / (110 - 90 * strength),
                                                            kCIInputCenterKey: CIVector(x: 0, y: 0)]).cropped(to: extent)
        case .blur:
            base.clampedToExtent().applyingGaussianBlur(sigma: longest * (0.006 + 0.03 * strength)).cropped(to: extent)
        case .block:
            CIImage(color: CIColor(red: 0.08, green: 0.08, blue: 0.08)).cropped(to: extent)
        }
        var mask = CIImage(color: .black).cropped(to: extent)
        for face in faces {
            // Vision boxes hug the face; grow them to cover hair and chin.
            let w = face.width * extent.width, h = face.height * extent.height
            let center = CGPoint(x: extent.minX + face.midX * extent.width, y: extent.minY + face.midY * extent.height + h * 0.08)
            let rx = w * 0.72, ry = h * 0.85
            let outer = rx * (1 + 0.35 * feather)
            let inner = max(1, rx * (1 - 0.55 * feather))
            let oval = CIFilter(name: "CIRadialGradient", parameters: [
                "inputCenter": CIVector(cgPoint: .zero), "inputRadius0": inner, "inputRadius1": max(inner + 1, outer),
                "inputColor0": CIColor.white, "inputColor1": CIColor.black,
            ])!.outputImage!
                .transformed(by: CGAffineTransform(scaleX: 1, y: ry / rx).concatenating(.init(translationX: center.x, y: center.y)))
            mask = oval.applyingFilter("CIMaximumCompositing", parameters: [kCIInputBackgroundImageKey: mask]).cropped(to: extent)
        }
        let output = effect.applyingFilter("CIBlendWithMask", parameters: [kCIInputBackgroundImageKey: base, kCIInputMaskImageKey: mask])
        // No color management: everything outside the ovals must come out byte-for-byte unchanged.
        let context = CIContext(options: [.workingColorSpace: NSNull(), .outputColorSpace: NSNull()])
        // RGBA can't be written in a gray (or CMYK) color space.
        let space = image.colorSpace.flatMap { $0.model == .rgb ? $0 : nil } ?? CGColorSpace(name: CGColorSpace.sRGB)!
        return context.createCGImage(output, from: extent, format: .RGBA8, colorSpace: space)
    }
}

/// The photo with what Vision found, in the style of the Camera and Photos apps: while it
/// looks, a soft band of light sweeps across a slightly dimmed photo; each face it finds gets
/// viewfinder corner brackets that settle in; once the effect is applied the brackets fade
/// away so the result stands on its own.
struct FacePreview: View {
    let image: CGImage
    let faces: [CGRect]
    let phase: BlurFacesTool.Phase
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        Image(decorative: image, scale: 1)
            .resizable().scaledToFit()
            .overlay {
                GeometryReader { geo in
                    let size = geo.size
                    ZStack(alignment: .topLeading) {
                        Color.black.opacity(phase == .scanning ? 0.18 : 0)
                        if phase == .scanning && !reduceMotion {
                            ScanSweep().transition(.opacity)
                        }
                        ForEach(Array(faces.enumerated()), id: \.offset) { index, f in
                            // Vision's origin is bottom-left; SwiftUI's is top-left.
                            let r = CGRect(x: f.minX * size.width, y: (1 - f.maxY) * size.height,
                                           width: f.width * size.width, height: f.height * size.height)
                                .insetBy(dx: -f.width * size.width * 0.18, dy: -f.height * size.height * 0.22)
                            FaceBrackets()
                                .stroke(.white, style: StrokeStyle(lineWidth: 2.5, lineCap: .round, lineJoin: .round))
                                .shadow(color: .black.opacity(0.25), radius: 3)
                                .frame(width: r.width, height: r.height)
                                .position(x: r.midX, y: r.midY)
                                .opacity(phase == .applied ? 0 : 1)
                                .transition(reduceMotion ? .identity : .scale(scale: 1.12).combined(with: .opacity)
                                    .animation(.smooth(duration: 0.4).delay(Double(index) * 0.06)))
                        }
                    }
                    .frame(width: size.width, height: size.height)
                }
            }
            .clipShape(.rect(cornerRadius: 12, style: .continuous))
            .frame(maxWidth: .infinity)
    }
}

/// A soft diagonal band of light that crosses the photo again and again. It starts and ends
/// fully off the photo, so each pass begins without a visible jump.
private struct ScanSweep: View {
    @State private var start = Date()

    var body: some View {
        TimelineView(.animation) { timeline in
            GeometryReader { geo in
                let period = 1.6
                let t = timeline.date.timeIntervalSince(start).truncatingRemainder(dividingBy: period) / period
                let eased = t * t * (3 - 2 * t) // smoothstep: eases in and out of each pass
                let band = max(geo.size.width, geo.size.height) * 0.45
                LinearGradient(colors: [.clear, .white.opacity(0.32), .clear], startPoint: .leading, endPoint: .trailing)
                    .frame(width: band, height: geo.size.height * 1.6)
                    .rotationEffect(.degrees(18))
                    .position(x: -band + (geo.size.width + band * 2) * eased, y: geo.size.height / 2)
                    .blendMode(.plusLighter)
            }
        }
        .allowsHitTesting(false)
    }
}

/// Four rounded corner brackets, like the Camera app's face-detection frame.
struct FaceBrackets: Shape {
    func path(in rect: CGRect) -> Path {
        let side = min(rect.width, rect.height)
        let arm = side * 0.24, radius = side * 0.12
        var p = Path()
        // Each corner: along one edge, around the rounded corner, along the other edge.
        let corners: [(CGPoint, CGFloat, CGFloat)] = [
            (CGPoint(x: rect.minX, y: rect.minY), 1, 1), (CGPoint(x: rect.maxX, y: rect.minY), -1, 1),
            (CGPoint(x: rect.maxX, y: rect.maxY), -1, -1), (CGPoint(x: rect.minX, y: rect.maxY), 1, -1),
        ]
        for (c, dx, dy) in corners {
            p.move(to: CGPoint(x: c.x, y: c.y + dy * arm))
            p.addLine(to: CGPoint(x: c.x, y: c.y + dy * radius))
            p.addQuadCurve(to: CGPoint(x: c.x + dx * radius, y: c.y), control: c)
            p.addLine(to: CGPoint(x: c.x + dx * arm, y: c.y))
        }
        return p
    }
}

// MARK: - Color picker

struct ColorPickerTool: View {
    var files: [URL] = []
    @State private var color: NSColor?
    @State private var history: [NSColor] = []
    @State private var image: URL?
    /// The image's main colors; nil while they are being worked out.
    @State private var palette: [NSColor]?

    var body: some View {
        ToolLayout(onDrop: use) {
            if color != nil || image != nil {
                PaneStage {
                    if let image { imagePanel(image) }
                    if let color { valuesPanel(color) }
                    HStack {
                        ForEach(Array(history.enumerated()), id: \.offset) { _, c in
                            Button { color = c } label: {
                                Circle().fill(Color(nsColor: c)).frame(width: 26, height: 26)
                                    .overlay(Circle().strokeBorder(.quaternary))
                            }.buttonStyle(.plain).help(Self.hex(c)).accessibilityLabel(Self.hex(c))
                        }
                        Spacer()
                        chooseButton.controlSize(.large)
                        pickButton
                    }
                }
            } else {
                EmptyStage(title: "Pick a Color", symbol: "eyedropper",
                           message: "Click Pick Color, then click anywhere on screen. Or drop an image to see its main colors.") {
                    pickButton
                    chooseButton
                }
            }
        }
        .onAppear { if image == nil { use(files) } }
        .task(id: image) {
            guard let url = image else { return }
            let found = await Task.detached { Self.mainColors(of: url) }.value
            guard !Task.isCancelled else { return }
            palette = found
            if let first = found.first { color = first }
        }
    }

    private func imagePanel(_ url: URL) -> some View {
        GlassPanel(title: "Main Colors") {
            MediaPreview(url: url, height: 220)
            if let palette {
                if palette.isEmpty {
                    Text("Couldn't read any colors from that image.").foregroundStyle(.secondary)
                } else {
                    HStack(spacing: 10) {
                        ForEach(Array(palette.enumerated()), id: \.offset) { _, c in
                            Button { add(c) } label: {
                                VStack(spacing: 4) {
                                    RoundedRectangle(cornerRadius: 8).fill(Color(nsColor: c)).frame(height: 44)
                                        .overlay(RoundedRectangle(cornerRadius: 8).strokeBorder(.quaternary))
                                    Text(Self.hex(c)).font(.caption.monospaced()).lineLimit(1).minimumScaleFactor(0.7)
                                }
                            }
                            .buttonStyle(.plain).accessibilityLabel(Self.hex(c))
                        }
                    }
                }
            } else {
                LateSpinner().controlSize(.small).frame(maxWidth: .infinity, minHeight: 64)
            }
        }
    }

    private func valuesPanel(_ c: NSColor) -> some View {
        GlassPanel {
            HStack(spacing: 20) {
                RoundedRectangle(cornerRadius: 18)
                    .fill(Color(nsColor: c))
                    .overlay(RoundedRectangle(cornerRadius: 18).strokeBorder(.quaternary))
                    .frame(width: 110, height: 110)
                    .accessibilityLabel("Picked color")
                VStack(alignment: .leading, spacing: 8) {
                    ValueRow(label: "HEX", value: Self.hex(c))
                    ValueRow(label: "RGB", value: Self.rgb(c))
                    ValueRow(label: "HSL", value: Self.hsl(c))
                    ValueRow(label: "SwiftUI", value: Self.swiftUI(c))
                }
            }
        }
    }

    private var pickButton: some View {
        Button("Pick Color", systemImage: "eyedropper") {
            NSColorSampler().show { picked in
                guard let picked = picked?.usingColorSpace(.sRGB) else { return }
                add(picked)
            }
        }
        .buttonStyle(.glassProminent).controlSize(.large)
    }

    private var chooseButton: some View {
        Button("Choose Image…", systemImage: "photo") { use(ChosenItem.panel([.image])) }
            .buttonStyle(.bordered)
    }

    private func use(_ urls: [URL]) {
        guard let url = urls.first(where: { UTType(filenameExtension: $0.pathExtension)?.conforms(to: .image) == true }),
              url != image else { return }
        palette = nil
        image = url
    }

    private func add(_ c: NSColor) {
        color = c
        history.insert(c, at: 0)
        history = Array(history.prefix(12))
    }

    /// The colors that cover the most of an image, largest first, leaving out near-duplicates.
    nonisolated static func mainColors(of url: URL, count: Int = 6) -> [NSColor] {
        let options = [kCGImageSourceCreateThumbnailFromImageAlways: true,
                       kCGImageSourceCreateThumbnailWithTransform: true,
                       kCGImageSourceThumbnailMaxPixelSize: 120] as CFDictionary
        guard let source = CGImageSourceCreateWithURL(url as CFURL, nil),
              let small = CGImageSourceCreateThumbnailAtIndex(source, 0, options),
              let space = CGColorSpace(name: CGColorSpace.sRGB),
              let context = CGContext(data: nil, width: small.width, height: small.height, bitsPerComponent: 8,
                                      bytesPerRow: small.width * 4, space: space,
                                      bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue) else { return [] }
        context.draw(small, in: CGRect(x: 0, y: 0, width: small.width, height: small.height))
        guard let data = context.data else { return [] }
        let bytes = data.bindMemory(to: UInt8.self, capacity: small.width * small.height * 4)
        // Group pixels into coarse cells, then average each cell.
        var cells: [Int: (n: Int, r: Int, g: Int, b: Int)] = [:]
        for i in stride(from: 0, to: small.width * small.height * 4, by: 4) {
            let a = Int(bytes[i + 3])
            guard a >= 128 else { continue }
            let r = min(255, Int(bytes[i]) * 255 / a), g = min(255, Int(bytes[i + 1]) * 255 / a), b = min(255, Int(bytes[i + 2]) * 255 / a)
            let key = (r >> 4) << 8 | (g >> 4) << 4 | (b >> 4)
            let old = cells[key] ?? (0, 0, 0, 0)
            cells[key] = (old.n + 1, old.r + r, old.g + g, old.b + b)
        }
        var chosen: [(Int, Int, Int)] = []
        let total = cells.values.reduce(0) { $0 + $1.n }
        for (_, cell) in cells.sorted(by: { $0.value.n != $1.value.n ? $0.value.n > $1.value.n : $0.key < $1.key }) {
            // Under 1% is mostly the blend along an edge between two colors.
            if cell.n * 100 < total && !chosen.isEmpty { break }
            let c = (cell.r / cell.n, cell.g / cell.n, cell.b / cell.n)
            let close = chosen.contains { abs($0.0 - c.0) + abs($0.1 - c.1) + abs($0.2 - c.2) < 48 }
            if !close { chosen.append(c) }
            if chosen.count == count { break }
        }
        return chosen.map { NSColor(srgbRed: Double($0.0) / 255, green: Double($0.1) / 255, blue: Double($0.2) / 255, alpha: 1) }
    }

    static func comps(_ c: NSColor) -> (Int, Int, Int) {
        (Int((c.redComponent * 255).rounded()), Int((c.greenComponent * 255).rounded()), Int((c.blueComponent * 255).rounded()))
    }
    static func hex(_ c: NSColor) -> String { let (r, g, b) = comps(c); return String(format: "#%02X%02X%02X", r, g, b) }
    static func rgb(_ c: NSColor) -> String { let (r, g, b) = comps(c); return "rgb(\(r), \(g), \(b))" }
    static func swiftUI(_ c: NSColor) -> String {
        String(format: "Color(red: %.3f, green: %.3f, blue: %.3f)", c.redComponent, c.greenComponent, c.blueComponent)
    }
    static func hsl(_ c: NSColor) -> String {
        let r = c.redComponent, g = c.greenComponent, b = c.blueComponent
        let mx = max(r, g, b), mn = min(r, g, b), l = (mx + mn) / 2
        var h = 0.0, s = 0.0
        if mx != mn {
            let d = mx - mn
            s = l > 0.5 ? d / (2 - mx - mn) : d / (mx + mn)
            h = mx == r ? (g - b) / d + (g < b ? 6 : 0) : mx == g ? (b - r) / d + 2 : (r - g) / d + 4
            h /= 6
        }
        return "hsl(\(Int((h * 360).rounded())), \(Int((s * 100).rounded()))%, \(Int((l * 100).rounded()))%)"
    }
}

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

    var body: some View {
        FileBatchView(accepted: [.image], actionTitle: "Convert", files: $files) {
            Picker("Format", selection: $format) { ForEach(ImageFormat.allCases) { Text($0.rawValue).tag($0) } }
                .pickerStyle(.segmented)
            if format.lossy { Slider(value: $quality, in: 0.3...1) { Text("Quality \(Int(quality * 100))%") } }
            Toggle("Keep metadata (date, camera, location)", isOn: $keepMetadata)
        } process: { [format, quality, keepMetadata] url in
            try await offMain {
                let image = try ImageFile.load(url)
                let out = OutputPath.beside(url, suffix: "", ext: format.type.preferredFilenameExtension)
                try ImageFile.write(image, to: out, type: format.type, quality: format.lossy ? quality : nil,
                                    metadata: keepMetadata ? ImageFile.metadata(url) : [:])
                return out
            }
        }
    }
}

// MARK: - Compress

struct CompressImagesTool: View {
    @State var files: [URL]
    @AppStorage("CompressImagesTool.quality") private var quality = 0.7
    @AppStorage("CompressImagesTool.format") private var format: ImageFormat = .jpeg
    @AppStorage("CompressImagesTool.limitSize") private var limitSize = false
    @AppStorage("CompressImagesTool.maxSide") private var maxSide = 2560.0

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
                let image = try ImageFile.load(url, maxPixel: limitSize ? Int(maxSide) : nil)
                let out = OutputPath.beside(url, suffix: " compressed", ext: format.type.preferredFilenameExtension)
                try ImageFile.write(image, to: out, type: format.type, quality: quality)
                return out
            }
        }
    }
}

// MARK: - Resize

struct ResizeImagesTool: View {
    enum Mode: String, CaseIterable { case longest = "Longest side", percent = "Percent", width = "Width" }
    @State var files: [URL]
    @AppStorage("ResizeImagesTool.mode") private var mode: Mode = .longest
    @AppStorage("ResizeImagesTool.pixels") private var pixels = 1920
    @AppStorage("ResizeImagesTool.percent") private var percent = 50.0

    var body: some View {
        FileBatchView(accepted: [.image], actionTitle: "Resize", files: $files) {
            Picker("Resize by", selection: $mode) { ForEach(Mode.allCases, id: \.self) { Text($0.rawValue) } }
                .pickerStyle(.segmented)
            if mode == .percent {
                Slider(value: $percent, in: 5...200, step: 5) { Text("\(Int(percent))%") }
            } else {
                TextField("Pixels", value: $pixels, format: .number).frame(width: 120)
            }
            Text("Aspect ratio is always kept.").font(.caption).foregroundStyle(.secondary)
        } process: { [mode, pixels, percent] url in
            try await offMain {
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
        }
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

    var body: some View {
        FileBatchView(accepted: [.image], actionTitle: "Rotate", files: $files) {
            Picker("Rotate", selection: $turn) { ForEach(Turn.allCases) { Text($0.rawValue).tag($0) } }
                .pickerStyle(.segmented)
        } process: { [turn] url in
            try await offMain {
                let ci = CIImage(cgImage: try ImageFile.load(url)).oriented(turn.orientation)
                guard let cg = CIContext().createCGImage(ci, from: ci.extent) else { throw ToolError("Couldn't rotate.") }
                let type = ImageFile.outputType(for: url)
                let out = OutputPath.beside(url, suffix: " rotated", ext: type.preferredFilenameExtension)
                try ImageFile.write(cg, to: out, type: type, quality: 0.92, metadata: ImageFile.metadata(url))
                return out
            }
        }
    }
}

// MARK: - Remove metadata

struct RemoveMetadataTool: View {
    @State var files: [URL]

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("Saves a clean copy with no EXIF, GPS location, camera or date info. The original is untouched.")
                .foregroundStyle(.secondary)
            FileBatchView(accepted: [.image], actionTitle: "Remove Metadata", files: $files) { url in
                try await offMain {
                    let image = try ImageFile.load(url)
                    let type = ImageFile.outputType(for: url)
                    let out = OutputPath.beside(url, suffix: " clean", ext: type.preferredFilenameExtension)
                    try ImageFile.write(image, to: out, type: type, quality: 0.95)
                    return out
                }
            }
        }
    }
}

// MARK: - Remove background (Vision subject lifting)

struct RemoveBackgroundTool: View {
    @State var files: [URL]

    var body: some View {
        FileBatchView(accepted: [.image], actionTitle: "Remove Background", files: $files) { url in
            try await offMain {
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
        }
    }
}

// MARK: - Blur faces (Vision face detection)

struct BlurFacesTool: View {
    enum Style: String, CaseIterable { case pixelate = "Pixelate", blur = "Blur", block = "Black box" }
    @State var files: [URL]
    @AppStorage("BlurFacesTool.style") private var style: Style = .pixelate

    var body: some View {
        FileBatchView(accepted: [.image], actionTitle: "Hide Faces", files: $files) {
            Picker("Style", selection: $style) { ForEach(Style.allCases, id: \.self) { Text($0.rawValue) } }
                .pickerStyle(.segmented)
        } process: { [style] url in
            try await offMain {
                let image = try ImageFile.load(url)
                let request = VNDetectFaceRectanglesRequest()
                try VNImageRequestHandler(cgImage: image).perform([request])
                let faces = request.results ?? []
                guard !faces.isEmpty else { throw ToolError("No faces found.") }

                let base = CIImage(cgImage: image)
                let extent = base.extent
                let effect: CIImage = switch style {
                case .pixelate:
                    base.applyingFilter("CIPixellate", parameters: [kCIInputScaleKey: max(extent.width, extent.height) / 60,
                                                                    kCIInputCenterKey: CIVector(x: 0, y: 0)])
                case .blur:
                    base.clampedToExtent().applyingGaussianBlur(sigma: max(extent.width, extent.height) / 80)
                case .block:
                    CIImage(color: .black)
                }
                var output = base
                for face in faces {
                    // Vision boxes are normalized with a bottom-left origin, same as Core Image.
                    let r = VNImageRectForNormalizedRect(face.boundingBox, Int(extent.width), Int(extent.height))
                        .insetBy(dx: -0.2 * face.boundingBox.width * extent.width,
                                 dy: -0.25 * face.boundingBox.height * extent.height)
                        .intersection(extent)
                    output = effect.cropped(to: r).composited(over: output)
                }
                guard let cg = CIContext().createCGImage(output, from: extent) else { throw ToolError("Couldn't render.") }
                let type = ImageFile.outputType(for: url)
                let out = OutputPath.beside(url, suffix: " faces hidden", ext: type.preferredFilenameExtension)
                try ImageFile.write(cg, to: out, type: type, quality: 0.92)
                return out
            }
        }
    }
}

// MARK: - Color picker

struct ColorPickerTool: View {
    @State private var color: NSColor?
    @State private var history: [NSColor] = []

    var body: some View {
        VStack(spacing: 16) {
            GlassPanel {
                HStack(spacing: 20) {
                    RoundedRectangle(cornerRadius: 18)
                        .fill(Color(nsColor: color ?? .clear))
                        .overlay(RoundedRectangle(cornerRadius: 18).strokeBorder(.quaternary))
                        .frame(width: 110, height: 110)
                    VStack(alignment: .leading, spacing: 8) {
                        if let c = color {
                            ValueRow(label: "HEX", value: Self.hex(c))
                            ValueRow(label: "RGB", value: Self.rgb(c))
                            ValueRow(label: "HSL", value: Self.hsl(c))
                            ValueRow(label: "SwiftUI", value: Self.swiftUI(c))
                        } else {
                            Text("Click **Pick Color**, then click anywhere on screen.").foregroundStyle(.secondary)
                        }
                    }
                }
            }
            HStack {
                ForEach(Array(history.enumerated()), id: \.offset) { _, c in
                    Button { color = c } label: {
                        Circle().fill(Color(nsColor: c)).frame(width: 26, height: 26)
                            .overlay(Circle().strokeBorder(.quaternary))
                    }.buttonStyle(.plain).help(Self.hex(c))
                }
                Spacer()
                Button("Pick Color", systemImage: "eyedropper") {
                    NSColorSampler().show { picked in
                        guard let picked = picked?.usingColorSpace(.sRGB) else { return }
                        color = picked
                        history.insert(picked, at: 0)
                        history = Array(history.prefix(12))
                    }
                }
                .buttonStyle(.glassProminent).controlSize(.large)
            }
        }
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

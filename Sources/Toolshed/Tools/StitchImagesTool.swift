import SwiftUI

/// Joins pictures into one: a long screenshot, a side-by-side comparison or a grid.
struct StitchImagesTool: View {
    enum Layout: String, CaseIterable { case column = "Top to bottom", row = "Side by side", grid = "Grid" }

    @State var files: [URL]
    @AppStorage("StitchImagesTool.layout") private var layout: Layout = .column
    @AppStorage("StitchImagesTool.gap") private var gap = 0.0
    @State private var pictures: [Picture] = []

    /// A picture read small for the preview, with its real size so the layout matches what gets saved.
    struct Picture: Identifiable, @unchecked Sendable {
        let id: Int
        let image: CGImage
        let size: CGSize
    }

    var body: some View {
        FileBatchView(accepted: [.image], mode: .combine, actionTitle: "Stitch", files: $files, options: {
            Picker("Layout", selection: $layout) { ForEach(Layout.allCases, id: \.self) { Text($0.rawValue) } }
                .pickerStyle(.menu)
            Slider(value: $gap, in: 0...80, step: 4) { Text("Gap \(Int(gap)) px") }
            Text("Pictures are joined in the order listed.").font(.caption).foregroundStyle(.secondary)
        }, combine: { [layout, gap] urls in
            try await offMain { try Self.stitch(urls, layout: layout, gap: Int(gap)) }
        })
        .stage(key: "\(layout.rawValue)\(gap)", pictures.count < 2 ? nil : StitchPreview(pictures: pictures, layout: layout, gap: gap))
        .task(id: files) {
            let urls = files
            let read = (try? await offMain { try urls.enumerated().map { try Self.picture($0.element, id: $0.offset) } }) ?? []
            guard !Task.isCancelled else { return }
            pictures = read
        }
    }

    nonisolated static func picture(_ url: URL, id: Int) throws -> Picture {
        let small = try ImageFile.load(url, maxPixel: 800)
        var size = CGSize(width: small.width, height: small.height)
        if let source = CGImageSourceCreateWithURL(url as CFURL, nil),
           let info = CGImageSourceCopyPropertiesAtIndex(source, 0, nil) as? [CFString: Any],
           let w = info[kCGImagePropertyPixelWidth] as? CGFloat, let h = info[kCGImagePropertyPixelHeight] as? CGFloat {
            // Photos taken on their side are stored that way; the small copy is already turned upright.
            size = (w > h) == (small.width > small.height) ? CGSize(width: w, height: h) : CGSize(width: h, height: w)
        }
        return Picture(id: id, image: small, size: size)
    }

    /// Where each picture goes, from the top left, and the size of the whole. A column takes the narrowest
    /// picture's width and a row the shortest's height, so nothing is enlarged. A grid gives every picture a
    /// cell of the first one's size and fits it inside.
    nonisolated static func arrange(_ sizes: [CGSize], layout: Layout, gap: CGFloat) -> (frames: [CGRect], size: CGSize) {
        var frames: [CGRect] = []
        switch layout {
        case .column:
            let width = sizes.map(\.width).min() ?? 0
            var y: CGFloat = 0
            for s in sizes {
                let h = (s.height * width / s.width).rounded()
                frames.append(CGRect(x: 0, y: y, width: width, height: h))
                y += h + gap
            }
        case .row:
            let height = sizes.map(\.height).min() ?? 0
            var x: CGFloat = 0
            for s in sizes {
                let w = (s.width * height / s.height).rounded()
                frames.append(CGRect(x: x, y: 0, width: w, height: height))
                x += w + gap
            }
        case .grid:
            let cell = sizes.first ?? .zero
            let columns = Int(Double(sizes.count).squareRoot().rounded(.up))
            for (i, s) in sizes.enumerated() {
                let scale = min(cell.width / s.width, cell.height / s.height)
                let fit = CGSize(width: (s.width * scale).rounded(), height: (s.height * scale).rounded())
                frames.append(CGRect(x: CGFloat(i % columns) * (cell.width + gap) + ((cell.width - fit.width) / 2).rounded(),
                                     y: CGFloat(i / columns) * (cell.height + gap) + ((cell.height - fit.height) / 2).rounded(),
                                     width: fit.width, height: fit.height))
            }
            let rows = (sizes.count + columns - 1) / max(columns, 1)
            return (frames, CGSize(width: CGFloat(columns) * (cell.width + gap) - gap,
                                   height: CGFloat(rows) * (cell.height + gap) - gap))
        }
        return (frames, frames.reduce(CGRect.null) { $0.union($1) }.size)
    }

    nonisolated static func stitch(_ urls: [URL], layout: Layout, gap: Int) throws -> URL {
        guard urls.count >= 2 else { throw ToolError("Add at least two pictures.") }
        let images = try urls.map { try ImageFile.load($0) }
        let (frames, size) = arrange(images.map { CGSize(width: $0.width, height: $0.height) },
                                     layout: layout, gap: CGFloat(gap))
        guard size.width * size.height <= 150_000_000 else {
            throw ToolError("That would be \(Int(size.width)) × \(Int(size.height)) pixels, which is too big. Use fewer or smaller pictures.")
        }
        // JPEGs stay JPEG, with white showing in the gaps. Anything else becomes a PNG, which can keep them clear.
        let jpeg = urls.allSatisfy { ["jpg", "jpeg"].contains($0.pathExtension.lowercased()) }
        guard let context = CGContext(data: nil, width: Int(size.width), height: Int(size.height), bitsPerComponent: 8,
                                      bytesPerRow: 0, space: CGColorSpace(name: CGColorSpace.sRGB)!,
                                      bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue) else {
            throw ToolError("Couldn't make a picture that size.")
        }
        context.interpolationQuality = .high
        if jpeg {
            context.setFillColor(CGColor(gray: 1, alpha: 1))
            context.fill(CGRect(origin: .zero, size: size))
        }
        for (image, frame) in zip(images, frames) {
            try Task.checkCancellation()
            // Core Graphics counts up from the bottom.
            context.draw(image, in: CGRect(x: frame.minX, y: size.height - frame.maxY, width: frame.width, height: frame.height))
        }
        guard let out = context.makeImage() else { throw ToolError("Couldn't stitch the pictures.") }
        let url = OutputPath.named("Stitched", in: urls[0].deletingLastPathComponent(), ext: jpeg ? "jpg" : "png")
        try ImageFile.write(out, to: url, type: jpeg ? .jpeg : .png, quality: 0.92)
        return url
    }
}

/// The pictures where Stitch will put them, scaled to fit. Moving them is all it takes to follow an option.
private struct StitchPreview: View {
    let pictures: [StitchImagesTool.Picture]
    let layout: StitchImagesTool.Layout
    let gap: Double
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        let (frames, size) = StitchImagesTool.arrange(pictures.map(\.size), layout: layout, gap: gap)
        VStack(spacing: 10) {
            GeometryReader { space in
                let scale = min(space.size.width / max(size.width, 1), space.size.height / max(size.height, 1), 1)
                ZStack(alignment: .topLeading) {
                    ForEach(Array(zip(pictures, frames)), id: \.0.id) { picture, frame in
                        Image(decorative: picture.image, scale: 1).resizable()
                            .frame(width: frame.width * scale, height: frame.height * scale)
                            .offset(x: frame.minX * scale, y: frame.minY * scale)
                    }
                }
                .frame(width: size.width * scale, height: size.height * scale, alignment: .topLeading)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .animation(reduceMotion ? nil : .smooth(duration: 0.3), value: layout)
            }
            Text("\(Int(size.width)) × \(Int(size.height)) pixels").font(.caption).foregroundStyle(.secondary)
        }
        .padding(16)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("Preview, \(layout.rawValue), \(pictures.count) pictures")
    }
}

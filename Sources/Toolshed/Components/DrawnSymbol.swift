import SwiftUI
import AppKit
import Vision
import os

/// Any SF Symbol's outline as a vector path.
///
/// Apple's own stroke-by-stroke "Draw" data isn't readable by apps, and only some symbols
/// have it. So Toolshed renders the symbol once at high resolution and has Vision trace its
/// contours (about 30 ms, then cached). That gives every symbol a real path to draw along,
/// so all 89 tools animate the same way.
enum SymbolOutline {
    /// A traced outline in a box `aspect` wide and 1 tall, y pointing down.
    final class Traced: @unchecked Sendable {
        let path: CGPath
        let aspect: CGFloat
        /// The last fitted path: cards are all one size, so this saves redoing the transform
        /// on every layout pass while scrolling.
        private let fitted = OSAllocatedUnfairLock<(CGSize, Path)?>(initialState: nil)

        init(path: CGPath, aspect: CGFloat) { self.path = path; self.aspect = aspect }

        func fit(in rect: CGRect) -> Path {
            if let (size, path) = fitted.withLock({ $0 }), size == rect.size {
                return path.offsetBy(dx: rect.minX, dy: rect.minY)
            }
            let height = min(rect.height, rect.width / aspect)
            let width = height * aspect
            let transform = CGAffineTransform(translationX: (rect.width - width) / 2, y: (rect.height - height) / 2)
                .scaledBy(x: height, y: height)
            let local = Path(path).applying(transform)
            fitted.withLock { $0 = (rect.size, local) }
            return local.offsetBy(dx: rect.minX, dy: rect.minY)
        }
    }

    private static let cache = OSAllocatedUnfairLock<[String: Traced]>(initialState: [:])

    /// Already traced (this launch or an earlier one): no waiting, no state change after appearing.
    /// SF Symbols adjust their padding and stroke with size, so an outline is traced at the size
    /// it's shown: the cache key is the symbol plus that size.
    static func key(_ name: String, _ side: CGFloat) -> String { "\(name)@\(Int(side.rounded()))" }

    static func cached(_ name: String, side: CGFloat) -> Traced? { cache.withLock { $0[key(name, side)] } }

    static func load(_ name: String, side: CGFloat) async -> Traced? {
        if let hit = cached(name, side: side) { return hit }
        let traced = await trace(name, side: side, priority: .userInitiated)
        if let traced { cache.withLock { $0[key(name, side)] = traced } }
        return traced
    }

    /// Symbols that ship with Apple's own stroke-by-stroke Draw data, which plays with more
    /// character (a signature signs itself, a ring closes) than a traced outline. Apple has no
    /// API to ask, so this list comes from watching every catalog symbol draw in slow motion:
    /// run with `TOOLSHED_DRAWTEST=1` to see the grid again after a macOS update.
    static let nativeDraw: Set<String> = [
        "signature", "globe", "arrow.down.circle", "info.circle", "number.circle", "record.circle",
        "number.square", "trash.square", "square.grid.3x3.square",
        "arrow.down.right.and.arrow.up.left.square", "rectangle.dashed.and.paperclip",
    ]

    // MARK: Warm-up and disk cache

    /// Traces every symbol the app shows, once, in the background, one at a time, so nothing
    /// is traced while the user scrolls. Results are kept on disk for the next launch (keyed
    /// by macOS build, since symbol artwork can change between releases).
    static func prepare(_ names: [String], side: CGFloat) {
        Task.detached(priority: .utility) {
            restore()
            let missing = Set(names).subtracting(nativeDraw).filter { cached($0, side: side) == nil }
            guard !missing.isEmpty else { return }
            for name in missing.sorted() {
                if let traced = await trace(name, side: side, priority: .utility) {
                    cache.withLock { $0[key(name, side)] = traced }
                }
            }
            persist()
        }
    }

    private static var diskURL: URL {
        let dir = FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask)[0]
            .appendingPathComponent("Toolshed", isDirectory: true)
        try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let build = ProcessInfo.processInfo.operatingSystemVersionString
            .filter { $0.isLetter || $0.isNumber }
        return dir.appendingPathComponent("symbol-outlines-v4-\(build).plist")
    }

    /// Each path as flat numbers: an element code, then its points.
    private static func encode(_ path: CGPath) -> [Double] {
        var out: [Double] = []
        path.applyWithBlock { element in
            let e = element.pointee
            let count: Int
            switch e.type {
            case .moveToPoint: out.append(0); count = 1
            case .addLineToPoint: out.append(1); count = 1
            case .addQuadCurveToPoint: out.append(2); count = 2
            case .addCurveToPoint: out.append(3); count = 3
            case .closeSubpath: out.append(4); count = 0
            @unknown default: count = 0
            }
            for k in 0..<count { out.append(e.points[k].x); out.append(e.points[k].y) }
        }
        return out
    }

    private static func decode(_ data: [Double]) -> CGPath {
        let path = CGMutablePath()
        var i = 0
        func point() -> CGPoint { defer { i += 2 }; return CGPoint(x: data[i], y: data[i + 1]) }
        while i < data.count {
            let code = Int(data[i]); i += 1
            switch code {
            case 0: path.move(to: point())
            case 1: path.addLine(to: point())
            case 2: let c = point(); path.addQuadCurve(to: point(), control: c)
            case 3: let c1 = point(), c2 = point(); path.addCurve(to: point(), control1: c1, control2: c2)
            default: path.closeSubpath()
            }
        }
        return path
    }

    private static func persist() {
        let all = cache.withLock { $0 }
        let plist = all.mapValues { ["aspect": [Double($0.aspect)], "path": encode($0.path)] }
        if let data = try? PropertyListSerialization.data(fromPropertyList: plist, format: .binary, options: 0) {
            try? data.write(to: diskURL, options: .atomic)
        }
    }

    private static func restore() {
        guard cache.withLock({ $0.isEmpty }),
              let data = try? Data(contentsOf: diskURL),
              let plist = try? PropertyListSerialization.propertyList(from: data, format: nil) as? [String: [String: [Double]]]
        else { return }
        var restored: [String: Traced] = [:]
        for (name, entry) in plist {
            guard let aspect = entry["aspect"]?.first, let path = entry["path"] else { continue }
            restored[name] = Traced(path: decode(path), aspect: aspect)
        }
        let loaded = restored
        cache.withLock { $0.merge(loaded) { current, _ in current } }
    }

    // MARK: Tracing

    /// The bitmap is made by SwiftUI from the very view the app shows (`SymbolGlyph` in a
    /// square of the same size), rasterized at about 400 px for detail, so the traced outline
    /// lands exactly on the real symbol.
    static let padding: CGFloat = 0.05

    @MainActor static func render(_ name: String, side: CGFloat) -> CGImage? {
        let renderer = ImageRenderer(content:
            SymbolGlyph(name: name)
                .foregroundStyle(.black)
                .frame(width: side, height: side)
                .padding(side * padding)
                .background(.white))
        renderer.scale = 400 / side
        return renderer.cgImage
    }

    static func trace(_ name: String, side: CGFloat, priority: TaskPriority) async -> Traced? {
        guard side > 0, let image = await MainActor.run(body: { render(name, side: side) }) else { return nil }
        return await Task.detached(priority: priority) { outline(of: image) }.value
    }

    nonisolated static func outline(of image: CGImage) -> Traced? {
        let request = VNDetectContoursRequest()
        request.detectsDarkOnLight = true
        request.maximumImageDimension = 512
        guard (try? VNImageRequestHandler(cgImage: image).perform([request])) != nil,
              let contours = request.results?.first else { return nil }

        // Vision's points are normalized to the bitmap with y up; map them into the unit square
        // the symbol was drawn in (y down). Each contour is simplified to a polygon: a few dozen
        // points instead of thousands.
        let full = 1 + padding * 2
        let path = CGMutablePath()
        for index in 0..<contours.contourCount {
            guard let contour = try? contours.contour(at: index),
                  let simple = try? contour.polygonApproximation(epsilon: 0.0012) else { continue }
            let points = simple.normalizedPoints.map { p in
                CGPoint(x: CGFloat(p.x) * full - padding,
                        y: (1 - CGFloat(p.y)) * full - padding)
            }
            guard points.count > 2 else { continue }
            path.addLines(between: points)
            path.closeSubpath()
        }
        guard !path.isEmpty else { return nil }
        let aspect: CGFloat = 1
        return Traced(path: path, aspect: aspect)
    }
}

/// The traced outline, scaled to fit its frame (centered, aspect kept).
struct SymbolOutlineShape: Shape {
    let traced: SymbolOutline.Traced

    func path(in rect: CGRect) -> Path { traced.fit(in: rect) }
}

/// A symbol that draws itself: its outline is traced stroke by stroke over a faded copy of
/// the real symbol, then the symbol fades back in and the outline fades away. Bump `trigger`
/// to play it.
///
/// At rest it's just `Image(systemName:)`, which the system draws from a cached glyph, so a
/// shelf of cards costs nothing extra to scroll. The traced outline only exists while a
/// drawing plays, and because the real symbol is what fades back in, the end matches the
/// start exactly: nothing snaps.
struct DrawnSymbol: View {
    let name: String
    let trigger: Int
    /// Start blank and draw in when first shown (tool page headers).
    let drawsOnAppear: Bool
    let lineWidth: CGFloat
    let duration: Double

    /// Developer aid: `TOOLSHED_SLOWMO=8` plays drawings 8× slower, to check them frame by frame.
    private static let slowmo = Double(ProcessInfo.processInfo.environment["TOOLSHED_SLOWMO"] ?? "") ?? 1

    @State private var traced: SymbolOutline.Traced?
    @State private var progress: CGFloat = 0
    @State private var symbol: Double
    @State private var outline: Double = 0
    @State private var playing = false
    @State private var side: CGFloat = 0
    @State private var nativeCopy = false

    init(name: String, trigger: Int = 0, drawsOnAppear: Bool = false, lineWidth: CGFloat = 1.5,
         duration: Double = 1.1) {
        self.name = name
        self.trigger = trigger
        self.drawsOnAppear = drawsOnAppear
        self.lineWidth = lineWidth
        self.duration = duration
        _symbol = State(initialValue: drawsOnAppear ? 0 : 1)
    }

    var body: some View {
        // Symbol and outline share one square, the same one the outline was traced in.
        ZStack {
            SymbolGlyph(name: name).opacity(symbol)
            if nativeCopy {
                // Apple's Draw On plays as this fresh copy appears, so the symbol underneath is
                // never erased first (erasing is what made rings look like they snapped back).
                SymbolGlyph(name: name).transition(.symbolEffect(.drawOn))
            }
            if playing, let traced {
                SymbolOutlineShape(traced: traced)
                    .trim(from: 0, to: progress)
                    .stroke(style: StrokeStyle(lineWidth: lineWidth, lineCap: .round, lineJoin: .round))
                    .opacity(outline)
            }
        }
        .aspectRatio(1, contentMode: .fit)
        .onGeometryChange(for: CGFloat.self) { min($0.size.width, $0.size.height) } action: { side = $0 }
        .task(id: name) {
            if drawsOnAppear {
                // Wait one layout pass for the size, which the outline is traced at.
                while side == 0 && !Task.isCancelled { try? await Task.sleep(for: .milliseconds(16)) }
                await play(fromBlank: true)
            }
        }
        .onChange(of: trigger) { Task { await play(fromBlank: false) } }
    }

    private func play(fromBlank: Bool) async {
        guard !playing, !nativeCopy else { return }
        if SymbolOutline.nativeDraw.contains(name) { return await playNative(fromBlank: fromBlank) }
        traced = await SymbolOutline.load(name, side: side)
        guard traced != nil else {
            withAnimation(.easeOut(duration: 0.3)) { symbol = 1 }
            return
        }
        let duration = duration * Self.slowmo
        var reset = Transaction()
        reset.disablesAnimations = true
        withTransaction(reset) { progress = 0; outline = 1; playing = true }
        if !fromBlank { withAnimation(.easeOut(duration: 0.25 * Self.slowmo)) { symbol = 0.15 } }
        withAnimation(.easeInOut(duration: duration)) { progress = 1 }
        try? await Task.sleep(for: .seconds(duration * 0.7))
        withAnimation(.easeInOut(duration: duration * 0.45)) { symbol = 1 }
        try? await Task.sleep(for: .seconds(duration * 0.35))
        withAnimation(.easeOut(duration: 0.4 * Self.slowmo)) { outline = 0 }
        try? await Task.sleep(for: .seconds(0.4 * Self.slowmo))
        withTransaction(reset) { playing = false }
    }

    private func playNative(fromBlank: Bool) async {
        let slow = Self.slowmo
        var instant = Transaction()
        instant.disablesAnimations = true
        if !fromBlank {
            withAnimation(.easeOut(duration: 0.25 * slow)) { symbol = 0.15 }
            try? await Task.sleep(for: .seconds(0.12 * slow))
        }
        withAnimation(.default) { nativeCopy = true }
        // Long enough for any Draw On to finish; then the copy hands over to the real symbol,
        // which is pixel-identical, so the swap can't be seen.
        try? await Task.sleep(for: .seconds(1.6 * slow))
        withTransaction(instant) { symbol = 1; nativeCopy = false }
    }
}

/// The symbol as the app draws it, filling a square.
struct SymbolGlyph: View {
    let name: String
    var body: some View {
        Image(systemName: name)
            .resizable()
            .fontWeight(.medium)
            .scaledToFit()
            .frame(maxWidth: .infinity, maxHeight: .infinity)
    }
}

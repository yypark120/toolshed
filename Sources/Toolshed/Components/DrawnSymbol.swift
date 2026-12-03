import SwiftUI
import AppKit
import os

/// A symbol's pen strokes, for drawing it in the way Apple's Draw animation does.
///
/// Apple's own stroke-by-stroke "Draw" data isn't readable by apps, and only some symbols have
/// it. For the rest, Toolshed renders the symbol once and works out its strokes itself
/// (`StrokeExtractor`: the centerline of every line, in the order a hand would draw them),
/// about 5 ms per symbol, cached on disk.
enum SymbolOutline {
    /// A symbol's strokes in the unit square it's drawn in.
    final class Traced: @unchecked Sendable {
        let strokes: [SymbolStroke]
        init(strokes: [SymbolStroke]) { self.strokes = strokes }
    }

    private static let cache = OSAllocatedUnfairLock<[String: Traced]>(initialState: [:])

    /// SF Symbols adjust their padding and stroke with size, so strokes are found at the size
    /// the symbol is shown: the cache key is the symbol plus that size.
    static func key(_ name: String, _ side: CGFloat) -> String { "\(name)@\(Int(side.rounded()))" }

    static func cached(_ name: String, side: CGFloat) -> Traced? { cache.withLock { $0[key(name, side)] } }

    static func load(_ name: String, side: CGFloat) async -> Traced? {
        if let hit = cached(name, side: side) { return hit }
        let traced = await trace(name, side: side, priority: .userInitiated)
        if let traced { cache.withLock { $0[key(name, side)] = traced } }
        return traced
    }

    /// Symbols that ship with Apple's own stroke-by-stroke Draw data, which plays with more
    /// character (a signature signs itself, a ring closes) than strokes worked out here. Apple
    /// has no API to ask, so this list comes from watching every catalog symbol draw in slow
    /// motion: run with `TOOLSHED_DRAWTEST=1` to see the grid again after a macOS update.
    static let nativeDraw: Set<String> = [
        "signature", "globe", "arrow.down.circle", "info.circle", "number.circle", "record.circle",
        "number.square", "trash.square", "square.grid.3x3.square",
        "arrow.down.right.and.arrow.up.left.square", "rectangle.dashed.and.paperclip",
    ]

    // MARK: Warm-up and disk cache

    /// Works out every symbol's strokes once, in the background, one at a time, so nothing is
    /// computed while the user scrolls. Results are kept on disk for the next launch (keyed by
    /// macOS build, since symbol artwork can change between releases).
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
        return dir.appendingPathComponent("symbol-strokes-v7-\(build).plist")
    }

    /// Each stroke as flat numbers: width (negative for a square-ended fill), start, end, point
    /// count, then the points.
    private static func encode(_ strokes: [SymbolStroke]) -> [Double] {
        strokes.flatMap { s in
            [Double(s.square ? -s.width : s.width), Double(s.start), Double(s.end), Double(s.points.count)]
                + s.points.flatMap { [Double($0.x), Double($0.y)] }
        }
    }

    private static func decode(_ data: [Double]) -> [SymbolStroke] {
        var strokes: [SymbolStroke] = []
        var i = 0
        while i + 4 <= data.count {
            let count = Int(data[i + 3])
            guard i + 4 + count * 2 <= data.count else { break }
            let points = (0..<count).map { CGPoint(x: data[i + 4 + $0 * 2], y: data[i + 5 + $0 * 2]) }
            var stroke = SymbolStroke(points: points, width: abs(data[i]), start: data[i + 1], end: data[i + 2])
            stroke.square = data[i] < 0
            stroke.measure()
            strokes.append(stroke)
            i += 4 + count * 2
        }
        return strokes
    }

    private static func persist() {
        let all = cache.withLock { $0 }
        let plist = all.mapValues { encode($0.strokes) }
        if let data = try? PropertyListSerialization.data(fromPropertyList: plist, format: .binary, options: 0) {
            try? data.write(to: diskURL, options: .atomic)
        }
    }

    private static func restore() {
        guard cache.withLock({ $0.isEmpty }),
              let data = try? Data(contentsOf: diskURL),
              let plist = try? PropertyListSerialization.propertyList(from: data, format: nil) as? [String: [Double]]
        else { return }
        let restored = plist.mapValues { Traced(strokes: decode($0)) }.filter { !$0.value.strokes.isEmpty }
        cache.withLock { $0.merge(restored) { current, _ in current } }
    }

    // MARK: Finding strokes

    /// The bitmap is made by SwiftUI from the very view the app shows (`SymbolGlyph` in a
    /// square of the same size), so the strokes land exactly on the real symbol.
    static let padding: CGFloat = 0.05
    static let pixels: CGFloat = 240

    @MainActor static func render(_ name: String, side: CGFloat) -> CGImage? {
        let renderer = ImageRenderer(content:
            SymbolGlyph(name: name)
                .foregroundStyle(.black)
                .frame(width: side, height: side)
                .padding(side * padding)
                .background(.white))
        renderer.scale = pixels / side
        return renderer.cgImage
    }

    static func trace(_ name: String, side: CGFloat, priority: TaskPriority) async -> Traced? {
        guard side > 0, let image = await MainActor.run(body: { render(name, side: side) }) else { return nil }
        return await Task.detached(priority: priority) { strokes(in: image, name: name) }.value
    }

    nonisolated static func strokes(in image: CGImage, name: String) -> Traced? {
        let w = image.width, h = image.height
        guard let ctx = CGContext(data: nil, width: w, height: h, bitsPerComponent: 8, bytesPerRow: w,
                                  space: CGColorSpaceCreateDeviceGray(), bitmapInfo: 0) else { return nil }
        ctx.draw(image, in: CGRect(x: 0, y: 0, width: w, height: h))
        guard let data = ctx.data?.assumingMemoryBound(to: UInt8.self) else { return nil }
        let ink = (0..<(w * h)).map { data[$0] < 128 }
        // The symbol's square sits inside the padding; strokes are measured against it.
        let side = CGFloat(w) / (1 + padding * 2)
        let strokes = StrokeExtractor.strokes(ink: ink, width: w, height: h,
                                              origin: CGPoint(x: side * padding, y: side * padding), side: side,
                                              name: name)
        return strokes.isEmpty ? nil : Traced(strokes: strokes)
    }
}

/// Every stroke drawn up to where the pen has reached at `progress` (0...1 of the whole
/// drawing; each stroke has its own slot within that), merged into one filled shape so
/// overlapping strokes never stack up brighter where they cross.
struct StrokesReveal: Shape {
    let strokes: [SymbolStroke]
    var progress: CGFloat

    var animatableData: CGFloat {
        get { progress }
        set { progress = newValue }
    }

    func path(in rect: CGRect) -> Path {
        let side = min(rect.width, rect.height)
        let origin = CGPoint(x: rect.midX - side / 2, y: rect.midY - side / 2)
        func place(_ p: CGPoint) -> CGPoint { CGPoint(x: origin.x + p.x * side, y: origin.y + p.y * side) }
        var outline = Path()
        for stroke in strokes {
            let t = min(max((progress - stroke.start) / max(stroke.end - stroke.start, 0.0001), 0), 1)
            guard t > 0, let first = stroke.points.first else { continue }
            var line = Path()
            line.move(to: place(first))
            let reach = stroke.length * t
            for i in 1..<stroke.points.count {
                if stroke.lengths[i] <= reach {
                    line.addLine(to: place(stroke.points[i]))
                } else {
                    // Partway along this segment.
                    let a = stroke.points[i - 1], b = stroke.points[i]
                    let segment = stroke.lengths[i] - stroke.lengths[i - 1]
                    let f = segment > 0 ? (reach - stroke.lengths[i - 1]) / segment : 0
                    line.addLine(to: place(CGPoint(x: a.x + (b.x - a.x) * f, y: a.y + (b.y - a.y) * f)))
                    break
                }
            }
            if stroke.points.count == 2 && stroke.length < 0.02 { line.addLine(to: place(stroke.points[1])) } // a dot
            // Normalized, so every outline winds the same way: a line drawn left to right and one
            // drawn right to left would otherwise cancel where they overlap and leave a hole.
            outline.addPath(line.strokedPath(StrokeStyle(lineWidth: stroke.width * side, lineCap: stroke.square ? .butt : .round,
                                                         lineJoin: .round)).normalized(eoFill: false))
        }
        return outline
    }
}

/// A symbol that draws itself, like Apple's Draw On: solid pen strokes run along each line of
/// the symbol in the order a hand would draw it (outer shapes first, then details), clipped to
/// the symbol's real shape, then the real symbol takes over. Bump `trigger` to play it.
///
/// At rest it's just `Image(systemName:)`, which the system draws from a cached glyph, so a
/// shelf of cards costs nothing extra to scroll. The strokes only exist while a drawing plays,
/// and since they end up covering exactly the symbol, handing back to it can't be seen.
struct DrawnSymbol: View {
    let name: String
    let trigger: Int
    /// Start blank and draw in when first shown (tool page headers).
    let drawsOnAppear: Bool
    let duration: Double

    /// Developer aid: `TOOLSHED_SLOWMO=8` plays drawings 8× slower, to check them frame by frame.
    private static let slowmo = Double(ProcessInfo.processInfo.environment["TOOLSHED_SLOWMO"] ?? "") ?? 1

    @State private var traced: SymbolOutline.Traced?
    @State private var progress: CGFloat = 0
    @State private var symbol: Double
    @State private var playing = false
    @State private var side: CGFloat = 0
    @State private var nativeCopy = false
    /// While a drawing plays, everything is drawn as one shape filled once (see `body`).
    @State private var active = false

    init(name: String, trigger: Int = 0, drawsOnAppear: Bool = false, duration: Double = 1.1) {
        self.name = name
        self.trigger = trigger
        self.drawsOnAppear = drawsOnAppear
        self.duration = duration
        _symbol = State(initialValue: drawsOnAppear ? 0 : 1)
    }

    var body: some View {
        // Symbol and strokes share one square, the same one the strokes were found in.
        ZStack {
            if active {
                // The faint symbol, Apple's drawing copy and the pen strokes are combined into one
                // mask and filled once with the current color. Drawn as separate translucent
                // layers they would stack up brighter wherever they overlap.
                Rectangle().fill(ForegroundStyle()).mask {
                    ZStack {
                        SymbolGlyph(name: name).opacity(symbol)
                        if nativeCopy {
                            // Apple's Draw On plays as this fresh copy appears, so the symbol
                            // underneath is never erased first (that made rings snap back).
                            SymbolGlyph(name: name).transition(.symbolEffect(.drawOn))
                        }
                        if playing, let traced {
                            StrokesReveal(strokes: traced.strokes, progress: progress)
                                .mask(SymbolGlyph(name: name))
                        }
                    }
                }
            } else {
                SymbolGlyph(name: name).opacity(symbol)
            }
        }
        .aspectRatio(1, contentMode: .fit)
        .onGeometryChange(for: CGFloat.self) { min($0.size.width, $0.size.height) } action: { side = $0 }
        .task(id: name) {
            if drawsOnAppear {
                // Wait one layout pass for the size, which the strokes are found at.
                while side == 0 && !Task.isCancelled { try? await Task.sleep(for: .milliseconds(16)) }
                await play(fromBlank: true)
            }
        }
        .onChange(of: trigger) { Task { await play(fromBlank: false) } }
    }

    private func play(fromBlank: Bool) async {
        guard !playing, !nativeCopy, !active else { return }
        if SymbolOutline.nativeDraw.contains(name) { return await playNative(fromBlank: fromBlank) }
        traced = await SymbolOutline.load(name, side: side)
        guard traced != nil else {
            withAnimation(.easeOut(duration: 0.3)) { symbol = 1 }
            return
        }
        let slow = Self.slowmo
        let duration = duration * slow
        var instant = Transaction()
        instant.disablesAnimations = true
        withTransaction(instant) { active = true }
        if !fromBlank {
            withAnimation(.easeOut(duration: 0.25 * slow)) { symbol = 0.15 }
            try? await Task.sleep(for: .seconds(0.12 * slow))
        }
        withTransaction(instant) { progress = 0; playing = true }
        withAnimation(.timingCurve(0.45, 0, 0.25, 1, duration: duration)) { progress = 1 }
        // As the pen finishes, the real symbol fades up underneath, so any last sliver the
        // strokes reach late eases in instead of popping.
        let fade = duration * 0.2
        try? await Task.sleep(for: .seconds(duration - fade))
        withAnimation(.easeIn(duration: fade)) { symbol = 1 }
        try? await Task.sleep(for: .seconds(fade + 0.05))
        // The strokes now cover the symbol; hand over to the real one.
        withTransaction(instant) { symbol = 1; playing = false; active = false }
    }

    private func playNative(fromBlank: Bool) async {
        let slow = Self.slowmo
        var instant = Transaction()
        instant.disablesAnimations = true
        withTransaction(instant) { active = true }
        if !fromBlank {
            withAnimation(.easeOut(duration: 0.25 * slow)) { symbol = 0.15 }
            try? await Task.sleep(for: .seconds(0.12 * slow))
        } else {
            // Let the combined layer appear first, so the copy's own entrance (the drawing) runs.
            try? await Task.sleep(for: .milliseconds(30))
        }
        withAnimation(.default) { nativeCopy = true }
        // Long enough for any Draw On to finish; then the copy hands over to the real symbol,
        // which is pixel-identical, so the swap can't be seen.
        try? await Task.sleep(for: .seconds(1.6 * slow))
        withTransaction(instant) { symbol = 1; nativeCopy = false; active = false }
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

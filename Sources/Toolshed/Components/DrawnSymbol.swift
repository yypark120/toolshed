import SwiftUI
import AppKit
import os

/// When the pen reaches each bit of a symbol, for drawing it in the way Apple's Draw animation does.
///
/// Apple's own stroke-by-stroke "Draw" data isn't readable by apps, and only some symbols have
/// it. For the rest, Toolshed renders the symbol once and works out its strokes itself
/// (`StrokeExtractor`: the centerline of every line, in the order a hand would draw them), then
/// lets the ink spread through the symbol's shape from where and when each stroke starts
/// (`InkMap`), so every bit of ink appears only once ink next to it has. Cached on disk.
enum SymbolOutline {
    /// A symbol's ink map.
    final class Traced: Sendable {
        let map: InkMap
        init(map: InkMap) { self.map = map }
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
        return dir.appendingPathComponent("symbol-ink-v13-\(build).plist")
    }

    /// A map as bytes: width, height, origin x and y, side (each a little-endian Float32), then
    /// one arrival time per pixel.
    private static func encode(_ map: InkMap) -> Data {
        var data = Data()
        for v in [Float(map.width), Float(map.height), Float(map.origin.x), Float(map.origin.y), Float(map.side)] {
            withUnsafeBytes(of: v.bitPattern.littleEndian) { data.append(contentsOf: $0) }
        }
        data.append(contentsOf: map.times)
        return data
    }

    private static func decode(_ data: Data) -> InkMap? {
        guard data.count >= 20 else { return nil }
        let bytes = [UInt8](data)
        let v = (0..<5).map { k in
            Float(bitPattern: (0..<4).reduce(UInt32(0)) { $0 | UInt32(bytes[k * 4 + $1]) << (8 * $1) })
        }
        let w = Int(v[0]), h = Int(v[1])
        guard w > 0, h > 0, bytes.count == 20 + w * h else { return nil }
        return InkMap(width: w, height: h, origin: CGPoint(x: CGFloat(v[2]), y: CGFloat(v[3])),
                      side: CGFloat(v[4]), times: Array(bytes[20...]))
    }

    private static func persist() {
        let all = cache.withLock { $0 }
        let plist = all.mapValues { encode($0.map) }
        if let data = try? PropertyListSerialization.data(fromPropertyList: plist, format: .binary, options: 0) {
            try? data.write(to: diskURL, options: .atomic)
        }
    }

    private static func restore() {
        guard let data = try? Data(contentsOf: diskURL),
              let plist = try? PropertyListSerialization.propertyList(from: data, format: nil) as? [String: Data]
        else { return }
        let restored = plist.compactMapValues { decode($0).map(Traced.init(map:)) }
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
        // The soft, antialiased edge round the ink, which the spreading ink also covers.
        let soft = (0..<(w * h)).map { data[$0] < 250 }
        // The symbol's square sits inside the padding; strokes are measured against it.
        let side = CGFloat(w) / (1 + padding * 2)
        return StrokeExtractor.inkMap(ink: ink, soft: soft, width: w, height: h,
                                      origin: CGPoint(x: side * padding, y: side * padding), side: side,
                                      name: name).map(Traced.init(map:))
    }
}

/// A symbol that draws itself, like Apple's Draw On: ink runs along each line of the symbol in
/// the order a hand would draw it (outer shapes first, then details), clipped to the symbol's
/// real shape, then the real symbol takes over. Bump `trigger` to play it.
///
/// At rest it's just `Image(systemName:)`, which the system draws from a cached glyph, so a
/// shelf of cards costs nothing extra to scroll. The strokes only exist while a drawing plays,
/// and since they end up covering exactly the symbol, handing back to it can't be seen.
struct DrawnSymbol: View {
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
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
                            InkReveal(map: traced.map, progress: progress)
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
        .onChange(of: trigger) { if !reduceMotion { Task { await play(fromBlank: false) } } }
    }

    private func play(fromBlank: Bool) async {
        guard !playing, !nativeCopy, !active else { return }
        if SymbolOutline.nativeDraw.contains(name) { return await playNative(fromBlank: fromBlank) }
        traced = await SymbolOutline.load(name, side: side)
        // Another play may have started while the strokes were loading.
        guard !playing, !active else { return }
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
        // The ink now covers the symbol; hand over to the real one.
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

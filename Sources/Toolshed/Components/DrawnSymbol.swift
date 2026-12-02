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
    struct Traced: @unchecked Sendable {
        let path: CGPath
        let aspect: CGFloat
    }

    private static let cache = OSAllocatedUnfairLock<[String: Traced]>(initialState: [:])

    static func load(_ name: String) async -> Traced? {
        if let hit = cache.withLock({ $0[name] }) { return hit }
        let traced = await Task.detached(priority: .userInitiated) { trace(name) }.value
        if let traced { cache.withLock { $0[name] = traced } }
        return traced
    }

    nonisolated static func trace(_ name: String) -> Traced? {
        let px: CGFloat = 400
        guard let symbol = NSImage(systemSymbolName: name, accessibilityDescription: nil)?
            .withSymbolConfiguration(.init(pointSize: px * 0.7, weight: .medium)) else { return nil }
        let size = symbol.size
        let scale = px / max(size.width, size.height)
        let w = Int(size.width * scale) + 20, h = Int(size.height * scale) + 20
        guard let ctx = CGContext(data: nil, width: w, height: h, bitsPerComponent: 8, bytesPerRow: 0,
                                  space: CGColorSpaceCreateDeviceRGB(),
                                  bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue) else { return nil }
        ctx.setFillColor(.white)
        ctx.fill(CGRect(x: 0, y: 0, width: w, height: h))
        NSGraphicsContext.saveGraphicsState()
        NSGraphicsContext.current = NSGraphicsContext(cgContext: ctx, flipped: false)
        symbol.draw(in: CGRect(x: 10, y: 10, width: size.width * scale, height: size.height * scale))
        NSGraphicsContext.restoreGraphicsState()
        guard let image = ctx.makeImage() else { return nil }

        let request = VNDetectContoursRequest()
        request.detectsDarkOnLight = true
        request.maximumImageDimension = 512
        guard (try? VNImageRequestHandler(cgImage: image).perform([request])) != nil,
              let contours = request.results?.first else { return nil }

        // Vision's path is normalized to the image with y up. Crop to the ink, put it in a
        // box 1 tall, and flip y so it lines up with SwiftUI.
        let raw = contours.normalizedPath
        let box = raw.boundingBoxOfPath
        guard box.width > 0, box.height > 0 else { return nil }
        let imageAspect = CGFloat(w) / CGFloat(h)
        let aspect = box.width * imageAspect / box.height
        var t = CGAffineTransform(scaleX: 1 / box.height * aspect / (box.width / box.height), y: -1 / box.height)
            .translatedBy(x: -box.minX, y: -box.maxY)
        guard let path = raw.copy(using: &t) else { return nil }
        return Traced(path: path, aspect: aspect)
    }
}

/// The traced outline, scaled to fit its frame (centered, aspect kept).
struct SymbolOutlineShape: Shape {
    let traced: SymbolOutline.Traced

    func path(in rect: CGRect) -> Path {
        let height = min(rect.height, rect.width / traced.aspect)
        let width = height * traced.aspect
        let transform = CGAffineTransform(translationX: rect.midX - width / 2, y: rect.midY - height / 2)
            .scaledBy(x: height, y: height)
        return Path(traced.path).applying(transform)
    }
}

/// A symbol that draws itself: its outline is traced stroke by stroke, then the fill rises in
/// and the outline fades away, ending exactly where it started. Bump `trigger` to play it.
/// Every step eases; a drawing in progress always finishes, and nothing jumps.
struct DrawnSymbol: View {
    let name: String
    var trigger = 0
    /// Start blank and draw in once the outline is ready (tool page headers).
    var drawsOnAppear = false
    var lineWidth: CGFloat = 1.5
    var duration: Double = 1.1

    /// Developer aid: `TOOLSHED_SLOWMO=8` plays drawings 8× slower, to check them frame by frame.
    private static let slowmo = Double(ProcessInfo.processInfo.environment["TOOLSHED_SLOWMO"] ?? "") ?? 1

    @State private var traced: SymbolOutline.Traced?
    @State private var progress: CGFloat = 1
    @State private var fill: Double = 1
    @State private var outline: Double = 0
    @State private var playing = false

    var body: some View {
        ZStack {
            if let traced {
                let shape = SymbolOutlineShape(traced: traced)
                shape.fill(style: FillStyle(eoFill: true)).opacity(fill)
                // Only while drawing: a resting symbol is a single filled path, which keeps
                // shelves of cards cheap to scroll.
                if outline > 0 {
                    shape.trim(from: 0, to: progress)
                        .stroke(style: StrokeStyle(lineWidth: lineWidth, lineCap: .round, lineJoin: .round))
                        .opacity(outline)
                }
            }
        }
        .task(id: name) {
            if drawsOnAppear { fill = 0; progress = 0 }
            traced = await SymbolOutline.load(name)
            if drawsOnAppear { await play(fromBlank: true) }
        }
        .onChange(of: trigger) { Task { await play(fromBlank: false) } }
    }

    private func play(fromBlank: Bool) async {
        guard traced != nil, !playing else { return }
        let duration = duration * Self.slowmo
        playing = true
        defer { playing = false }
        // Reset without animation: the outline is zero-length, so nothing visibly jumps.
        var reset = Transaction()
        reset.disablesAnimations = true
        withTransaction(reset) { progress = 0; outline = 1 }
        if !fromBlank { withAnimation(.easeOut(duration: 0.25 * Self.slowmo)) { fill = 0.12 } }
        withAnimation(.easeInOut(duration: duration)) { progress = 1 }
        try? await Task.sleep(for: .seconds(duration * 0.7))
        withAnimation(.easeInOut(duration: duration * 0.45)) { fill = 1 }
        try? await Task.sleep(for: .seconds(duration * 0.35))
        withAnimation(.easeOut(duration: 0.4 * Self.slowmo)) { outline = 0 }
        try? await Task.sleep(for: .seconds(0.4 * Self.slowmo))
    }
}

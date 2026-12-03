import SwiftUI
import AppKit

// Test harness: renders each symbol the way the app does, extracts strokes, and draws frames.
// OUT=x.png ./skt [--hi] names...   (--hi: red ghost shows ink not yet drawn)

struct SymbolGlyph: View {
    let name: String
    var body: some View {
        Image(systemName: name).resizable().fontWeight(.medium).scaledToFit()
            .frame(maxWidth: .infinity, maxHeight: .infinity)
    }
}

struct StrokesReveal: Shape {
    let strokes: [SymbolStroke]
    var progress: CGFloat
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
                if stroke.lengths[i] <= reach { line.addLine(to: place(stroke.points[i])) } else {
                    let a = stroke.points[i - 1], b = stroke.points[i]
                    let segment = stroke.lengths[i] - stroke.lengths[i - 1]
                    let f = segment > 0 ? (reach - stroke.lengths[i - 1]) / segment : 0
                    line.addLine(to: place(CGPoint(x: a.x + (b.x - a.x) * f, y: a.y + (b.y - a.y) * f)))
                    break
                }
            }
            if stroke.points.count == 2 && stroke.length < 0.02 { line.addLine(to: place(stroke.points[1])) }
            outline.addPath(line.strokedPath(StrokeStyle(lineWidth: stroke.width * side, lineCap: stroke.square ? .butt : .round,
                                                         lineJoin: .round)).normalized(eoFill: false))
        }
        return outline
    }
}

let padding: CGFloat = 0.05, pixels: CGFloat = 240, side: CGFloat = 94

@MainActor func strokes(_ name: String) -> [SymbolStroke] {
    let r = ImageRenderer(content: SymbolGlyph(name: name).foregroundStyle(.black)
        .frame(width: side, height: side).padding(side * padding).background(.white))
    r.scale = pixels / side
    guard let image = r.cgImage else { return [] }
    let w = image.width, h = image.height
    let ctx = CGContext(data: nil, width: w, height: h, bitsPerComponent: 8, bytesPerRow: w,
                        space: CGColorSpaceCreateDeviceGray(), bitmapInfo: 0)!
    ctx.draw(image, in: CGRect(x: 0, y: 0, width: w, height: h))
    let data = ctx.data!.assumingMemoryBound(to: UInt8.self)
    let ink = (0..<(w * h)).map { data[$0] < 128 }
    let s = CGFloat(w) / (1 + padding * 2)
    let t0 = Date()
    let out = StrokeExtractor.strokes(ink: ink, width: w, height: h, origin: CGPoint(x: s * padding, y: s * padding), side: s, name: name)
    let ms = Date().timeIntervalSince(t0) * 1000
    print(name, out.count, "strokes", String(format: "%.1fms", ms), out.map { String(format: "%.2f-%.2f w%.3f%@", $0.start, $0.end, $0.width, $0.square ? "s" : "") }.joined(separator: " | "))
    return out
}

@MainActor func run() {
    var args = Array(CommandLine.arguments.dropFirst())
    let hi = args.first == "--hi"
    if hi { args.removeFirst() }
    let ps: [CGFloat] = (ProcessInfo.processInfo.environment["PS"] ?? (hi ? "0.15,0.3,0.45,0.6,0.75,0.9,1.0" : "0.1,0.2,0.3,0.4,0.5,0.6,0.7,0.8,0.9"))
        .split(separator: ",").map { CGFloat(Double($0)!) }
    let cell: CGFloat = hi ? 100 : 44
    let rows = args.map { n in (n, strokes(n)) }
    let view = VStack(alignment: .leading, spacing: hi ? 8 : 4) {
        ForEach(rows, id: \.0) { n, s in
            HStack(spacing: hi ? 8 : 4) {
                ForEach(ps, id: \.self) { p in
                    ZStack {
                        SymbolGlyph(name: n).foregroundStyle(hi ? Color.red.opacity(0.75) : Color.black.opacity(0.12))
                        StrokesReveal(strokes: s, progress: p).fill(.black).mask(SymbolGlyph(name: n))
                    }
                    .frame(width: cell, height: cell)
                }
                Text(n).font(.system(size: 9)).frame(width: 120, alignment: .leading)
            }
        }
    }.padding(10).background(.white)
    let r = ImageRenderer(content: view)
    r.scale = 1
    if let img = r.nsImage, let tiff = img.tiffRepresentation, let rep = NSBitmapImageRep(data: tiff),
       let png = rep.representation(using: .png, properties: [:]) {
        try? png.write(to: URL(fileURLWithPath: ProcessInfo.processInfo.environment["OUT"] ?? "out.png"))
    }
}
MainActor.assumeIsolated { run() }

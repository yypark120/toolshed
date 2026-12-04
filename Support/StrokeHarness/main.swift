import SwiftUI
import AppKit

// Test harness: renders each symbol the way the app does, works out when the ink reaches each
// pixel (the app's own StrokeExtractor.inkMap), and draws frames.
// OUT=x.png ./skt [--hi|--plot] names...   (--hi: red ghost shows ink not yet drawn;
// --plot: each stroke's centerline in its own color over the glyph, a dot at its start)

struct SymbolGlyph: View {
    let name: String
    var body: some View {
        Image(systemName: name).resizable().fontWeight(.medium).scaledToFit()
            .frame(maxWidth: .infinity, maxHeight: .infinity)
    }
}

let padding: CGFloat = 0.05, pixels: CGFloat = 240, side: CGFloat = 94

@MainActor func bitmap(_ name: String) -> (ink: [Bool], soft: [Bool], w: Int, h: Int, s: CGFloat)? {
    let r = ImageRenderer(content: SymbolGlyph(name: name).foregroundStyle(.black)
        .frame(width: side, height: side).padding(side * padding).background(.white))
    r.scale = pixels / side
    guard let image = r.cgImage else { return nil }
    let w = image.width, h = image.height
    let ctx = CGContext(data: nil, width: w, height: h, bitsPerComponent: 8, bytesPerRow: w,
                        space: CGColorSpaceCreateDeviceGray(), bitmapInfo: 0)!
    ctx.draw(image, in: CGRect(x: 0, y: 0, width: w, height: h))
    let data = ctx.data!.assumingMemoryBound(to: UInt8.self)
    return ((0..<(w * h)).map { data[$0] < 128 }, (0..<(w * h)).map { data[$0] < 250 }, w, h, CGFloat(w) / (1 + padding * 2))
}

/// The ink map, as the app builds it.
@MainActor func inkMap(_ name: String) -> InkMap? {
    guard let b = bitmap(name) else { return nil }
    let t0 = Date()
    let map = StrokeExtractor.inkMap(ink: b.ink, soft: b.soft, width: b.w, height: b.h,
                                     origin: CGPoint(x: b.s * padding, y: b.s * padding), side: b.s, name: name)
    print(name, String(format: "%.1fms", Date().timeIntervalSince(t0) * 1000))
    return map
}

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
    if ProcessInfo.processInfo.environment["SDEBUG"] != nil {
        for t in out { print(String(format: "  %.3f-%.3f w%.3f%@ %@", t.start, t.end, t.width, t.square ? "s" : "", t.region.isEmpty ? "" : "flood"), t.points.map { String(format: "%.0f,%.0f", $0.x * 240, $0.y * 240) }.joined(separator: " ")) }
    }
    print(name, out.count, "strokes", String(format: "%.1fms", ms), out.map { String(format: "%.2f-%.2f w%.3f%@", $0.start, $0.end, $0.width, $0.square ? "s" : "") }.joined(separator: " | "))
    return out
}

@MainActor func run() {
    var args = Array(CommandLine.arguments.dropFirst())
    let hi = args.first == "--hi"
    if hi { args.removeFirst() }
    if args.first == "--plot" {
        args.removeFirst()
        let colors: [Color] = [.red, .blue, .green, .orange, .purple, .pink, .teal, .brown, .cyan, .indigo, .mint, .yellow]
        let rows = args.map { n in (n, strokes(n)) }
        let view = VStack(alignment: .leading, spacing: 8) {
            ForEach(rows, id: \.0) { n, s in
                HStack {
                    ZStack {
                        SymbolGlyph(name: n).foregroundStyle(Color.black.opacity(0.15))
                        Canvas { ctx, size in
                            for (i, st) in s.enumerated() {
                                var path = Path()
                                path.addLines(st.points.map { CGPoint(x: $0.x * size.width, y: $0.y * size.height) })
                                let c = colors[i % colors.count]
                                ctx.stroke(path, with: .color(c.opacity(0.8)), lineWidth: st.square ? 2 : 3)
                                if let f = st.points.first {
                                    ctx.fill(Path(ellipseIn: CGRect(x: f.x * size.width - 4, y: f.y * size.height - 4, width: 8, height: 8)), with: .color(c))
                                }
                                ctx.draw(Text("\(i)").font(.system(size: 9)).foregroundStyle(c),
                                         at: CGPoint(x: st.points[st.points.count / 2].x * size.width + 6, y: st.points[st.points.count / 2].y * size.height))
                            }
                        }
                    }.frame(width: 300, height: 300)
                    Text(n).font(.system(size: 11))
                }
            }
        }.padding(10).background(.white)
        let r = ImageRenderer(content: view)
        if let img = r.nsImage, let tiff = img.tiffRepresentation, let rep = NSBitmapImageRep(data: tiff),
           let png = rep.representation(using: .png, properties: [:]) {
            try? png.write(to: URL(fileURLWithPath: ProcessInfo.processInfo.environment["OUT"] ?? "out.png"))
        }
        return
    }
    let ps: [CGFloat] = (ProcessInfo.processInfo.environment["PS"] ?? (hi ? "0.15,0.3,0.45,0.6,0.75,0.9,1.0" : "0.1,0.2,0.3,0.4,0.5,0.6,0.7,0.8,0.9"))
        .split(separator: ",").map { CGFloat(Double($0)!) }
    let cell: CGFloat = hi ? 100 : 44
    let rows = args.compactMap { n in inkMap(n).map { (n, $0) } }
    let view = VStack(alignment: .leading, spacing: hi ? 8 : 4) {
        ForEach(rows, id: \.0) { n, s in
            HStack(spacing: hi ? 8 : 4) {
                ForEach(ps, id: \.self) { p in
                    ZStack {
                        SymbolGlyph(name: n).foregroundStyle(hi ? Color.red.opacity(0.75) : Color.black.opacity(0.12))
                        InkReveal(map: s, progress: p).fill(.black).mask(SymbolGlyph(name: n))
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

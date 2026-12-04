import CoreGraphics
import Foundation
import SwiftUI

/// One pen stroke of a symbol, in the unit square the symbol is drawn in (y down).
struct SymbolStroke: Sendable {
    /// The stroke's centerline, in drawing order.
    var points: [CGPoint]
    /// Pen width, as a fraction of the square's side: wide enough to cover the ink around it.
    var width: CGFloat
    /// When this stroke draws, as fractions of the whole drawing (0...1). Strokes overlap a
    /// little, like a hand moving on to the next one.
    var start: CGFloat = 0
    var end: CGFloat = 1
    /// A filled patch swept in with square ends (a battery's charge), rather than a pen line.
    var square = false
    /// For a solid fill: the patch's shape, as rectangles. It floods out from `points[0]` as a
    /// round front clipped to this shape (ink spreading from where the pen meets it), so it's
    /// never half drawn with a straight edge or a wedge.
    var region: [CGRect] = []
    /// The ink this stroke owns (what's nearer its line than any other's), as rectangles. Its
    /// pen is clipped to it, so a wide pen never uncovers a sliver of a neighbor (a slash beside
    /// a speaker) before that neighbor's turn.
    var territory: [CGRect] = [] { didSet { territoryPath = Self.shape(territory) } }
    private(set) var territoryPath: Path?
    /// Running length along `points`, for drawing part of the stroke.
    var lengths: [CGFloat] = []

    static func shape(_ boxes: [CGRect]) -> Path? {
        guard !boxes.isEmpty else { return nil }
        var path = Path()
        for box in boxes { path.addRect(box) }
        return path.normalized(eoFill: false)
    }

    var length: CGFloat { lengths.last ?? 0 }

    mutating func measure() {
        var total: CGFloat = 0
        lengths = points.indices.map { i in
            if i > 0 { total += hypot(points[i].x - points[i - 1].x, points[i].y - points[i - 1].y) }
            return total
        }
    }
}

/// When the ink reaches each pixel of a symbol, for drawing it in: ink spreads through the
/// symbol's own shape from where each stroke starts, at the moment it starts, at an even pace.
/// It can only travel through ink, so lines grow along themselves, branches open together,
/// solid areas and cut-out signs fill as they would under a pen, and nothing shows before the
/// ink gets there (no slivers of a neighbor uncovered by a wide pen).
struct InkMap: Sendable {
    let width: Int, height: Int
    /// Where the symbol's square sits in the bitmap, and its side, in pixels.
    let origin: CGPoint, side: CGFloat
    /// Per pixel: 0...254, the moment the ink arrives as a share of the whole drawing; 255 for
    /// no ink.
    let times: [UInt8]

    /// Everything the ink has reached by `progress` (0...1), as rectangles of pixel runs,
    /// placed in a square of side `scale` at `at`.
    func reached(_ progress: CGFloat, in rect: CGRect) -> Path {
        let s = min(rect.width, rect.height)
        let o = CGPoint(x: rect.midX - s / 2, y: rect.midY - s / 2)
        let k = s / side
        let limit = UInt8(max(0, min(254, (progress * 254).rounded(.down))))
        var path = Path()
        guard progress > 0 else { return path }
        // Each run reaches half a pixel into the next row, so rows never leave a hairline seam
        // between them when the square isn't a whole number of pixels.
        times.withUnsafeBufferPointer { t in
            for y in 0..<height {
                var x = 0
                let row = y * width
                while x < width {
                    guard t[row + x] <= limit else { x += 1; continue }
                    var e = x
                    while e + 1 < width, t[row + e + 1] <= limit { e += 1 }
                    path.addRect(CGRect(x: o.x + (CGFloat(x) - origin.x) * k, y: o.y + (CGFloat(y) - origin.y) * k,
                                        width: CGFloat(e - x + 1) * k, height: k * 1.5))
                    x = e + 1
                }
            }
        }
        return path
    }
}

/// The ink a symbol has reached at `progress`.
struct InkReveal: Shape {
    let map: InkMap
    var progress: CGFloat

    var animatableData: CGFloat {
        get { progress }
        set { progress = newValue }
    }

    func path(in rect: CGRect) -> Path { map.reached(progress, in: rect) }
}

extension StrokeExtractor {
    /// The symbol's ink map: the strokes' timeline (which shape first, where each starts) gives
    /// the starting points and moments; the ink spreads from them through the symbol's shape.
    /// `ink` is the solid ink, `soft` also takes in the soft edge round it.
    static func inkMap(ink: [Bool], soft: [Bool], width w: Int, height h: Int, origin: CGPoint, side: CGFloat,
                       name: String = "") -> InkMap? {
        var parts: [Part] = [], line: CGFloat = 1
        let strokes = strokes(ink: ink, width: w, height: h, origin: origin, side: side, name: name) { parts = $0; line = $1 }
        guard !strokes.isEmpty, !parts.isEmpty else { return nil }
        var time = [CGFloat](repeating: .infinity, count: w * h)
        // A small binary heap of (time, pixel).
        var heap: [(CGFloat, Int)] = []
        func push(_ t: CGFloat, _ i: Int) {
            guard t < time[i] else { return }
            time[i] = t
            heap.append((t, i))
            var c = heap.count - 1
            while c > 0 { let p = (c - 1) / 2; if heap[p].0 <= heap[c].0 { break }; heap.swapAt(p, c); c = p }
        }
        func pop() -> (CGFloat, Int)? {
            guard let top = heap.first else { return nil }
            let last = heap.removeLast()
            if !heap.isEmpty {
                heap[0] = last
                var c = 0
                while true {
                    let l = 2 * c + 1, r = l + 1
                    var m = c
                    if l < heap.count, heap[l].0 < heap[m].0 { m = l }
                    if r < heap.count, heap[r].0 < heap[m].0 { m = r }
                    if m == c { break }
                    heap.swapAt(m, c); c = m
                }
            }
            return top
        }
        func snap(_ q: CGPoint) -> Int? {
            let cx = Int(q.x.rounded()), cy = Int(q.y.rounded())
            var best: (Int, CGFloat)?
            for r in 0...Int(line + 4) {
                for y in max(0, cy - r)...min(h - 1, cy + r) {
                    for x in max(0, cx - r)...min(w - 1, cx + r) where ink[y * w + x] {
                        let d = hypot(CGFloat(x - cx), CGFloat(y - cy))
                        if d < best?.1 ?? .infinity { best = (y * w + x, d) }
                    }
                }
                if best != nil { return best!.0 }
            }
            return nil
        }
        for part in parts {
            if !part.region.isEmpty {
                if part.level {
                    // A level rising: from the patch's bottom row, all along it.
                    let bottom = part.region.map(\.maxY).max()!
                    for r in part.region where r.maxY >= bottom - 3 {
                        for x in max(0, Int(r.minX))..<min(w, Int(r.maxX)) {
                            if let i = snap(CGPoint(x: CGFloat(x), y: r.maxY - 1)) { push(part.start, i) }
                        }
                    }
                } else if let i = snap(part.seed ?? part.points[0]) {
                    push(part.start, i)
                }
            } else if !part.blob || part.width > line * 4 {
                // Lines, and solid shapes swept in whole (a battery's charge), from where they start.
                if let i = snap(part.points[0]) { push(part.start, i) }
            }
        }
        // Spread through the solid ink, a pixel's width per unit of pen travel.
        let steps: [(Int, Int, CGFloat)] = [(1, 0, 1), (-1, 0, 1), (0, 1, 1), (0, -1, 1),
                                            (1, 1, 1.414), (1, -1, 1.414), (-1, 1, 1.414), (-1, -1, 1.414)]
        func spread() {
            while let (t, i) = pop() {
                guard t <= time[i] else { continue }
                let x = i % w, y = i / w
                for (dx, dy, cost) in steps {
                    let nx = x + dx, ny = y + dy
                    guard nx >= 0, ny >= 0, nx < w, ny < h, ink[ny * w + nx] else { continue }
                    push(t + cost, ny * w + nx)
                }
            }
        }
        spread()
        // Ink no start reached (a speck on its own) starts when the drawing is half done.
        let reachedTimes = time.filter { $0 < .infinity }
        let middle = reachedTimes.isEmpty ? 0 : reachedTimes.sorted()[reachedTimes.count / 2]
        for i in ink.indices where ink[i] && time[i] == .infinity {
            push(middle, i)
            spread()
        }
        // The soft edge round the ink comes in with the ink beside it, never on its own, so a
        // thin gap between two shapes (a slash and the speaker it crosses) is never bridged.
        var final = time
        for i in soft.indices where soft[i] && !ink[i] {
            let x = i % w, y = i / w
            var t = CGFloat.infinity
            for (dx, dy, _) in steps {
                let nx = x + dx, ny = y + dy
                guard nx >= 0, ny >= 0, nx < w, ny < h, ink[ny * w + nx] else { continue }
                t = min(t, time[ny * w + nx])
            }
            final[i] = t
        }
        let total = max(final.filter { $0 < .infinity }.max() ?? 1, 1)
        let times = final.map { t -> UInt8 in t == .infinity ? 255 : UInt8(min(254, max(0, t / total * 254))) }
        return InkMap(width: w, height: h, origin: origin, side: side, times: times)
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
            if !stroke.region.isEmpty {
                // A fill: a growing disc from where the pen met it, kept inside the patch, its edge
                // moving at the pen's steady pace. Worked out band by band (each band's run cut to
                // the disc's chord), so the front stays smooth.
                let c = place(first)
                // From a seed outside the patch (a level rising from far below), the front starts
                // at the patch's near edge, not at the seed.
                let near: CGFloat = stroke.region.map { (b: CGRect) -> CGFloat in
                    let x = origin.x + b.minX * side, y = origin.y + b.minY * side
                    return hypot(max(x - c.x, 0, c.x - x - b.width * side), max(y - c.y, 0, c.y - y - b.height * side))
                }.min() ?? 0
                let r = near + (stroke.width / 2 * side - near) * t
                var flood = Path()
                for box in stroke.region {
                    let x0 = origin.x + box.minX * side, x1 = origin.x + box.maxX * side
                    let ya = max(origin.y + box.minY * side, c.y - r), yb = min(origin.y + box.maxY * side, c.y + r)
                    guard ya < yb else { continue }
                    func chord(_ y: CGFloat) -> (CGFloat, CGFloat) {
                        let half = sqrt(max(r * r - (y - c.y) * (y - c.y), 0))
                        return (max(x0, c.x - half), min(x1, c.x + half))
                    }
                    // Where the disc's widest point falls inside the band, the band bulges there.
                    var ys = [ya, yb]
                    if c.y > ya, c.y < yb { ys.insert(c.y, at: 1) }
                    let spans = ys.map(chord)
                    guard spans.contains(where: { $0.0 < $0.1 }) else { continue }
                    var lefts = zip(ys, spans).map { CGPoint(x: min($1.0, $1.1), y: $0) }
                    let rights = zip(ys, spans).map { CGPoint(x: max($1.1, $1.0), y: $0) }
                    lefts.reverse()
                    flood.addLines(rights + lefts)
                    flood.closeSubpath()
                }
                outline.addPath(flood.normalized(eoFill: false))
                continue
            }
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
            let pen = line.strokedPath(StrokeStyle(lineWidth: stroke.width * side, lineCap: stroke.square ? .butt : .round,
                                                   lineJoin: .round))
            if let own = stroke.territoryPath {
                let place = CGAffineTransform(a: side, b: 0, c: 0, d: side, tx: origin.x, ty: origin.y)
                outline.addPath(pen.intersection(own.applying(place)))
            } else {
                outline.addPath(pen.normalized(eoFill: false))
            }
        }
        return outline
    }
}

/// Finds the pen strokes inside a symbol's bitmap, so it can be drawn the way a hand would draw
/// it: along the middle of each line, outer shapes first, each stroke from its natural start.
///
/// 1. Thin the ink to a one-pixel skeleton (Zhang–Suen), and measure how far each ink pixel
///    is from the edge (a distance transform), which gives each stroke's width.
/// 2. Walk the skeleton into pieces between ends and junctions, drop the short spurs thinning
///    leaves at corners, and join pieces that carry straight on through a junction.
/// 3. Order the connected shapes the way the symbol is built (layers behind first, the frame,
///    then what's inside it, a slash and a badge last), and within each shape let the pen
///    spread along its lines from one starting point, like Apple's Draw On.
enum StrokeExtractor {
    struct Point: Hashable { var x: Int, y: Int }

    /// `ink` is width×height, row-major from the top, true where the symbol is.
    /// `origin` and `side` map pixels into the unit square (the symbol's square in the bitmap).
    /// `name` is the symbol's name, which says which piece is a slash or a badge.
    static func strokes(ink: [Bool], width w: Int, height h: Int, origin: CGPoint, side: CGFloat,
                        name: String = "", timeline: (([Part], CGFloat) -> Void)? = nil) -> [SymbolStroke] {
        guard ink.count == w * h, side > 0 else { return [] }
        let distance = distanceTransform(ink, w, h)
        var skeleton = thin(ink, w, h)
        removeStairs(&skeleton, w, h)
        let pieces = trace(&skeleton, w, h)
        var paths = joinStraight(pruneSpurs(pieces, distance, w)).map(\.points)
        paths = paths.filter { $0.count >= 2 }
        guard !paths.isEmpty else { return [] }

        func unit(_ p: CGPoint) -> CGPoint {
            CGPoint(x: (p.x + 0.5 - origin.x) / side, y: (p.y + 0.5 - origin.y) / side)
        }

        // Strokes in pixels first, to see what ink they leave uncovered.
        // A line running through a solid area (a photo's hills joined to its frame, a person's
        // shoulders) isn't a line there: cut it out and leave the area to fill as a solid.
        let typical: CGFloat = {
            let all = paths.flatMap { $0.map { distance[$0.y * w + $0.x] } }.sorted()
            return all.isEmpty ? 1 : all[all.count / 2]
        }()
        var runs: [(points: [Point], head: Bool, tail: Bool)] = []
        for path in paths {
            // Only a long thick stretch is a solid area; a short one is a joint (a magnifier's
            // handle meeting its lens) and the line carries on through it.
            var thick = [Bool](repeating: false, count: path.count)
            var i = 0
            while i < path.count {
                guard distance[path[i].y * w + path[i].x] > typical * 2.2 else { i += 1; continue }
                var j = i
                while j < path.count, distance[path[j].y * w + path[j].x] > typical * 2.2 { j += 1 }
                if CGFloat(j - i) > typical * 3 { for k in i..<j { thick[k] = true } }
                i = j
            }
            var current: [Point] = [], head = true
            for (i, q) in path.enumerated() {
                if thick[i] {
                    if current.count >= 3 { runs.append((current, head, false)) }
                    current = []; head = false
                } else {
                    current.append(q)
                    if i == path.count - 1 { runs.append((current, head, true)) }
                }
            }
        }
        runs = runs.filter { $0.points.count >= 3 || ($0.head && $0.tail) }
        var pixelStrokes: [(points: [CGPoint], width: CGFloat)] = runs.compactMap { run in
            let path = run.points
            guard path.count >= 2 else { return nil }
            // The pen is as wide as the line usually is; spots much thicker than that (a
            // dropper's collar) are left for `blobs` to fill as their own detail.
            let thickness = path.map { distance[$0.y * w + $0.x] }.sorted()
            let maxDistance = thickness.isEmpty ? 1 : thickness[min(thickness.count - 1, thickness.count * 55 / 100)]
            let oriented = orient(path)
            let flipped = oriented.first != path.first
            var points = simplify(oriented.map { CGPoint(x: CGFloat($0.x), y: CGFloat($0.y)) }, epsilon: 0.8)
            // Only a line's own ends reach out to the edge of the ink; a cut end stops at the solid.
            extendEnds(&points, ink, distance, w, h, start: flipped ? run.tail : run.head, end: flipped ? run.head : run.tail)
            return (points, 2 * maxDistance + 5) // a little extra: the symbol's own shape clips it
        }
        widenToCover(&pixelStrokes, ink: ink, w: w, h: h)
        // How thick the symbol's lines usually are (half the pen, in pixels).
        let halves = pixelStrokes.map { ($0.width - 5) / 2 }.sorted()
        let line = halves.isEmpty ? 1 : halves[halves.count / 2]
        // A solid body (translate's filled bubble, a badge's disc with its sign cut out) has no
        // pen lines: what thinning finds inside it just runs round the cut-out. Its lines go, and
        // the body floods in whole, from where the pen meets it.
        let body = solidBodies(ink: ink, distance: distance, w: w, h: h, line: typical, side: side)
        func inBody(_ q: CGPoint) -> Bool {
            let x = Int(q.x.rounded()), y = Int(q.y.rounded())
            return x >= 0 && y >= 0 && x < w && y < h && body[y * w + x]
        }
        pixelStrokes = pixelStrokes.flatMap { stroke -> [(points: [CGPoint], width: CGFloat)] in
            guard stroke.points.contains(where: inBody) else { return [stroke] }
            // Keep only the stretches outside the body, sampled finely so a cut lands at its edge.
            var dense: [CGPoint] = [stroke.points[0]]
            for k in stroke.points.indices.dropFirst() {
                let a = stroke.points[k - 1], b = stroke.points[k]
                let steps = max(Int(hypot(b.x - a.x, b.y - a.y) / 2), 1)
                for i in 1...steps { let f = CGFloat(i) / CGFloat(steps); dense.append(CGPoint(x: a.x + (b.x - a.x) * f, y: a.y + (b.y - a.y) * f)) }
            }
            // Mostly inside: it's no line at all.
            if CGFloat(dense.filter(inBody).count) >= CGFloat(dense.count) * 0.6 { return [] }
            // A line running on into a body (translate's outline into its solid bubble) stops at
            // its edge; one passing through (a photo frame's edge under its hills) stays whole.
            var lo = 0, hi = dense.count - 1
            while lo < hi, inBody(dense[lo]) { lo += 1 }
            while hi > lo, inBody(dense[hi]) { hi -= 1 }
            let kept = Array(dense[lo...hi])
            guard length(kept) > typical * 2 else { return [] }
            return [(lo == 0 && hi == dense.count - 1 ? stroke.points : simplify(kept, epsilon: 0.8), stroke.width)]
        }
        let parts = pixelStrokes.map { Part(points: $0.points, width: $0.width, blob: false) }
            + blobs(ink, distance, w, h, covered: pixelStrokes.map { ($0.points, $0.width, false) }, line: line)

        // Each shape in turn, a little overlapped, each spreading along its lines from where it starts.
        var timed: [Part] = []
        var offset: CGFloat = 0
        for group in order(parts, ink: ink, distance: distance, line: line, w: w, h: h, side: side, name: name) {
            let drawn = spread(group, side: side)
            let duration = max(drawn.map(\.end).max() ?? 0, side * 0.06)
            let begin = offset
            timed += drawn.map { var p = $0; p.start += begin; p.end += begin; return p }
            offset = max(offset, begin + duration * 0.6)
        }
        fillLeftovers(&timed, ink: ink, distance: distance, w: w, h: h)
        timed = timed.filter { $0.points.count >= 2 }
        timeline?(timed, line)
        let owned = territories(timed, ink: ink, w: w, h: h)
        let total = max(timed.map(\.end).max() ?? 1, 0.0001)
        return timed.indices.map { k in
            let p = timed[k]
            var stroke = SymbolStroke(points: p.points.map(unit), width: p.width / side,
                                      start: p.start / total, end: max(p.end, p.start + 0.0001) / total)
            stroke.square = p.square
            if !p.region.isEmpty {
                // Floods from the point of the patch nearest where the pen meets it, far enough
                // to reach its farthest corner.
                let target = p.seed ?? p.points[0]
                let seed = p.level ? target : p.region.map { r in
                    CGPoint(x: min(max(target.x, r.minX + 1), r.maxX - 1), y: min(max(target.y, r.minY + 1), r.maxY - 1))
                }.min { hypot($0.x - target.x, $0.y - target.y) < hypot($1.x - target.x, $1.y - target.y) }!
                let reach = p.region.flatMap { r in
                    [CGPoint(x: r.minX, y: r.minY), CGPoint(x: r.maxX, y: r.minY), CGPoint(x: r.minX, y: r.maxY), CGPoint(x: r.maxX, y: r.maxY)]
                }.map { hypot($0.x - seed.x, $0.y - seed.y) }.max()!
                stroke.points = [unit(seed), unit(CGPoint(x: seed.x + 0.01, y: seed.y))]
                stroke.width = 2 * reach / side
                stroke.region = p.region.map { r in
                    CGRect(x: (r.minX - origin.x) / side, y: (r.minY - origin.y) / side, width: r.width / side, height: r.height / side)
                }
            }
            if p.region.isEmpty {
                stroke.territory = owned[k].map { r in
                    CGRect(x: (r.minX - origin.x) / side, y: (r.minY - origin.y) / side, width: r.width / side, height: r.height / side)
                }
            }
            stroke.measure()
            return stroke
        }
    }

    /// Hands every ink pixel (and the soft pixel round it) to the stroke whose line is nearest;
    /// a fill owns its own shape outright. Each stroke's share comes back as rectangles: runs
    /// along each row, a pixel wider each side so neighbors meet without a seam, with rows that
    /// match merged.
    static func territories(_ parts: [Part], ink: [Bool], w: Int, h: Int) -> [[CGRect]] {
        var owner = [Int](repeating: -1, count: w * h)
        var best = [CGFloat](repeating: .infinity, count: w * h)
        for (k, part) in parts.enumerated() {
            if !part.region.isEmpty {
                for r in part.region {
                    for y in max(0, Int(r.minY))..<min(h, Int(r.maxY)) {
                        for x in max(0, Int(r.minX))..<min(w, Int(r.maxX)) { owner[y * w + x] = k; best[y * w + x] = -1 }
                    }
                }
                continue
            }
            let reach = part.width / 2 + 2
            for i in part.points.indices {
                let a = part.points[i], b = part.points[min(i + 1, part.points.count - 1)]
                let x0 = max(0, Int(min(a.x, b.x) - reach)), x1 = min(w - 1, Int(max(a.x, b.x) + reach) + 1)
                let y0 = max(0, Int(min(a.y, b.y) - reach)), y1 = min(h - 1, Int(max(a.y, b.y) + reach) + 1)
                guard x0 <= x1, y0 <= y1 else { continue }
                let dx = b.x - a.x, dy = b.y - a.y, l2 = dx * dx + dy * dy
                for y in y0...y1 { for x in x0...x1 {
                    let px = CGFloat(x) + 0.5, py = CGFloat(y) + 0.5
                    let t = l2 > 0 ? min(max(((px - a.x) * dx + (py - a.y) * dy) / l2, 0), 1) : 0
                    let d = hypot(a.x + dx * t - px, a.y + dy * t - py)
                    let j = y * w + x
                    if d < best[j] { best[j] = d; owner[j] = k }
                } }
            }
        }
        var result = [[CGRect]](repeating: [], count: parts.count)
        // Runs per row, per owner; then runs identical to the row above extend it downward.
        var open: [Int: [(x0: Int, x1: Int, y0: Int)]] = [:]
        func close(_ k: Int, _ run: (x0: Int, x1: Int, y0: Int), _ y: Int) {
            result[k].append(CGRect(x: run.x0 - 1, y: run.y0, width: run.x1 - run.x0 + 3, height: y - run.y0))
        }
        for y in 0...h {
            var row: [Int: [(Int, Int)]] = [:]
            if y < h {
                var x = 0
                while x < w {
                    let k = owner[y * w + x]
                    guard k >= 0 else { x += 1; continue }
                    var e = x
                    while e + 1 < w, owner[y * w + e + 1] == k { e += 1 }
                    row[k, default: []].append((x, e))
                    x = e + 1
                }
            }
            var next: [Int: [(x0: Int, x1: Int, y0: Int)]] = [:]
            for (k, runs) in open {
                for run in runs {
                    if let i = row[k]?.firstIndex(where: { $0.0 == run.x0 && $0.1 == run.x1 }) {
                        next[k, default: []].append(run)
                        row[k]!.remove(at: i)
                    } else {
                        close(k, run, y)
                    }
                }
            }
            for (k, runs) in row { for (a, b) in runs { next[k, default: []].append((a, b, y)) } }
            open = next
        }
        return result
    }

    /// Widens each pen to cover all the ink nearer its line than any other, so a line is never
    /// drawn thinner than it is (leaving slivers along its edges and outer corners to pop in
    /// later). A pen grows by at most 70%, so a thick spot on a thin line (a dropper's collar)
    /// stays a detail of its own.
    static func widenToCover(_ strokes: inout [(points: [CGPoint], width: CGFloat)], ink: [Bool], w: Int, h: Int) {
        guard !strokes.isEmpty else { return }
        var reach = [CGFloat](repeating: 0, count: strokes.count)
        // Segment boxes, to skip far segments quickly.
        var segments: [(k: Int, a: CGPoint, b: CGPoint)] = []
        for (k, s) in strokes.enumerated() {
            for i in s.points.indices.dropFirst() { segments.append((k, s.points[i - 1], s.points[i])) }
            if s.points.count == 1 { segments.append((k, s.points[0], s.points[0])) }
        }
        for i in ink.indices where ink[i] {
            let px = CGFloat(i % w), py = CGFloat(i / w)
            var best = CGFloat.infinity, owner = -1
            for seg in segments {
                let dx = seg.b.x - seg.a.x, dy = seg.b.y - seg.a.y, l2 = dx * dx + dy * dy
                let t = l2 > 0 ? min(max(((px - seg.a.x) * dx + (py - seg.a.y) * dy) / l2, 0), 1) : 0
                let ex = seg.a.x + dx * t - px, ey = seg.a.y + dy * t - py
                let d = ex * ex + ey * ey
                if d < best { best = d; owner = seg.k }
            }
            guard owner >= 0 else { continue }
            let d = best.squareRoot()
            // Past the cap it's a thick detail, left for its own fill.
            if d <= strokes[owner].width * 0.5 * 1.7 { reach[owner] = max(reach[owner], d) }
        }
        for k in strokes.indices {
            strokes[k].width = min(max(strokes[k].width, 2 * reach[k] + 3), strokes[k].width * 1.7)
        }
    }

    /// Fills every bit of ink no stroke reaches (a sliver beside a line, the corner of a
    /// knocked-out letter, the soft edge of the shape), each as the pen passes nearest to it,
    /// so no half-drawn patch lingers and then pops in at the end.
    static func fillLeftovers(_ timed: inout [Part], ink: [Bool], distance: [CGFloat], w: Int, h: Int) {
        // A pixel wider than the ink, to take in the shape's soft edge.
        var grown = ink
        for i in ink.indices where ink[i] {
            let x = i % w, y = i / w
            for (dx, dy) in around {
                let nx = x + dx, ny = y + dy
                if nx >= 0, ny >= 0, nx < w, ny < h { grown[ny * w + nx] = true }
            }
        }
        for _ in 0..<2 {
            // A flooding fill covers its whole shape, whatever its pen says.
            let floods = timed.flatMap { part in
                part.region.map { r in ([CGPoint(x: r.minX, y: r.midY), CGPoint(x: r.maxX, y: r.midY)], r.height, true) }
            }
            let leftovers = blobs(grown, distance, w, h, covered: timed.map { ($0.points, $0.width, $0.square) } + floods,
                                  everything: true)
            if leftovers.isEmpty { return }
            let drawn = timed
            for var patch in leftovers {
                let c = CGPoint(x: (patch.points[0].x + patch.points.last!.x) / 2, y: (patch.points[0].y + patch.points.last!.y) / 2)
                // When the pen passes closest to it.
                var best: (d: CGFloat, t: CGFloat) = (.infinity, 0)
                for part in drawn {
                    let total = max(length(part.points), 0.0001)
                    var walked: CGFloat = 0
                    for k in part.points.indices.dropFirst() {
                        let a = part.points[k - 1], b = part.points[k]
                        let dx = b.x - a.x, dy = b.y - a.y, l = hypot(dx, dy)
                        let f = l > 0 ? min(max(((c.x - a.x) * dx + (c.y - a.y) * dy) / (l * l), 0), 1) : 0
                        let d = hypot(a.x + dx * f - c.x, a.y + dy * f - c.y)
                        if d < best.d { best = (d, part.start + (part.end - part.start) * (walked + l * f) / total) }
                        walked += l
                    }
                }
                patch.start = best.t
                patch.end = best.t + max(length(patch.points), 3)
                timed.append(patch)
            }
        }
    }

    // MARK: Distance and thinning

    /// Chamfer (3-4) distance from each ink pixel to the nearest background pixel, in pixels.
    static func distanceTransform(_ ink: [Bool], _ w: Int, _ h: Int) -> [CGFloat] {
        let big = 1 << 20
        var d = ink.map { $0 ? big : 0 }
        func at(_ x: Int, _ y: Int) -> Int { (x < 0 || y < 0 || x >= w || y >= h) ? 0 : d[y * w + x] }
        for y in 0..<h { for x in 0..<w where d[y * w + x] > 0 {
            d[y * w + x] = min(d[y * w + x], at(x - 1, y) + 3, at(x, y - 1) + 3, at(x - 1, y - 1) + 4, at(x + 1, y - 1) + 4)
        } }
        for y in stride(from: h - 1, through: 0, by: -1) { for x in stride(from: w - 1, through: 0, by: -1) where d[y * w + x] > 0 {
            d[y * w + x] = min(d[y * w + x], at(x + 1, y) + 3, at(x, y + 1) + 3, at(x + 1, y + 1) + 4, at(x - 1, y + 1) + 4)
        } }
        return d.map { CGFloat($0) / 3 }
    }

    /// Zhang–Suen thinning: peels the ink down to a one-pixel-wide centerline.
    static func thin(_ ink: [Bool], _ w: Int, _ h: Int) -> [Bool] {
        var img = ink
        func p(_ x: Int, _ y: Int) -> Int { (x < 0 || y < 0 || x >= w || y >= h) ? 0 : (img[y * w + x] ? 1 : 0) }
        var changed = true
        while changed {
            changed = false
            for pass in 0..<2 {
                var remove: [Int] = []
                for y in 0..<h { for x in 0..<w where img[y * w + x] {
                    // Neighbors clockwise from north: P2..P9.
                    let n = [p(x, y - 1), p(x + 1, y - 1), p(x + 1, y), p(x + 1, y + 1),
                             p(x, y + 1), p(x - 1, y + 1), p(x - 1, y), p(x - 1, y - 1)]
                    let b = n.reduce(0, +)
                    guard b >= 2 && b <= 6 else { continue }
                    var a = 0
                    for i in 0..<8 where n[i] == 0 && n[(i + 1) % 8] == 1 { a += 1 }
                    guard a == 1 else { continue }
                    if pass == 0 {
                        guard n[0] * n[2] * n[4] == 0, n[2] * n[4] * n[6] == 0 else { continue }
                    } else {
                        guard n[0] * n[2] * n[6] == 0, n[0] * n[4] * n[6] == 0 else { continue }
                    }
                    remove.append(y * w + x)
                } }
                if !remove.isEmpty { changed = true; for i in remove { img[i] = false } }
            }
        }
        return img
    }

    /// Thinning leaves little L-shaped steps where a line runs diagonally; each would look
    /// like a junction. A pixel whose neighbors stay connected without it is one of those steps.
    static func removeStairs(_ sk: inout [Bool], _ w: Int, _ h: Int) {
        func on(_ x: Int, _ y: Int) -> Bool { x >= 0 && y >= 0 && x < w && y < h && sk[y * w + x] }
        for y in 0..<h { for x in 0..<w where sk[y * w + x] {
            let ring = around.map { on(x + $0.0, y + $0.1) }
            let count = ring.filter { $0 }.count
            guard count >= 2 else { continue }
            // Count groups among the neighbors: ring neighbors touch the next one around, and
            // the corner pixels (odd index in `around` is an edge pixel) also bridge.
            var seen = [Bool](repeating: false, count: 8), groups = 0
            for i in 0..<8 where ring[i] && !seen[i] {
                groups += 1
                var stack = [i]; seen[i] = true
                while let j = stack.popLast() {
                    var links = [(j + 1) % 8, (j + 7) % 8]
                    if j % 2 == 1 { links += [(j + 2) % 8, (j + 6) % 8] } // edge neighbors touch the next edge neighbors
                    for k in links where ring[k] && !seen[k] { seen[k] = true; stack.append(k) }
                }
            }
            if groups == 1 && count <= 3 { sk[y * w + x] = false }
        } }
    }

    // MARK: Skeleton to pieces

    /// A run of skeleton between two ends or junctions. `a` and `b` name the junction (or end)
    /// at each side, so pieces meeting at the same junction can be found; nil means a loop.
    struct Piece { var points: [Point]; var a: Int?; var b: Int? }

    static let around = [(-1, -1), (0, -1), (1, -1), (1, 0), (1, 1), (0, 1), (-1, 1), (-1, 0)]

    /// Splits the skeleton into pieces running between ends and junctions (plus closed loops).
    static func trace(_ sk: inout [Bool], _ w: Int, _ h: Int) -> [Piece] {
        func on(_ q: Point) -> Bool { q.x >= 0 && q.y >= 0 && q.x < w && q.y < h && sk[q.y * w + q.x] }
        func neighbors(_ q: Point) -> [Point] {
            around.map { Point(x: q.x + $0.0, y: q.y + $0.1) }.filter(on)
        }
        var degree = [Int](repeating: 0, count: w * h)
        for y in 0..<h { for x in 0..<w where sk[y * w + x] { degree[y * w + x] = neighbors(Point(x: x, y: y)).count } }
        func isNode(_ q: Point) -> Bool { degree[q.y * w + q.x] != 2 }
        // Junction pixels that touch are one junction.
        var cluster = [Int](repeating: -1, count: w * h)
        for y in 0..<h { for x in 0..<w where sk[y * w + x] && degree[y * w + x] != 2 && cluster[y * w + x] < 0 {
            let id = y * w + x
            var stack = [Point(x: x, y: y)]; cluster[id] = id
            while let q = stack.popLast() {
                for n in neighbors(q) where degree[n.y * w + n.x] >= 3 && degree[q.y * w + q.x] >= 3 && cluster[n.y * w + n.x] < 0 {
                    cluster[n.y * w + n.x] = id; stack.append(n)
                }
            }
        } }
        func clusterOf(_ q: Point) -> Int? { let c = cluster[q.y * w + q.x]; return c >= 0 ? c : nil }

        var used = Set<[Int]>() // edges already walked, as pixel-index pairs
        func edgeKey(_ a: Point, _ b: Point) -> [Int] { let i = a.y * w + a.x, j = b.y * w + b.x; return [min(i, j), max(i, j)] }
        var pieces: [Piece] = []

        func walk(from start: Point, to first: Point) -> [Point] {
            var path = [start, first]
            used.insert(edgeKey(start, first))
            var prev = start, cur = first
            while !isNode(cur) {
                let next = neighbors(cur).filter { $0 != prev && !used.contains(edgeKey(cur, $0)) }
                    // Prefer stepping straight onto a junction, then the farthest pixel (skips staircases).
                    .max { a, b in
                        let ka = (isNode(a) ? 10 : 0) + abs(a.x - prev.x) + abs(a.y - prev.y)
                        let kb = (isNode(b) ? 10 : 0) + abs(b.x - prev.x) + abs(b.y - prev.y)
                        return ka < kb
                    }
                guard let next else { break }
                used.insert(edgeKey(cur, next))
                // Close off the edges cur shares with its other neighbors, so staircases aren't walked twice.
                for other in neighbors(cur) where other != next && other != prev && !isNode(other) {
                    if neighbors(other).contains(next) { used.insert(edgeKey(cur, other)) }
                }
                prev = cur; cur = next
                path.append(cur)
            }
            return path
        }

        for y in 0..<h { for x in 0..<w where sk[y * w + x] {
            let q = Point(x: x, y: y)
            guard isNode(q) else { continue }
            for n in neighbors(q) where !used.contains(edgeKey(q, n)) {
                let path = walk(from: q, to: n)
                let a = clusterOf(path.first!), b = clusterOf(path.last!)
                // Links inside one junction aren't strokes.
                if a != nil && a == b && path.count <= 4 { continue }
                if path.count >= 2 { pieces.append(Piece(points: path, a: a, b: b)) }
            }
        } }
        // Closed loops have no ends or junctions: start each at its topmost pixel.
        for y in 0..<h { for x in 0..<w where sk[y * w + x] {
            let q = Point(x: x, y: y)
            guard let n = neighbors(q).first(where: { !used.contains(edgeKey(q, $0)) }) else { continue }
            var path = walk(from: q, to: n)
            // walk() stops only at nodes; on a loop it comes back around to the start.
            if let back = path.lastIndex(of: q), back > 0 { path = Array(path[...back]) }
            if path.count >= 3 { pieces.append(Piece(points: path, a: nil, b: nil)) }
        } }
        return pieces
    }

    /// Removes the short side branches that thinning grows into corners and line ends.
    static func pruneSpurs(_ pieces: [Piece], _ distance: [CGFloat], _ w: Int) -> [Piece] {
        var pieces = pieces
        for _ in 0..<2 {
            var count: [Int: Int] = [:]
            for p in pieces { if let a = p.a { count[a, default: 0] += 1 }; if let b = p.b { count[b, default: 0] += 1 } }
            pieces = pieces.filter { p in
                guard let a = p.a, let b = p.b, a != b else { return true }
                let aEnd = count[a] == 1, bEnd = count[b] == 1
                guard aEnd != bEnd else { return true } // isolated pieces and junction-to-junction stay
                let junction = aEnd ? p.points.last! : p.points.first!
                let reach = distance[junction.y * w + junction.x] * 1.6 + 2
                return CGFloat(p.points.count) > reach
            }
        }
        return pieces
    }

    /// Joins pieces that meet at a junction and carry on in nearly the same direction, so a line
    /// crossing another is drawn as one stroke, and pieces split by a pruned spur rejoin.
    static func joinStraight(_ pieces: [Piece]) -> [Piece] {
        var pieces = pieces
        func direction(_ p: [Point], atStart: Bool) -> (CGFloat, CGFloat) {
            // Heading away from the joint, over a few pixels to smooth out pixel steps.
            let k = min(8, p.count - 1)
            let a = atStart ? p[0] : p[p.count - 1], b = atStart ? p[k] : p[p.count - 1 - k]
            let dx = CGFloat(b.x - a.x), dy = CGFloat(b.y - a.y), l = max(hypot(dx, dy), 0.001)
            return (dx / l, dy / l)
        }
        var merged = true
        while merged {
            merged = false
            var ends: [Int: [(Int, Bool)]] = [:]
            for (i, p) in pieces.enumerated() where !(p.a != nil && p.a == p.b) {
                if let a = p.a { ends[a, default: []].append((i, true)) }
                if let b = p.b { ends[b, default: []].append((i, false)) }
            }
            var best: (CGFloat, Int, Bool, Int, Bool)?
            for (_, list) in ends where list.count >= 2 {
                for m in 0..<list.count { for n in (m + 1)..<list.count where list[m].0 != list[n].0 {
                    let (i, si) = list[m], (j, sj) = list[n]
                    let a = direction(pieces[i].points, atStart: si), b = direction(pieces[j].points, atStart: sj)
                    let straightness = -(a.0 * b.0 + a.1 * b.1) // 1 when they head in opposite ways (a straight line)
                    // Two pieces meeting with nothing else there are always one line.
                    let threshold: CGFloat = list.count == 2 ? -2 : 0.72
                    if straightness > threshold, straightness > (best?.0 ?? -3) { best = (straightness, i, si, j, sj) }
                } }
            }
            if let (_, i, si, j, sj) = best {
                let pi = pieces[i], pj = pieces[j]
                let a = si ? Array(pi.points.reversed()) : pi.points // ends at the joint
                let b = sj ? pj.points : Array(pj.points.reversed()) // starts at the joint
                let joined = Piece(points: a + b, a: si ? pi.b : pi.a, b: sj ? pj.b : pj.a)
                pieces = pieces.enumerated().filter { $0.offset != i && $0.offset != j }.map(\.element) + [joined]
                merged = true
            }
        }
        return pieces
    }

    /// Thinning stops short of a line's tip by about half its width. Push each open end out
    /// along its heading to where the ink ends, so the round pen cap reaches the tip.
    static func extendEnds(_ points: inout [CGPoint], _ ink: [Bool], _ distance: [CGFloat], _ w: Int, _ h: Int,
                           start: Bool = true, end: Bool = true) {
        guard points.count >= 2, points.first != points.last else { return }
        func inked(_ p: CGPoint) -> Bool {
            let x = Int(p.x.rounded()), y = Int(p.y.rounded())
            return x >= 0 && y >= 0 && x < w && y < h && ink[y * w + x]
        }
        func push(_ end: CGPoint, from inner: CGPoint) -> CGPoint {
            let dx = end.x - inner.x, dy = end.y - inner.y, l = hypot(dx, dy)
            guard l > 0.001 else { return end }
            let ux = dx / l, uy = dy / l
            let x = Int(end.x), y = Int(end.y)
            let reach = (x >= 0 && y >= 0 && x < w && y < h) ? distance[y * w + x] : 0
            var p = end, step: CGFloat = 0
            // Stop half a pen width short of the edge: the round cap covers the rest.
            while step < reach * 2, inked(CGPoint(x: p.x + ux * (reach * 0.6 + 1), y: p.y + uy * (reach * 0.6 + 1))) {
                p = CGPoint(x: p.x + ux, y: p.y + uy); step += 1
            }
            return p
        }
        if start { points[0] = push(points[0], from: points[1]) }
        let n = points.count
        if end { points[n - 1] = push(points[n - 1], from: points[n - 2]) }
    }

    /// Solid dots and blobs (a gauge's dots, a face's eyes, a dropper's bulb) thin down to almost
    /// nothing, so no stroke covers them. Each patch of ink the strokes miss gets its own short
    /// stroke along its long axis, wide enough to fill it.
    /// With `everything`, every leftover speck counts, however small: nothing may be left
    /// unfilled to pop in when the real symbol takes over.
    static func blobs(_ ink: [Bool], _ distance: [CGFloat], _ w: Int, _ h: Int,
                      covered strokes: [(points: [CGPoint], width: CGFloat, square: Bool)],
                      everything: Bool = false, line: CGFloat = 0) -> [Part] {
        var uncovered = ink
        for (points, width, square) in strokes {
            let r = width / 2, r2 = r * r
            for k in points.indices {
                let a = points[k], b = points[min(k + 1, points.count - 1)]
                let x0 = max(0, Int(min(a.x, b.x) - r)), x1 = min(w - 1, Int(max(a.x, b.x) + r) + 1)
                let y0 = max(0, Int(min(a.y, b.y) - r)), y1 = min(h - 1, Int(max(a.y, b.y) + r) + 1)
                guard x0 <= x1, y0 <= y1 else { continue }
                let dx = b.x - a.x, dy = b.y - a.y, l2 = max(dx * dx + dy * dy, 0.0001)
                for y in y0...y1 { for x in x0...x1 where uncovered[y * w + x] {
                    let px = CGFloat(x), py = CGFloat(y)
                    let along = ((px - a.x) * dx + (py - a.y) * dy) / l2
                    // A square-ended fill covers nothing past its ends.
                    if square && (along < -0.001 || along > 1.001) { continue }
                    let t = min(max(along, 0), 1)
                    let ex = a.x + t * dx - px, ey = a.y + t * dy - py
                    if ex * ex + ey * ey <= r2 { uncovered[y * w + x] = false }
                } }
            }
        }
        var result: [Part] = []
        var seen = [Bool](repeating: false, count: w * h)
        for start in uncovered.indices where uncovered[start] && !seen[start] {
            var stack = [start], pixels: [Int] = []
            seen[start] = true
            while let i = stack.popLast() {
                pixels.append(i)
                let x = i % w, y = i / w
                for (dx, dy) in around {
                    let nx = x + dx, ny = y + dy
                    guard nx >= 0, ny >= 0, nx < w, ny < h else { continue }
                    let j = ny * w + nx
                    if uncovered[j] && !seen[j] { seen[j] = true; stack.append(j) }
                }
            }
            // Slivers along a stroke's edge are filled when the real symbol takes over.
            var thickness = pixels.map { distance[$0] }.max() ?? 0
            if everything { thickness = max(thickness, 1) } else { guard pixels.count >= 16, thickness >= 2.5 else { continue } }
            let region = everything ? [] : outline(of: pixels, w)
            // The patch's long axis, from its spread (principal axis).
            let n = CGFloat(pixels.count)
            let cx = pixels.reduce(0) { $0 + CGFloat($1 % w) } / n, cy = pixels.reduce(0) { $0 + CGFloat($1 / w) } / n
            var sxx: CGFloat = 0, syy: CGFloat = 0, sxy: CGFloat = 0
            for i in pixels { let dx = CGFloat(i % w) - cx, dy = CGFloat(i / w) - cy; sxx += dx * dx; syy += dy * dy; sxy += dx * dy }
            var angle = 0.5 * atan2(2 * sxy, sxx - syy)
            // Square-ish patches (a battery's charge) have no clear long axis: sweep them left to
            // right. Nearly level or upright ones are squared up, so the fill's edge stays straight.
            let spreadDifference = sqrt((sxx - syy) * (sxx - syy) + 4 * sxy * sxy)
            let major = (sxx + syy + spreadDifference) / 2, minor = max((sxx + syy - spreadDifference) / 2, 0.0001)
            if major / minor < 2.2 { angle = 0 }
            // A big fill (a photo's mountains) comes down from the top in one level sweep, so it's
            // never half drawn along a slanted edge.
            let bigFill = line > 0 && pixels.count > w * h / 80 && thickness > line * 1.8
            if bigFill { angle = .pi / 2 }
            for snap in [0, CGFloat.pi / 2, -CGFloat.pi / 2, CGFloat.pi, -CGFloat.pi] where abs(angle - snap) < 0.26 { angle = snap }
            let ux = cos(angle), uy = sin(angle)
            var lo = CGFloat.infinity, hi = -CGFloat.infinity
            for i in pixels { let t = (CGFloat(i % w) - cx) * ux + (CGFloat(i / w) - cy) * uy; lo = min(lo, t); hi = max(hi, t) }
            let half = thickness + 1
            // A long patch is swept end to end with a square-ended pen, like a fill wiping in.
            var a = CGPoint(x: cx + ux * (lo - 1), y: cy + uy * (lo - 1))
            var b = CGPoint(x: cx + ux * (hi + 1), y: cy + uy * (hi + 1))
            var width = 2 * thickness + 3
            var square = true
            // Only a patch that fills its round outline is a dot; a wide one (a photo's hills)
            // would pop in whole, so it's swept.
            let farthest = pixels.map { hypot(CGFloat($0 % w) - cx, CGFloat($0 / w) - cy) }.max() ?? thickness
            if hi - lo <= half * 2, n >= .pi * farthest * farthest * 0.45 {
                square = false
                // Round enough to be a dot: one pen touch wide enough to reach its farthest pixel.
                a = CGPoint(x: cx - 0.01, y: cy); b = CGPoint(x: cx + 0.01, y: cy)
                let reach = pixels.map { hypot(CGFloat($0 % w) - cx, CGFloat($0 / w) - cy) }.max() ?? thickness
                width = 2 * reach + 3
                if reach > 6 {
                    // A bigger disc (a badge, a head, a dropper's bulb) fills like a clock hand
                    // sweeping round from the top, never popping in or wiping with a hard edge.
                    let r = (reach + 2) / 2
                    let ring = (0...40).map { i -> CGPoint in
                        let t = -CGFloat.pi / 2 + CGFloat(i) / 40 * 2 * .pi
                        return CGPoint(x: cx + cos(t) * r, y: cy + sin(t) * r)
                    }
                    let inside = pixels.min { hypot(CGFloat($0 % w) - cx, CGFloat($0 / w) - cy) < hypot(CGFloat($1 % w) - cx, CGFloat($1 / w) - cy) }!
                    result.append(Part(points: ring, width: 2 * r + 2, blob: true, square: true,
                                       anchor: CGPoint(x: inside % w, y: inside / w), region: region))
                    continue
                }
            }
            if (a.y + a.x * 0.6) > (b.y + b.x * 0.6) { swap(&a, &b) }
            if square {
                // As wide as the patch reaches across its axis, so the square ends cover it.
                var reach: CGFloat = 0
                for i in pixels { reach = max(reach, abs((CGFloat(i % w) - cx) * -uy + (CGFloat(i / w) - cy) * ux)) }
                width = 2 * reach + 3
                // A rounded lump (a dropper's bulb, a note's head) fills like a clock hand
                // sweeping round from where the line meets it, not with a straight wiping edge.
                let along = hi - lo, across = 2 * reach
                if line > 0, !bigFill, min(along, across) > 12, along < across * 1.8, n > along * across * 0.55 {
                    let r = (farthest + 2) / 2
                    let ring = (0...40).map { i -> CGPoint in
                        let t = -CGFloat.pi / 2 + CGFloat(i) / 40 * 2 * .pi
                        return CGPoint(x: cx + cos(t) * r, y: cy + sin(t) * r)
                    }
                    let inside = pixels.min { hypot(CGFloat($0 % w) - cx, CGFloat($0 / w) - cy) < hypot(CGFloat($1 % w) - cx, CGFloat($1 / w) - cy) }!
                    result.append(Part(points: ring, width: 2 * r + 2, blob: true, square: true,
                                       anchor: CGPoint(x: inside % w, y: inside / w), region: region))
                    continue
                }
            }
            let inside = pixels.min { hypot(CGFloat($0 % w) - cx, CGFloat($0 / w) - cy) < hypot(CGFloat($1 % w) - cx, CGFloat($1 / w) - cy) }!
            result.append(Part(points: [a, b], width: width, blob: true, square: square,
                               anchor: CGPoint(x: inside % w, y: inside / w), region: square ? region : []))
        }
        return result
    }

    /// Where the ink is a solid body rather than lines: everywhere a disc much wider than the
    /// usual line fits, grown back to the ink it came from (a morphological opening), kept only
    /// where it makes up a good-sized area, not a thick corner or joint.
    static func solidBodies(ink: [Bool], distance: [CGFloat], w: Int, h: Int, line: CGFloat, side: CGFloat) -> [Bool] {
        var body = [Bool](repeating: false, count: w * h)
        let core = line * 1.6
        guard line > 0 else { return body }
        for i in ink.indices where distance[i] >= core {
            let r = distance[i], cx = i % w, cy = i / w, ri = Int(r)
            for y in max(0, cy - ri)...min(h - 1, cy + ri) {
                for x in max(0, cx - ri)...min(w - 1, cx + ri) {
                    let dx = CGFloat(x - cx), dy = CGFloat(y - cy)
                    if dx * dx + dy * dy <= r * r, ink[y * w + x] { body[y * w + x] = true }
                }
            }
        }
        // Grown out over the ink around it (a badge's rim), so pieces a cut-out splits apart
        // (the halves of a disc either side of its arrow) join up again.
        func components(_ mask: [Bool]) -> [[Int]] {
            var seen = [Bool](repeating: false, count: w * h), result: [[Int]] = []
            for start in mask.indices where mask[start] && !seen[start] {
                var stack = [start], pixels: [Int] = []
                seen[start] = true
                while let i = stack.popLast() {
                    pixels.append(i)
                    let x = i % w, y = i / w
                    for (dx, dy) in around {
                        let nx = x + dx, ny = y + dy
                        guard nx >= 0, ny >= 0, nx < w, ny < h else { continue }
                        let j = ny * w + nx
                        if mask[j] && !seen[j] { seen[j] = true; stack.append(j) }
                    }
                }
                result.append(pixels)
            }
            return result
        }
        var grown = [Bool](repeating: false, count: w * h)
        for piece in components(body) where CGFloat(piece.count) >= side * side * 0.003 {
            var frontier = piece
            for i in piece { grown[i] = true }
            for _ in 0..<Int(line * 2) {
                var next: [Int] = []
                for i in frontier {
                    let x = i % w, y = i / w
                    for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                        let nx = x + dx, ny = y + dy
                        guard nx >= 0, ny >= 0, nx < w, ny < h else { continue }
                        let j = ny * w + nx
                        if ink[j], !grown[j] { grown[j] = true; next.append(j) }
                    }
                }
                frontier = next
            }
        }
        // Kept only if it's sizable and holds a cut-out: blank space it closes in all round (a
        // sign knocked out of it). A thick area without one (a photo's hills) stays a fill
        // between the lines it touches.
        var keep = [Bool](repeating: false, count: w * h)
        for piece in components(grown) {
            let solid = piece.filter { body[$0] }.count
            guard CGFloat(solid) >= side * side * 0.012 else { continue }
            let xs = piece.map { $0 % w }, ys = piece.map { $0 / w }
            let x0 = xs.min()!, x1 = xs.max()!, y0 = ys.min()!, y1 = ys.max()!
            let bw = x1 - x0 + 1, bh = y1 - y0 + 1
            var open = [Bool](repeating: false, count: bw * bh)
            var queue: [Int] = []
            for x in 0..<bw { queue += [x, (bh - 1) * bw + x] }
            for y in 0..<bh { queue += [y * bw, y * bw + bw - 1] }
            while let k = queue.popLast() {
                guard !open[k], !ink[(y0 + k / bw) * w + x0 + k % bw] else { continue }
                open[k] = true
                let x = k % bw, y = k / bw
                if x > 0 { queue.append(k - 1) }
                if x < bw - 1 { queue.append(k + 1) }
                if y > 0 { queue.append(k - bw) }
                if y < bh - 1 { queue.append(k + bw) }
            }
            let holes = (0..<(bw * bh)).filter { k in !open[k] && !ink[(y0 + k / bw) * w + x0 + k % bw] }.count
            // Or it's a piece on its own (a badge's disc, whose sign may open out at its edge),
            // not a thick part of something bigger.
            var reached = Set([piece[0]]), stack = [piece[0]]
            while let i = stack.popLast(), reached.count <= piece.count * 2 {
                let x = i % w, y = i / w
                for (dx, dy) in around {
                    let nx = x + dx, ny = y + dy
                    guard nx >= 0, ny >= 0, nx < w, ny < h else { continue }
                    let j = ny * w + nx
                    if ink[j], !reached.contains(j) { reached.insert(j); stack.append(j) }
                }
            }
            let alone = CGFloat(piece.count) >= CGFloat(reached.count) * 0.85
            guard CGFloat(holes) >= line * line * 3 || alone else { continue }
            for i in piece { keep[i] = true }
        }
        return keep
    }

    /// A patch of pixels as a few rectangles: rows taken three at a time, each run across them
    /// one rectangle, a pixel wider each side. Bands meet edge to edge, never overlapping. (The
    /// symbol's own shape trims the extra.)
    static func outline(of pixels: [Int], _ w: Int) -> [CGRect] {
        var rows: [Int: [Int]] = [:]
        for i in pixels { rows[i / w / 3, default: []].append(i % w) }
        var result: [CGRect] = []
        for band in rows.keys.sorted() {
            let xs = Set(rows[band]!).sorted()
            var runStart = xs[0], last = xs[0]
            for x in xs.dropFirst() + [Int.max] {
                // Runs a pixel or two apart are one run (their widened edges would overlap).
                if x <= last + 3 { last = x; continue }
                result.append(CGRect(x: runStart - 1, y: band * 3, width: last - runStart + 3, height: 3))
                runStart = x; last = x
            }
        }
        return result
    }

    // MARK: Direction, order and timing

    /// Open strokes start at the end a hand would start from (top, then left); loops start at
    /// their top and run clockwise.
    static func orient(_ p: [Point]) -> [Point] {
        guard let a = p.first, let b = p.last else { return p }
        let closed = a == b || (abs(a.x - b.x) <= 1 && abs(a.y - b.y) <= 1 && p.count > 8)
        if closed {
            var ring = a == b ? Array(p.dropLast()) : p
            // Clockwise on screen (y down) means a positive shoelace sum.
            var area = 0
            for i in ring.indices { let u = ring[i], v = ring[(i + 1) % ring.count]; area += u.x * v.y - v.x * u.y }
            if area < 0 { ring.reverse() }
            let top = ring.indices.min { (ring[$0].y, ring[$0].x) < (ring[$1].y, ring[$1].x) } ?? 0
            let rotated = Array(ring[top...] + ring[..<top])
            return rotated + [rotated[0]]
        }
        let score = { (q: Point) in Double(q.y) + Double(q.x) * 0.6 }
        return score(a) <= score(b) ? p : p.reversed()
    }

    /// A stroke in pixels, before it's ordered. Blobs are the filled patches (arrowheads, dots).
    struct Part {
        var points: [CGPoint]
        var width: CGFloat
        var blob: Bool
        var square = false
        /// For a fill: a pixel inside it, which says which shape it belongs to.
        var anchor: CGPoint?
        /// For a fill that floods in: its shape, in pixels, and where the pen meets it.
        var region: [CGRect] = []
        var seed: CGPoint?
        /// Floods in as a level rising from below (a landscape filling up) rather than from a point.
        var level = false
        /// When it draws, in pixels of pen travel from the start of the drawing.
        var start: CGFloat = 0
        var end: CGFloat = 0
    }

    /// Orders the strokes the way the symbol is built up, one connected shape at a time:
    /// 1. Layers stacked behind the main shape (the lines above a photo stack), back to front,
    ///    so the stack seems to push forward toward the viewer.
    /// 2. The main shape (the frame, the page, the screen), and the other pieces outside it.
    /// 3. What sits inside the main shape (the note on a TV, the lines on a page).
    /// 4. A slash across the symbol, then a badge in its corner, last.
    /// Inside a shape: big strokes first, then the rest in reading order, and each arrowhead or
    /// dot right after the line it sits on, which is drawn toward it.
    static func order(_ parts: [Part], ink: [Bool], distance: [CGFloat], line: CGFloat,
                      w: Int, h: Int, side: CGFloat, name: String) -> [[Part]] {
        guard parts.count > 1 else { return [parts] }

        // Connected pieces of ink, each with its bounding box.
        var label = [Int](repeating: -1, count: w * h)
        var boxes: [CGRect] = []
        var counts: [Int] = []
        var thickest: [CGFloat] = []
        for start in ink.indices where ink[start] && label[start] < 0 {
            let id = boxes.count
            var stack = [start]
            label[start] = id
            var x0 = w, x1 = 0, y0 = h, y1 = 0, count = 0
            var deepest: CGFloat = 0
            while let i = stack.popLast() {
                count += 1
                deepest = max(deepest, distance[i])
                let x = i % w, y = i / w
                x0 = min(x0, x); x1 = max(x1, x); y0 = min(y0, y); y1 = max(y1, y)
                for (dx, dy) in around {
                    let nx = x + dx, ny = y + dy
                    guard nx >= 0, ny >= 0, nx < w, ny < h else { continue }
                    let j = ny * w + nx
                    if ink[j] && label[j] < 0 { label[j] = id; stack.append(j) }
                }
            }
            boxes.append(CGRect(x: x0, y: y0, width: x1 - x0 + 1, height: y1 - y0 + 1))
            counts.append(count)
            thickest.append(deepest)
        }
        // Each stroke belongs to the piece most of its points sit on.
        func pieceOf(_ part: Part) -> Int {
            if let a = part.anchor, label[Int(a.y) * w + Int(a.x)] >= 0 { return label[Int(a.y) * w + Int(a.x)] }
            var votes: [Int: Int] = [:]
            var samples = part.points
            for k in part.points.indices.dropLast() {
                let a = part.points[k], b = part.points[k + 1]
                samples.append(CGPoint(x: (a.x + b.x) / 2, y: (a.y + b.y) / 2))
            }
            for p in samples {
                let x = Int(p.x.rounded()), y = Int(p.y.rounded())
                guard x >= 0, y >= 0, x < w, y < h else { continue }
                if label[y * w + x] >= 0 { votes[label[y * w + x], default: 0] += 1 }
            }
            return votes.max { ($0.value, -$0.key) < ($1.value, -$1.key) }?.key ?? -1
        }
        // The slash across a ".slash" symbol. It's thicker than the rest, so it comes out in
        // pieces (a line here, a filled patch there): everything along that one diagonal is
        // joined back into a single stroke, drawn top-left to bottom-right, in a piece of its own.
        var parts = parts
        let slashID = -2
        var slashPart: Int?
        if name.contains("slash") {
            func straight(_ p: Part) -> (a: CGPoint, b: CGPoint, chord: CGFloat)? {
                guard let a = p.points.first, let b = p.points.last else { return nil }
                var length: CGFloat = 0
                for k in p.points.indices.dropFirst() {
                    length += hypot(p.points[k].x - p.points[k - 1].x, p.points[k].y - p.points[k - 1].y)
                }
                let chord = hypot(b.x - a.x, b.y - a.y)
                guard chord >= length * 0.95 else { return nil }
                return (a, b, chord)
            }
            let diagonal = parts.indices.compactMap { i -> (Int, CGPoint, CGPoint, CGFloat)? in
                guard let (a, b, chord) = straight(parts[i]), chord > side * 0.2,
                      abs(b.x - a.x) > chord * 0.4, abs(b.y - a.y) > chord * 0.4 else { return nil }
                return (i, a, b, chord)
            }
            if let (_, a, b, chord) = diagonal.max(by: { $0.3 < $1.3 }) {
                let ux = (b.x - a.x) / chord, uy = (b.y - a.y) / chord
                func off(_ q: CGPoint) -> CGFloat { abs((q.x - a.x) * uy - (q.y - a.y) * ux) }
                func along(_ q: CGPoint) -> CGFloat { (q.x - a.x) * ux + (q.y - a.y) * uy }
                let members = parts.indices.filter { i in
                    if parts[i].blob {
                        // A filled piece of the slash: its middle sits on the slash line.
                        let c = CGPoint(x: (parts[i].points[0].x + parts[i].points.last!.x) / 2,
                                        y: (parts[i].points[0].y + parts[i].points.last!.y) / 2)
                        return off(c) < side * 0.035 && (parts[i].anchor.map { off($0) < side * 0.05 } ?? true)
                    }
                    guard straight(parts[i]) != nil else { return false }
                    return parts[i].points.allSatisfy { off($0) < side * 0.035 }
                }
                let ts = members.filter { !parts[$0].blob }.flatMap { parts[$0].points.map(along) }
                    + members.filter { parts[$0].blob }.flatMap { i -> [CGFloat] in
                        // A fill reaches half its pen width either side of its middle.
                        let c = CGPoint(x: (parts[i].points[0].x + parts[i].points.last!.x) / 2,
                                        y: (parts[i].points[0].y + parts[i].points.last!.y) / 2)
                        let reach = max(length(parts[i].points), parts[i].width) / 2
                        return [along(c) - reach * 0.7, along(c) + reach * 0.7]
                    }
                if let lo = ts.min(), let hi = ts.max(), hi - lo > side * 0.6 {
                    var ends = [CGPoint(x: a.x + ux * lo, y: a.y + uy * lo), CGPoint(x: a.x + ux * hi, y: a.y + uy * hi)]
                    if ends[0].y + ends[0].x * 0.6 > ends[1].y + ends[1].x * 0.6 { ends.reverse() }
                    let width = members.filter { !parts[$0].blob }.map { parts[$0].width }.max() ?? side * 0.05
                    parts = parts.indices.filter { !members.contains($0) }.map { parts[$0] }
                    parts.append(Part(points: ends, width: width, blob: false))
                    slashPart = parts.count - 1
                }
            }
        }
        var groups: [Int: [Int]] = [:]
        for i in parts.indices { groups[i == slashPart ? slashID : pieceOf(parts[i]), default: []].append(i) }
        func box(of points: [CGPoint]) -> CGRect {
            let xs = points.map(\.x), ys = points.map(\.y)
            return CGRect(x: xs.min()!, y: ys.min()!, width: xs.max()! - xs.min()!, height: ys.max()! - ys.min()!)
        }
        func groupBox(_ g: Int) -> CGRect {
            g >= 0 ? boxes[g] : groups[g]!.map { box(of: parts[$0].points) }.reduce(CGRect.null) { $0.union($1) }
        }
        var solid = Set<Int>()
        // A solid shape (a battery's charge, a filled badge) isn't drawn with a pen: it sweeps in
        // as one fill.
        // Solid means most of its outline (holes filled in: a knocked-out letter, a plus) is ink,
        // and that outline fills a good part of its box (a note's stem and head don't).
        func outlineArea(_ g: Int) -> Int {
            let b = boxes[g]
            let x0 = Int(b.minX), y0 = Int(b.minY), bw = Int(b.width), bh = Int(b.height)
            var outside = [Bool](repeating: false, count: bw * bh)
            var stack: [Int] = []
            for x in 0..<bw { stack += [x, (bh - 1) * bw + x] }
            for y in 0..<bh { stack += [y * bw, y * bw + bw - 1] }
            while let i = stack.popLast() {
                guard !outside[i], label[(y0 + i / bw) * w + x0 + i % bw] != g else { continue }
                outside[i] = true
                let x = i % bw, y = i / bw
                if x > 0 { stack.append(i - 1) }
                if x < bw - 1 { stack.append(i + 1) }
                if y > 0 { stack.append(i - bw) }
                if y < bh - 1 { stack.append(i + bw) }
            }
            return outside.filter { !$0 }.count
        }
        var backFills = Set<Int>()
        for (g, members) in groups where g >= 0 {
            let b = boxes[g]
            // Its ink gets clearly thicker than a line somewhere: a body of fill, not an outline.
            guard min(b.width, b.height) > side * 0.18, thickest[g] > line * 1.8 else { continue }
            let area = CGFloat(outlineArea(g))
            guard CGFloat(counts[g]) > area * 0.63, area > b.width * b.height * 0.5 else { continue }
            // A solid board with an outlined page in front of it (doc.on.clipboard): the board
            // fills first, top down, as a layer behind, then the page draws over it.
            let lines = members.filter { !parts[$0].blob && parts[$0].width <= line * 2.6 + 6 }
            let linesBox = lines.map { box(of: parts[$0].points) }.reduce(CGRect.null) { $0.union($1) }
            if !name.hasPrefix("battery"), lines.map({ length(parts[$0].points) }).reduce(0, +) > side * 0.8,
               linesBox.width < b.width * 0.85 || linesBox.height < b.height * 0.85 {
                let fills = members.filter { parts[$0].blob }
                // The board is one fill, flooding down from its top as a single front.
                var region: [CGRect] = []
                var top = CGFloat.infinity, bottom = -CGFloat.infinity, left = CGFloat.infinity, right = -CGFloat.infinity
                for i in fills {
                    let p = parts[i]
                    let a = p.points[0], c = p.points.last!
                    let dx = c.x - a.x, dy = c.y - a.y, l = max(hypot(dx, dy), 0.001)
                    let nx = -dy / l * p.width / 2, ny = dx / l * p.width / 2
                    let xs = [a.x + nx, a.x - nx, c.x + nx, c.x - nx], ys = [a.y + ny, a.y - ny, c.y + ny, c.y - ny]
                    top = min(top, ys.min()!); bottom = max(bottom, ys.max()!)
                    left = min(left, xs.min()!); right = max(right, xs.max()!)
                    region += p.region
                }
                if let first = fills.first {
                    let mid = (left + right) / 2
                    var board = parts[first]
                    board.points = [CGPoint(x: mid, y: top), CGPoint(x: mid, y: bottom)]
                    board.width = right - left
                    board.square = true
                    // All of the board's ink, under the page's lines too, so no gaps wait for them.
                    board.region = outline(of: ink.indices.filter { label[$0] == g }, w)
                    _ = region
                    board.seed = CGPoint(x: mid, y: top)
                    parts.append(board)
                    groups[-100 - g] = [parts.count - 1]
                    backFills.insert(-100 - g)
                }
                groups[g] = members.filter { !parts[$0].blob }
                continue
            }
            // Top down, like light falling on it and the stack pushing forward; a battery charges
            // left to right.
            let wide = name.hasPrefix("battery")
            let points = wide ? [CGPoint(x: b.minX - 1, y: b.midY), CGPoint(x: b.maxX + 1, y: b.midY)]
                              : [CGPoint(x: b.midX, y: b.minY - 1), CGPoint(x: b.midX, y: b.maxY + 1)]
            var whole = Part(points: points, width: (wide ? b.height : b.width) + 4, blob: true, square: true)
            if !wide {
                // A solid badge or shape floods in whole from the middle of its top, never wiping
                // down with a straight edge that shows its cut-out sign as an arch first.
                whole.region = outline(of: ink.indices.filter { label[$0] == g }, w)
                whole.seed = CGPoint(x: b.midX, y: b.minY)
            }
            parts.append(whole)
            groups[g] = [parts.count - 1]
            solid.insert(g)
            _ = members
        }
        let ids = groups.keys.sorted()

        let slash: Int? = slashPart == nil ? nil : slashID
        // The main shape has the most ink; between pieces about as big, the higher one (a cup
        // before its saucer, a mic's head before its stand).
        // A solid shape has far more ink than a drawn one of the same size: count it as less.
        func inkOf(_ g: Int) -> Int { g >= 0 ? (solid.contains(g) ? counts[g] / 3 : counts[g]) : 0 }
        // Something sitting inside another piece (a battery's charge) is never the main shape.
        func enclosed(_ g: Int) -> Bool {
            ids.contains { $0 != g && $0 != slash && groupBox($0).insetBy(dx: -2, dy: -2).contains(groupBox(g)) }
        }
        let most = ids.filter { $0 != slash && !enclosed($0) }.map(inkOf).max() ?? 0
        guard let main = ids.filter({ $0 != slash && !enclosed($0) && CGFloat(inkOf($0)) >= CGFloat(most) * 0.6 })
            .min(by: { groupBox($0).minY < groupBox($1).minY })
        else { return [parts] }
        let mainBox = groupBox(main)
        let all = ids.map(groupBox).reduce(CGRect.null) { $0.union($1) }

        // The main shape's closed outlines, to tell what sits inside it.
        let loops = groups[main]!.map { parts[$0] }.filter { p in
            guard let a = p.points.first, let b = p.points.last, p.points.count > 3 else { return false }
            return hypot(a.x - b.x, a.y - b.y) < 3
        }.map(\.points)
        func inside(_ q: CGPoint) -> Bool {
            if loops.isEmpty {
                // No closed outline (a page with a folded corner splits it): inside its box, well in.
                return mainBox.insetBy(dx: mainBox.width * 0.12, dy: mainBox.height * 0.12).contains(q)
            }
            return loops.contains { ring in
                var hit = false
                var j = ring.count - 1
                for i in ring.indices {
                    let a = ring[i], b = ring[j]
                    if (a.y > q.y) != (b.y > q.y), q.x < (b.x - a.x) * (q.y - a.y) / (b.y - a.y) + a.x { hit.toggle() }
                    j = i
                }
                return hit
            }
        }

        // The badge: the piece in a bottom corner, and anything inside its box.
        var badge = Set<Int>()
        if name.contains(".badge.") {
            let corners = [CGPoint(x: all.minX, y: all.maxY), CGPoint(x: all.maxX, y: all.maxY)]
            let candidates = ids.filter { g in
                let b = groupBox(g)
                return g != main && g != slash && hypot(b.width, b.height) < side * 0.75 && b.midY > all.midY
            }
            func reach(_ g: Int) -> CGFloat {
                let b = groupBox(g)
                return min(hypot(b.minX - corners[0].x, b.maxY - corners[0].y), hypot(b.maxX - corners[1].x, b.maxY - corners[1].y))
            }
            if let anchor = candidates.min(by: { reach($0) < reach($1) }), reach(anchor) < side * 0.2 {
                let area = groupBox(anchor).insetBy(dx: -2, dy: -2)
                badge = Set(ids.filter { $0 == anchor || ($0 != main && area.contains(CGPoint(x: groupBox($0).midX, y: groupBox($0).midY))) })
            }
        }

        // Rank every piece by its role, then by where it sits.
        func rank(_ g: Int) -> (Int, CGFloat, CGFloat) {
            let b = groupBox(g)
            if badge.contains(g) { return (5, b.minY, b.minX) }
            if g == slash { return (4, b.minY, b.minX) }
            if g == main { return (1, 0, 0) }
            if backFills.contains(g) { return (0, b.minY, b.minX) }
            // A layer stacked behind: a thin band above the main shape, about as wide.
            let behind = b.maxY <= mainBox.minY + side * 0.03 && b.height < side * 0.15
                && b.minX >= mainBox.minX - side * 0.05 && b.maxX <= mainBox.maxX + side * 0.05
                && b.width > mainBox.width * 0.4
            if behind { return (0, b.minY, b.minX) }
            if inside(CGPoint(x: b.midX, y: b.midY)) {
                return (3, (b.midY / (side * 0.06)).rounded(.down), b.minX)
            }
            return (2, b.minY, b.minX)
        }
        // A piece inside another piece's frame (a QR finder's dot) comes right after its frame.
        func container(_ g: Int) -> Int? {
            ids.filter { $0 != g && $0 != main && $0 != slash && !badge.contains($0)
                && groupBox($0).insetBy(dx: -2, dy: -2).contains(groupBox(g)) }
                .min { groupBox($0).width * groupBox($0).height < groupBox($1).width * groupBox($1).height }
        }
        let twins = ids.contains { $0 != main && $0 != slash && !badge.contains($0) && rank($0).0 == 2
            && CGFloat(inkOf($0)) >= CGFloat(inkOf(main)) * 0.8 }
        func key(_ g: Int) -> (Int, CGFloat, CGFloat, Int) {
            if !badge.contains(g), g != slash, let c = container(g) { let r = rank(c); return (r.0, r.1, r.2, 1) }
            let r = rank(g)
            // With look-alikes of the main shape beside it (a QR code's three finders), each is
            // finished, contents and all, before the next.
            if r.0 == 3, twins { return (1, 0, 0, 1) }
            return (r.0, r.1, r.2, 0)
        }
        let ordered = ids.sorted { key($0) < key($1) }
        return ordered.map { groups[$0]!.map { parts[$0] } }
    }

    /// Times one connected shape the way Apple's Draw On builds a symbol: the pen starts at one
    /// point and spreads along every line from there at an even speed. Where lines branch, each
    /// branch carries on at once (an arrow's two barbs open from its tip); where two fronts
    /// meet, they meet in the middle; a closed outline draws both ways from its top center and
    /// closes at the bottom. Arrowheads and fills sweep in as the line reaches them.
    ///
    /// The pen starts at the tail of the longest free end (an arrow's tail, not its barbs), or
    /// at the top-left free end when they're about as long, or at the top center of a shape
    /// with no free ends.
    static func spread(_ parts: [Part], side: CGFloat) -> [Part] {
        let lines = parts.filter { !$0.blob && $0.points.count >= 2 }
        let blobs = parts.filter(\.blob)
        guard !lines.isEmpty else {
            // Pieces of one solid swept top down together, as one wipe.
            if blobs.count > 1, blobs.allSatisfy({ $0.square && $0.points.count == 2 && abs($0.points[0].x - $0.points[1].x) < 0.5 }) {
                let top = blobs.map { min($0.points[0].y, $0.points[1].y) }.min()!
                return blobs.map { b in
                    var b = b
                    if b.points[0].y > b.points[1].y { b.points.reverse() }
                    b.start = (b.points[0].y - top) * 1.4
                    b.end = (b.points[1].y - top) * 1.4
                    return b
                }
            }
            // Only fills: sweep them one after another.
            var t: CGFloat = 0
            return blobs.map { b in
                var b = b
                // A small solid still takes a moment to fill, never a blink.
                let l = max(length(b.points), b.width * 0.5, side * 0.14)
                b.start = t; b.end = t + l; t += l * 0.8
                return b
            }
        }
        let tolerance = max(4, side * 0.035)
        var nodes: [CGPoint] = []
        func node(_ p: CGPoint) -> Int {
            if let i = nodes.firstIndex(where: { hypot($0.x - p.x, $0.y - p.y) < tolerance }) { return i }
            nodes.append(p)
            return nodes.count - 1
        }
        struct Edge { var a: Int; var b: Int; var points: [CGPoint]; var length: CGFloat; var width: CGFloat }
        var edges: [Edge] = []
        for line in lines {
            var points = line.points
            let closed = points.count > 3 && hypot(points[0].x - points.last!.x, points[0].y - points.last!.y) < 3
            if closed { points = topCenterRing(points) }
            let a = node(points[0]), b = closed ? a : node(points.last!)
            edges.append(Edge(a: a, b: b, points: points, length: length(points), width: line.width))
        }
        // A line that ends partway along another (a table's divider meeting its border) joins
        // it there: split the other line at that point so the pen can turn the corner.
        var changed = true
        while changed {
            changed = false
            search: for n in nodes.indices {
                for k in edges.indices where edges[k].a != n && edges[k].b != n {
                    let e = edges[k]
                    var walked: CGFloat = 0, best: (d: CGFloat, at: CGFloat)?
                    for i in e.points.indices.dropFirst() {
                        let a = e.points[i - 1], b = e.points[i]
                        let dx = b.x - a.x, dy = b.y - a.y, l = hypot(dx, dy)
                        let t = l > 0 ? min(max(((nodes[n].x - a.x) * dx + (nodes[n].y - a.y) * dy) / (l * l), 0), 1) : 0
                        let d = hypot(a.x + dx * t - nodes[n].x, a.y + dy * t - nodes[n].y)
                        if d < best?.d ?? .infinity { best = (d, walked + l * t) }
                        walked += l
                    }
                    // An end tucked into another line's rounded corner (an arrow's shaft in its head) still meets it.
                    guard let best, best.d < max(tolerance, e.width * 0.45), best.at > tolerance, best.at < e.length - tolerance else { continue }
                    let (first, second) = cut(e.points, at: best.at)
                    edges[k] = Edge(a: e.a, b: n, points: first, length: best.at, width: e.width)
                    edges.append(Edge(a: n, b: e.b, points: second, length: e.length - best.at, width: e.width))
                    changed = true
                    break search
                }
            }
        }
        // Lines inside a frame (a table's dividers, a page's fold) wait for the frame: an edge is
        // the frame where it faces open space, inner where every side runs into another line.
        var inner = innerEdges(edges.map { ($0.points, $0.width) })
        do {
            // Only when the rest still makes a frame (a closed loop) to draw first.
            var parent = Array(nodes.indices)
            func root(_ n: Int) -> Int { var n = n; while parent[n] != n { n = parent[n] }; return n }
            var cycle = false
            for k in edges.indices where !inner.contains(k) {
                let a = root(edges[k].a), b = root(edges[k].b)
                if a == b { cycle = true } else { parent[a] = b }
            }
            // A frame broken by a badge's cut-out still counts when it's most of the lines.
            let frameLength = edges.indices.filter { !inner.contains($0) }.map { edges[$0].length }.reduce(0, +)
            let innerLength = inner.map { edges[$0].length }.reduce(0, +)
            if !cycle && frameLength < innerLength * 2 { inner = [] }
        }
        var active = Set(edges.indices).subtracting(inner)
        var degree = [Int](repeating: 0, count: nodes.count)
        func countDegrees() {
            degree = [Int](repeating: 0, count: nodes.count)
            for k in active { degree[edges[k].a] += 1; degree[edges[k].b] += 1 }
        }
        countDegrees()
        // Arrowheads and fills hang off the node they sit at.
        var hanging: [Int: [Part]] = [:]
        var loose: [Part] = []
        // How wide the lines meeting at a node are.
        func pens(_ n: Int) -> CGFloat {
            active.filter { edges[$0].a == n || edges[$0].b == n }.map { edges[$0].width }.max() ?? tolerance
        }
        for blob in blobs {
            let c = blob.anchor ?? CGPoint(x: (blob.points[0].x + blob.points.last!.x) / 2, y: (blob.points[0].y + blob.points.last!.y) / 2)
            let ends = [blob.points[0], blob.points.last!]
            let near = nodes.indices.min { a, b in
                ends.map { hypot($0.x - nodes[a].x, $0.y - nodes[a].y) }.min()! < ends.map { hypot($0.x - nodes[b].x, $0.y - nodes[b].y) }.min()!
            }
            // Only small patches hang off a line's end (an arrowhead, a note's head); a big fill
            // waits for the outline around it.
            let small = extent(blob) < side * 0.3
            // A patch with a known shape (an arrow's barb cut off the line) hangs where the line
            // runs right into it.
            let touching = { (n: Int) -> Bool in
                !blob.region.isEmpty && gap(blob, nodes[n]) < pens(n) * 0.75 + 2
            }
            let nearest = blob.region.isEmpty ? near : nodes.indices.min { gap(blob, nodes[$0]) < gap(blob, nodes[$1]) }
            if small, let nearest, touching(nearest) {
                hanging[nearest, default: []].append(blob)
            } else if small, let near, min(hypot(c.x - nodes[near].x, c.y - nodes[near].y),
                             ends.map { hypot($0.x - nodes[near].x, $0.y - nodes[near].y) }.min()!) < blob.width * 0.9 {
                hanging[near, default: []].append(blob)
            } else {
                loose.append(blob)
            }
        }

        // An end with a head on it: a fork (an arrow's barbs) or a fill (a solid arrowhead).
        func headAt(_ n: Int) -> Bool {
            degree[n] >= 3 || hanging[n] != nil || loose.contains { b in
                // Only a small fill is a head; a big one (translate's solid bubble) just sits there.
                guard extent(b) < side * 0.25 else { return false }
                if !b.region.isEmpty { return gap(b, nodes[n]) < pens(n) * 0.75 + 2 }
                let a = b.points[0], c = b.points.last!, q = nodes[n]
                let dx = c.x - a.x, dy = c.y - a.y, l2 = dx * dx + dy * dy
                let t = l2 > 0 ? min(max(((q.x - a.x) * dx + (q.y - a.y) * dy) / l2, 0), 1) : 0
                let pen = edges.filter { $0.a == n || $0.b == n }.map(\.width).max() ?? 0
                return hypot(a.x + dx * t - q.x, a.y + dy * t - q.y) < b.width * 0.9 + pen * 0.5
            }
        }
        // A double-headed arrow (a shaft with a fork at each end) opens from its middle both ways.
        var center: Int?
        if inner.isEmpty, !edges.contains(where: { $0.a == $0.b }) {
            var parent = Array(nodes.indices)
            func root(_ n: Int) -> Int { var n = n; while parent[n] != n { n = parent[n] }; return n }
            var loop = false
            for e in edges { let a = root(e.a), b = root(e.b); if a == b { loop = true } else { parent[a] = b } }
            let total = edges.map(\.length).reduce(0, +)
            if !loop, let k = edges.indices.max(by: { edges[$0].length < edges[$1].length }),
               [edges[k].a, edges[k].b].allSatisfy({ degree[$0] >= 3 || hanging[$0] != nil }), edges[k].length > total * 0.3 {
                let e = edges[k]
                let (first, second) = cut(e.points, at: e.length / 2)
                nodes.append(first.last!)
                let m = nodes.count - 1
                edges[k] = Edge(a: e.a, b: m, points: first, length: e.length / 2, width: e.width)
                edges.append(Edge(a: m, b: e.b, points: second, length: e.length / 2, width: e.width))
                active.insert(edges.count - 1)
                center = m
                countDegrees()
            }
        }
        // A framed shape whose top edge runs corner to corner (a filmstrip's frame) gets a start
        // in that edge's middle, so it opens both ways from the top center like a closed ring.
        var topSeed: Int?
        if center == nil {
            var parent = Array(nodes.indices)
            func root(_ n: Int) -> Int { var n = n; while parent[n] != n { n = parent[n] }; return n }
            var loop = false
            for k in active { let a = root(edges[k].a), b = root(edges[k].b); if a == b { loop = true } else { parent[a] = b } }
            let all = active.flatMap { edges[$0].points }
            if loop, let top = all.map(\.y).min(), let x0 = all.map(\.x).min(), let x1 = all.map(\.x).max() {
                let mid = (x0 + x1) / 2
                func score(_ q: CGPoint) -> CGFloat { (q.y - top) + abs(q.x - mid) * 0.5 }
                var best: (k: Int, at: CGFloat, q: CGPoint)?
                for k in active where edges[k].a != edges[k].b {
                    var walked: CGFloat = 0
                    for (i, q) in edges[k].points.enumerated() {
                        if i > 0 { walked += hypot(q.x - edges[k].points[i - 1].x, q.y - edges[k].points[i - 1].y) }
                        if best == nil || score(q) < score(best!.q) { best = (k, walked, q) }
                    }
                }
                if let best, nodes.allSatisfy({ hypot($0.x - best.q.x, $0.y - best.q.y) > tolerance * 2 }),
                   score(best.q) < nodes.indices.map({ score(nodes[$0]) }).min()! - tolerance {
                    let e = edges[best.k]
                    let (first, second) = cut(e.points, at: best.at)
                    nodes.append(best.q)
                    let m = nodes.count - 1
                    edges[best.k] = Edge(a: e.a, b: m, points: first, length: best.at, width: e.width)
                    edges.append(Edge(a: m, b: e.b, points: second, length: e.length - best.at, width: e.width))
                    active.insert(edges.count - 1)
                    topSeed = m
                    countDegrees()
                }
            }
        }

        func neighbors(_ n: Int) -> [(edge: Int, other: Int)] {
            active.sorted().compactMap { k in
                edges[k].a == n ? (k, edges[k].b) : edges[k].b == n ? (k, edges[k].a) : nil
            }
        }
        // How far a free end runs before it reaches a fork.
        func branch(_ n: Int) -> CGFloat { reach(n).length }
        func reach(_ n: Int) -> (length: CGFloat, end: Int) {
            var total: CGFloat = 0, current = n, came = -1, steps = 0
            while steps < edges.count, let next = neighbors(current).first(where: { $0.edge != came }) {
                total += edges[next.edge].length
                came = next.edge; current = next.other; steps += 1
                if degree[current] != 2 || current == n { break }
            }
            return (total, current)
        }
        func seed(among pool: [Int]) -> Int {
            if let center, pool.contains(center) { return center }
            // Only a shape with no loops is an arrow; a table's cut-off border isn't one.
            var parent = Array(nodes.indices)
            func root(_ n: Int) -> Int { var n = n; while parent[n] != n { n = parent[n] }; return n }
            var loop = false
            for k in active where pool.contains(edges[k].a) {
                let a = root(edges[k].a), b = root(edges[k].b)
                if a == b { loop = true } else { parent[a] = b }
            }
            let ys = pool.map { nodes[$0].y }, midY = ((ys.min() ?? 0) + (ys.max() ?? 0)) / 2
            // An end with a fill at it (a solid arrowhead) is a head, never where the pen starts;
            // and a framed shape starts low only at a top end, not where a badge cut its border.
            let xs0 = pool.map { nodes[$0].x }, midX = ((xs0.min() ?? 0) + (xs0.max() ?? 0)) / 2
            let anyFree = pool.filter { n in
                degree[n] == 1 && !headAt(n)
                    && (!loop || (nodes[n].y < midY + (ys.max()! - ys.min()!) * 0.15 && nodes[n].x < midX))
            }
            // A much thicker line (translate's solid bubble edge) is never where the pen starts.
            let widths = edges.map(\.width).sorted()
            let usual = widths.isEmpty ? 0 : widths[widths.count / 2]
            let ordinary = anyFree.filter { n in edges.filter { $0.a == n || $0.b == n }.allSatisfy { $0.width <= usual * 1.4 } }
            func lead(_ n: Int) -> CGFloat { nodes[n].y + nodes[n].x * 0.6 }
            // In a framed shape, a loose end only leads if it's about as near the top left as the
            // frame itself (a slider's track end); one partway down (where translate's two
            // bubbles meet) would start the drawing in the middle.
            let frameLead = pool.map(lead).min() ?? 0
            let span = max((ys.max() ?? 0) - (ys.min() ?? 0), (xs0.max() ?? 0) - (xs0.min() ?? 0))
            let free = ordinary
            if let topLeft = free.min(by: { lead($0) < lead($1) }), !loop || lead(topLeft) <= frameLead + span * 0.12 {
                // An arrow's tail: a long, straight free end, drawn toward the head.
                let longest = free.max { branch($0) < branch($1) }!
                let (l, end) = reach(longest)
                let straight = hypot(nodes[end].x - nodes[longest].x, nodes[end].y - nodes[longest].y) > l * 0.9
                // A curved arrow's tail ends at its head: a fork, or a fill hanging there.
                let toHead = degree[end] >= 3 || hanging[end] != nil
                return !loop && (straight || toHead) && l > branch(topLeft) * 1.5 ? longest : topLeft
            }
            if let topSeed, pool.contains(topSeed) { return topSeed }
            let xs = pool.map { nodes[$0].x }, top = pool.map { nodes[$0].y }.min()!
            let mid = (xs.min()! + xs.max()!) / 2
            return pool.min { (nodes[$0].y - top) + abs(nodes[$0].x - mid) * 0.5 < (nodes[$1].y - top) + abs(nodes[$1].x - mid) * 0.5 }!
        }

        // Shortest pen travel to every node (Dijkstra), one connected run after another.
        func finish(_ e: Edge, _ time: [CGFloat]) -> CGFloat {
            let lo = min(time[e.a], time[e.b]), hi = max(time[e.a], time[e.b])
            return hi >= lo + e.length ? lo + e.length : (lo + hi + e.length) / 2
        }
        func run(_ time: inout [CGFloat], from start: CGFloat, seeded: Bool) {
            var finished = start
            var first = seeded
            while true {
                let touched = Set(active.flatMap { [edges[$0].a, edges[$0].b] })
                let pool = touched.filter { time[$0] == .infinity }
                if !first {
                    guard !pool.isEmpty else { break }
                    let n = seed(among: Array(pool).sorted())
                    time[n] = finished
                    // A piece that touches lines already drawn (a magnifier's handle at its lens)
                    // starts as the pen passes there, not after everything else.
                    var best = CGFloat.infinity
                    for k in active {
                        let e = edges[k]
                        guard time[e.a] < .infinity, time[e.b] < .infinity else { continue }
                        let ta = time[e.a], tb = time[e.b]
                        var walked: CGFloat = 0
                        for i in e.points.indices {
                            if i > 0 { walked += hypot(e.points[i].x - e.points[i - 1].x, e.points[i].y - e.points[i - 1].y) }
                            let d = hypot(e.points[i].x - nodes[n].x, e.points[i].y - nodes[n].y)
                            guard d < max(tolerance, e.width * 0.7) else { continue }
                            let at = e.a == e.b ? ta + min(walked, e.length - walked) : min(ta + walked, tb + e.length - walked)
                            best = min(best, at)
                        }
                    }
                    if best < .infinity { time[n] = best }
                }
                first = false
                let open = touched.filter { time[$0] < .infinity || pool.contains($0) }
                var done = Set<Int>()
                while let u = open.filter({ !done.contains($0) && time[$0] < .infinity }).min(by: { time[$0] < time[$1] }) {
                    done.insert(u)
                    for (k, v) in neighbors(u) where time[u] + edges[k].length < time[v] { time[v] = time[u] + edges[k].length }
                }
                // The next run starts as this one is finishing.
                let ends = active.map { edges[$0] }.filter { time[$0.a] < .infinity && time[$0.b] < .infinity }.map { finish($0, time) }
                finished = max(finished, (ends.max() ?? finished) * 0.9)
            }
        }
        var time = [CGFloat](repeating: .infinity, count: nodes.count)
        run(&time, from: 0, seeded: false)
        var frameEnd = active.map { finish(edges[$0], time) }.max() ?? 0
        // Then the inner lines, from where they meet the frame's top or left side.
        var innerTime = [CGFloat](repeating: .infinity, count: nodes.count)
        if !inner.isEmpty {
            let frameNodes = Set(active.flatMap { [edges[$0].a, edges[$0].b] })
            active = inner
            countDegrees()
            let joints = Set(inner.flatMap { [edges[$0].a, edges[$0].b] }).filter { frameNodes.contains($0) }
            let xs = edges.flatMap(\.points).map(\.x), ys = edges.flatMap(\.points).map(\.y)
            let minX = xs.min()!, minY = ys.min()!, size = max(xs.max()! - minX, ys.max()! - minY)
            func edge(_ n: Int) -> CGFloat { min(nodes[n].x - minX, nodes[n].y - minY) }
            let near = joints.filter { edge($0) < size * 0.2 }
            let starts = near.isEmpty ? Array(joints.min { edge($0) < edge($1) }.map { [$0] } ?? []) : Array(near)
            let begin = frameEnd * 0.7
            for n in starts { innerTime[n] = begin }
            run(&innerTime, from: begin, seeded: !starts.isEmpty)
            active = Set(edges.indices)
            frameEnd = max(frameEnd, inner.map { finish(edges[$0], innerTime) }.max() ?? 0)
        }
        // Each node's time on the lines that reach it; an inner line's own clock for its edges.
        for n in nodes.indices where time[n] == .infinity { time[n] = innerTime[n] }
        let linesEnd = frameEnd

        var result: [Part] = []
        func add(_ points: [CGPoint], width: CGFloat, from t: CGFloat, length l: CGFloat) {
            guard points.count >= 2, l > 0.5 else { return }
            result.append(Part(points: points, width: width, blob: false, start: t, end: t + l))
        }
        for (k, e) in edges.enumerated() {
            let time = inner.contains(k) ? innerTime : time
            if e.a == e.b {
                // A closed outline: both ways from its start, closing opposite.
                let (first, _) = cut(e.points, at: e.length / 2)
                let (back, _) = cut(e.points.reversed(), at: e.length / 2)
                add(first, width: e.width, from: time[e.a], length: e.length / 2)
                add(back, width: e.width, from: time[e.a], length: e.length / 2)
                continue
            }
            let forward = time[e.a] <= time[e.b]
            let points = forward ? e.points : e.points.reversed()
            let ta = min(time[e.a], time[e.b]), tb = max(time[e.a], time[e.b])
            if tb >= ta + e.length - 0.5 {
                add(points, width: e.width, from: ta, length: e.length)
            } else {
                // Reached from both ends: the two fronts meet partway.
                let x = (e.length + tb - ta) / 2
                let (near, far) = cut(points, at: x)
                add(near, width: e.width, from: ta, length: x)
                add(far.reversed(), width: e.width, from: tb, length: e.length - x)
            }
        }
        for (n, list) in hanging {
            for blob in list { result.append(sweep(blob, from: nodes[n], at: time[n])) }
        }
        // Lines all around a point: it sits inside an outline.
        func surrounded(_ c: CGPoint) -> Bool {
            // Three sides are enough: a photo's hills fill down to the frame's bottom edge.
            [(1, 0), (-1, 0), (0, 1), (0, -1)].filter { (dx: CGFloat, dy: CGFloat) in
                edges.contains { e in
                    e.points.indices.dropFirst().contains { k in
                        let a = e.points[k - 1], b = e.points[k]
                        // Does the ray from c along (dx, dy) cross segment ab?
                        let ex = b.x - a.x, ey = b.y - a.y
                        let den = dx * ey - dy * ex
                        guard abs(den) > 0.0001 else { return false }
                        let t = ((a.x - c.x) * ey - (a.y - c.y) * ex) / den
                        let u = ((a.x - c.x) * dy - (a.y - c.y) * dx) / den
                        return t > 0 && u >= 0 && u <= 1
                    }
                }
            }.count >= 3
        }
        // The moment the pen first touches a fill, and where: the fill spreads from there, so it
        // never shows up ahead of the line (a frame's corner) or out of nowhere.
        func touch(_ blob: Part) -> (time: CGFloat, at: CGPoint)? {
            guard !blob.region.isEmpty else { return nil }
            let box = blob.region.reduce(CGRect.null) { $0.union($1) }
            var best: (time: CGFloat, at: CGPoint)?
            for part in result where !part.blob {
                let reach = part.width / 2 + 1
                guard box.insetBy(dx: -reach, dy: -reach).intersects(
                    part.points.dropFirst().reduce(CGRect(origin: part.points[0], size: .zero)) { $0.union(CGRect(origin: $1, size: .zero)) })
                else { continue }
                let pace = (part.end - part.start) / max(length(part.points), 0.0001)
                var walked: CGFloat = 0
                for k in part.points.indices.dropFirst() {
                    let a = part.points[k - 1], b = part.points[k]
                    let l = hypot(b.x - a.x, b.y - a.y)
                    let steps = max(Int(l / 2), 1)
                    for i in 0...steps {
                        let f = CGFloat(i) / CGFloat(steps)
                        let q = CGPoint(x: a.x + (b.x - a.x) * f, y: a.y + (b.y - a.y) * f)
                        let t = part.start + (walked + l * f) * pace
                        if let best, best.time <= t { break }
                        if gap(blob, q) <= reach { best = (t, q); break }
                    }
                    walked += l
                }
            }
            return best
        }
        var rising: [(blob: Part, time: CGFloat)] = []
        for var blob in loose {
            // A patch on its own picks up from the nearest point the pen has reached.
            let c = blob.anchor ?? CGPoint(x: (blob.points[0].x + blob.points.last!.x) / 2, y: (blob.points[0].y + blob.points.last!.y) / 2)
            let n = nodes.indices.min { hypot(nodes[$0].x - c.x, nodes[$0].y - c.y) < hypot(nodes[$1].x - c.x, nodes[$1].y - c.y) }!
            var reached = time[n] + hypot(nodes[n].x - c.x, nodes[n].y - c.y) * 0.5
            // Where the pen passes nearest one of its ends (a magnifier's handle at its lens),
            // anywhere along a line, not just at a corner.
            var nearest = CGFloat.infinity
            for part in result where !part.blob {
                var walked: CGFloat = 0
                for (i, q) in part.points.enumerated() {
                    if i > 0 { walked += hypot(q.x - part.points[i - 1].x, q.y - part.points[i - 1].y) }
                    for end in [blob.points[0], blob.points.last!] {
                        let d = hypot(q.x - end.x, q.y - end.y)
                        if d < nearest { nearest = d; reached = part.start + walked + d * 0.5 }
                    }
                }
            }
            let touched = touch(blob)
            if let touched { reached = touched.time; blob.seed = touched.at }
            if surrounded(c) && !blob.region.isEmpty {
                // A fill inside an outline (a photo's hills) waits for the outline, then rises.
                rising.append((blob, max(reached, linesEnd * 0.6)))
            } else if surrounded(c) {
                var fill = sweep(blob, from: nodes[n], at: max(reached, linesEnd * 0.6), pace: 2)
                // Upright, it rises from the bottom edge the frame just drew, like a landscape.
                let a = fill.points[0], b = fill.points.last!
                if abs(b.y - a.y) > abs(b.x - a.x), a.y < b.y { fill.points.reverse() }
                result.append(fill)
            } else {
                let area = max(length(blob.points), 1) * blob.width
                if area > side * side * 0.06 {
                    // A big solid shape beside the lines (translate's second bubble) follows the
                    // outline and fills at an unhurried pace, instead of flashing in first.
                    result.append(sweep(blob, from: nodes[n], at: max(reached, linesEnd * 0.5), pace: 1.6))
                } else {
                    // A solid part of the line itself (a note's flag, a frame's thick corner)
                    // spreads from where the pen touches it, as the pen gets there.
                    result.append(sweep(blob, from: touched?.at ?? nodes[n], at: reached))
                }
            }
        }
        if !rising.isEmpty {
            // Every patch inside the outline (hills split by the lines over them) fills as one,
            // a level rising from the bottom like water, so it never bubbles up in pieces.
            let region = rising.flatMap(\.blob.region)
            let box = region.reduce(CGRect.null) { $0.union($1) }
            var fill = rising[0].blob
            fill.region = region
            fill.points = [CGPoint(x: box.midX, y: box.maxY), CGPoint(x: box.midX, y: box.minY)]
            fill.width = box.width
            fill.square = true
            fill.level = true
            fill.seed = CGPoint(x: box.midX, y: box.maxY + side * 4)
            fill.start = rising.map(\.time).min()!
            fill.end = fill.start + box.height * 2
            result.append(fill)
        }
        return result
    }

    /// Lines with other lines on every side: march out both ways from points along each line;
    /// a line is inner when hardly any of them reach open space.
    static func innerEdges(_ lines: [(points: [CGPoint], width: CGFloat)]) -> Set<Int> {
        let all = lines.flatMap(\.points)
        guard lines.count > 1, let x0 = all.map(\.x).min(), let x1 = all.map(\.x).max(),
              let y0 = all.map(\.y).min(), let y1 = all.map(\.y).max() else { return [] }
        var segments: [(a: CGPoint, b: CGPoint, reach: CGFloat)] = []
        for l in lines {
            for i in l.points.indices.dropFirst() { segments.append((l.points[i - 1], l.points[i], max(2, l.width * 0.3))) }
        }
        func blocked(_ q: CGPoint) -> Bool {
            segments.contains { s in
                let dx = s.b.x - s.a.x, dy = s.b.y - s.a.y, l2 = dx * dx + dy * dy
                let t = l2 > 0 ? min(max(((q.x - s.a.x) * dx + (q.y - s.a.y) * dy) / l2, 0), 1) : 0
                return hypot(s.a.x + dx * t - q.x, s.a.y + dy * t - q.y) < s.reach
            }
        }
        var result = Set<Int>()
        for (k, l) in lines.enumerated() {
            let total = length(l.points)
            guard total > 8 else { continue }
            var open = 0
            for f in [0.2, 0.35, 0.5, 0.65, 0.8] as [CGFloat] {
                let (head, tail) = cut(l.points, at: total * f)
                guard head.count >= 2, tail.count >= 2 else { continue }
                let p = head[head.count - 1], a = head[head.count - 2], b = tail[1]
                let dx = b.x - a.x, dy = b.y - a.y, d = max(hypot(dx, dy), 0.001)
                let n = CGPoint(x: -dy / d, y: dx / d)
                for sign in [1, -1] as [CGFloat] {
                    var r = l.width * 0.5 + 3, escaped = true
                    while true {
                        let q = CGPoint(x: p.x + n.x * r * sign, y: p.y + n.y * r * sign)
                        if q.x < x0 - 2 || q.x > x1 + 2 || q.y < y0 - 2 || q.y > y1 + 2 { break }
                        if blocked(q) { escaped = false; break }
                        r += 2
                    }
                    if escaped { open += 1; break }
                }
            }
            if open <= 1 { result.insert(k) }
        }
        return result
    }

    /// How big a fill is: its shape's longer side, or its sweep's length or pen.
    static func extent(_ b: Part) -> CGFloat {
        guard !b.region.isEmpty else { return max(length(b.points), b.width) }
        let box = b.region.reduce(CGRect.null) { $0.union($1) }
        return max(box.width, box.height)
    }

    /// How far a point is from a fill: from its shape when it has one, else from its sweep.
    static func gap(_ b: Part, _ q: CGPoint) -> CGFloat {
        if !b.region.isEmpty {
            return b.region.map { r in
                hypot(max(r.minX - q.x, 0, q.x - r.maxX), max(r.minY - q.y, 0, q.y - r.maxY))
            }.min()!
        }
        let a = b.points[0], c = b.points.last!
        let dx = c.x - a.x, dy = c.y - a.y, l2 = dx * dx + dy * dy
        let t = l2 > 0 ? min(max(((q.x - a.x) * dx + (q.y - a.y) * dy) / l2, 0), 1) : 0
        return max(hypot(a.x + dx * t - q.x, a.y + dy * t - q.y) - b.width / 2, 0)
    }

    /// A blob drawn outward from `point`, starting at `t`.
    static func sweep(_ blob: Part, from point: CGPoint, at t: CGFloat, pace: CGFloat = 1) -> Part {
        var b = blob
        b.seed = b.seed ?? point
        if b.points.count > 20, let f = b.points.first, let l = b.points.last, hypot(f.x - l.x, f.y - l.y) < 1 {
            // A clock-hand fill: start the hand pointing at where the pen arrives from.
            let ring = Array(b.points.dropLast())
            let k = ring.indices.min { hypot(ring[$0].x - point.x, ring[$0].y - point.y) < hypot(ring[$1].x - point.x, ring[$1].y - point.y) }!
            b.points = Array(ring[k...] + ring[..<k]) + [ring[k], ring[(k + 1) % ring.count]]
            b.start = t
            b.end = t + max(length(b.points), b.width * 0.4) * pace
            return b
        }
        if hypot(b.points.last!.x - point.x, b.points.last!.y - point.y) < hypot(b.points[0].x - point.x, b.points[0].y - point.y) {
            b.points.reverse()
        }
        b.start = t
        b.end = t + max(length(b.points), b.width * 0.4) * pace
        return b
    }

    /// A closed ring, restarted at the middle of its top edge, so it can open both ways from there.
    static func topCenterRing(_ closed: [CGPoint]) -> [CGPoint] {
        let ring = Array(closed.dropLast())
        guard ring.count > 2 else { return closed }
        let xs = ring.map(\.x)
        let mid = (xs.min()! + xs.max()!) / 2
        var best: (index: Int, point: CGPoint)?
        for i in ring.indices {
            let a = ring[i], b = ring[(i + 1) % ring.count]
            guard min(a.x, b.x) <= mid, max(a.x, b.x) >= mid, a.x != b.x else { continue }
            let y = a.y + (b.y - a.y) * (mid - a.x) / (b.x - a.x)
            if y < best?.point.y ?? .infinity { best = (i, CGPoint(x: mid, y: y)) }
        }
        guard let best else { return closed }
        let rotated = [best.point] + ring[(best.index + 1)...] + ring[...best.index]
        return rotated + [best.point]
    }

    static func length(_ points: [CGPoint]) -> CGFloat {
        var total: CGFloat = 0
        for k in points.indices.dropFirst() { total += hypot(points[k].x - points[k - 1].x, points[k].y - points[k - 1].y) }
        return total
    }

    /// Splits a polyline `d` along its length.
    static func cut(_ points: [CGPoint], at d: CGFloat) -> ([CGPoint], [CGPoint]) {
        var walked: CGFloat = 0
        for k in points.indices.dropFirst() {
            let a = points[k - 1], b = points[k]
            let l = hypot(b.x - a.x, b.y - a.y)
            if walked + l >= d {
                let f = l > 0 ? (d - walked) / l : 0
                let m = CGPoint(x: a.x + (b.x - a.x) * f, y: a.y + (b.y - a.y) * f)
                return (Array(points[..<k]) + [m], [m] + Array(points[k...]))
            }
            walked += l
        }
        return (points, [points.last!])
    }

    /// Ramer–Douglas–Peucker: drops points that sit on the line between their neighbors.
    static func simplify(_ points: [CGPoint], epsilon: CGFloat) -> [CGPoint] {
        guard points.count > 2 else { return points }
        let a = points[0], b = points[points.count - 1]
        let dx = b.x - a.x, dy = b.y - a.y, l = hypot(dx, dy)
        var far = 0, farDistance: CGFloat = 0
        for i in 1..<(points.count - 1) {
            let p = points[i]
            let d = l < 0.0001 ? hypot(p.x - a.x, p.y - a.y) : abs(dy * p.x - dx * p.y + b.x * a.y - b.y * a.x) / l
            if d > farDistance { farDistance = d; far = i }
        }
        guard farDistance > epsilon else { return [a, b] }
        return Array(simplify(Array(points[...far]), epsilon: epsilon).dropLast()) + simplify(Array(points[far...]), epsilon: epsilon)
    }
}

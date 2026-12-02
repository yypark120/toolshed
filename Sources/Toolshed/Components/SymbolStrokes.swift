import CoreGraphics
import Foundation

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
    /// Running length along `points`, for drawing part of the stroke.
    var lengths: [CGFloat] = []

    var length: CGFloat { lengths.last ?? 0 }

    mutating func measure() {
        var total: CGFloat = 0
        lengths = points.indices.map { i in
            if i > 0 { total += hypot(points[i].x - points[i - 1].x, points[i].y - points[i - 1].y) }
            return total
        }
    }
}

/// Finds the pen strokes inside a symbol's bitmap, so it can be drawn the way a hand would draw
/// it: along the middle of each line, outer shapes first, each stroke from its natural start.
///
/// 1. Thin the ink to a one-pixel skeleton (Zhang–Suen), and measure how far each ink pixel
///    is from the edge (a distance transform), which gives each stroke's width.
/// 2. Walk the skeleton into pieces between ends and junctions, drop the short spurs thinning
///    leaves at corners, and join pieces that carry straight on through a junction.
/// 3. Point each stroke the way it would be drawn (top-left end first; loops clockwise from
///    their top) and order them: large shapes first, then details, in reading order.
enum StrokeExtractor {
    struct Point: Hashable { var x: Int, y: Int }

    /// `ink` is width×height, row-major from the top, true where the symbol is.
    /// `origin` and `side` map pixels into the unit square (the symbol's square in the bitmap).
    /// `name` is the symbol's name, which says which piece is a slash or a badge.
    static func strokes(ink: [Bool], width w: Int, height h: Int, origin: CGPoint, side: CGFloat,
                        name: String = "") -> [SymbolStroke] {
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
        var pixelStrokes: [(points: [CGPoint], width: CGFloat)] = paths.map { path in
            // The pen is as wide as the line usually is; spots much thicker than that (a
            // dropper's collar) are left for `blobs` to fill as their own detail.
            let thickness = path.map { distance[$0.y * w + $0.x] }.sorted()
            let maxDistance = thickness.isEmpty ? 1 : thickness[min(thickness.count - 1, thickness.count * 55 / 100)]
            var points = simplify(orient(path).map { CGPoint(x: CGFloat($0.x), y: CGFloat($0.y)) }, epsilon: 0.8)
            extendEnds(&points, ink, distance, w, h)
            return (points, 2 * maxDistance + 5) // a little extra: the symbol's own shape clips it
        }
        let lines = pixelStrokes.count
        pixelStrokes += blobs(ink, distance, w, h, covered: pixelStrokes)
        let parts = pixelStrokes.indices.map { Part(points: pixelStrokes[$0].points, width: pixelStrokes[$0].width, blob: $0 >= lines) }

        var strokes: [SymbolStroke] = order(parts, ink: ink, w: w, h: h, side: side, name: name).map { s in
            var stroke = SymbolStroke(points: s.points.map(unit), width: s.width / side)
            stroke.measure()
            return stroke
        }
        schedule(&strokes)
        return strokes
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
    static func extendEnds(_ points: inout [CGPoint], _ ink: [Bool], _ distance: [CGFloat], _ w: Int, _ h: Int) {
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
        points[0] = push(points[0], from: points[1])
        let n = points.count
        points[n - 1] = push(points[n - 1], from: points[n - 2])
    }

    /// Solid dots and blobs (a gauge's dots, a face's eyes, a dropper's bulb) thin down to almost
    /// nothing, so no stroke covers them. Each patch of ink the strokes miss gets its own short
    /// stroke along its long axis, wide enough to fill it.
    static func blobs(_ ink: [Bool], _ distance: [CGFloat], _ w: Int, _ h: Int,
                      covered strokes: [(points: [CGPoint], width: CGFloat)]) -> [(points: [CGPoint], width: CGFloat)] {
        var uncovered = ink
        for (points, width) in strokes {
            let r = width / 2, r2 = r * r
            for k in points.indices {
                let a = points[k], b = points[min(k + 1, points.count - 1)]
                let x0 = max(0, Int(min(a.x, b.x) - r)), x1 = min(w - 1, Int(max(a.x, b.x) + r) + 1)
                let y0 = max(0, Int(min(a.y, b.y) - r)), y1 = min(h - 1, Int(max(a.y, b.y) + r) + 1)
                guard x0 <= x1, y0 <= y1 else { continue }
                let dx = b.x - a.x, dy = b.y - a.y, l2 = max(dx * dx + dy * dy, 0.0001)
                for y in y0...y1 { for x in x0...x1 where uncovered[y * w + x] {
                    let px = CGFloat(x), py = CGFloat(y)
                    let t = min(max(((px - a.x) * dx + (py - a.y) * dy) / l2, 0), 1)
                    let ex = a.x + t * dx - px, ey = a.y + t * dy - py
                    if ex * ex + ey * ey <= r2 { uncovered[y * w + x] = false }
                } }
            }
        }
        var result: [(points: [CGPoint], width: CGFloat)] = []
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
            let thickness = pixels.map { distance[$0] }.max() ?? 0
            guard pixels.count >= 16, thickness >= 2.5 else { continue }
            // The patch's long axis, from its spread (principal axis).
            let n = CGFloat(pixels.count)
            let cx = pixels.reduce(0) { $0 + CGFloat($1 % w) } / n, cy = pixels.reduce(0) { $0 + CGFloat($1 / w) } / n
            var sxx: CGFloat = 0, syy: CGFloat = 0, sxy: CGFloat = 0
            for i in pixels { let dx = CGFloat(i % w) - cx, dy = CGFloat(i / w) - cy; sxx += dx * dx; syy += dy * dy; sxy += dx * dy }
            let angle = 0.5 * atan2(2 * sxy, sxx - syy)
            let ux = cos(angle), uy = sin(angle)
            var lo = CGFloat.infinity, hi = -CGFloat.infinity
            for i in pixels { let t = (CGFloat(i % w) - cx) * ux + (CGFloat(i / w) - cy) * uy; lo = min(lo, t); hi = max(hi, t) }
            let half = thickness + 1
            var a = CGPoint(x: cx + ux * (lo + half), y: cy + uy * (lo + half))
            var b = CGPoint(x: cx + ux * (hi - half), y: cy + uy * (hi - half))
            var width = 2 * thickness + 3
            if hi - lo <= half * 2 {
                // Round enough to be a dot: one pen touch wide enough to reach its farthest pixel.
                a = CGPoint(x: cx - 0.01, y: cy); b = CGPoint(x: cx + 0.01, y: cy)
                let reach = pixels.map { hypot(CGFloat($0 % w) - cx, CGFloat($0 / w) - cy) }.max() ?? thickness
                width = 2 * reach + 3
            }
            if (a.y + a.x * 0.6) > (b.y + b.x * 0.6) { swap(&a, &b) }
            result.append(([a, b], width))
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
    struct Part { var points: [CGPoint]; var width: CGFloat; var blob: Bool }

    /// Orders the strokes the way the symbol is built up, one connected shape at a time:
    /// 1. Layers stacked behind the main shape (the lines above a photo stack), back to front,
    ///    so the stack seems to push forward toward the viewer.
    /// 2. The main shape (the frame, the page, the screen), and the other pieces outside it.
    /// 3. What sits inside the main shape (the note on a TV, the lines on a page).
    /// 4. A slash across the symbol, then a badge in its corner, last.
    /// Inside a shape: big strokes first, then the rest in reading order, and each arrowhead or
    /// dot right after the line it sits on, which is drawn toward it.
    static func order(_ parts: [Part], ink: [Bool], w: Int, h: Int, side: CGFloat, name: String) -> [Part] {
        guard parts.count > 1 else { return parts }

        // Connected pieces of ink, each with its bounding box.
        var label = [Int](repeating: -1, count: w * h)
        var boxes: [CGRect] = []
        var counts: [Int] = []
        for start in ink.indices where ink[start] && label[start] < 0 {
            let id = boxes.count
            var stack = [start]
            label[start] = id
            var x0 = w, x1 = 0, y0 = h, y1 = 0, count = 0
            while let i = stack.popLast() {
                count += 1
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
        }
        // Each stroke belongs to the piece most of its points sit on.
        func pieceOf(_ part: Part) -> Int {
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
                    guard straight(parts[i]) != nil else { return false }
                    return parts[i].points.allSatisfy { off($0) < side * 0.035 }
                }
                let ts = members.flatMap { parts[$0].points.map(along) }
                if let lo = ts.min(), let hi = ts.max(), hi - lo > side * 0.6 {
                    var ends = [CGPoint(x: a.x + ux * lo, y: a.y + uy * lo), CGPoint(x: a.x + ux * hi, y: a.y + uy * hi)]
                    if ends[0].y + ends[0].x * 0.6 > ends[1].y + ends[1].x * 0.6 { ends.reverse() }
                    let width = members.map { parts[$0].width }.max() ?? side * 0.05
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
        let ids = groups.keys.sorted()

        let slash: Int? = slashPart == nil ? nil : slashID
        // The main shape has the most ink; between pieces about as big, the higher one (a cup
        // before its saucer, a mic's head before its stand).
        func inkOf(_ g: Int) -> Int { g >= 0 ? counts[g] : 0 }
        let most = ids.filter { $0 != slash }.map(inkOf).max() ?? 0
        guard let main = ids.filter({ $0 != slash && CGFloat(inkOf($0)) >= CGFloat(most) * 0.6 })
            .min(by: { groupBox($0).minY < groupBox($1).minY })
        else { return parts }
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
            // A layer stacked behind: a thin band above the main shape, about as wide.
            let behind = b.maxY <= mainBox.minY + side * 0.03 && b.height < side * 0.15
                && b.minX >= mainBox.minX - side * 0.05 && b.maxX <= mainBox.maxX + side * 0.05
                && b.width > mainBox.width * 0.4
            if behind { return (0, b.minY, b.minX) }
            if inside(CGPoint(x: b.midX, y: b.midY)) {
                return (3, (b.midY / (side * 0.2)).rounded(.down), b.minX)
            }
            return (2, b.minY, b.minX)
        }
        let ordered = ids.sorted { rank($0) < rank($1) }
        return ordered.flatMap { orderWithin(groups[$0]!.map { parts[$0] }) }
    }

    /// One connected shape: big strokes first, the rest in reading order, then each blob (an
    /// arrowhead, a dot) slotted in right after the line that leads into it.
    static func orderWithin(_ parts: [Part]) -> [Part] {
        func box(_ p: Part) -> CGRect {
            let xs = p.points.map(\.x), ys = p.points.map(\.y)
            return CGRect(x: xs.min()!, y: ys.min()!, width: xs.max()! - xs.min()!, height: ys.max()! - ys.min()!)
        }
        var lines = parts.filter { !$0.blob }
        let blobs = parts.filter(\.blob)
        let biggest = lines.map { p -> CGFloat in let b = box(p); return hypot(b.width, b.height) }.max() ?? 1
        // Strokes that run along the shape's edge, rather than across its middle.
        let whole = lines.map(box).reduce(CGRect.null) { $0.union($1) }
        let outer = lines.map { line -> Bool in
            // Sampled along each segment: a divider is just two points, both on the edge.
            var samples: [CGPoint] = []
            for k in line.points.indices.dropLast() {
                let a = line.points[k], b = line.points[k + 1]
                for t in 0..<8 {
                    let f = CGFloat(t) / 8
                    samples.append(CGPoint(x: a.x + (b.x - a.x) * f, y: a.y + (b.y - a.y) * f))
                }
            }
            let gaps = samples.map { p in min(p.x - whole.minX, whole.maxX - p.x, p.y - whole.minY, whole.maxY - p.y) }
            // An outline spans the shape both ways; a saucer's wide, flat rim doesn't.
            let b = box(line)
            guard b.width > whole.width * 0.8, b.height > whole.height * 0.8 else { return false }
            return gaps.reduce(0, +) / CGFloat(max(gaps.count, 1)) < biggest * 0.08
        }
        // Outlines first, then the other big strokes, each top to bottom; then the details in
        // reading order.
        let row = max(biggest * 0.25, 1)
        let big = lines.map { line -> Bool in let b = box(line); return hypot(b.width, b.height) > biggest * 0.55 }
        let sorted = lines.indices.sorted { i, j in
            if outer[i] != outer[j] { return outer[i] }
            if big[i] != big[j] { return big[i] }
            let bi = box(lines[i]), bj = box(lines[j])
            if big[i] { return (bi.minY, bi.minX) < (bj.minY, bj.minX) }
            return (Int(bi.midY / row), bi.minX) < (Int(bj.midY / row), bj.minX)
        }
        let leading = sorted.filter { big[$0] }.count
        lines = sorted.map { lines[$0] }

        // Each blob goes after the line that ends at it. A line is drawn toward its blob (tail
        // to arrowhead), unless it has one at both ends (a note's stem), when it keeps its way.
        var after: [Int: [Part]] = [:]
        var loose: [Part] = []
        var ends: [Int: Set<Bool>] = [:]
        for blob in blobs {
            let c = CGPoint(x: (blob.points[0].x + blob.points.last!.x) / 2, y: (blob.points[0].y + blob.points.last!.y) / 2)
            var best: (index: Int, atStart: Bool, distance: CGFloat)?
            for (k, line) in lines.enumerated() {
                guard let a = line.points.first, let b = line.points.last, hypot(a.x - b.x, a.y - b.y) > 3 else { continue }
                for (end, atStart) in [(a, true), (b, false)] {
                    let d = hypot(end.x - c.x, end.y - c.y)
                    if d < (best?.distance ?? blob.width * 0.9) { best = (k, atStart, d) }
                }
            }
            guard let best else { loose.append(blob); continue }
            ends[best.index, default: []].insert(best.atStart)
            after[best.index, default: []].append(blob)
        }
        for (k, at) in ends where at == [true] { lines[k].points.reverse() }
        // The outlines, then the rest in reading order, the pen carrying on to a stroke that
        // continues from where it is.
        var sequence = Array(lines.indices.prefix(leading))
        var left = Set(lines.indices).subtracting(sequence)
        var pen = sequence.last.flatMap { lines[$0].points.last }
        while !left.isEmpty {
            let reading = left.sorted()
            var next = reading[0]
            if let pen {
                // Stay with the line just drawn when another one carries on from it.
                let near = reading.min { i, j in
                    func gap(_ k: Int) -> CGFloat {
                        min(hypot(lines[k].points[0].x - pen.x, lines[k].points[0].y - pen.y),
                            hypot(lines[k].points.last!.x - pen.x, lines[k].points.last!.y - pen.y))
                    }
                    return gap(i) < gap(j)
                }!
                let a = lines[near].points[0], b = lines[near].points.last!
                if min(hypot(a.x - pen.x, a.y - pen.y), hypot(b.x - pen.x, b.y - pen.y)) < biggest * 0.12 { next = near }
                // Start from the end nearest the pen, unless that would point it away from its arrowhead.
                if next == near, hypot(b.x - pen.x, b.y - pen.y) < hypot(a.x - pen.x, a.y - pen.y), after[next] == nil,
                   hypot(a.x - b.x, a.y - b.y) > 3 {
                    lines[next].points.reverse()
                }
            }
            sequence.append(next)
            left.remove(next)
            pen = lines[next].points.last
        }
        var result: [Part] = []
        for k in sequence { result.append(lines[k]); result += after[k] ?? [] }
        return result + loose.sorted { (Int(box($0).midY / row), box($0).minX) < (Int(box($1).midY / row), box($1).minX) }
    }

    /// Gives each stroke its slot in the drawing: time in proportion to its length (short
    /// strokes still get a moment), each starting a little before the previous one ends.
    static func schedule(_ strokes: inout [SymbolStroke]) {
        let lengths = strokes.map(\.length)
        let average = lengths.reduce(0, +) / CGFloat(max(lengths.count, 1))
        let spans = lengths.map { $0 + average * 0.35 }
        let overlap: CGFloat = 0.3
        var t: CGFloat = 0
        var slots: [(CGFloat, CGFloat)] = []
        for (i, span) in spans.enumerated() {
            slots.append((t, t + span))
            t += span * (i == spans.count - 1 ? 1 : 1 - overlap)
        }
        let total = max(slots.map(\.1).max() ?? 1, 0.0001) // a long stroke can finish after a later short one
        for i in strokes.indices { strokes[i].start = slots[i].0 / total; strokes[i].end = slots[i].1 / total }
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

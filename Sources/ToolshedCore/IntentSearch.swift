import Foundation
import UniformTypeIdentifiers

public struct SearchResult: Identifiable, Hashable, Sendable {
    public let tool: Tool
    public let score: Double
    public var id: String { tool.id }
}

/// Offline, deterministic "I need to…" matcher. No ML: synonyms + stemming + fuzzy token
/// matching + IDF weighting + hand-written example phrases per tool.
public final class IntentSearch: @unchecked Sendable {
    private struct Entry {
        let tool: Tool
        let weights: [String: Double]      // stem → importance within this tool
        let phrases: [[String]]
        let directions: [(from: Set<String>, to: Set<String>)]
        let excludes: Set<String>
        let objects: Set<String>
        let nameStems: [String]
        let accepts: [UTType]
    }

    public let normalizer: TextNormalizer
    private let entries: [Entry]
    private let vocabulary: [String]
    private let idf: [String: Double]
    private let defaultIDF: Double

    public init(catalog: Catalog) {
        let normalizer = TextNormalizer(synonyms: catalog.synonyms)
        self.normalizer = normalizer

        entries = catalog.tools.map { tool in
            var weights: [String: Double] = [:]
            func add(_ text: String, _ w: Double) {
                for s in normalizer.stems(text) { weights[s] = max(weights[s] ?? 0, w) }
            }
            tool.phrases.forEach { add($0, 1.0) }
            tool.objects.forEach { add($0, 1.5) }
            tool.keywords.forEach { add($0, 2.0) }
            add(tool.name, 3.0)
            return Entry(
                tool: tool,
                weights: weights,
                phrases: tool.phrases.map { Array(Set(normalizer.stems($0))) }.filter { !$0.isEmpty },
                directions: tool.phrases.compactMap { normalizer.direction($0) },
                excludes: Set(tool.excludes.flatMap { normalizer.stems($0) }),
                objects: Set(tool.objects.flatMap { normalizer.stems($0) }),
                nameStems: normalizer.stems(tool.name),
                accepts: tool.accepts.compactMap { UTType($0) }
            )
        }

        var df: [String: Int] = [:]
        for e in entries { for s in e.weights.keys { df[s, default: 0] += 1 } }
        let n = Double(entries.count)
        idf = df.mapValues { log(1 + n / Double($0)) }
        defaultIDF = log(1 + n)
        vocabulary = Array(df.keys)
    }

    /// - Parameters:
    ///   - fileTypes: types of files the user dropped in; boosts tools that accept them.
    public func search(_ query: String, fileTypes: [UTType] = [], limit: Int = 6) -> [SearchResult] {
        let q = Array(NSOrderedSet(array: normalizer.stems(query))) as! [String]

        if q.isEmpty {
            guard !fileTypes.isEmpty else { return [] }
            return entries.filter { accepts($0, fileTypes) }
                .map { SearchResult(tool: $0.tool, score: 0.5) }
                .prefix(limit * 3).map { $0 }
        }

        // For each query token, which vocabulary stems does it plausibly mean, and how strongly?
        let candidates: [[(stem: String, sim: Double)]] = q.map { token in
            vocabulary.compactMap { v in
                let s = Self.similarity(token, v)
                return s > 0 ? (v, s) : nil
            }
        }
        // Best similarity of any query token to each vocabulary stem.
        var qmap: [String: Double] = [:]
        for list in candidates { for c in list { qmap[c.stem] = max(qmap[c.stem] ?? 0, c.sim) } }
        let qIDF: [Double] = candidates.enumerated().map { i, list in
            let best = list.max { $0.sim < $1.sim }
            return best.map { idf[$0.stem] ?? defaultIDF } ?? defaultIDF
        }
        let qSet = Set(q)
        let qDir = normalizer.direction(query)

        var results: [SearchResult] = []
        for e in entries {
            // 1. Coverage: how much of the query (IDF-weighted) this tool explains.
            var covered = 0.0, total = 0.0
            for (i, list) in candidates.enumerated() {
                var best = 0.0, bestIDF = qIDF[i]
                for c in list {
                    guard let w = e.weights[c.stem] else { continue }
                    let hit = c.sim * (0.6 + 0.4 * min(w, 3) / 3)
                    if hit > best { best = hit; bestIDF = idf[c.stem] ?? qIDF[i] }
                }
                covered += best * bestIDF
                total += bestIDF
            }
            let coverage = total > 0 ? covered / total : 0
            if coverage == 0 { continue }

            // 2. Best example-phrase overlap (Dice coefficient with fuzzy hits).
            var phrase = 0.0
            for p in e.phrases {
                let overlap = p.reduce(0.0) { $0 + (qmap[$1] ?? 0) }
                phrase = max(phrase, 2 * overlap / Double(q.count + p.count))
            }

            var score = 0.55 * coverage + 0.45 * min(phrase, 1)
            // "pdf to jpg" must not pick "jpg to pdf".
            var same = false, reversed = false
            if let qDir {
                same = e.directions.contains { !$0.from.isDisjoint(with: qDir.from) && !$0.to.isDisjoint(with: qDir.to) }
                reversed = e.directions.contains { !$0.from.isDisjoint(with: qDir.to) && !$0.to.isDisjoint(with: qDir.from) }
            }
            // Name stems drop "to", so a reversed query can spell out the other tool's name.
            if q == e.nameStems, same || !reversed { score += 0.3 }
            if !qSet.isDisjoint(with: e.objects) { score += 0.05 }
            // A tool's own example phrase isn't penalised for containing an excluded word.
            if !qSet.isDisjoint(with: e.excludes), !e.phrases.contains(where: { Set($0) == qSet }) { score *= 0.35 }
            if same { score += 0.15 } else if reversed { score -= 0.25 }
            if !fileTypes.isEmpty { score = accepts(e, fileTypes) ? score + 0.15 : score * 0.5 }

            if score > 0.2 { results.append(SearchResult(tool: e.tool, score: score)) }
        }

        results.sort { $0.score != $1.score ? $0.score > $1.score : $0.tool.name < $1.tool.name }
        // Drop results far below the leader so a confident match isn't buried in noise.
        if let top = results.first?.score { results = results.filter { $0.score >= top * 0.45 } }
        return Array(results.prefix(limit))
    }

    private func accepts(_ e: Entry, _ types: [UTType]) -> Bool {
        types.contains { t in e.accepts.contains { t.conforms(to: $0) } }
    }

    // MARK: Fuzzy token similarity

    static func similarity(_ q: String, _ v: String) -> Double {
        if q == v { return 1 }
        let qc = q.count, vc = v.count
        if qc >= 3, v.hasPrefix(q) { return 0.85 * Double(qc) / Double(max(qc, min(vc, qc + 4))) + 0.0 }
        if vc >= 4, q.hasPrefix(v) { return 0.75 }
        let m = min(qc, vc)
        guard m >= 3, abs(qc - vc) <= 2 else { return 0 }
        let d = editDistance(q, v, limit: 2)
        // Short stems ("meg" for "merg"): one edit, same first letter, other side longer.
        if m == 3 { return d == 1 && q.first == v.first && max(qc, vc) >= 4 ? 0.6 : 0 }
        if d <= 1 { return 0.75 }
        if d == 2, m >= 7 { return 0.6 }
        return 0
    }

    /// Optimal string alignment distance (Levenshtein + adjacent transpositions), capped at `limit + 1`.
    static func editDistance(_ a: String, _ b: String, limit: Int) -> Int {
        let a = Array(a), b = Array(b)
        var prev2 = [Int](repeating: 0, count: b.count + 1)
        var prev = Array(0...b.count)
        var cur = prev
        for i in 1...a.count {
            cur[0] = i
            var rowMin = cur[0]
            for j in 1...b.count {
                let cost = a[i - 1] == b[j - 1] ? 0 : 1
                cur[j] = min(prev[j] + 1, cur[j - 1] + 1, prev[j - 1] + cost)
                if i > 1, j > 1, a[i - 1] == b[j - 2], a[i - 2] == b[j - 1] {
                    cur[j] = min(cur[j], prev2[j - 2] + 1)
                }
                rowMin = min(rowMin, cur[j])
            }
            if rowMin > limit { return limit + 1 }
            prev2 = prev; prev = cur
        }
        return prev[b.count]
    }
}

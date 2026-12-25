import Foundation

/// Turns free text ("I need to make this vid smaller") into canonical stems
/// (["compress", "video"]). Applied identically to queries and catalog phrases,
/// so both sides always agree.
public struct TextNormalizer: Sendable {
    /// Keyed by first token; each group is longest pattern first.
    private let multiword: [String: [(pattern: [String], replacement: String)]]
    private let words: [String: String]

    public init(synonyms: Synonyms) {
        let patterns = synonyms.multiword
            .map { (pattern: Self.rawTokens($0.key), replacement: $0.value) }
            .filter { !$0.pattern.isEmpty }
            .sorted { $0.pattern.count > $1.pattern.count }
        multiword = Dictionary(grouping: patterns) { $0.pattern[0] }
        words = synonyms.words
    }

    static let stopwords: Set<String> = [
        "i", "im", "me", "my", "mine", "we", "our", "us", "you", "your", "he", "she", "they", "them",
        "need", "needs", "want", "wanna", "wants", "would", "like", "to", "how", "do", "does", "did",
        "can", "could", "should", "please", "pls", "help", "a", "an", "the", "this", "that", "these",
        "those", "it", "its", "is", "are", "was", "were", "be", "been", "am", "of", "for", "on", "in",
        "at", "with", "from", "into", "onto", "and", "or", "so", "just", "some", "any", "there", "here",
        "what", "whats", "which", "who", "where", "when", "why", "get", "got", "make", "made", "let",
        "lets", "try", "trying", "way", "quick", "quickly", "easily", "easy", "really", "very", "thing",
        "things", "stuff", "something", "s", "t", "m", "ll", "re", "ve", "d", "up", "out", "by", "as",
        "using", "use", "will", "going", "gonna", "have", "has", "had", "tool", "bunch",
    ]

    /// Lowercase, strip accents, split on anything that isn't a letter or digit.
    static func rawTokens(_ text: String) -> [String] {
        let folded = text.folding(options: [.caseInsensitive, .diacriticInsensitive], locale: nil)
            .replacingOccurrences(of: "'", with: "")
            .replacingOccurrences(of: "’", with: "")
        var out: [String] = []
        for part in folded.split(whereSeparator: { !($0.isLetter || $0.isNumber) }) {
            let token = String(part)
            // "25mb" → "25", "mb" so size units match on their own.
            if let unit = ["mb", "kb", "gb"].first(where: { token.hasSuffix($0) && token.count > $0.count }),
               token.dropLast(unit.count).allSatisfy(\.isNumber) {
                out.append(String(token.dropLast(unit.count)))
                out.append(unit)
            } else {
                out.append(token)
            }
        }
        return out
    }

    /// For "pdf to jpg"-style queries: stems before and after the last "to"/"into"
    /// that has meaningful words on both sides, or "make a pdf from photos" the other
    /// way round. Nil when there's no direction.
    public func direction(_ text: String) -> (from: Set<String>, to: Set<String>)? {
        let raw = Self.rawTokens(text)
        for i in raw.indices.reversed() where raw[i] == "to" || raw[i] == "into" {
            let from = Set(stems(raw[..<i].joined(separator: " ")))
            let to = Set(stems(raw[(i + 1)...].joined(separator: " ")))
            if !from.isEmpty, !to.isEmpty { return (from, to) }
        }
        // Only after "make"/"create": "remove background from a photo" has no direction.
        if let i = raw.lastIndex(of: "from"), let verb = raw[..<i].firstIndex(where: { $0 == "make" || $0 == "create" }) {
            let to = Set(stems(raw[(verb + 1)..<i].joined(separator: " ")))
            let from = Set(stems(raw[(i + 1)...].joined(separator: " ")))
            if !from.isEmpty, !to.isEmpty { return (from, to) }
        }
        return nil
    }

    /// Full pipeline: tokens → multiword synonyms → word synonyms → stopwords → stems.
    public func stems(_ text: String) -> [String] {
        let raw = Self.rawTokens(text)
        var merged: [String] = []
        var i = 0
        outer: while i < raw.count {
            for (pattern, replacement) in multiword[raw[i]] ?? [] where i + pattern.count <= raw.count {
                if raw[i..<(i + pattern.count)].elementsEqual(pattern) {
                    merged.append(replacement)
                    i += pattern.count
                    continue outer
                }
            }
            merged.append(raw[i])
            i += 1
        }
        return merged
            .map { words[$0] ?? $0 }
            .filter { !Self.stopwords.contains($0) }
            .map(Self.stem)
    }

    private static let irregular: [String: String] = [
        "making": "make", "took": "take", "taken": "take", "said": "say",
        "shrank": "compress", "shrunk": "compress", "children": "kid", "people": "person",
        "videos": "video", "audios": "audio", "photos": "image", "copies": "copy", "copied": "copy",
    ]
    private static let keepAsIs: Set<String> = [
        "string", "everything", "nothing", "ring", "bring", "spring", "during", "ping",
        "speed", "feed", "seed", "embed", "always", "macos", "news", "lens", "less", "unless",
        "class", "pass", "glass", "process", "address", "access", "series", "species", "chess",
        "plus", "status", "canvas", "atlas", "alias",
    ]

    /// A deliberately tiny stemmer: it only needs to be consistent, not linguistically perfect.
    static func stem(_ word: String) -> String {
        if let mapped = irregular[word] { return mapped }
        if word.count <= 3 || word.first!.isNumber || keepAsIs.contains(word) { return word }
        var w = word
        if w.hasSuffix("ies"), w.count > 4 { w = String(w.dropLast(3)) + "y" }
        else if w.hasSuffix("sses") { w = String(w.dropLast(2)) }
        else if ["ches", "shes", "xes", "zes"].contains(where: w.hasSuffix) { w = String(w.dropLast(2)) }
        else if w.hasSuffix("s"), !w.hasSuffix("ss"), !w.hasSuffix("us"), w.count > 3 { w = String(w.dropLast()) }

        if w.hasSuffix("ing"), w.count > 5 { w = undouble(String(w.dropLast(3))) }
        else if w.hasSuffix("ed"), !w.hasSuffix("eed"), w.count > 4 { w = undouble(String(w.dropLast(2))) }

        if w.hasSuffix("e"), w.count > 3 { w = String(w.dropLast()) }
        return w
    }

    /// "trimm" → "trim", "stopp" → "stop" (but leave "compress", "fill", "add").
    private static func undouble(_ w: String) -> String {
        guard w.count > 3, let last = w.last, w.dropLast().last == last,
              !"slzaeiou".contains(last) else { return w }
        return String(w.dropLast())
    }
}

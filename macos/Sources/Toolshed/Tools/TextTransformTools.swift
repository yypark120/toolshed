import SwiftUI
import AppKit

// MARK: - Change case

struct ChangeCaseTool: View {
    enum Style: String, CaseIterable, Identifiable {
        case upper = "UPPERCASE", lower = "lowercase", title = "Title Case", sentence = "Sentence case",
             camel = "camelCase", pascal = "PascalCase", snake = "snake_case", kebab = "kebab-case", constant = "CONSTANT_CASE"
        var id: String { rawValue }
    }
    @State private var input = ""
    @AppStorage("ChangeCaseTool.style") private var style: Style = .title

    var body: some View {
        TextIOView(input: $input, output: Self.convert(input, to: style)) {
            Picker("Case", selection: $style) { ForEach(Style.allCases) { Text($0.rawValue).tag($0) } }
                .pickerStyle(.radioGroup)
        }
    }

    static let smallWords: Set<String> = ["a", "an", "the", "and", "but", "or", "nor", "for", "so", "yet", "as", "at",
                                          "by", "in", "of", "off", "on", "per", "to", "up", "via", "vs", "from", "into", "with"]

    /// Converts each line separately, so lists keep their line breaks.
    static func convert(_ text: String, to style: Style) -> String {
        switch style {
        case .upper: return text.uppercased()
        case .lower: return text.lowercased()
        case .sentence: return sentence(text)
        default: return text.components(separatedBy: "\n").map { line($0, style) }.joined(separator: "\n")
        }
    }

    private static func line(_ line: String, _ style: Style) -> String {
        if style == .title {
            // A shouted line has no mixed-case words worth keeping.
            var line = line
            if line.split(separator: " ").count > 1, !line.contains(where: \.isLowercase) { line = line.lowercased() }
            // Keep spacing and punctuation; change only the letters of each word.
            let parts = line.split(separator: " ", omittingEmptySubsequences: false).map(String.init)
            let lastWord = parts.lastIndex { !$0.isEmpty } ?? 0
            let firstWord = parts.firstIndex { !$0.isEmpty } ?? 0
            return parts.enumerated().map { i, w in
                let bare = w.lowercased().trimmingCharacters(in: .punctuationCharacters)
                if i != firstWord, i != lastWord, smallWords.contains(bare) { return w.lowercased() }
                // Leave words that already mix cases (iPhone, McDonald, NASA) alone.
                if w.dropFirst().contains(where: \.isUppercase) { return w }
                return capitalizeFirstLetter(w.lowercased())
            }.joined(separator: " ")
        }
        let words = self.words(line).map { $0.lowercased() }
        guard !words.isEmpty else { return line }
        switch style {
        case .camel: return words[0] + words.dropFirst().map(capitalizeFirstLetter).joined()
        case .pascal: return words.map(capitalizeFirstLetter).joined()
        case .snake: return words.joined(separator: "_")
        case .kebab: return words.joined(separator: "-")
        case .constant: return words.joined(separator: "_").uppercased()
        default: return line
        }
    }

    private static func capitalizeFirstLetter(_ w: String) -> String {
        guard let i = w.firstIndex(where: \.isLetter) else { return w }
        return w[..<i] + w[i].uppercased() + w[w.index(after: i)...]
    }

    private static func sentence(_ text: String) -> String {
        // A sentence ends at .!? only when a space follows, so "3.5" and "file.txt" stay whole.
        var out = "", startOfSentence = true, ended = false, word = ""
        for ch in text.lowercased() {
            if ch == "\n" || (ended && ch.isWhitespace) { startOfSentence = true }
            if ch.isLetter || ch.isNumber { ended = false }
            if ch == "!" || ch == "?" { ended = true }
            // Not after "i.e.", "e.g." or "vs.".
            if ch == "." { ended = !(word.contains(".") || word == "vs") }
            word = ch.isWhitespace ? "" : word + String(ch)
            if startOfSentence, ch.isLetter { out += ch.uppercased(); startOfSentence = false; continue }
            out.append(ch)
        }
        // "i" on its own is always a capital (but not in "i.e.").
        return out.replacingOccurrences(of: #"\bi\b(?!\.\p{L})"#, with: "I", options: .regularExpression)
    }

    /// Splits "parseHTMLFile v2_name-x" into ["parse", "HTML", "File", "v2", "name", "x"].
    static func words(_ s: String) -> [String] {
        var words: [String] = [], current = ""
        let chars = Array(s)
        for (i, c) in chars.enumerated() {
            guard c.isLetter || c.isNumber else {
                if !current.isEmpty { words.append(current); current = "" }
                continue
            }
            if !current.isEmpty, let prev = current.last {
                let next = i + 1 < chars.count ? chars[i + 1] : nil
                // aB → a|B, and ABc → A|Bc (the end of an acronym).
                if (prev.isLowercase && c.isUppercase) || (prev.isUppercase && c.isUppercase && next?.isLowercase == true) {
                    words.append(current); current = ""
                }
            }
            current.append(c)
        }
        if !current.isEmpty { words.append(current) }
        return words
    }
}

// MARK: - Sort and dedupe lines

struct SortLinesTool: View {
    enum Order: String, CaseIterable, Identifiable {
        case keep = "Keep order", az = "A → Z", za = "Z → A", natural = "Numbers in order", length = "Shortest first",
             reverse = "Reverse", shuffle = "Shuffle"
        var id: String { rawValue }
    }
    struct Options: Equatable {
        var order: Order = .az
        var dedupe = true
        var ignoreCase = false
        var trim = true
        var dropEmpty = true
    }
    @State private var input = ""
    @AppStorage("SortLinesTool.order") private var order: Order = .az
    @AppStorage("SortLinesTool.dedupe") private var dedupe = true
    @AppStorage("SortLinesTool.ignoreCase") private var ignoreCase = false
    @AppStorage("SortLinesTool.trim") private var trim = true
    @AppStorage("SortLinesTool.dropEmpty") private var dropEmpty = true
    @State private var seed = UInt64.random(in: 1...UInt64.max)

    var body: some View {
        let options = Options(order: order, dedupe: dedupe, ignoreCase: ignoreCase, trim: trim, dropEmpty: dropEmpty)
        let lines = input.isEmpty ? [] : input.components(separatedBy: "\n")
        let result = Self.process(lines, options, seed: seed)
        TextIOView(input: $input, output: result.joined(separator: "\n"),
                   outputLabel: input.isEmpty ? "Output" : "Output · \(lines.count) → \(result.count) lines") {
            Picker("Order", selection: $order) { ForEach(Order.allCases) { Text($0.rawValue).tag($0) } }
            if order == .shuffle { Button("Shuffle Again") { seed = .random(in: 1...UInt64.max) } }
            Toggle("Remove duplicates", isOn: $dedupe)
            Toggle("Ignore case", isOn: $ignoreCase)
            Toggle("Trim spaces", isOn: $trim)
            Toggle("Remove empty lines", isOn: $dropEmpty)
        }
    }

    static func process(_ lines: [String], _ o: Options, seed: UInt64 = 1) -> [String] {
        var out = o.trim ? lines.map { $0.trimmingCharacters(in: .whitespaces) } : lines
        if o.dropEmpty { out.removeAll { $0.trimmingCharacters(in: .whitespaces).isEmpty } }
        if o.dedupe {
            var seen = Set<String>()
            out = out.filter { seen.insert(o.ignoreCase ? $0.lowercased() : $0).inserted }
        }
        let options: String.CompareOptions = o.ignoreCase ? [.caseInsensitive] : []
        switch o.order {
        case .keep: break
        case .az: out.sort { $0.compare($1, options: options) == .orderedAscending }
        case .za: out.sort { $0.compare($1, options: options) == .orderedDescending }
        case .natural: out.sort { $0.compare($1, options: options.union(.numeric)) == .orderedAscending }
        case .length: out = out.enumerated().sorted { ($0.element.count, $0.offset) < ($1.element.count, $1.offset) }.map(\.element)
        case .reverse: out.reverse()
        case .shuffle:
            var rng = SeededRandom(seed: seed)
            out.shuffle(using: &rng)
        }
        return out
    }
}

/// A small repeatable random source (SplitMix64), so "Shuffle" doesn't reshuffle on every keystroke.
struct SeededRandom: RandomNumberGenerator {
    var state: UInt64
    init(seed: UInt64) { state = seed }
    mutating func next() -> UInt64 {
        state &+= 0x9E3779B97F4A7C15
        var z = state
        z = (z ^ (z >> 30)) &* 0xBF58476D1CE4E5B9
        z = (z ^ (z >> 27)) &* 0x94D049BB133111EB
        return z ^ (z >> 31)
    }
}

// MARK: - Find and replace in files

enum FindReplace {
    struct Query: Sendable {
        var find: String
        var replace: String
        var matchCase = false
        var wholeWords = false
        var regex = false
    }
    struct FileMatch: Identifiable, Sendable {
        var id: URL { url }
        let url: URL
        let count: Int
        /// A few changed lines: (line number, before, after).
        let samples: [(Int, String, String)]
    }

    static func expression(_ q: Query) throws -> NSRegularExpression {
        var pattern = q.regex ? q.find : NSRegularExpression.escapedPattern(for: q.find)
        if q.wholeWords { pattern = #"\b(?:"# + pattern + #")\b"# }
        var options: NSRegularExpression.Options = q.matchCase ? [] : [.caseInsensitive]
        // ^ and $ mean each line, as in the preview.
        if q.regex { options.insert(.anchorsMatchLines) }
        do { return try NSRegularExpression(pattern: pattern, options: options) }
        catch { throw ToolError("That isn't a valid regular expression.") }
    }

    /// The replacement text, taken literally unless regex mode is on (where $1 means group 1).
    static func template(_ q: Query) -> String {
        q.regex ? q.replace : NSRegularExpression.escapedTemplate(for: q.replace)
    }

    /// Text files under the given files and folders. Skips hidden items, packages, binaries and huge files.
    static func textFiles(in roots: [URL], extensions: [String], includeHidden: Bool) -> [URL] {
        let exts = Set(extensions.map { $0.lowercased().trimmingCharacters(in: CharacterSet(charactersIn: "*. ")) }.filter { !$0.isEmpty })
        var found: [URL] = []
        func consider(_ url: URL) {
            if !exts.isEmpty, !exts.contains(url.pathExtension.lowercased()) { return }
            guard let size = try? url.resourceValues(forKeys: [.fileSizeKey]).fileSize, size <= 20_000_000 else { return }
            if isText(url) { found.append(url) }
        }
        for root in roots {
            if (try? root.resourceValues(forKeys: [.isDirectoryKey]).isDirectory) == true {
                var options: FileManager.DirectoryEnumerationOptions = [.skipsPackageDescendants]
                if !includeHidden { options.insert(.skipsHiddenFiles) }
                let e = FileManager.default.enumerator(at: root, includingPropertiesForKeys: [.isRegularFileKey], options: options)
                while let url = e?.nextObject() as? URL {
                    if ["node_modules", ".git", ".build"].contains(url.lastPathComponent) { e?.skipDescendants(); continue }
                    if (try? url.resourceValues(forKeys: [.isRegularFileKey]).isRegularFile) == true { consider(url) }
                }
            } else {
                consider(root)
            }
        }
        return found.sorted { $0.path < $1.path }
    }

    static func isText(_ url: URL) -> Bool {
        guard let handle = try? FileHandle(forReadingFrom: url) else { return false }
        defer { try? handle.close() }
        let head = (try? handle.read(upToCount: 8192)) ?? Data()
        return !head.contains(0) && (String(data: head, encoding: .utf8) != nil || head.count == 8192)
    }

    static func scan(_ files: [URL], _ q: Query) throws -> [FileMatch] {
        let regex = try expression(q)
        let template = self.template(q)
        return files.compactMap { url in
            guard let text = try? String(contentsOf: url, encoding: .utf8) else { return nil }
            let count = regex.numberOfMatches(in: text, range: NSRange(text.startIndex..., in: text))
            guard count > 0 else { return nil }
            var samples: [(Int, String, String)] = []
            for (n, line) in text.components(separatedBy: "\n").enumerated() where samples.count < 3 {
                let range = NSRange(line.startIndex..., in: line)
                if regex.firstMatch(in: line, range: range) != nil {
                    samples.append((n + 1, line, regex.stringByReplacingMatches(in: line, range: range, withTemplate: template)))
                }
            }
            return FileMatch(url: url, count: count, samples: samples)
        }
    }

    /// Stopped part way: `changed` files were already rewritten and can be undone.
    struct PartialReplace: LocalizedError {
        let changed: Int
        let underlying: Error
        var errorDescription: String? {
            changed == 0 ? underlying.localizedDescription
                : "\(underlying.localizedDescription) \(changed) file\(changed == 1 ? " was" : "s were") already changed; Undo puts \(changed == 1 ? "it" : "them") back."
        }
    }

    /// Rewrites each file, first copying the original into `backup` (mirroring its full path) for Undo.
    static func apply(_ matches: [FileMatch], _ q: Query, backup: URL) throws -> Int {
        let regex = try expression(q)
        let template = self.template(q)
        var changed = 0
        for m in matches {
            guard let text = try? String(contentsOf: m.url, encoding: .utf8) else { continue }
            let new = regex.stringByReplacingMatches(in: text, range: NSRange(text.startIndex..., in: text), withTemplate: template)
            guard new != text else { continue }
            let copy = backup.appendingPathComponent(m.url.path)
            do {
                try FileManager.default.createDirectory(at: copy.deletingLastPathComponent(), withIntermediateDirectories: true)
                try FileManager.default.copyItem(at: m.url, to: copy)
                do { try new.write(to: m.url, atomically: true, encoding: .utf8) }
                // It wasn't changed, so Undo mustn't try to put it back.
                catch { try? FileManager.default.removeItem(at: copy); throw error }
            } catch { throw PartialReplace(changed: changed, underlying: error) }
            changed += 1
        }
        return changed
    }

    /// Puts every backed-up file back where it came from.
    static func undo(_ backup: URL) throws -> Int {
        var restored = 0
        // The enumerator reports resolved paths (/private/var…), so compare against the resolved root.
        let root = backup.resolvingSymlinksInPath().path
        let e = FileManager.default.enumerator(at: backup, includingPropertiesForKeys: [.isRegularFileKey])
        while let item = e?.nextObject() as? URL {
            let copy = item.resolvingSymlinksInPath()
            guard copy.path.hasPrefix(root + "/"),
                  (try? copy.resourceValues(forKeys: [.isRegularFileKey]).isRegularFile) == true else { continue }
            let original = URL(fileURLWithPath: String(copy.path.dropFirst(root.count)))
            _ = try FileManager.default.replaceItemAt(original, withItemAt: copy)
            restored += 1
        }
        try? FileManager.default.removeItem(at: backup)
        return restored
    }

    static var backupRoot: URL { SearchLog.fileURL.deletingLastPathComponent().appendingPathComponent("Replace Backups") }
}

struct FindReplaceFilesTool: View {
    @State var files: [URL]
    @State private var find = ""
    @State private var replace = ""
    @AppStorage("FindReplaceFilesTool.matchCase") private var matchCase = false
    @AppStorage("FindReplaceFilesTool.wholeWords") private var wholeWords = false
    @AppStorage("FindReplaceFilesTool.regex") private var regex = false
    @AppStorage("FindReplaceFilesTool.extensions") private var extensions = ""
    @AppStorage("FindReplaceFilesTool.hidden") private var includeHidden = false
    @State private var matches: [FindReplace.FileMatch] = []
    @State private var scanned = 0
    @State private var message: String?
    @State private var lastBackup: URL?
    @State private var busy = false

    private var query: FindReplace.Query {
        .init(find: find, replace: replace, matchCase: matchCase, wholeWords: wholeWords, regex: regex)
    }

    var body: some View {
        ToolLayout(onDrop: { files = $0 }) {
            if files.isEmpty {
                EmptyStage(title: "Drop a Folder or Files Here", symbol: "doc.text.magnifyingglass") {
                    Button("Choose…", action: choose)
                }
            } else if matches.isEmpty {
                EmptyStage(title: "Preview Before Replacing", symbol: "doc.text.magnifyingglass",
                           message: "Type what to find, then press Preview to see every change first.")
            } else {
                ScrollView {
                    GlassPanel(title: "\(matches.reduce(0) { $0 + $1.count }) matches in \(matches.count) of \(scanned) files") {
                        LazyVStack(alignment: .leading, spacing: 8) {
                            ForEach(matches.prefix(200)) { m in
                                VStack(alignment: .leading, spacing: 3) {
                                    HStack {
                                        Text(m.url.lastPathComponent).bold()
                                        Text(m.url.deletingLastPathComponent().path.replacingOccurrences(of: NSHomeDirectory(), with: "~"))
                                            .foregroundStyle(.secondary).lineLimit(1).truncationMode(.head)
                                        Spacer()
                                        Text("\(m.count)").monospacedDigit().foregroundStyle(.secondary)
                                    }
                                    ForEach(m.samples, id: \.0) { n, before, after in
                                        let was = Text(before.trimmingCharacters(in: .whitespaces)).strikethrough().foregroundStyle(.red)
                                        let now = Text(after.trimmingCharacters(in: .whitespaces)).foregroundStyle(.green)
                                        Text("\(Text("\(n): ").foregroundStyle(.secondary))\(was)  →  \(now)")
                                    }
                                    .font(.system(.caption, design: .monospaced)).lineLimit(1)
                                }
                            }
                        }
                    }
                    .padding(16)
                }
            }
        } controls: {
            ChosenItem(url: files.first, prompt: "No folder or files", choose: choose)
            if files.count > 1 { Text("and \(files.count - 1) more").font(.caption).foregroundStyle(.secondary) }
            TextField("Find", text: $find).textFieldStyle(.roundedBorder)
            TextField("Replace with", text: $replace).textFieldStyle(.roundedBorder)
            Toggle("Match case", isOn: $matchCase)
            Toggle("Whole words", isOn: $wholeWords)
            Toggle("Regular expression", isOn: $regex)
            Toggle("Include hidden files", isOn: $includeHidden)
            Text("Only these extensions")
            TextField("all text files (e.g. txt, md)", text: $extensions).textFieldStyle(.roundedBorder)
                .accessibilityLabel("Only these extensions")
            if let message { Text(message).font(.callout).foregroundStyle(.secondary) }
        } actions: {
            Button("Replace in \(matches.count) File\(matches.count == 1 ? "" : "s")") { Task { await apply() } }
                .buttonStyle(.glassProminent)
                .disabled(matches.isEmpty || busy)
            Button("Preview") { Task { await preview() } }
                .disabled(files.isEmpty || find.isEmpty || busy)
            if lastBackup != nil { Button("Undo Last Replace") { undo() } }
        }
        .onChange(of: [find, replace, extensions]) { matches = [] }
        .onChange(of: [matchCase, wholeWords, regex, includeHidden]) { matches = [] }
        .onChange(of: files) { matches = [] }
    }

    private func choose() {
        let picked = ChosenItem.panel(folders: true, multiple: true)
        if !picked.isEmpty { files = picked }
    }

    private func preview() async {
        busy = true; defer { busy = false }
        let roots = files, q = query, exts = extensions.split(separator: ",").map(String.init), hidden = includeHidden
        do {
            let (found, total) = try await offMain {
                let list = FindReplace.textFiles(in: roots, extensions: exts, includeHidden: hidden)
                return (try FindReplace.scan(list, q), list.count)
            }
            matches = found; scanned = total
            message = found.isEmpty ? "No matches in \(total) text file\(total == 1 ? "" : "s")." : nil
        } catch { message = error.localizedDescription }
    }

    private func apply() async {
        busy = true; defer { busy = false }
        let m = matches, q = query
        let backup = FindReplace.backupRoot.appendingPathComponent(ISO8601DateFormatter().string(from: Date()))
        do {
            let n = try await offMain { try FindReplace.apply(m, q, backup: backup) }
            lastBackup = backup
            SaveUndo.shared.forget() // these files changed in place: ⌘Z mustn't reach past that to an older save
            matches = []
            message = "Changed \(n) file\(n == 1 ? "" : "s"). The originals are saved, so Undo can put them back."
        } catch {
            message = error.localizedDescription
            if let partial = error as? FindReplace.PartialReplace, partial.changed > 0 { lastBackup = backup; matches = []; SaveUndo.shared.forget() }
        }
    }

    private func undo() {
        guard let backup = lastBackup else { return }
        do { let n = try FindReplace.undo(backup); message = "Restored \(n) file\(n == 1 ? "" : "s")."; lastBackup = nil }
        catch { message = error.localizedDescription }
    }
}

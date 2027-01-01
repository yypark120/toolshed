import SwiftUI
import CryptoKit

// MARK: - JSON formatter

struct JSONFormatterTool: View {
    enum Mode: String, CaseIterable { case pretty = "Pretty", minify = "Minify" }
    @State private var input = ""
    @AppStorage("JSONFormatterTool.mode") private var mode: Mode = .pretty
    @AppStorage("JSONFormatterTool.sortKeys") private var sortKeys = false

    var body: some View {
        let (output, isError) = Self.format(input, mode: mode, sortKeys: sortKeys)
        TextIOView(input: $input, output: output, outputLabel: isError ? "Invalid JSON" : "Output", isError: isError) {
            Picker("Format", selection: $mode) { ForEach(Mode.allCases, id: \.self) { Text($0.rawValue) } }
                .pickerStyle(.segmented).labelsHidden()
            Toggle("Sort keys", isOn: $sortKeys)
        }
    }

    static func format(_ s: String, mode: Mode, sortKeys: Bool) -> (String, Bool) {
        guard !s.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { return ("", false) }
        do {
            let obj = try JSONSerialization.jsonObject(with: Data(s.utf8), options: [.fragmentsAllowed, .json5Allowed])
            // JSON5 accepts NaN and Infinity, but JSON can't contain them (writing them would crash).
            let writable = (obj is [Any] || obj is [String: Any]) ? JSONSerialization.isValidJSONObject(obj)
                : (obj as? NSNumber).map { $0.doubleValue.isFinite } ?? true
            guard writable else { return ("NaN and Infinity aren't allowed in JSON.", true) }
            var opts: JSONSerialization.WritingOptions = [.withoutEscapingSlashes, .fragmentsAllowed]
            if mode == .pretty { opts.insert(.prettyPrinted) }
            if sortKeys { opts.insert(.sortedKeys) }
            let data = try JSONSerialization.data(withJSONObject: tidyNumbers(obj), options: opts)
            return (String(decoding: data, as: UTF8.self), false)
        } catch {
            let ns = error as NSError
            return ((ns.userInfo[NSDebugDescriptionErrorKey] as? String) ?? error.localizedDescription, true)
        }
    }

    /// JSONSerialization writes the double 0.1 as 0.10000000000000001; its shortest decimal form
    /// is the same number. (Decimal only reaches 1e127, so extremes are left alone.)
    static func tidyNumbers(_ value: Any) -> Any {
        if let a = value as? [Any] { return a.map(tidyNumbers) }
        if let o = value as? [String: Any] { return o.mapValues(tidyNumbers) }
        guard let n = value as? NSNumber, !(n is NSDecimalNumber), CFNumberIsFloatType(n),
              abs(n.doubleValue) > 1e-100, abs(n.doubleValue) < 1e100 else { return value }
        return NSDecimalNumber(string: "\(n.doubleValue)", locale: Locale(identifier: "en_US_POSIX"))
    }
}

// MARK: - Base64

struct Base64Tool: View {
    @State private var input = ""
    @AppStorage("Base64Tool.decode") private var decode = false
    @AppStorage("Base64Tool.urlSafe") private var urlSafe = false

    var body: some View {
        let result = Self.convert(input, decode: decode, urlSafe: urlSafe)
        TextIOView(input: $input, output: result ?? "Not valid Base64", isError: result == nil) {
            Picker("Direction", selection: $decode) { Text("Encode").tag(false); Text("Decode").tag(true) }
                .pickerStyle(.segmented).labelsHidden()
            Toggle("URL-safe", isOn: $urlSafe)
        }
    }

    static func convert(_ s: String, decode: Bool, urlSafe: Bool) -> String? {
        if !decode {
            var out = Data(s.utf8).base64EncodedString()
            if urlSafe {
                out = out.replacingOccurrences(of: "+", with: "-").replacingOccurrences(of: "/", with: "_")
                    .replacingOccurrences(of: "=", with: "")
            }
            return out
        }
        guard let data = base64Data(s) else { return s.isEmpty ? "" : nil }
        return String(data: data, encoding: .utf8) ?? "(\(data.count) bytes of binary data)"
    }

    /// Accepts standard or URL-safe Base64, with or without padding/whitespace.
    static func base64Data(_ s: String) -> Data? {
        var t = s.filter { !$0.isWhitespace }.replacingOccurrences(of: "-", with: "+").replacingOccurrences(of: "_", with: "/")
        while t.count % 4 != 0 { t += "=" }
        return Data(base64Encoded: t)
    }
}

// MARK: - Hash

struct HashTool: View {
    @State private var input = ""
    @State private var fileURL: URL?
    @State private var fileHashes: [(String, String)] = []
    @State private var verify = ""

    var body: some View {
        let hashes = fileURL == nil ? Self.hashes(Data(input.utf8)) : fileHashes
        ToolLayout(onDrop: { fileURL = $0.first }) {
            VStack(spacing: 12) {
                GlassPanel(title: fileURL == nil ? "Text" : "File") {
                    if let fileURL {
                        Label(fileURL.lastPathComponent, systemImage: "doc").lineLimit(1).truncationMode(.middle)
                    } else {
                        CodeEditor(text: $input).frame(maxHeight: .infinity)
                    }
                }
                GlassPanel(title: "Hashes") {
                    if hashes.isEmpty { ProgressView().controlSize(.small) }
                    ForEach(hashes, id: \.0) { ValueRow(label: $0.0, value: $0.1) }
                }
            }
            .padding(16)
        } controls: {
            Text("Expected checksum").font(.headline)
            TextField("Paste to verify", text: $verify).textFieldStyle(.roundedBorder)
            if !verify.isEmpty, !hashes.isEmpty {
                let match = hashes.first { $0.1.caseInsensitiveCompare(verify.trimmingCharacters(in: .whitespaces)) == .orderedSame }
                Label(match.map { "Matches \($0.0)" } ?? "No match", systemImage: match == nil ? "xmark.octagon" : "checkmark.seal")
                    .foregroundStyle(match == nil ? .red : .green)
            }
        } actions: {
            Button("Hash a File…") { if let url = ChosenItem.panel().first { fileURL = url } }
            if fileURL != nil { Button("Back to Text") { fileURL = nil } }
        }
        .task(id: fileURL) {
            fileHashes = []   // never show one file's hashes under another's name
            guard let fileURL else { return }
            let result = (try? await offMain { try Self.hashes(Data(contentsOf: fileURL, options: .mappedIfSafe)) }) ?? []
            if !Task.isCancelled { fileHashes = result }
        }
    }

    nonisolated static func hashes(_ data: Data) -> [(String, String)] {
        func hex<D: Sequence>(_ d: D) -> String where D.Element == UInt8 { d.map { String(format: "%02x", $0) }.joined() }
        return [("MD5", hex(Insecure.MD5.hash(data: data))), ("SHA-1", hex(Insecure.SHA1.hash(data: data))),
                ("SHA-256", hex(SHA256.hash(data: data))), ("SHA-512", hex(SHA512.hash(data: data)))]
    }
}

// MARK: - UUID

struct UUIDTool: View {
    @AppStorage("UUIDTool.count") private var count = 5
    @AppStorage("UUIDTool.uppercase") private var uppercase = false
    @AppStorage("UUIDTool.v7") private var v7 = false
    @State private var uuids: [String] = []

    var body: some View {
        ToolLayout {
            ScrollView {
                Text(uuids.joined(separator: "\n")).font(.system(.body, design: .monospaced)).textSelection(.enabled)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(16)
            }
        } controls: {
            Stepper("Count: \(count)", value: $count, in: 1...500)
            Picker("Version", selection: $v7) { Text("v4 (random)").tag(false); Text("v7 (time-ordered)").tag(true) }
                .pickerStyle(.radioGroup)
            Toggle("Uppercase", isOn: $uppercase)
        } actions: {
            Button("Generate") { generate() }.buttonStyle(.glassProminent).keyboardShortcut(.return, modifiers: .command)
            CopyButton(text: uuids.joined(separator: "\n"), label: "Copy All")
        }
        .onAppear(perform: generate)
        .onChange(of: count) { generate() }
        .onChange(of: uppercase) { generate() }
        .onChange(of: v7) { generate() }
    }

    private func generate() {
        uuids = (0..<count).map { _ in
            let s = v7 ? Self.uuidV7() : UUID().uuidString
            return uppercase ? s.uppercased() : s.lowercased()
        }
    }

    static func uuidV7() -> String {
        var bytes = withUnsafeBytes(of: UUID().uuid) { Array($0) }
        let ms = UInt64(Date().timeIntervalSince1970 * 1000)
        for i in 0..<6 { bytes[i] = UInt8((ms >> (8 * (5 - UInt64(i)))) & 0xFF) }
        bytes[6] = (bytes[6] & 0x0F) | 0x70
        bytes[8] = (bytes[8] & 0x3F) | 0x80
        let t = bytes.withUnsafeBytes { $0.load(as: uuid_t.self) }
        return UUID(uuid: t).uuidString
    }
}

// MARK: - JWT

struct JWTTool: View {
    @State private var token = ""

    var body: some View {
        let parts = token.trimmingCharacters(in: .whitespacesAndNewlines)
            .replacingOccurrences(of: "Bearer ", with: "").split(separator: ".").map(String.init)
        let header = parts.count > 0 ? Self.decode(parts[0]) : nil
        let payload = parts.count > 1 ? Self.decode(parts[1]) : nil
        ToolLayout {
            PaneStage(width: 900) {
                GlassPanel(title: "Token") { CodeEditor(text: $token).frame(height: 120) }
                if !token.isEmpty && (header == nil || payload == nil) {
                    Text("That doesn't look like a JWT (header.payload.signature).").foregroundStyle(.red)
                }
                if let header { GlassPanel(title: "Header") { mono(header.text) } }
                if let payload {
                    GlassPanel(title: "Payload") {
                        mono(payload.text)
                        ForEach(["iat", "nbf", "exp"], id: \.self) { key in
                            if let t = payload.object?[key] as? Double {
                                let date = Date(timeIntervalSince1970: t)
                                ValueRow(label: key, value: date.formatted(date: .abbreviated, time: .standard)
                                         + (key == "exp" ? (date < .now ? "  (expired)" : "  (valid)") : ""))
                            }
                        }
                    }
                }
                Text("The signature isn't verified; decoding happens locally.").font(.caption).foregroundStyle(.secondary)
            }
        }
    }

    private func mono(_ s: String) -> some View {
        Text(s).font(.system(.body, design: .monospaced)).textSelection(.enabled).frame(maxWidth: .infinity, alignment: .leading)
    }

    static func decode(_ part: String) -> (text: String, object: [String: Any]?)? {
        guard let data = Base64Tool.base64Data(part),
              let obj = try? JSONSerialization.jsonObject(with: data),
              let pretty = try? JSONSerialization.data(withJSONObject: obj, options: [.prettyPrinted, .sortedKeys, .withoutEscapingSlashes])
        else { return nil }
        return (String(decoding: pretty, as: UTF8.self), obj as? [String: Any])
    }
}

// MARK: - Timestamp

struct TimestampTool: View {
    @State private var input = String(Int(Date().timeIntervalSince1970))

    var body: some View {
        let date = Self.parse(input)
        ToolLayout {
            PaneStage {
                GlassPanel(title: "Timestamp or date") {
                    HStack {
                        TextField("1700000000, 1700000000000, or 2025-01-31T12:00:00Z", text: $input)
                            .textFieldStyle(.roundedBorder).font(.system(.body, design: .monospaced))
                        Button("Now") { input = String(Int(Date().timeIntervalSince1970)) }.buttonStyle(.bordered)
                    }
                }
                GlassPanel(title: "Conversions") {
                    if let date {
                        ValueRow(label: "Unix (s)", value: String(Int(date.timeIntervalSince1970)))
                        ValueRow(label: "Unix (ms)", value: String(Int64(date.timeIntervalSince1970 * 1000)))
                        ValueRow(label: "ISO 8601", value: date.ISO8601Format())
                        ValueRow(label: "Local", value: date.formatted(date: .complete, time: .complete))
                        ValueRow(label: "Relative", value: date.formatted(.relative(presentation: .named)))
                    } else {
                        Text("Can't read that as a timestamp or date.").foregroundStyle(.secondary)
                    }
                }
            }
        }
    }

    static func parse(_ s: String) -> Date? {
        let t = s.trimmingCharacters(in: .whitespaces)
        if let n = Double(t) {
            // Guess the unit from magnitude: s, ms, µs.
            let secs = n > 1e14 ? n / 1e6 : n > 1e11 ? n / 1000 : n
            // Beyond ±100,000 years the date can't be shown (and converting it would overflow).
            guard secs.isFinite, abs(secs) < 3e12 else { return nil }
            return Date(timeIntervalSince1970: secs)
        }
        if let d = try? Date(t, strategy: .iso8601) { return d }
        let f = DateFormatter(); f.locale = Locale(identifier: "en_US_POSIX")
        for fmt in ["yyyy-MM-dd HH:mm:ss", "yyyy-MM-dd'T'HH:mm:ss", "yyyy-MM-dd", "MM/dd/yyyy"] {
            f.dateFormat = fmt
            if let d = f.date(from: t) { return d }
        }
        return nil
    }
}

// MARK: - Clean links

struct CleanLinksTool: View {
    @State private var input = ""

    var body: some View {
        TextIOView(input: $input, output: Self.clean(input), inputLabel: "Text or links", outputLabel: "Cleaned")
    }

    static let trackers: Set<String> = [
        "fbclid", "gclid", "gclsrc", "dclid", "msclkid", "mc_cid", "mc_eid", "igshid", "igsh", "si", "yclid",
        "_hsenc", "_hsmi", "mkt_tok", "oly_anon_id", "oly_enc_id", "vero_id", "wickedid", "twclid", "ttclid",
        "ref_src", "ref_url", "spm", "share_id", "trk", "trkCampaign", "sc_campaign", "s_cid", "_ga", "_gl", "ved", "ei",
    ]

    static func clean(_ text: String) -> String {
        guard let detector = try? NSDataDetector(types: NSTextCheckingResult.CheckingType.link.rawValue) else { return text }
        var result = text
        let matches = detector.matches(in: text, range: NSRange(text.startIndex..., in: text))
        for match in matches.reversed() {
            // Web links only: the detector also reports email addresses (as mailto:).
            guard let range = Range(match.range, in: result), let url = match.url,
                  ["http", "https"].contains(url.scheme?.lowercased() ?? "") else { continue }
            let original = String(result[range])
            let hasScheme = original.contains("://")
            guard var comps = (hasScheme ? URLComponents(string: original) : nil)
                    ?? URLComponents(url: url, resolvingAgainstBaseURL: false) else { continue }
            let before = comps.string
            // Filter the still-encoded values, so "%2B" doesn't turn into "+".
            comps.percentEncodedQueryItems = comps.percentEncodedQueryItems?.filter { item in
                let exact = item.name.removingPercentEncoding ?? item.name
                let name = exact.lowercased()
                return !(name.hasPrefix("utm_") || trackers.contains(exact) || trackers.contains(name))
            }
            if comps.percentEncodedQueryItems?.isEmpty == true { comps.percentEncodedQueryItems = nil }
            // Amazon: /dp/ASIN is all that matters.
            if comps.host?.contains("amazon.") == true, let asin = comps.path.range(of: #"/dp/[A-Z0-9]{10}"#, options: .regularExpression) {
                comps.path = String(comps.path[asin]); comps.queryItems = nil
            }
            guard var cleaned = comps.string, cleaned != before else { continue }
            // Don't add "https://" to a bare domain.
            if !hasScheme, let r = cleaned.range(of: "://") { cleaned = String(cleaned[r.upperBound...]) }
            result.replaceSubrange(range, with: cleaned)
        }
        return result
    }
}

// MARK: - Unicode inspector

struct UnicodeTool: View {
    @State private var input = "Hello 👋🏽\u{200B}!"

    var body: some View {
        ToolLayout {
            VStack(spacing: 12) {
                GlassPanel(title: "Text") { CodeEditor(text: $input).frame(height: 100) }
                GlassPanel(title: "\(input.unicodeScalars.count) code points in \(input.count) characters") {
                    ScrollView {
                        Grid(alignment: .leading, horizontalSpacing: 18, verticalSpacing: 6) {
                            ForEach(Array(input.unicodeScalars.prefix(400).enumerated()), id: \.offset) { _, scalar in
                                let invisible = scalar.properties.generalCategory == .format || scalar.properties.isWhitespace
                                GridRow {
                                    Text(invisible ? "␣" : String(scalar)).font(.title3).frame(width: 30)
                                        .foregroundStyle(invisible ? .orange : .primary)
                                    Text(String(format: "U+%04X", scalar.value)).font(.system(.body, design: .monospaced))
                                    Text(scalar.properties.name ?? scalar.properties.nameAlias ?? "–").font(.callout)
                                    Text(scalar.utf8.map { String(format: "%02X", $0) }.joined(separator: " "))
                                        .font(.system(.caption, design: .monospaced)).foregroundStyle(.secondary)
                                }
                            }
                        }
                        .textSelection(.enabled)
                        .frame(maxWidth: .infinity, alignment: .leading)
                    }
                    .frame(maxHeight: .infinity)
                }
            }
            .padding(16)
        }
    }
}

// MARK: - Lorem ipsum

struct LoremTool: View {
    @AppStorage("LoremTool.paragraphs") private var paragraphs = 3
    @State private var seed = 0

    static let words = """
    lorem ipsum dolor sit amet consectetur adipiscing elit sed do eiusmod tempor incididunt ut labore et dolore \
    magna aliqua enim ad minim veniam quis nostrud exercitation ullamco laboris nisi aliquip ex ea commodo consequat \
    duis aute irure in reprehenderit voluptate velit esse cillum fugiat nulla pariatur excepteur sint occaecat \
    cupidatat non proident sunt culpa qui officia deserunt mollit anim id est laborum
    """.split(separator: " ").map(String.init)

    var body: some View {
        let text = Self.generate(paragraphs: paragraphs, seed: seed)
        ToolLayout {
            ScrollView {
                Text(text).textSelection(.enabled).frame(maxWidth: 680, alignment: .leading)
                    .padding(16).frame(maxWidth: .infinity)
            }
        } controls: {
            Stepper("Paragraphs: \(paragraphs)", value: $paragraphs, in: 1...50)
        } actions: {
            CopyButton(text: text)
            Button("Shuffle") { seed += 1 }
        }
    }

    static func generate(paragraphs: Int, seed: Int) -> String {
        var rng = SeededRandom(seed: UInt64(seed) &+ 0x9E3779B97F4A7C15)
        return (0..<paragraphs).map { p in
            (0..<Int.random(in: 4...7, using: &rng)).map { s in
                var w = (0..<Int.random(in: 7...14, using: &rng)).map { _ in words.randomElement(using: &rng)! }
                if p == 0 && s == 0 && seed == 0 { w = Array(words.prefix(8)) }
                return w.joined(separator: " ").prefix(1).uppercased() + w.joined(separator: " ").dropFirst() + "."
            }.joined(separator: " ")
        }.joined(separator: "\n\n")
    }
}

// MARK: - Password generator

struct PasswordTool: View {
    @AppStorage("PasswordTool.length") private var length = 20.0
    @AppStorage("PasswordTool.symbols") private var symbols = true
    @AppStorage("PasswordTool.digits") private var digits = true
    @AppStorage("PasswordTool.avoidSimilar") private var avoidSimilar = true
    @AppStorage("PasswordTool.passphrase") private var passphrase = false
    @State private var password = ""

    var body: some View {
        ToolLayout {
            VStack(spacing: 12) {
                Text(password).font(.system(size: 28, weight: .medium, design: .monospaced))
                    .textSelection(.enabled).multilineTextAlignment(.center).lineLimit(3).minimumScaleFactor(0.5)
                Text("Generated with the system's secure random number generator. Never stored or logged.")
                    .font(.caption).foregroundStyle(.secondary).multilineTextAlignment(.center)
            }
            .padding(24)
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .background(.quinary, in: .rect(cornerRadius: 12))
            .padding(16)
        } controls: {
            Picker("Kind", selection: $passphrase) { Text("Characters").tag(false); Text("Passphrase").tag(true) }
                .pickerStyle(.segmented).labelsHidden()
            Text(passphrase ? "\(Int(length)) words" : "\(Int(length)) characters")
            Slider(value: $length, in: passphrase ? 3...10 : 8...64, step: 1) { Text("Length") }
                .labelsHidden()
            if !passphrase {
                Toggle("Numbers", isOn: $digits)
                Toggle("Symbols", isOn: $symbols)
                Toggle("Avoid look-alikes (0/O, 1/l/I)", isOn: $avoidSimilar)
            }
        } actions: {
            CopyButton(text: password, secret: true)
            Button("New", systemImage: "arrow.clockwise") { generate() }
        }
        .onAppear(perform: generate)
        .onChange(of: length) { generate() }
        .onChange(of: symbols) { generate() }
        .onChange(of: digits) { generate() }
        .onChange(of: avoidSimilar) { generate() }
        .onChange(of: passphrase) { length = passphrase ? 5 : 20; generate() }
    }

    private func generate() {
        var rng = SystemRandomNumberGenerator()
        if passphrase {
            let list = PassphraseWords.all
            password = (0..<Int(min(max(length, 3), 10))).map { _ in list.randomElement(using: &rng)! }.joined(separator: "-")
                + "-\(Int.random(in: 10...99, using: &rng))"
            return
        }
        var pool = Array("abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ")
        if digits { pool += Array("0123456789") }
        if symbols { pool += Array("!@#$%^&*-_=+?") }
        if avoidSimilar { pool.removeAll { "0O1lI".contains($0) } }
        password = String((0..<Int(min(max(length, 8), 64))).map { _ in pool.randomElement(using: &rng)! })
    }
}

// MARK: - CSV ↔ JSON

struct CSVJSONTool: View {
    @State private var input = "name,age\nAda,36\nLinus,28"

    var body: some View {
        let looksLikeJSON = input.trimmingCharacters(in: .whitespacesAndNewlines).first.map { "[{".contains($0) } ?? false
        let result = looksLikeJSON ? Self.jsonToCSV(input) : Self.csvToJSON(input)
        TextIOView(input: $input, output: result.0,
                   inputLabel: looksLikeJSON ? "JSON (detected)" : "CSV (detected)",
                   outputLabel: looksLikeJSON ? "CSV" : "JSON", isError: result.1)
    }

    static func parseCSV(_ s: String) -> [[String]] {
        var rows: [[String]] = [], row: [String] = [], field = "", quoted = false
        var it = Array(s).makeIterator(), pending: Character? = nil
        func next() -> Character? { if let p = pending { pending = nil; return p }; return it.next() }
        while let c = next() {
            if quoted {
                if c == "\"" { if let n = next() { if n == "\"" { field.append("\"") } else { quoted = false; pending = n } } else { quoted = false } }
                else { field.append(c) }
            } else {
                switch c {
                case "\"": quoted = true
                case ",": row.append(field); field = ""
                case "\n", "\r\n", "\r": row.append(field); rows.append(row); row = []; field = ""
                default: field.append(c)
                }
            }
        }
        if !field.isEmpty || !row.isEmpty { row.append(field); rows.append(row) }
        return rows.filter { !($0.count == 1 && $0[0].isEmpty) }
    }

    static func csvToJSON(_ s: String) -> (String, Bool) {
        let rows = parseCSV(s)
        guard let header = rows.first else { return ("", false) }
        let objects: [[String: Any]] = rows.dropFirst().map { row in
            var obj: [String: Any] = [:]
            for (i, key) in header.enumerated() {
                let v = i < row.count ? row[i] : ""
                // Only text already written as a JSON number becomes one, so "02134", "+1" and long IDs
                // stay text, as do "nan"/"inf" (JSON can't hold them).
                if v.range(of: #"^-?(0|[1-9][0-9]*)(\.[0-9]+)?([eE][+-]?[0-9]+)?$"#, options: .regularExpression) != nil,
                   v.contains(where: { ".eE".contains($0) }) || v.count <= 15, let d = Double(v), d.isFinite {
                    obj[key] = d.truncatingRemainder(dividingBy: 1) == 0 && abs(d) < 1e15 ? Int(d) as Any : d as Any
                } else {
                    obj[key] = v
                }
            }
            return obj
        }
        let data = try! JSONSerialization.data(withJSONObject: JSONFormatterTool.tidyNumbers(objects), options: [.prettyPrinted, .sortedKeys, .withoutEscapingSlashes])
        return (String(decoding: data, as: UTF8.self), false)
    }

    static func jsonToCSV(_ s: String) -> (String, Bool) {
        guard let obj = try? JSONSerialization.jsonObject(with: Data(s.utf8)) else { return ("Invalid JSON.", true) }
        let rows = (obj as? [[String: Any]]) ?? ((obj as? [String: Any]).map { [$0] } ?? [])
        guard !rows.isEmpty else { return ("Expected an array of objects.", true) }
        var keys: [String] = []
        for r in rows { for k in r.keys.sorted() where !keys.contains(k) { keys.append(k) } }
        func esc(_ v: Any?) -> String {
            guard let v, !(v is NSNull) else { return "" }
            var str: String
            if let n = v as? NSNumber { str = CFGetTypeID(n) == CFBooleanGetTypeID() ? "\(n.boolValue)" : n.stringValue }
            else if let s = v as? String { str = s }
            else { str = String(decoding: try! JSONSerialization.data(withJSONObject: v), as: UTF8.self) }
            if str.contains(where: { ",\"\n\r".contains($0) }) { str = "\"" + str.replacingOccurrences(of: "\"", with: "\"\"") + "\"" }
            return str
        }
        let lines = [keys.map { esc($0) }.joined(separator: ",")] + rows.map { r in keys.map { esc(r[$0]) }.joined(separator: ",") }
        return (lines.joined(separator: "\n"), false)
    }
}

import SwiftUI
import AppKit

// MARK: - Color converter

/// An sRGB color, components 0…1.
struct RGBA: Equatable {
    var r: Double, g: Double, b: Double, a: Double = 1

    // MARK: Reading

    static let named: [String: String] = [
        "black": "000000", "white": "ffffff", "red": "ff0000", "green": "008000", "lime": "00ff00", "blue": "0000ff",
        "yellow": "ffff00", "cyan": "00ffff", "aqua": "00ffff", "magenta": "ff00ff", "fuchsia": "ff00ff", "gray": "808080",
        "grey": "808080", "silver": "c0c0c0", "maroon": "800000", "olive": "808000", "navy": "000080", "purple": "800080",
        "teal": "008080", "orange": "ffa500", "pink": "ffc0cb", "brown": "a52a2a", "gold": "ffd700", "indigo": "4b0082",
        "violet": "ee82ee", "coral": "ff7f50", "salmon": "fa8072", "tomato": "ff6347", "crimson": "dc143c", "khaki": "f0e68c",
        "beige": "f5f5dc", "ivory": "fffff0", "lavender": "e6e6fa", "turquoise": "40e0d0", "tan": "d2b48c", "chocolate": "d2691e",
        "skyblue": "87ceeb", "steelblue": "4682b4", "royalblue": "4169e1", "slategray": "708090", "hotpink": "ff69b4",
        "rebeccapurple": "663399", "transparent": "00000000",
    ]

    /// Reads hex, rgb(), hsl(), hsb()/hsv(), oklch(), CSS color names, "0xRRGGBB", "r, g, b" and
    /// SwiftUI/UIKit `red: green: blue:` initializers.
    static func parse(_ input: String) -> RGBA? {
        let s = input.trimmingCharacters(in: .whitespacesAndNewlines).lowercased().replacingOccurrences(of: ";", with: "")
        guard !s.isEmpty else { return nil }
        if let hex = named[s.replacingOccurrences(of: " ", with: "")] { return fromHex(hex) }
        if let c = fromHex(s.hasPrefix("0x") ? String(s.dropFirst(2)) : s.hasPrefix("#") ? String(s.dropFirst()) : s) { return c }
        if s.contains("red:"), s.contains("green:"), s.contains("blue:") {
            func value(_ key: String) -> Double? {
                guard let r = s.range(of: key + ":") else { return nil }
                let rest = s[r.upperBound...].drop { $0 == " " }
                return Double(rest.prefix { $0.isNumber || $0 == "." || $0 == "-" })
            }
            guard let r = value("red"), let g = value("green"), let b = value("blue") else { return nil }
            return RGBA(r: r, g: g, b: b, a: value("alpha") ?? value("opacity") ?? 1).clamped
        }
        let function = String(s.prefix { $0.isLetter })
        let body = s.drop { $0.isLetter }.trimmingCharacters(in: CharacterSet(charactersIn: "() "))
        // "1 2 3 / 50%", "1, 2, 3, 0.5" → numbers, with percent flags.
        let tokens = body.replacingOccurrences(of: "/", with: " ").replacingOccurrences(of: ",", with: " ")
            .split(whereSeparator: \.isWhitespace).map(String.init)
        // Angles become degrees, and "none" counts as 0.
        let units = ["": 1, "%": 1, "deg": 1, "grad": 0.9, "rad": 180 / Double.pi, "turn": 360]
        let values: [(Double, Bool)] = tokens.compactMap { t in
            if t == "none", function == "oklch" { return (0, false) }
            let unit = String(t.reversed().prefix { $0.isLetter || $0 == "%" }.reversed())
            guard let scale = units[unit], let n = Double(t.dropLast(unit.count)), n.isFinite else { return nil }
            return (n * scale, unit == "%")
        }
        guard values.count == tokens.count, values.count >= 3 else { return nil }
        func alpha() -> Double { values.count > 3 ? (values[3].1 ? values[3].0 / 100 : values[3].0) : 1 }
        func unit(_ v: (Double, Bool), max: Double) -> Double { v.1 ? v.0 / 100 : v.0 / max }
        switch function {
        case "rgb", "rgba", "":
            return RGBA(r: unit(values[0], max: 255), g: unit(values[1], max: 255), b: unit(values[2], max: 255), a: alpha()).clamped
        case "hsl", "hsla":
            return fromHSL(h: values[0].0, s: unit(values[1], max: 100), l: unit(values[2], max: 100), a: alpha())
        case "hsb", "hsv":
            return fromHSB(h: values[0].0, s: unit(values[1], max: 100), b: unit(values[2], max: 100), a: alpha())
        case "oklch":
            let l = values[0].1 ? values[0].0 / 100 : values[0].0
            let c = values[1].1 ? values[1].0 / 100 * 0.4 : values[1].0
            return fromOKLCH(l: l, c: c, h: values[2].0, a: alpha())
        default: return nil
        }
    }

    static func fromHex(_ h: String) -> RGBA? {
        guard [3, 4, 6, 8].contains(h.count), h.allSatisfy(\.isHexDigit) else { return nil }
        let full = h.count <= 4 ? h.map { "\($0)\($0)" }.joined() : h
        guard let v = UInt64(full, radix: 16) else { return nil }
        let n = full.count == 8
        let r = Double((v >> (n ? 24 : 16)) & 0xff), g = Double((v >> (n ? 16 : 8)) & 0xff), b = Double((v >> (n ? 8 : 0)) & 0xff)
        return RGBA(r: r / 255, g: g / 255, b: b / 255, a: n ? Double(v & 0xff) / 255 : 1)
    }

    static func fromHSL(h: Double, s: Double, l: Double, a: Double = 1) -> RGBA {
        let c = (1 - abs(2 * l - 1)) * s
        return fromHue(h, chroma: c, match: l - c / 2, a: a)
    }

    static func fromHSB(h: Double, s: Double, b: Double, a: Double = 1) -> RGBA {
        let c = b * s
        return fromHue(h, chroma: c, match: b - c, a: a)
    }

    private static func fromHue(_ h: Double, chroma c: Double, match m: Double, a: Double) -> RGBA {
        let hp = (h.truncatingRemainder(dividingBy: 360) + 360).truncatingRemainder(dividingBy: 360) / 60
        let x = c * (1 - abs(hp.truncatingRemainder(dividingBy: 2) - 1))
        let (r, g, b): (Double, Double, Double) = switch Int(hp) {
        case 0: (c, x, 0)
        case 1: (x, c, 0)
        case 2: (0, c, x)
        case 3: (0, x, c)
        case 4: (x, 0, c)
        default: (c, 0, x)
        }
        return RGBA(r: r + m, g: g + m, b: b + m, a: a).clamped
    }

    /// A color sRGB can't show keeps its lightness and hue and loses only as much chroma as it has to.
    /// Clipping red, green and blue separately would shift all three.
    static func fromOKLCH(l: Double, c: Double, h: Double, a: Double = 1) -> RGBA {
        if l <= 0 { return RGBA(r: 0, g: 0, b: 0, a: a).clamped }
        if l >= 1 { return RGBA(r: 1, g: 1, b: 1, a: a).clamped }
        // No sRGB color reaches a chroma of 0.4 (the most is about 0.32).
        let c = min(max(c, 0), 0.4)
        // Clipping is fine when it barely moves the color. Without this, rounded values such as our own
        // OKLCH text for pure blue land just outside sRGB and come back visibly duller.
        let clipped = unclampedOKLCH(l: l, c: c, h: h, a: a).clamped
        let (cl, cc, ch) = clipped.oklchValues
        let moved = sqrt(max(0, pow(cl - l, 2) + cc * cc + c * c - 2 * cc * c * cos((ch - h) * .pi / 180)))
        if moved < 0.002 { return clipped }
        var low = 0.0, high = c
        for _ in 0..<20 {
            let middle = (low + high) / 2
            let color = unclampedOKLCH(l: l, c: middle, h: h, a: 1)
            if color == color.clamped { low = middle } else { high = middle }
        }
        return unclampedOKLCH(l: l, c: low, h: h, a: a).clamped
    }

    private static func unclampedOKLCH(l: Double, c: Double, h: Double, a: Double) -> RGBA {
        let hr = h * .pi / 180
        let (L, A, B) = (l, c * cos(hr), c * sin(hr))
        let l_ = L + 0.3963377774 * A + 0.2158037573 * B
        let m_ = L - 0.1055613458 * A - 0.0638541728 * B
        let s_ = L - 0.0894841775 * A - 1.2914855480 * B
        let (lc, mc, sc) = (l_ * l_ * l_, m_ * m_ * m_, s_ * s_ * s_)
        let r = 4.0767416621 * lc - 3.3077115913 * mc + 0.2309699292 * sc
        let g = -1.2684380046 * lc + 2.6097574011 * mc - 0.3413193965 * sc
        let b = -0.0041960863 * lc - 0.7034186147 * mc + 1.7076147010 * sc
        return RGBA(r: gamma(r), g: gamma(g), b: gamma(b), a: a)
    }

    private static func gamma(_ x: Double) -> Double { x <= 0.0031308 ? 12.92 * x : 1.055 * pow(x, 1 / 2.4) - 0.055 }
    private static func linear(_ x: Double) -> Double { x <= 0.04045 ? x / 12.92 : pow((x + 0.055) / 1.055, 2.4) }

    var clamped: RGBA { RGBA(r: min(max(r, 0), 1), g: min(max(g, 0), 1), b: min(max(b, 0), 1), a: min(max(a, 0), 1)) }

    // MARK: Writing

    private var bytes: (Int, Int, Int, Int) {
        (Int((r * 255).rounded()), Int((g * 255).rounded()), Int((b * 255).rounded()), Int((a * 255).rounded()))
    }
    /// Always a decimal point: these strings are code and CSS, whatever the Mac's region.
    private func fmt(_ v: Double, _ digits: Int = 3) -> String {
        v.formatted(.number.precision(.fractionLength(0...digits)).locale(Locale(identifier: "en_US_POSIX")))
    }

    var hex: String {
        let (r, g, b, a) = bytes
        return a < 255 ? String(format: "#%02X%02X%02X%02X", r, g, b, a) : String(format: "#%02X%02X%02X", r, g, b)
    }
    var rgb: String {
        let (r, g, b, _) = bytes
        return a < 1 ? "rgb(\(r) \(g) \(b) / \(fmt(a, 2)))" : "rgb(\(r), \(g), \(b))"
    }
    var hslValues: (Double, Double, Double) {
        let mx = max(r, g, b), mn = min(r, g, b), l = (mx + mn) / 2, d = mx - mn
        let s = d == 0 ? 0 : d / (1 - abs(2 * l - 1))
        return (hue(mx, d), s, l)
    }
    var hsl: String {
        let (h, s, l) = hslValues
        return "hsl(\(Int(h.rounded())), \(Int((s * 100).rounded()))%, \(Int((l * 100).rounded()))%)"
    }
    var hsb: String {
        let mx = max(r, g, b), d = mx - min(r, g, b)
        return "hsb(\(Int(hue(mx, d).rounded())), \(Int(((mx == 0 ? 0 : d / mx) * 100).rounded()))%, \(Int((mx * 100).rounded()))%)"
    }
    private func hue(_ mx: Double, _ d: Double) -> Double {
        guard d > 0 else { return 0 }
        let h: Double = mx == r ? ((g - b) / d).truncatingRemainder(dividingBy: 6) : mx == g ? (b - r) / d + 2 : (r - g) / d + 4
        return (h * 60 + 360).truncatingRemainder(dividingBy: 360)
    }
    var oklchValues: (Double, Double, Double) {
        let (lr, lg, lb) = (Self.linear(r), Self.linear(g), Self.linear(b))
        let l = cbrt(0.4122214708 * lr + 0.5363325363 * lg + 0.0514459929 * lb)
        let m = cbrt(0.2119034982 * lr + 0.6806995451 * lg + 0.1073969566 * lb)
        let s = cbrt(0.0883024619 * lr + 0.2817188376 * lg + 0.6299787005 * lb)
        let L = 0.2104542553 * l + 0.7936177850 * m - 0.0040720468 * s
        let A = 1.9779984951 * l - 2.4285922050 * m + 0.4505937099 * s
        let B = 0.0259040371 * l + 0.7827717662 * m - 0.8086757660 * s
        let c = sqrt(A * A + B * B)
        return (L, c, c < 0.0001 ? 0 : (atan2(B, A) * 180 / .pi + 360).truncatingRemainder(dividingBy: 360))
    }
    var oklch: String {
        let (l, c, h) = oklchValues
        return "oklch(\(fmt(l * 100, 1))% \(fmt(c, 3)) \(fmt(h, 1))\(a < 1 ? " / \(fmt(a, 2))" : ""))"
    }
    var cmyk: String {
        let k = 1 - max(r, g, b)
        guard k < 1 else { return "cmyk(0%, 0%, 0%, 100%)" }
        func p(_ v: Double) -> Int { Int(((1 - v - k) / (1 - k) * 100).rounded()) }
        return "cmyk(\(p(r))%, \(p(g))%, \(p(b))%, \(Int((k * 100).rounded()))%)"
    }
    var swiftUI: String { "Color(red: \(fmt(r)), green: \(fmt(g)), blue: \(fmt(b))\(a < 1 ? ", opacity: \(fmt(a))" : ""))" }
    var appKit: String { "NSColor(srgbRed: \(fmt(r)), green: \(fmt(g)), blue: \(fmt(b)), alpha: \(fmt(a)))" }

    /// WCAG relative luminance and contrast ratio.
    var luminance: Double { 0.2126 * Self.linear(r) + 0.7152 * Self.linear(g) + 0.0722 * Self.linear(b) }
    func contrast(with other: RGBA) -> Double {
        let (x, y) = (luminance, other.luminance)
        return (max(x, y) + 0.05) / (min(x, y) + 0.05)
    }

    var color: Color { Color(.sRGB, red: r, green: g, blue: b, opacity: a) }
    init(r: Double, g: Double, b: Double, a: Double = 1) { self.r = r; self.g = g; self.b = b; self.a = a }
    init?(_ color: Color) {
        guard let c = NSColor(color).usingColorSpace(.sRGB) else { return nil }
        self.init(r: c.redComponent, g: c.greenComponent, b: c.blueComponent, a: c.alphaComponent)
    }
}

struct ColorConverterTool: View {
    @AppStorage("ColorConverterTool.input") private var input = "#0A84FF"

    var body: some View {
        let color = RGBA.parse(input)
        ToolLayout {
            PaneStage {
                if let color {
                    GlassPanel(title: "Formats") {
                        ValueRow(label: "HEX", value: color.hex)
                        ValueRow(label: "RGB", value: color.rgb)
                        ValueRow(label: "HSL", value: color.hsl)
                        ValueRow(label: "HSB / HSV", value: color.hsb)
                        ValueRow(label: "OKLCH", value: color.oklch)
                        ValueRow(label: "CMYK", value: color.cmyk)
                        ValueRow(label: "SwiftUI", value: color.swiftUI)
                        ValueRow(label: "AppKit", value: color.appKit)
                    }
                    GlassPanel(title: "Contrast (WCAG)") {
                        ViewThatFits(in: .horizontal) {
                            HStack(spacing: 12) { contrastCards(color) }
                            VStack(spacing: 8) { contrastCards(color) }
                        }
                    }
                } else {
                    Text("Type a color to see it in every format.").foregroundStyle(.secondary).padding(.top, 40)
                }
            }
        } controls: {
            RoundedRectangle(cornerRadius: 12)
                .fill(color?.color ?? .clear)
                .overlay { RoundedRectangle(cornerRadius: 12).strokeBorder(.secondary.opacity(0.4)) }
                .frame(height: 96)
                .accessibilityLabel("Color swatch")
            TextField("#FF8800, rgb(…), coral", text: $input)
                .textFieldStyle(.roundedBorder).font(.system(.title3, design: .monospaced))
                .accessibilityLabel("Color")
            Text(color == nil ? "Type a color in any format: hex, rgb, hsl, hsb, oklch, or a CSS name." : "Edit any format above, or pick one:")
                .font(.caption).foregroundStyle(color == nil && !input.isEmpty ? .red : .secondary)
            ColorPicker("Pick a color", selection: Binding(get: { color?.color ?? .black },
                                                           set: { if let c = RGBA($0) { input = c.hex } }), supportsOpacity: true)
        }
    }

    @ViewBuilder private func contrastCards(_ color: RGBA) -> some View {
        contrastCard(color, on: RGBA(r: 1, g: 1, b: 1), "On white")
        contrastCard(color, on: RGBA(r: 0, g: 0, b: 0), "On black")
    }

    private func contrastCard(_ color: RGBA, on background: RGBA, _ label: String) -> some View {
        let ratio = color.contrast(with: background)
        let verdict = ratio >= 7 ? "AAA" : ratio >= 4.5 ? "AA" : ratio >= 3 ? "AA large text only" : "Fails"
        return HStack {
            Text("Aa").font(.title.bold()).foregroundStyle(color.color).frame(width: 64, height: 48)
                .background(background.color, in: .rect(cornerRadius: 10))
            VStack(alignment: .leading) {
                Text("\(label): \(ratio.formatted(.number.precision(.fractionLength(2)))):1").monospacedDigit()
                Text(verdict).font(.caption).foregroundStyle(ratio >= 4.5 ? .green : ratio >= 3 ? .orange : .red)
            }
            Spacer()
        }
        .frame(maxWidth: .infinity)
    }
}

// MARK: - URL encode / decode

struct URLCodingTool: View {
    enum Mode: String, CaseIterable { case encode = "Encode", encodeURL = "Encode whole URL", decode = "Decode" }
    @State private var input = ""
    @AppStorage("URLCodingTool.mode") private var mode: Mode = .encode
    @AppStorage("URLCodingTool.plusIsSpace") private var plusIsSpace = true

    var body: some View {
        let result = Self.convert(input, mode: mode, plusIsSpace: plusIsSpace)
        TextIOView(input: $input, output: result ?? "Not valid percent-encoding", isError: result == nil) {
            Picker("Mode", selection: $mode) { ForEach(Mode.allCases, id: \.self) { Text($0.rawValue) } }
                .pickerStyle(.radioGroup)
            if mode == .decode { Toggle("Treat + as a space (form data)", isOn: $plusIsSpace) }
            Text(mode == .encode ? "Encodes everything except letters, digits and - . _ ~ (for one query value or path part)."
                 : mode == .encodeURL ? "Keeps the URL's structure (: / ? & = #) and encodes spaces, accents and other unsafe characters."
                 : "Turns %20 and friends back into text.")
                .font(.caption).foregroundStyle(.secondary)
            let parts = Self.parts(of: input, mode: mode, plusIsSpace: plusIsSpace)
            if !parts.isEmpty {
                Divider()
                Text("URL parts").font(.headline)
                ForEach(parts, id: \.0) { ValueRow(label: $0.0, value: $0.1) }
            }
        }
    }

    static let unreserved = CharacterSet(charactersIn: "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-._~")

    static func convert(_ s: String, mode: Mode, plusIsSpace: Bool) -> String? {
        switch mode {
        case .encode:
            return s.addingPercentEncoding(withAllowedCharacters: unreserved)
        case .encodeURL:
            // Leave existing %XX escapes and URL punctuation alone.
            let allowed = unreserved.union(CharacterSet(charactersIn: ":/?#[]@!$&'()*+,;=%"))
            // A "%" that doesn't start an escape is just a percent sign.
            return s.replacingOccurrences(of: "%(?![0-9A-Fa-f]{2})", with: "%25", options: .regularExpression)
                .addingPercentEncoding(withAllowedCharacters: allowed)
        case .decode:
            let t = plusIsSpace ? s.replacingOccurrences(of: "+", with: " ") : s
            return t.removingPercentEncoding ?? (t.contains("%") ? nil : t)
        }
    }

    /// The parts of what was typed. They're read before decoding, so an encoded "&" or "=" stays inside
    /// its value; a URL that was encoded as a whole is decoded first.
    static func parts(of input: String, mode: Mode, plusIsSpace: Bool) -> [(String, String)] {
        guard mode == .decode else { return parts(input) }
        let raw = parts(plusIsSpace ? input.replacingOccurrences(of: "+", with: "%20") : input)
        return raw.isEmpty ? parts(convert(input, mode: .decode, plusIsSpace: plusIsSpace) ?? "") : raw
    }

    /// Scheme, host, path, each query parameter (decoded) and fragment, for anything that looks like a URL.
    static func parts(_ s: String) -> [(String, String)] {
        let t = s.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !t.contains("\n"), let c = URLComponents(string: t), let scheme = c.scheme, let host = c.host else { return [] }
        var rows: [(String, String)] = [("Scheme", scheme), ("Host", host)]
        if let port = c.port { rows.append(("Port", "\(port)")) }
        if !c.path.isEmpty { rows.append(("Path", c.path)) }
        for (i, item) in (c.queryItems ?? []).enumerated() {
            rows.append(("\(i + 1). \(item.name)", item.value ?? ""))
        }
        if let f = c.fragment { rows.append(("Fragment", f)) }
        return rows
    }
}

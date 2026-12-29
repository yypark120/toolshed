import SwiftUI
import AppKit

// MARK: - Diff checker

struct DiffCheckerTool: View {
    enum Line: Hashable, Sendable { case same(String), added(String), removed(String) }
    private struct Input: Equatable, Sendable { var left = "", right = "", ignoreWhitespace = false }
    private struct Output: Sendable { var input = Input(), lines: [Line] = [], added = 0, removed = 0 }
    /// Runs one diff at a time off the main thread; inputs replaced while waiting are skipped.
    private actor Differ {
        func run(_ input: Input) -> Output? {
            if Task.isCancelled { return nil }
            let lines = DiffCheckerTool.diff(input.left, input.right, ignoreWhitespace: input.ignoreWhitespace)
            var out = Output(input: input, lines: lines)
            for line in lines {
                switch line { case .added: out.added += 1; case .removed: out.removed += 1; case .same: break }
            }
            return out
        }
    }
    /// Small inputs get their own queue, so they never wait for a large diff that is no longer wanted.
    private static let smallDiffer = Differ(), largeDiffer = Differ()
    @State private var left = ""
    @State private var right = ""
    @AppStorage("DiffCheckerTool.ignoreWhitespace") private var ignoreWhitespace = false

    @State private var result = Output()
    @State private var slow = false

    var body: some View {
        let input = Input(left: left, right: right, ignoreWhitespace: ignoreWhitespace)
        let diff = result.lines, added = result.added, removed = result.removed
        ToolLayout {
            VStack(spacing: 12) {
                HStack(spacing: 12) {
                    GlassPanel(title: "Original") { CodeEditor(text: $left, label: "Original") }
                    GlassPanel(title: "Changed") { CodeEditor(text: $right, label: "Changed") }
                }
                GlassPanel {
                    HStack {
                        Text("Differences").font(.headline)
                        Text("+\(added)").foregroundStyle(.green).monospacedDigit()
                        Text("−\(removed)").foregroundStyle(.red).monospacedDigit()
                        if slow { ProgressView().controlSize(.small) }
                        Spacer()
                        Toggle("Ignore whitespace", isOn: $ignoreWhitespace)
                    }
                    if !left.isEmpty || !right.isEmpty, result.input == input && added == 0 && removed == 0 {
                        Label("Identical", systemImage: "checkmark.circle.fill").foregroundStyle(.green)
                    }
                    ScrollView {
                        LazyVStack(alignment: .leading, spacing: 0) {
                            if !left.isEmpty || !right.isEmpty {
                                ForEach(Array(diff.enumerated()), id: \.offset) { _, line in
                                    switch line {
                                    case .same(let s): row(" ", s, nil)
                                    case .added(let s): row("+", s, .green)
                                    case .removed(let s): row("−", s, .red)
                                    }
                                }
                            }
                        }
                    }
                    .frame(maxHeight: .infinity)
                }
            }
            .padding(16)
        }
        .task(id: input) {
            let spinner = Task { try await Task.sleep(for: .milliseconds(200)); try Task.checkCancellation(); slow = true }
            defer { spinner.cancel() }
            let small = input.left.utf8.count + input.right.utf8.count < 100_000
            let differ = small ? Self.smallDiffer : Self.largeDiffer
            guard let out = await differ.run(input), !Task.isCancelled else { return }
            result = out
            slow = false
        }
    }

    private func row(_ mark: String, _ text: String, _ color: Color?) -> some View {
        HStack(alignment: .top, spacing: 8) {
            Text(mark).foregroundStyle(color ?? .secondary).frame(width: 12)
            Text(text.isEmpty ? " " : text).textSelection(.enabled).frame(maxWidth: .infinity, alignment: .leading)
        }
        .font(.system(.callout, design: .monospaced))
        .padding(.vertical, 1).padding(.horizontal, 6)
        .background(color?.opacity(0.14) ?? .clear)
    }

    /// Line diff with the same result as Swift's CollectionDifference (Myers' algorithm).
    nonisolated static func diff(_ a: String, _ b: String, ignoreWhitespace: Bool) -> [Line] {
        let la = a.components(separatedBy: "\n"), lb = b.components(separatedBy: "\n")
        let norm: (String) -> String = ignoreWhitespace ? { $0.split(whereSeparator: \.isWhitespace).joined(separator: " ") } : { $0 }
        let (removed, inserted) = changedLines(la.map(norm), lb.map(norm))
        var out: [Line] = [], i = 0, j = 0
        while i < la.count || j < lb.count {
            if i < la.count, removed.contains(i) { out.append(.removed(la[i])); i += 1 }
            else if j < lb.count, inserted.contains(j) { out.append(.added(lb[j])); j += 1 }
            else { out.append(.same(lb[j])); i += 1; j += 1 }
        }
        return out
    }

    /// The offsets `new.difference(from: old)` removes and inserts. When more than `directLimit` lines differ
    /// between the common start and end, lines are numbered first, which keeps the same matches but compares
    /// integers instead of strings, and texts with no line in common skip the search (it takes seconds there,
    /// and can only remove every old line and insert every new one).
    nonisolated static func changedLines(_ old: [String], _ new: [String], directLimit: Int = 1000)
        -> (removed: Set<Int>, inserted: Set<Int>) {
        func offsets<T: Equatable>(_ a: [T], _ b: [T]) -> (removed: Set<Int>, inserted: Set<Int>) {
            var removed = Set<Int>(), inserted = Set<Int>()
            for change in b.difference(from: a) {
                switch change { case .remove(let o, _, _): removed.insert(o); case .insert(let o, _, _): inserted.insert(o) }
            }
            return (removed, inserted)
        }
        let shorter = min(old.count, new.count)
        var start = 0, end = 0
        while start < shorter, old[start] == new[start] { start += 1 }
        while start + end < shorter, old[old.count - 1 - end] == new[new.count - 1 - end] { end += 1 }
        if max(old.count, new.count) - start - end <= directLimit { return offsets(old, new) }

        var ids: [String: Int] = [:]
        ids.reserveCapacity(old.count)
        let a = old.map { line in
            if let id = ids[line] { return id }
            let id = ids.count
            ids[line] = id
            return id
        }
        var shared = false
        let b = new.map { line in
            if let id = ids[line] { shared = true; return id }
            return -1   // not in `old`, so it matches nothing
        }
        guard shared else { return (Set(old.indices), Set(new.indices)) }
        return offsets(a, b)
    }
}

// MARK: - Regex tester

struct RegexTesterTool: View {
    @State private var pattern = #"(\w+)@(\w+)\.com"#
    @State private var text = "Contact ada@example.com or linus@kernel.com for details."
    @AppStorage("RegexTesterTool.caseInsensitive") private var caseInsensitive = false
    @AppStorage("RegexTesterTool.multiline") private var multiline = true
    @State private var replacement = ""

    var body: some View {
        let regex: NSRegularExpression? = {
            var opts: NSRegularExpression.Options = []
            if caseInsensitive { opts.insert(.caseInsensitive) }
            if multiline { opts.insert(.anchorsMatchLines) }
            return try? NSRegularExpression(pattern: pattern, options: opts)
        }()
        let ns = text as NSString
        let matches = regex?.matches(in: text, range: NSRange(location: 0, length: ns.length)) ?? []
        ToolLayout {
            VStack(spacing: 12) {
                GlassPanel(title: "Test text") { CodeEditor(text: $text).frame(height: 120) }
                ScrollView {
                    VStack(spacing: 12) {
                        GlassPanel {
                            Text(Self.highlight(text, matches)).font(.system(.body, design: .monospaced)).textSelection(.enabled)
                                .frame(maxWidth: .infinity, alignment: .leading)
                        }
                        if let regex, !replacement.isEmpty {
                            GlassPanel(title: "Replaced") {
                                Text(regex.stringByReplacingMatches(in: text, range: NSRange(location: 0, length: ns.length), withTemplate: replacement))
                                    .font(.system(.body, design: .monospaced)).textSelection(.enabled)
                            }
                        }
                        if !matches.isEmpty {
                            GlassPanel(title: "Matches") {
                                ForEach(Array(matches.prefix(50).enumerated()), id: \.offset) { i, m in
                                    VStack(alignment: .leading, spacing: 2) {
                                        Text("\(i + 1). \(ns.substring(with: m.range))").font(.system(.callout, design: .monospaced))
                                        ForEach(1..<max(m.numberOfRanges, 1), id: \.self) { g in
                                            let r = m.range(at: g)
                                            Text("   group \(g): \(r.location == NSNotFound ? "–" : ns.substring(with: r))")
                                                .font(.system(.caption, design: .monospaced)).foregroundStyle(.secondary)
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            .padding(16)
        } controls: {
            Text("Pattern").font(.headline)
            TextField("Regular expression", text: $pattern, axis: .vertical).lineLimit(1...4)
                .textFieldStyle(.roundedBorder).font(.system(.body, design: .monospaced))
            if regex == nil && !pattern.isEmpty { Text("Invalid pattern").foregroundStyle(.red) }
            else { Text("\(matches.count) match\(matches.count == 1 ? "" : "es")").foregroundStyle(.secondary) }
            Toggle("Ignore case", isOn: $caseInsensitive)
            Toggle("^ and $ match each line", isOn: $multiline)
            Text("Replace").font(.headline)
            TextField("Replacement ($1 for group 1)", text: $replacement).textFieldStyle(.roundedBorder)
        }
    }

    static func highlight(_ text: String, _ matches: [NSTextCheckingResult]) -> AttributedString {
        let ns = NSMutableAttributedString(string: text)
        for m in matches { ns.addAttribute(.backgroundColor, value: NSColor.systemYellow.withAlphaComponent(0.45), range: m.range) }
        return (try? AttributedString(ns, including: \.appKit)) ?? AttributedString(text)
    }
}

// MARK: - Coordinate picker

@MainActor @Observable
final class CoordinateOverlay {
    static let shared = CoordinateOverlay()
    var picked: [(CGPoint, String)] = []
    private var windows: [OverlayWindow] = []

    func start() {
        windows = NSScreen.screens.map { screen in
            let w = OverlayWindow.covering(screen, transparent: true)
            let view = CrosshairView(screen: screen) { [weak self] point, isEscape in
                if let point { self?.picked.insert((point, screen.localizedName), at: 0) }
                if isEscape || point != nil { self?.stop() }
            }
            w.contentView = view
            w.acceptsMouseMovedEvents = true
            w.makeKeyAndOrderFront(nil)
            w.makeFirstResponder(view)
            return w
        }
        NSApp.activate()
    }

    func stop() { windows.forEach { $0.orderOut(nil) }; windows = [] }
}

/// Transparent full-screen view with a crosshair and live readout. Click to pick, drag to measure, Esc to cancel.
final class CrosshairView: NSView {
    let screen: NSScreen
    let done: (CGPoint?, Bool) -> Void
    var mouse: CGPoint = .zero
    var dragStart: CGPoint?

    init(screen: NSScreen, done: @escaping (CGPoint?, Bool) -> Void) {
        self.screen = screen; self.done = done
        super.init(frame: .zero)
        addTrackingArea(NSTrackingArea(rect: .zero, options: [.mouseMoved, .activeAlways, .inVisibleRect], owner: self))
    }
    required init?(coder: NSCoder) { nil }
    override var acceptsFirstResponder: Bool { true }

    /// Top-left-origin global coordinates in points, the convention most tools and scripts use.
    func global(_ p: CGPoint) -> CGPoint {
        let primaryHeight = NSScreen.screens.first?.frame.height ?? screen.frame.height
        return CGPoint(x: screen.frame.minX + p.x, y: primaryHeight - (screen.frame.minY + p.y))
    }

    override func mouseMoved(with e: NSEvent) { mouse = convert(e.locationInWindow, from: nil); needsDisplay = true }
    override func mouseDragged(with e: NSEvent) { mouse = convert(e.locationInWindow, from: nil); needsDisplay = true }
    override func mouseDown(with e: NSEvent) { dragStart = convert(e.locationInWindow, from: nil) }
    override func mouseUp(with e: NSEvent) {
        let end = convert(e.locationInWindow, from: nil)
        if let s = dragStart, hypot(end.x - s.x, end.y - s.y) > 4 {
            let size = "\(Int(abs(end.x - s.x))) × \(Int(abs(end.y - s.y))) pt"
            NSPasteboard.general.clearContents(); NSPasteboard.general.setString(size, forType: .string)
            done(global(s), false)
        } else { done(global(end), false) }
        dragStart = nil
    }
    override func keyDown(with e: NSEvent) { if e.keyCode == 53 { done(nil, true) } }

    override func draw(_ dirtyRect: NSRect) {
        NSColor.black.withAlphaComponent(0.04).setFill(); bounds.fill()
        NSColor.systemRed.setStroke()
        let h = NSBezierPath(); h.move(to: CGPoint(x: 0, y: mouse.y)); h.line(to: CGPoint(x: bounds.width, y: mouse.y))
        let v = NSBezierPath(); v.move(to: CGPoint(x: mouse.x, y: 0)); v.line(to: CGPoint(x: mouse.x, y: bounds.height))
        h.lineWidth = 0.5; v.lineWidth = 0.5; h.stroke(); v.stroke()
        if let s = dragStart {
            let r = CGRect(x: min(s.x, mouse.x), y: min(s.y, mouse.y), width: abs(mouse.x - s.x), height: abs(mouse.y - s.y))
            NSColor.systemBlue.withAlphaComponent(0.15).setFill(); r.fill()
            NSColor.systemBlue.setStroke(); NSBezierPath(rect: r).stroke()
        }
        let g = global(mouse)
        var label = "x \(Int(g.x))  y \(Int(g.y))"
        if let s = dragStart { label += "   \(Int(abs(mouse.x - s.x))) × \(Int(abs(mouse.y - s.y)))" }
        let attrs: [NSAttributedString.Key: Any] = [.font: NSFont.monospacedSystemFont(ofSize: 13, weight: .semibold), .foregroundColor: NSColor.white]
        let str = NSAttributedString(string: label, attributes: attrs)
        let box = CGRect(x: mouse.x + 14, y: mouse.y - 32, width: str.size().width + 16, height: 24)
        NSColor.black.withAlphaComponent(0.75).setFill(); NSBezierPath(roundedRect: box, xRadius: 6, yRadius: 6).fill()
        str.draw(at: CGPoint(x: box.minX + 8, y: box.minY + 4))
    }
}

struct CoordinatePickerTool: View {
    @State private var overlay = CoordinateOverlay.shared

    var body: some View {
        ToolLayout {
            if overlay.picked.isEmpty {
                EmptyStage(title: "Pick a Point Anywhere on Screen", symbol: "scope",
                           message: "Click to record its coordinates (points, top-left origin). Drag to measure a width and height, which is also copied. Esc cancels.") {
                    pickButton
                }
            } else {
                PaneStage {
                    GlassPanel(title: "Picked") {
                        ForEach(Array(overlay.picked.prefix(20).enumerated()), id: \.offset) { _, p in
                            ValueRow(label: p.1, value: "\(Int(p.0.x)), \(Int(p.0.y))")
                        }
                    }
                    pickButton
                }
            }
        }
    }

    private var pickButton: some View {
        Button("Pick") { overlay.start() }.buttonStyle(.glassProminent).controlSize(.large)
    }
}

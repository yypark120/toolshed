import SwiftUI
import PDFKit
import Vision
import CoreText
import UniformTypeIdentifiers

// MARK: - Add page numbers

struct PageNumbersTool: View {
    enum Position: String, CaseIterable, Identifiable, Sendable {
        case bottomCenter = "Bottom center", bottomRight = "Bottom right", bottomLeft = "Bottom left",
             topCenter = "Top center", topRight = "Top right", topLeft = "Top left"
        var id: String { rawValue }
    }
    enum Style: String, CaseIterable, Identifiable, Sendable {
        case plain = "1", page = "Page 1", pageOf = "Page 1 of 9", slash = "1 / 9", dashes = "– 1 –"
        var id: String { rawValue }
    }
    struct Spec: Sendable {
        var position: Position = .bottomCenter
        var style: Style = .plain
        var start = 1
        var skipFirst = false
        var fontSize = 10.0
    }

    @State var files: [URL]
    @AppStorage("PageNumbersTool.position") private var position: Position = .bottomCenter
    @AppStorage("PageNumbersTool.style") private var style: Style = .plain
    @AppStorage("PageNumbersTool.start") private var start = 1
    @AppStorage("PageNumbersTool.skipFirst") private var skipFirst = false
    @AppStorage("PageNumbersTool.fontSize") private var fontSize = 10.0

    var body: some View {
        FileBatchView(accepted: [.pdf], actionTitle: "Add Page Numbers", files: $files) {
            Picker("Position", selection: $position) { ForEach(Position.allCases) { Text($0.rawValue).tag($0) } }
            Picker("Style", selection: $style) { ForEach(Style.allCases) { Text($0.rawValue).tag($0) } }
                .pickerStyle(.menu)
            HStack {
                Text("Start at")
                TextField("1", value: $start, format: .number.grouping(.never)).textFieldStyle(.roundedBorder).frame(width: 60)
                Toggle("Don't number the first page (cover)", isOn: $skipFirst).padding(.leading, 12)
            }
            Slider(value: $fontSize, in: 6...24, step: 1) { Text("Size \(Int(fontSize)) pt") }
        } process: { [position, style, start, skipFirst, fontSize] url in
            let spec = Spec(position: position, style: style, start: start, skipFirst: skipFirst, fontSize: fontSize)
            return try await offMain { try Self.apply(url, spec: spec) }
        }
    }

    /// The label for page `n` (already offset by the start number) of `total`.
    nonisolated static func label(_ style: Style, _ n: Int, of total: Int) -> String {
        switch style {
        case .plain: "\(n)"
        case .page: "Page \(n)"
        case .pageOf: "Page \(n) of \(total)"
        case .slash: "\(n) / \(total)"
        case .dashes: "– \(n) –"
        }
    }

    nonisolated static func apply(_ url: URL, spec: Spec) throws -> URL {
        let doc = try PDFFile.open(url)
        let first = spec.skipFirst ? 1 : 0
        guard doc.pageCount > first else { throw ToolError("There are no pages to number.") }
        // When the cover is skipped, the page after it is still "page `start`".
        let total = doc.pageCount - first + spec.start - 1
        let out = OutputPath.beside(url, suffix: " numbered")
        try PageOverlay.render(doc, pages: Set(first..<doc.pageCount), to: out) { ctx, canvas, index, _ in
            let text = label(spec.style, index - first + spec.start, of: total)
            let line = WatermarkSpec.line(text, fontSize: spec.fontSize, dark: true)
            var ascent: CGFloat = 0, descent: CGFloat = 0
            let width = CTLineGetTypographicBounds(line, &ascent, &descent, nil)
            let margin = max(24, min(canvas.width, canvas.height) * 0.05)
            let x: CGFloat = switch spec.position {
            case .bottomCenter, .topCenter: (canvas.width - width) / 2
            case .bottomRight, .topRight: canvas.width - margin - width
            case .bottomLeft, .topLeft: margin
            }
            let top = [.topCenter, .topRight, .topLeft].contains(spec.position)
            let y = top ? canvas.height - margin * 0.75 - ascent : margin * 0.75 + descent
            ctx.textPosition = CGPoint(x: x, y: y)
            CTLineDraw(line, ctx)
        }
        return out
    }
}

// MARK: - Redact PDF

/// Draws black boxes on pages by dragging.
final class RedactPDFView: PDFView {
    // PDFView claims file drags for itself, which would keep them from the page's drop target.
    override func registerForDraggedTypes(_ newTypes: [NSPasteboard.PasteboardType]) {}

    var onBox: ((PDFPage, CGRect) -> Void)?
    var drawing = false
    private var start: (PDFPage, CGPoint)?
    private var live: PDFAnnotation?

    override func mouseDown(with event: NSEvent) {
        guard drawing else { return super.mouseDown(with: event) }
        let point = convert(event.locationInWindow, from: nil)
        guard let page = page(for: point, nearest: true) else { return }
        start = (page, convert(point, to: page))
    }

    override func mouseDragged(with event: NSEvent) {
        guard drawing, let (page, origin) = start else { return super.mouseDragged(with: event) }
        let point = convert(convert(event.locationInWindow, from: nil), to: page)
        let rect = CGRect(x: min(origin.x, point.x), y: min(origin.y, point.y),
                          width: abs(point.x - origin.x), height: abs(point.y - origin.y))
        if let live { page.removeAnnotation(live) }
        let box = RedactPDFTool.previewBox(rect)
        page.addAnnotation(box)
        live = box
    }

    override func mouseUp(with event: NSEvent) {
        guard drawing, let (page, _) = start else { return super.mouseUp(with: event) }
        if let live {
            page.removeAnnotation(live)
            if live.bounds.width > 3, live.bounds.height > 3 { onBox?(page, live.bounds) }
        }
        start = nil
        live = nil
    }

    override func resetCursorRects() {
        super.resetCursorRects()
        if drawing { addCursorRect(bounds, cursor: .crosshair) }
    }
}

struct RedactPagesView: NSViewRepresentable {
    let document: PDFDocument
    let drawing: Bool
    let onBox: (PDFPage, CGRect) -> Void

    func makeNSView(context: Context) -> RedactPDFView {
        let view = RedactPDFView()
        view.autoScales = true
        view.displayMode = .singlePageContinuous
        view.backgroundColor = .clear
        view.document = document
        return view
    }

    func updateNSView(_ view: RedactPDFView, context: Context) {
        if view.document !== document { view.document = document }
        view.onBox = onBox
        if view.drawing != drawing { view.drawing = drawing; view.window?.invalidateCursorRects(for: view) }
    }
}

struct RedactPDFTool: View {
    enum Preset: String, CaseIterable, Identifiable, Sendable {
        case emails = "Email addresses", phones = "Phone numbers", ssn = "Social Security numbers", cards = "Card numbers"
        var id: String { rawValue }
        var pattern: String {
            switch self {
            case .emails: #"[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}"#
            case .phones: #"(?<!\d)(?:\+?1[ .-]?)?\(?\d{3}\)?[ .-]?\d{3}[ .-]?\d{4}(?!\d)"#
            case .ssn: #"(?<!\d)\d{3}-\d{2}-\d{4}(?!\d)"#
            case .cards: #"(?<!\d)(?:\d[ -]?){13,16}(?!\d)"#
            }
        }
    }
    struct Mark: Hashable, Sendable { let page: Int; let rect: CGRect }

    @State var files: [URL]
    @State private var url: URL?
    @State private var doc: PDFDocument?
    @State private var marks: [Mark] = []
    @State private var shown: [PDFAnnotation] = []
    @State private var drawing = true
    @State private var terms = ""
    @State private var presets: Set<Preset> = []
    @AppStorage("RedactPDFTool.searchable") private var keepSearchable = true
    @State private var message: String?
    @State private var saved: URL?
    @State private var saving = false

    var body: some View {
        ToolLayout(onDrop: { urls in Task { if let pdf = PDFPickerHeader.dropped(urls, over: url, saved: saved) { url = pdf } } }) {
            if let doc {
                VStack(spacing: 8) {
                    SavedResult(url: $saved, originals: url?.deletingLastPathComponent(), preview: false)
                    RedactPagesView(document: doc, drawing: drawing) { page, rect in add(Mark(page: doc.index(for: page), rect: rect)) }
                        .clipShape(.rect(cornerRadius: 12))
                }
                .padding(16)
            } else {
                PDFDropStage(url: $url)
            }
        } controls: {
            PDFPickerHeader(url: $url)
            if doc != nil {
                Divider()
                Text("Find and black out").font(.headline)
                TextField("Words or names, separated by commas", text: $terms, axis: .vertical).lineLimit(1...3)
                    .textFieldStyle(.roundedBorder)
                ForEach(Preset.allCases) { p in
                    Toggle(p.rawValue, isOn: Binding(get: { presets.contains(p) },
                                                     set: { if $0 { presets.insert(p) } else { presets.remove(p) } }))
                }
                Button("Mark Matches") { markMatches() }
                    .disabled(terms.trimmingCharacters(in: .whitespaces).isEmpty && presets.isEmpty)
                if let message { Text(message).foregroundStyle(.secondary) }
                Divider()
                Toggle("Drag on the page to draw a box", isOn: $drawing)
                Text("\(marks.count) box\(marks.count == 1 ? "" : "es")").foregroundStyle(.secondary).monospacedDigit()
                HStack {
                    Button("Undo") { undo() }.disabled(marks.isEmpty)
                    Button("Clear") { clear() }.disabled(marks.isEmpty)
                }
                Toggle("Keep the rest searchable", isOn: $keepSearchable)
                Text("Pages with boxes are rebuilt as images, so the hidden text is truly gone, not just covered. Other pages look the same. Bookmarks are removed, since they can repeat what you blacked out.")
                    .font(.caption).foregroundStyle(.secondary)
            }
        } actions: {
            Button(saving ? "Saving…" : "Save Redacted PDF") { Task { await save() } }
                .buttonStyle(.glassProminent).disabled(marks.isEmpty || saving)
        }
        .onAppear { if url == nil { url = files.first } }
        .onChange(of: url, initial: true) {
            doc = url.flatMap { PDFDocument(url: $0) }
            marks = []; shown = []; message = nil; saved = nil
        }
    }

    static func previewBox(_ rect: CGRect) -> PDFAnnotation {
        let box = PDFAnnotation(bounds: rect, forType: .square, withProperties: nil)
        box.color = .black
        box.interiorColor = .black
        return box
    }

    private func add(_ mark: Mark) {
        guard let page = doc?.page(at: mark.page), !marks.contains(mark) else { return }
        let box = Self.previewBox(mark.rect)
        page.addAnnotation(box)
        marks.append(mark); shown.append(box)
        SaveUndo.shared.forget()
    }

    private func undo() {
        guard !marks.isEmpty else { return }
        marks.removeLast()
        let box = shown.removeLast()
        box.page?.removeAnnotation(box)
    }

    private func clear() { while !marks.isEmpty { undo() } }

    private func markMatches() {
        guard let url, let fresh = PDFDocument(url: url) else { return }
        let words = terms.split(separator: ",").map { $0.trimmingCharacters(in: .whitespaces) }.filter { !$0.isEmpty }
        let found = Self.find(in: fresh, terms: words, presets: presets)
        let before = marks.count
        found.forEach(add)
        let added = marks.count - before
        message = added == 0 ? "No matches found. Scanned pages need Make PDF Searchable first." : "Marked \(added) match\(added == 1 ? "" : "es")."
    }

    private func save() async {
        guard let url else { return }
        let choice = SaveLocation.defaultChoice
        saving = true; defer { saving = false }
        let marks = self.marks, searchable = keepSearchable
        do {
            let out = try SaveLocation.move(try await offMain { try Self.redact(url, marks: marks, keepSearchable: searchable) }, to: choice)
            saved = out
            SaveUndo.shared.record([out])
            message = nil
        } catch { message = error.localizedDescription }
    }

    /// Boxes around every match of the terms (case-insensitive) and preset patterns, line by line.
    nonisolated static func find(in doc: PDFDocument, terms: [String], presets: Set<Preset>) -> [Mark] {
        let patterns = terms.map { NSRegularExpression.escapedPattern(for: $0) } + presets.map(\.pattern)
        let regexes = patterns.compactMap { try? NSRegularExpression(pattern: $0, options: [.caseInsensitive]) }
        var marks: [Mark] = []
        for i in 0..<doc.pageCount {
            guard let page = doc.page(at: i), let text = page.string, !text.isEmpty else { continue }
            let ns = text as NSString
            for regex in regexes {
                for m in regex.matches(in: text, range: NSRange(location: 0, length: ns.length)) where m.range.length > 0 {
                    guard let selection = page.selection(for: m.range) else { continue }
                    for line in selection.selectionsByLine() {
                        let r = line.bounds(for: page)
                        if r.width > 0, r.height > 0 { marks.append(Mark(page: i, rect: r.insetBy(dx: -1.5, dy: -1.5))) }
                    }
                }
            }
        }
        return marks
    }

    /// Rebuilds each marked page as an image with the boxes painted in, so nothing under them survives.
    /// With `keepSearchable`, the visible text that remains is put back as an invisible OCR layer.
    /// The whole file is then written afresh, so nothing of the old pages can ride along: bookmarks and document
    /// info are dropped (they can repeat what was redacted), as are links under a box or naming covered text.
    nonisolated static func redact(_ url: URL, marks: [Mark], keepSearchable: Bool, dpi: Double = 200) throws -> URL {
        let doc = try PDFFile.open(url)
        let pages = (0..<doc.pageCount).compactMap { doc.page(at: $0) }
        let byPage = Dictionary(grouping: marks, by: \.page)
        var flattened: [Int: CGPDFPage] = [:], holders: [CGPDFDocument] = []
        var covered: [String] = []
        for (index, pageMarks) in byPage {
            guard pages.indices.contains(index), let ref = pages[index].pageRef else { continue }
            let page = pages[index]
            covered += pageMarks.compactMap { page.selection(for: $0.rect)?.string }
            let media = page.bounds(for: .mediaBox)
            let scale = dpi / 72
            let w = Int(media.width * scale), h = Int(media.height * scale)
            guard let ctx = CGContext(data: nil, width: w, height: h, bitsPerComponent: 8, bytesPerRow: 0,
                                      space: CGColorSpace(name: CGColorSpace.sRGB)!,
                                      bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue) else { throw ToolError("Out of memory.") }
            ctx.setFillColor(.white)
            ctx.fill(CGRect(x: 0, y: 0, width: w, height: h))
            ctx.scaleBy(x: scale, y: scale)
            ctx.translateBy(x: -media.minX, y: -media.minY)
            ctx.saveGState()
            ctx.drawPDFPage(ref)
            ctx.restoreGState()
            // Filled fields, stamps and notes go into the picture too; the boxes are painted over them.
            FillFormsTool.draw(annotationsOf: page, in: ctx)
            ctx.setFillColor(.black)
            for m in pageMarks { ctx.fill(m.rect) }
            guard let image = ctx.makeImage() else { throw ToolError("Couldn't render page \(index + 1).") }

            // A one-page PDF holding the flattened image (and, optionally, invisible OCR text).
            let data = NSMutableData()
            var box = media
            guard let consumer = CGDataConsumer(data: data as CFMutableData),
                  let pdf = CGContext(consumer: consumer, mediaBox: &box, nil) else { throw ToolError("Couldn't build the page.") }
            pdf.beginPDFPage(nil)
            pdf.draw(image, in: media)
            if keepSearchable {
                let request = VNRecognizeTextRequest()
                request.recognitionLevel = .accurate
                try VNImageRequestHandler(cgImage: image).perform([request])
                pdf.setTextDrawingMode(.invisible)
                for obs in request.results ?? [] {
                    guard let text = obs.topCandidates(1).first?.string else { continue }
                    let r = CGRect(x: media.minX + obs.boundingBox.minX * media.width, y: media.minY + obs.boundingBox.minY * media.height,
                                   width: obs.boundingBox.width * media.width, height: obs.boundingBox.height * media.height)
                    let font = CTFontCreateWithName("Helvetica" as CFString, max(r.height * 0.85, 1), nil)
                    let line = CTLineCreateWithAttributedString(NSAttributedString(string: text, attributes: [.font: font]))
                    let lineWidth = CTLineGetTypographicBounds(line, nil, nil, nil)
                    guard lineWidth > 0 else { continue }
                    pdf.saveGState()
                    pdf.translateBy(x: r.minX, y: r.minY + r.height * 0.15)
                    pdf.scaleBy(x: r.width / lineWidth, y: 1)
                    pdf.textPosition = .zero
                    CTLineDraw(line, pdf)
                    pdf.restoreGState()
                }
            }
            pdf.endPDFPage()
            pdf.closePDF()
            guard let provider = CGDataProvider(data: data as CFData), let single = CGPDFDocument(provider),
                  let rebuilt = single.page(at: 1) else { throw ToolError("Couldn't build the page.") }
            holders.append(single)
            flattened[index] = rebuilt
        }
        let secrets = Self.secrets(in: covered)
        let out = OutputPath.beside(url, suffix: " redacted")
        // Pages hold their documents only weakly, so keep them until the file is written.
        try withExtendedLifetime((doc, holders)) {
            try PageOverlay.write(pages, replacing: flattened, keepLink: { i, rect, address in
                if (byPage[i] ?? []).contains(where: { $0.rect.intersects(rect) }) { return false }
                guard let address else { return true }
                let text = (address.absoluteString.removingPercentEncoding ?? address.absoluteString).lowercased()
                let digits = text.filter(\.isNumber)
                return !secrets.contains { text.contains($0) || ($0.count >= 7 && $0.allSatisfy(\.isNumber) && digits.contains($0)) }
            }, to: out)
        }
        return out
    }

    /// What a link address mustn't repeat: each covered word, its longer parts, and long numbers without spacing.
    private nonisolated static func secrets(in covered: [String]) -> Set<String> {
        var result: Set<String> = []
        for text in covered.map({ $0.lowercased() }) {
            result.formUnion(text.split(whereSeparator: \.isWhitespace).map(String.init).filter { $0.count >= 3 })
            result.formUnion(text.split { !$0.isLetter && !$0.isNumber }.map(String.init)
                .filter { $0.count >= 4 && !["http", "https", "mail", "mailto"].contains($0) })
            let digits = text.filter(\.isNumber)
            if digits.count >= 7 { result.insert(digits) }
        }
        return result
    }
}

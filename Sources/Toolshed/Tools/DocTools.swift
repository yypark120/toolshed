import SwiftUI
import PDFKit
import Vision
import WebKit
import CoreText
import UniformTypeIdentifiers

// MARK: - PDF viewer shared by Fill Forms and Sign

/// What the PDF views in tools have in common.
class ToolPDFView: PDFView {
    // PDFView claims file drags for itself, which would keep them from the page's drop target.
    override func registerForDraggedTypes(_ newTypes: [NSPasteboard.PasteboardType]) {}

    // A resize rescales the page but keeps the scroll offset in points, which can leave a blank
    // part of it showing. Keep the same spot of the page at the top instead.
    override func setFrameSize(_ newSize: NSSize) {
        let top = newSize == frame.size || frame.isEmpty ? nil : currentDestination
        super.setFrameSize(newSize)
        guard let top, !newSize.equalTo(.zero) else { return }
        layoutDocumentView()
        go(to: top)
    }
}

final class ClickablePDFView: ToolPDFView {
    var onClick: ((PDFPage, CGPoint) -> Void)?
    override func mouseDown(with event: NSEvent) {
        if let onClick {
            let point = convert(event.locationInWindow, from: nil)
            if let page = page(for: point, nearest: true) {
                onClick(page, convert(point, to: page))
                return
            }
        }
        super.mouseDown(with: event)
    }
}

struct PDFKitView: NSViewRepresentable {
    let document: PDFDocument
    var onClick: ((PDFPage, CGPoint) -> Void)? = nil

    func makeNSView(context: Context) -> ClickablePDFView {
        let view = ClickablePDFView()
        view.autoScales = true
        view.displayMode = .singlePageContinuous
        view.backgroundColor = .clear
        view.document = document
        return view
    }

    func updateNSView(_ view: ClickablePDFView, context: Context) {
        if view.document !== document { view.document = document }
        view.onClick = onClick
    }
}

/// The chosen PDF, in the inspector of the interactive PDF tools.
struct PDFPickerHeader: View {
    @Binding var url: URL?
    @Environment(\.madeFile) private var inWorkspace

    var body: some View {
        // A workspace has one file, named in its title bar.
        if inWorkspace == nil { ChosenItem(url: url, prompt: "No PDF chosen") { Self.choose(&url) } }
    }

    static func choose(_ url: inout URL?) {
        if let picked = ChosenItem.panel([.pdf]).first { url = picked }
    }

    static func pdf(in urls: [URL]) -> URL? { urls.first { $0.pathExtension.lowercased() == "pdf" } }

    /// The PDF a drop should open. Edits live only in the open document, so replacing one asks first,
    /// and dragging a page's own file back onto it does nothing.
    static func dropped(_ urls: [URL], over current: URL?, saved: URL?) -> URL? {
        guard let pdf = pdf(in: urls), pdf.path != current?.path, pdf.path != saved?.path else { return nil }
        guard current != nil else { return pdf }
        let alert = NSAlert()
        alert.messageText = "Open “\(pdf.lastPathComponent)” instead?"
        alert.informativeText = "Changes you haven't saved to the current PDF will be lost."
        alert.addButton(withTitle: "Open")
        alert.addButton(withTitle: "Cancel")
        return alert.runModal() == .alertFirstButtonReturn ? pdf : nil
    }
}

/// What those tools show before a PDF is chosen.
struct PDFDropStage: View {
    @Binding var url: URL?
    var body: some View {
        EmptyStage(title: "Drop a PDF Here", symbol: "doc.richtext") { Button("Choose…") { PDFPickerHeader.choose(&url) } }
    }
}

/// Runs a save, keeping the file it made for the tool to show. Returns the error, if any.
@MainActor func keepResult(in saved: inout URL?, of action: () throws -> URL) -> String? {
    let started = Date()
    do { saved = try action(); SaveUndo.shared.record([saved].compactMap { $0 }, since: started); return nil }
    catch { return error.localizedDescription }
}

// MARK: - Fill & flatten forms

struct FillFormsTool: View {
    @Environment(\.madeFile) private var madeFile
    @State var files: [URL]
    @State private var url: URL?
    @State private var doc: PDFDocument?

    /// The file is open before the first frame, so the page never flashes an empty drop area.
    init(files: [URL]) {
        _files = State(initialValue: files)
        _url = State(initialValue: files.first)
        _doc = State(initialValue: files.first.flatMap { PDFDocument(url: $0) })
    }
    @State private var message: String?
    @State private var saved: URL?

    var body: some View {
        ToolLayout(onDrop: { urls in Task { if let pdf = PDFPickerHeader.dropped(urls, over: url, saved: saved) { url = pdf } } }) {
            if let doc {
                VStack(spacing: 8) {
                    SavedResult(url: $saved, originals: url?.deletingLastPathComponent(), preview: false)
                    PDFKitView(document: doc).clipShape(.rect(cornerRadius: 12))
                }
                .padding(16)
            } else {
                PDFDropStage(url: $url)
            }
        } controls: {
            PDFPickerHeader(url: $url)
            Text("Click a field to type. Checkboxes and menus work too.").font(.caption).foregroundStyle(.secondary)
            if let message { Text(message).foregroundStyle(.red) }
        } actions: {
            Button(madeFile == nil ? "Save Flattened" : "Apply & Flatten") { save(flatten: true) }.buttonStyle(.glassProminent).keyboardShortcut(.return, modifiers: .command).disabled(doc == nil)
                .help("Bakes the answers into the page so they can't be edited")
            Button(madeFile == nil ? "Save Copy" : "Apply Answers") { save(flatten: false) }.disabled(doc == nil)
        }
        .onAppear { if url == nil { url = files.first } }
        .onChange(of: url, initial: true) { if doc?.documentURL != url || url == nil { doc = url.flatMap { PDFDocument(url: $0) } }; saved = nil; message = nil }
    }

    private func save(flatten: Bool) {
        guard let doc, let url else { return }
        NSApp.keyWindow?.makeFirstResponder(nil)   // commit the field being edited
        Task {
            let choice = SaveLocation.defaultChoice
            message = keepResult(in: &saved) {
                let out = OutputPath.beside(url, suffix: flatten ? " flattened" : " filled")
                if flatten { try Self.flatten(doc, source: url, to: out) }
                else { try PDFFile.save(doc, to: out) }
                return try SaveLocation.move(out, to: choice)
            }
        }
    }

    /// Bakes the answers into the pages. PDFKit's burn-in also throws away every link, so a document with
    /// links is redrawn instead (links read from the untouched file, so `doc` can still be saved afterwards).
    static func flatten(_ doc: PDFDocument, source: URL, to out: URL) throws {
        let pages = (0..<doc.pageCount).compactMap { doc.page(at: $0) }
        guard pages.contains(where: { $0.annotations.contains { $0.type == "Link" } }) else {
            try PDFFile.save(doc, to: out, options: [.burnInAnnotationsOption: true])
            return
        }
        let original = try PDFFile.open(source)
        try withExtendedLifetime(original) { // its pages hold it only weakly
            try PageOverlay.write(pages, outlines: [original], attributes: doc.documentAttributes,
                                  linksFrom: (0..<original.pageCount).compactMap { original.page(at: $0) },
                                  copyingAnnotations: false, to: out) { ctx, page, _ in Self.draw(annotationsOf: page, in: ctx) }
        }
    }

    /// Paints a page's visible annotations (not links) in unrotated page space.
    nonisolated static func draw(annotationsOf page: PDFPage, in ctx: CGContext) {
        let rotation = page.rotation, box = page.bounds(for: .mediaBox)
        page.rotation = 0 // `draw` applies the page's rotation itself
        defer { page.rotation = rotation }
        for note in page.annotations where note.type != "Link" && note.type != "Popup" && note.shouldDisplay {
            ctx.saveGState()
            ctx.translateBy(x: box.minX, y: box.minY)
            note.draw(with: .mediaBox, in: ctx)
            ctx.restoreGState()
        }
    }
}

// MARK: - Sign PDF

final class ImageStampAnnotation: PDFAnnotation {
    let image: CGImage
    init(image: CGImage, bounds: CGRect) {
        self.image = image
        super.init(bounds: bounds, forType: .stamp, withProperties: nil)
    }
    required init?(coder: NSCoder) { nil }
    override func draw(with box: PDFDisplayBox, in context: CGContext) {
        context.saveGState()
        context.draw(image, in: bounds)
        context.restoreGState()
    }
}

struct SignPDFTool: View {
    @Environment(\.madeFile) private var madeFile
    @State var files: [URL]
    @State private var url: URL?
    @State private var doc: PDFDocument?
    @State private var strokes: [[CGPoint]] = []
    @State private var signature: CGImage? = SignPDFTool.loadSaved()
    @State private var placing = false
    @State private var padSize = CGSize(width: 260, height: 110)
    @AppStorage("SignPDFTool.mode") private var mode = SignatureMode.draw
    @AppStorage("SignPDFTool.name") private var typedName = NSFullUserName()
    @AppStorage("SignPDFTool.style") private var style = SignatureStyle.snell
    @AppStorage("SignPDFTool.width") private var width = 180.0
    @State private var placed: [(PDFPage, PDFAnnotation)] = []
    @State private var message: String?
    @State private var saved: URL?

    init(files: [URL]) {
        _files = State(initialValue: files)
        _url = State(initialValue: files.first)
        _doc = State(initialValue: files.first.flatMap { PDFDocument(url: $0) })
    }

    var body: some View {
        ToolLayout(onDrop: { urls in Task { if let pdf = PDFPickerHeader.dropped(urls, over: url, saved: saved) { url = pdf } } }) {
            if let doc {
                VStack(spacing: 8) {
                    SavedResult(url: $saved, originals: url?.deletingLastPathComponent(), preview: false)
                    PDFKitView(document: doc, onClick: placing ? place : nil).clipShape(.rect(cornerRadius: 12))
                }
                .padding(16)
            } else {
                PDFDropStage(url: $url)
            }
        } controls: {
            PDFPickerHeader(url: $url)
            Divider()
            Text("Your signature").font(.headline)
            Picker("Signature", selection: $mode) {
                Text("Draw").tag(SignatureMode.draw)
                Text("Type Your Name").tag(SignatureMode.type)
            }
            .pickerStyle(.segmented)
            .labelsHidden()
            if mode == .draw {
                SignaturePad(strokes: $strokes).frame(height: 110)
                    .onGeometryChange(for: CGSize.self) { $0.size } action: { padSize = $0 }
            } else {
                TextField("Your full name", text: $typedName).textFieldStyle(.roundedBorder)
                LazyVGrid(columns: [GridItem(.adaptive(minimum: 100), spacing: 8)], spacing: 8) {
                    ForEach(SignatureStyle.allCases) { option in
                        Button { style = option } label: {
                            TypedSignature(name: typedName.isEmpty ? "Signature" : typedName, style: option)
                                .frame(height: 40)
                                .background(.white.opacity(0.9), in: .rect(cornerRadius: 8))
                                .overlay {
                                    RoundedRectangle(cornerRadius: 8)
                                        .strokeBorder(style == option ? Color.app : .clear, lineWidth: 2)
                                }
                        }
                        .buttonStyle(.plain)
                        .help(option.title)
                        .accessibilityLabel(option.title)
                        .accessibilityAddTraits(style == option ? .isSelected : [])
                    }
                }
            }
            HStack {
                Button("Use This Signature") { mode == .draw ? useDrawn() : useTyped() }
                    .disabled(mode == .draw ? strokes.isEmpty : typedName.trimmingCharacters(in: .whitespaces).isEmpty)
                if mode == .draw { Button("Clear") { strokes = [] } }
            }
            if let signature {
                Image(decorative: signature, scale: 3).resizable().scaledToFit().frame(maxHeight: 44)
                    .padding(6).background(.white.opacity(0.9), in: .rect(cornerRadius: 8))
                Text("Saved on this Mac for next time.").font(.caption).foregroundStyle(.secondary)
            }
            Divider()
            Toggle("Click the page to place signature", isOn: $placing).disabled(signature == nil || doc == nil)
            Text("Size")
            Slider(value: $width, in: 80...320) { Text("Size") }.labelsHidden()
            Button("Undo Placement") { undo() }.disabled(placed.isEmpty)
            if let message { Text(message).foregroundStyle(.red) }
        } actions: {
            Button(madeFile == nil ? "Save Signed PDF" : "Apply Signature") { save() }.buttonStyle(.glassProminent).keyboardShortcut(.return, modifiers: .command).disabled(placed.isEmpty)
        }
        .onAppear { if url == nil { url = files.first } }
        .onChange(of: url, initial: true) { if doc?.documentURL != url || url == nil { doc = url.flatMap { PDFDocument(url: $0) } }; placed = []; saved = nil; message = nil }
    }

    private func useDrawn() {
        let points = strokes.flatMap { $0 }
        let width = max(padSize.width, (points.map(\.x).max() ?? 0) + 4), height = max(padSize.height, (points.map(\.y).max() ?? 0) + 4)
        adopt(ImageRenderer(content: SignatureStrokes(strokes: strokes).frame(width: width, height: height)))
    }

    private func useTyped() {
        let name = typedName.trimmingCharacters(in: .whitespaces)
        adopt(ImageRenderer(content: TypedSignature(name: name, style: style).padding(.horizontal, 20).frame(width: 520, height: 130)))
    }

    private func adopt<V: View>(_ renderer: ImageRenderer<V>) {
        renderer.scale = 3
        guard let image = renderer.cgImage, let trimmed = Self.trim(image) else { return }
        signature = trimmed
        Self.save(trimmed)
        placing = true
    }

    private func place(_ page: PDFPage, _ point: CGPoint) {
        guard let signature else { return }
        let h = width * Double(signature.height) / Double(signature.width)
        let annotation = ImageStampAnnotation(image: signature,
                                              bounds: CGRect(x: point.x - width / 2, y: point.y - h / 2, width: width, height: h))
        page.addAnnotation(annotation)
        placed.append((page, annotation))
        SaveUndo.shared.forget()
    }

    private func undo() {
        guard let (page, annotation) = placed.popLast() else { return }
        page.removeAnnotation(annotation)
    }

    private func save() {
        guard let doc, let url else { return }
        Task {
            let choice = SaveLocation.defaultChoice
            message = keepResult(in: &saved) {
                try SaveLocation.move(try Self.sign(doc, to: OutputPath.beside(url, suffix: " signed")), to: choice)
            }
        }
    }

    /// Writes `doc` with every placed signature painted into the page as real content.
    /// PDFKit's "burn in annotations" draws a crossed box for custom annotations on macOS 26,
    /// so the pages are rebuilt instead, the same way Watermark and Page Numbers are.
    /// The signatures stay on the open document, so Undo still works after saving.
    static func sign(_ doc: PDFDocument, to out: URL) throws -> URL {
        var stamps: [Int: [ImageStampAnnotation]] = [:]
        for i in 0..<doc.pageCount {
            guard let page = doc.page(at: i) else { continue }
            let found = page.annotations.compactMap { $0 as? ImageStampAnnotation }
            if !found.isEmpty { stamps[i] = found; found.forEach(page.removeAnnotation) }
        }
        defer {
            for (i, found) in stamps { found.forEach { doc.page(at: i)?.addAnnotation($0) } }
        }
        try PageOverlay.render(doc, pages: Set(stamps.keys), to: out) { ctx, _, i, _ in
            guard let page = doc.page(at: i) else { return }
            // Placements are in page space; the overlay draws in the page as it's seen.
            let toVisible = page.transform(for: .cropBox)
            let origin = page.bounds(for: .cropBox).applying(toVisible).standardized.origin
            for stamp in stamps[i] ?? [] {
                let rect = stamp.bounds.applying(toVisible).standardized.offsetBy(dx: -origin.x, dy: -origin.y)
                ctx.draw(stamp.image, in: rect)
            }
        }
        return out
    }

    // Signature image persistence (Application Support, never uploaded).
    static var savedURL: URL {
        SearchLog.fileURL.deletingLastPathComponent().appendingPathComponent("signature.png")
    }
    static func loadSaved() -> CGImage? {
        guard let src = CGImageSourceCreateWithURL(savedURL as CFURL, nil) else { return nil }
        return CGImageSourceCreateImageAtIndex(src, 0, nil)
    }
    static func save(_ image: CGImage) { try? ImageFile.write(image, to: savedURL, type: .png) }

    /// Crops transparent space around the ink.
    static func trim(_ image: CGImage) -> CGImage? {
        let w = image.width, h = image.height
        guard let ctx = CGContext(data: nil, width: w, height: h, bitsPerComponent: 8, bytesPerRow: w * 4,
                                  space: CGColorSpace(name: CGColorSpace.sRGB)!,
                                  bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue) else { return nil }
        ctx.draw(image, in: CGRect(x: 0, y: 0, width: w, height: h))
        guard let data = ctx.data?.assumingMemoryBound(to: UInt8.self) else { return nil }
        var minX = w, minY = h, maxX = -1, maxY = -1
        for y in 0..<h { for x in 0..<w where data[(y * w + x) * 4 + 3] > 10 {
            minX = min(minX, x); maxX = max(maxX, x); minY = min(minY, y); maxY = max(maxY, y)
        } }
        guard maxX >= minX else { return nil }
        return image.cropping(to: CGRect(x: minX, y: minY, width: maxX - minX + 1, height: maxY - minY + 1).insetBy(dx: -6, dy: -6)
            .intersection(CGRect(x: 0, y: 0, width: w, height: h)))
    }
}

enum SignatureMode: String { case draw, type }

/// Handwriting fonts that ship with every Mac, so typed signatures need no downloads.
enum SignatureStyle: String, CaseIterable, Identifiable {
    case snell, savoye, bradley, brush
    var id: Self { self }
    var title: String {
        switch self {
        case .snell: "Snell Roundhand"
        case .savoye: "Savoye"
        case .bradley: "Bradley Hand"
        case .brush: "Brush Script"
        }
    }
    var fontName: String {
        switch self {
        case .snell: "SnellRoundhand"
        case .savoye: "SavoyeLetPlain"
        case .bradley: "BradleyHandITCTT-Bold"
        case .brush: "BrushScriptMT"
        }
    }
}

/// A name written in a handwriting font, in the same ink as drawn signatures.
struct TypedSignature: View {
    let name: String
    let style: SignatureStyle
    var body: some View {
        Text(name)
            .font(.custom(style.fontName, size: style == .savoye ? 72 : 56))
            .foregroundStyle(Color(red: 0.05, green: 0.1, blue: 0.35))
            .lineLimit(1)
            .minimumScaleFactor(0.2)
            .frame(maxWidth: .infinity, maxHeight: .infinity)
    }
}

struct SignaturePad: View {
    @Binding var strokes: [[CGPoint]]
    var body: some View {
        SignatureStrokes(strokes: strokes)
            .background(.white.opacity(0.9), in: .rect(cornerRadius: 12))
            .overlay(alignment: .bottomLeading) {
                Rectangle().fill(Color(white: 0.75)).frame(height: 1).padding(.horizontal, 20).padding(.bottom, 30)
            }
            .overlay {
                if strokes.isEmpty {
                    Text("Sign here with your mouse or trackpad").foregroundStyle(Color(white: 0.4))
                        .multilineTextAlignment(.center).padding(.horizontal, 8).allowsHitTesting(false)
                }
            }
            .gesture(DragGesture(minimumDistance: 0)
                .onChanged { v in
                    if v.translation == .zero || strokes.isEmpty { strokes.append([v.location]) }
                    else { strokes[strokes.count - 1].append(v.location) }
                })
    }
}

struct SignatureStrokes: View {
    let strokes: [[CGPoint]]
    var body: some View {
        Canvas { ctx, _ in
            for stroke in strokes where !stroke.isEmpty {
                var path = Path()
                path.move(to: stroke[0])
                for p in stroke.dropFirst() { path.addLine(to: p) }
                ctx.stroke(path, with: .color(Color(red: 0.05, green: 0.1, blue: 0.35)),
                           style: StrokeStyle(lineWidth: 2.6, lineCap: .round, lineJoin: .round))
            }
        }
    }
}

// MARK: - Organize PDF

struct OrganizePDFTool: View {
    @Environment(\.madeFile) private var madeFile
    struct Item: Identifiable { let id = UUID(); let page: PDFPage; var rotation = 0 }
    @State var files: [URL]
    @State private var url: URL?
    @State private var items: [Item] = []
    @State private var document: PDFDocument? // pages hold their document only weakly
    @State private var message: String?
    @State private var saved: URL?

    init(files: [URL]) {
        _files = State(initialValue: files)
        _url = State(initialValue: files.first)
        let doc = files.first.flatMap { PDFDocument(url: $0) }
        _document = State(initialValue: doc)
        _items = State(initialValue: Self.pages(of: doc))
    }

    private static func pages(of doc: PDFDocument?) -> [Item] {
        guard let doc else { return [] }
        return (0..<doc.pageCount).compactMap { doc.page(at: $0) }.map { Item(page: $0) }
    }

    var body: some View {
        ToolLayout(onDrop: { urls in Task { if let pdf = PDFPickerHeader.dropped(urls, over: url, saved: saved) { url = pdf } } }) {
            if items.isEmpty {
                PDFDropStage(url: $url)
            } else {
                VStack(spacing: 8) {
                    SavedResult(url: $saved, originals: url?.deletingLastPathComponent(), preview: false)
                    List {
                        ForEach($items) { $item in
                            HStack(spacing: 8) {
                                Image(nsImage: item.page.thumbnail(of: CGSize(width: 90, height: 120), for: .cropBox))
                                    .rotationEffect(.degrees(Double(item.rotation)))
                                    .frame(width: 90, height: 120)
                                    .accessibilityHidden(true)
                                Text("Page \(index(of: item) + 1)").monospacedDigit().fixedSize()
                                Spacer()
                                Button { item.rotation = (item.rotation + 270) % 360 } label: { Image(systemName: "rotate.left") }
                                    .accessibilityLabel("Rotate left")
                                Button { item.rotation = (item.rotation + 90) % 360 } label: { Image(systemName: "rotate.right") }
                                    .accessibilityLabel("Rotate right")
                                Button(role: .destructive) { items.removeAll { $0.id == item.id } } label: { Image(systemName: "trash") }
                                    .accessibilityLabel("Remove page")
                            }
                            .buttonStyle(.bordered)
                        }
                        .onMove { items.move(fromOffsets: $0, toOffset: $1) }
                    }
                    .scrollContentBackground(.hidden)
                }
                .padding(16)
            }
        } controls: {
            PDFPickerHeader(url: $url)
            if !items.isEmpty { Text("\(items.count) page\(items.count == 1 ? "" : "s") · drag to reorder").foregroundStyle(.secondary) }
            if let message { Text(message).foregroundStyle(.red) }
        } actions: {
            Button(madeFile == nil ? "Save Copy" : "Apply Changes") { save() }.buttonStyle(.glassProminent).keyboardShortcut(.return, modifiers: .command).disabled(items.isEmpty)
        }
        .onAppear { if url == nil { url = files.first } }
        .onChange(of: url, initial: true) {
            saved = nil; message = nil
            if url != nil, document?.documentURL == url { return }
            document = url.flatMap { PDFDocument(url: $0) }
            items = Self.pages(of: document)
        }
    }

    private func index(of item: Item) -> Int { items.firstIndex { $0.id == item.id } ?? 0 }

    private func save() {
        guard let url else { return }
        Task {
        let choice = SaveLocation.defaultChoice
        message = keepResult(in: &saved) {
            let dest = OutputPath.beside(url, suffix: " organized")
            let docs = document.map { [$0] } ?? []
            try PDFFile.write(items.map(\.page), turning: items.map(\.rotation), of: docs, to: dest)
            return try SaveLocation.move(dest, to: choice)
        }
        }
    }
}

// MARK: - Crop PDF

struct CropPDFTool: View {
    enum Mode: String, CaseIterable { case auto = "Trim white margins", fixed = "Fixed margins" }
    @State var files: [URL]
    @AppStorage("CropPDFTool.mode") private var mode: Mode = .auto
    @AppStorage("CropPDFTool.padding") private var padding = 12.0
    @AppStorage("CropPDFTool.margin") private var margin = 36.0

    var body: some View {
        FileBatchView(accepted: [.pdf], actionTitle: "Crop", files: $files) {
            Picker("Mode", selection: $mode) { ForEach(Mode.allCases, id: \.self) { Text($0.rawValue) } }.labelsHidden().pickerStyle(.segmented)
            if mode == .auto {
                Slider(value: $padding, in: 0...72) { Text("Keep \(Int(padding)) pt around the content") }
            } else {
                Slider(value: $margin, in: 0...144) { Text("Cut \(Int(margin)) pt (\(String(format: "%.1f", margin / 72 * 2.54)) cm) from each edge") }
            }
        } process: { [mode, padding, margin] url in
            try await offMain {
                let doc = try PDFFile.open(url)
                return try Self.crop(doc, url: url, mode: mode, padding: padding, margin: margin)
            }
        }
    }

    nonisolated static func crop(_ doc: PDFDocument, url: URL, mode: Mode, padding: Double, margin: Double) throws -> URL {
        var cropped = 0
        for i in 0..<doc.pageCount {
            guard let page = doc.page(at: i) else { continue }
            let media = page.bounds(for: .mediaBox)
            let rect: CGRect
            if mode == .auto {
                // A blank page has nothing to trim to, so it keeps its size.
                guard let content = contentBounds(page) else { continue }
                rect = content.insetBy(dx: -padding, dy: -padding).intersection(media)
            } else {
                rect = media.insetBy(dx: margin, dy: margin)
            }
            if rect.width > 20, rect.height > 20, rect != page.bounds(for: .cropBox) {
                page.setBounds(rect, for: .cropBox)
                cropped += 1
            }
        }
        guard cropped > 0 else {
            throw ToolError(mode == .auto ? "There are no white margins to trim." : "Those margins are too big for this page, or it's already cropped that way.")
        }
        let out = OutputPath.beside(url, suffix: " cropped")
        try PDFFile.save(doc, to: out)
        return out
    }

    /// Bounding box of non-white pixels, in page (media box) coordinates.
    nonisolated static func contentBounds(_ page: PDFPage) -> CGRect? {
        guard let ref = page.pageRef else { return nil }
        let media = page.bounds(for: .mediaBox)
        let w = Int(media.width), h = Int(media.height)
        guard w > 0, h > 0, let ctx = CGContext(data: nil, width: w, height: h, bitsPerComponent: 8, bytesPerRow: w,
                                                space: CGColorSpaceCreateDeviceGray(), bitmapInfo: 0) else { return nil }
        ctx.setFillColor(gray: 1, alpha: 1)
        ctx.fill(CGRect(x: 0, y: 0, width: w, height: h))
        ctx.translateBy(x: -media.minX, y: -media.minY)
        ctx.drawPDFPage(ref)
        guard let data = ctx.data?.assumingMemoryBound(to: UInt8.self) else { return nil }
        var minX = w, minY = h, maxX = -1, maxY = -1
        for row in 0..<h { for x in 0..<w where data[row * w + x] < 235 {
            minX = min(minX, x); maxX = max(maxX, x); minY = min(minY, row); maxY = max(maxY, row)
        } }
        guard maxX >= minX else { return nil }
        // Bitmap rows run top-down in memory; flip to PDF's bottom-up space.
        return CGRect(x: media.minX + CGFloat(minX), y: media.minY + CGFloat(h - 1 - maxY),
                      width: CGFloat(maxX - minX + 1), height: CGFloat(maxY - minY + 1))
    }
}

// MARK: - Make PDF searchable (OCR text layer)

struct OCRPDFTool: View {
    @State var files: [URL]

    var body: some View {
        FileBatchView(accepted: [.pdf], actionTitle: "Make Searchable", files: $files) { url in
            try await offMain { try Self.makeSearchable(url) }
        }
        .note("Adds an invisible text layer to scanned pages so you can search, select and copy. Pages that already have text are left as they are.")
    }

    /// The page is redrawn with CoreGraphics to add the text, so links, bookmarks and crop are written
    /// back by hand (rewriting with PDFKit instead loses in-document links). Rotated pages come out
    /// upright; form fields and comments stay visible but are no longer editable.
    nonisolated static func makeSearchable(_ url: URL) throws -> URL {
        let doc = try PDFFile.open(url)
        let out = OutputPath.beside(url, suffix: " searchable")
        let pages = (0..<doc.pageCount).compactMap { doc.page(at: $0) }
        let needsText = pages.map { ($0.string ?? "").trimmingCharacters(in: .whitespacesAndNewlines).count <= 20 }
        if !needsText.contains(true) { // nothing to add, so keep the file exactly as it is
            try FileManager.default.copyItem(at: url, to: out)
            // A copy keeps the original's creation date, which undo would take for a file it didn't make.
            try? FileManager.default.setAttributes([.creationDate: Date()], ofItemAtPath: out.path)
            return out
        }
        // Page space → the upright page that gets written. Unrotated pages keep their own coordinates.
        let turns = pages.map { page -> CGAffineTransform in
            let box = page.bounds(for: .mediaBox)
            let turn: CGAffineTransform
            switch page.rotation % 360 {
            case 90: turn = CGAffineTransform(a: 0, b: -1, c: 1, d: 0, tx: 0, ty: box.width)
            case 180: turn = CGAffineTransform(a: -1, b: 0, c: 0, d: -1, tx: box.width, ty: box.height)
            case 270: turn = CGAffineTransform(a: 0, b: 1, c: -1, d: 0, tx: box.height, ty: 0)
            default: return .identity
            }
            return CGAffineTransform(translationX: -box.minX, y: -box.minY).concatenating(turn)
        }
        let navigation = PDFNavigation(pages: pages, turns: turns)
        var firstBox = doc.page(at: 0)?.bounds(for: .mediaBox) ?? .zero
        let info = [kCGPDFContextTitle: doc.documentAttributes?[PDFDocumentAttribute.titleAttribute] as? String,
                    kCGPDFContextAuthor: doc.documentAttributes?[PDFDocumentAttribute.authorAttribute] as? String]
            .compactMapValues { $0 } as CFDictionary
        guard let ctx = CGContext(out as CFURL, mediaBox: &firstBox, info) else { throw ToolError("Couldn't create the PDF.") }
        for (i, page) in pages.enumerated() {
            guard let ref = page.pageRef else { continue }
            let turn = turns[i]
            var box = page.bounds(for: .mediaBox).applying(turn), crop = page.bounds(for: .cropBox).applying(turn)
            ctx.beginPDFPage([kCGPDFContextMediaBox: Data(bytes: &box, count: MemoryLayout<CGRect>.size),
                              kCGPDFContextCropBox: Data(bytes: &crop, count: MemoryLayout<CGRect>.size)] as CFDictionary)
            ctx.saveGState()
            ctx.concatenate(turn)
            ctx.drawPDFPage(ref)
            ctx.restoreGState()
            for note in page.annotations where note.type != "Link" && note.type != "Popup" && note.shouldDisplay {
                ctx.saveGState()
                ctx.translateBy(x: box.minX, y: box.minY) // `draw` applies the page's rotation itself
                note.draw(with: .mediaBox, in: ctx)
                ctx.restoreGState()
            }
            if needsText[i] {
                let image = try PDFToImagesTool.render(page, dpi: 220)
                let request = VNRecognizeTextRequest()
                request.recognitionLevel = .accurate
                request.usesLanguageCorrection = true
                try VNImageRequestHandler(cgImage: image).perform([request])
                ctx.saveGState()
                ctx.setTextDrawingMode(.invisible)
                for obs in request.results ?? [] {
                    guard let text = obs.topCandidates(1).first?.string else { continue }
                    let r = CGRect(x: box.minX + obs.boundingBox.minX * box.width, y: box.minY + obs.boundingBox.minY * box.height,
                                   width: obs.boundingBox.width * box.width, height: obs.boundingBox.height * box.height)
                    let font = CTFontCreateWithName("Helvetica" as CFString, max(r.height * 0.85, 1), nil)
                    let line = CTLineCreateWithAttributedString(NSAttributedString(string: text, attributes: [.font: font]))
                    let lineWidth = CTLineGetTypographicBounds(line, nil, nil, nil)
                    guard lineWidth > 0 else { continue }
                    ctx.saveGState()
                    ctx.translateBy(x: r.minX, y: r.minY + r.height * 0.15)
                    ctx.scaleBy(x: r.width / lineWidth, y: 1)
                    ctx.textPosition = .zero
                    CTLineDraw(line, ctx)
                    ctx.restoreGState()
                }
                ctx.restoreGState()
            }
            navigation.write(page: i, into: ctx)
            ctx.endPDFPage()
        }
        if let outline = navigation.outline(of: [doc]) { CGPDFContextSetOutline(ctx, outline) }
        ctx.closePDF()
        return out
    }
}

// MARK: - Compress PDF (Ghostscript)

struct CompressPDFTool: View {
    enum Level: String, CaseIterable { case strong = "Smallest (72 dpi images)", balanced = "Balanced (150 dpi)", light = "Light (300 dpi)"
        var setting: String { switch self { case .strong: "/screen"; case .balanced: "/ebook"; case .light: "/printer" } }
    }
    @State var files: [URL]
    @AppStorage("CompressPDFTool.level") private var level: Level = .balanced

    nonisolated static func compress(_ url: URL, level: Level) async throws -> URL {
        guard let gs = Brew.path("gs") else { throw ToolError("Ghostscript isn't installed: brew install ghostscript") }
        let out = OutputPath.beside(url, suffix: " compressed")
        try await Shell.run(gs, ["-sDEVICE=pdfwrite", "-dCompatibilityLevel=1.6", "-dPDFSETTINGS=\(level.setting)",
                                 "-dNOPAUSE", "-dBATCH", "-dQUIET", "-dDetectDuplicateImages=true",
                                 "-sOutputFile=\(out.path.replacingOccurrences(of: "%", with: "%%"))", url.path])
        if FileSize.bytes(out) >= FileSize.bytes(url) {
            try? FileManager.default.removeItem(at: out)
            throw ToolError("Already as small as it gets: compressing made it bigger, so nothing was saved.")
        }
        return out
    }

    var body: some View {
        Requires(tool: "gs", package: "ghostscript") {
            FileBatchView(accepted: [.pdf], actionTitle: "Compress", files: $files) {
                Picker("Level", selection: $level) { ForEach(Level.allCases, id: \.self) { Text($0.rawValue) } }
                    .pickerStyle(.menu)
                Text("Biggest gains on scans and photo-heavy PDFs. Text-only PDFs are usually already small.")
                    .font(.caption).foregroundStyle(.secondary)
            } process: { [level] url in
                try await Self.compress(url, level: level)
            }
        }
    }
}

// MARK: - LibreOffice conversions

enum LibreOffice {
    static let path = "/Applications/LibreOffice.app/Contents/MacOS/soffice"

    static func arguments(_ inputs: [URL], to format: String, outdir: URL) -> [String] {
        // A private profile lets conversions run even while LibreOffice itself is open.
        let profile = FileManager.default.temporaryDirectory.appendingPathComponent("toolshed-lo-profile").absoluteString
        return ["-env:UserInstallation=\(profile)", "--headless", "--norestore",
                "--convert-to", format, "--outdir", outdir.path] + inputs.map(\.path)
    }

    static func convert(_ url: URL, to format: String, ext: String) async throws -> URL {
        let work = FileManager.default.temporaryDirectory.appendingPathComponent("toolshed-lo-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: work, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: work) }
        try await Shell.run(path, arguments([url], to: format, outdir: work), killAfter: 5)
        guard let produced = try FileManager.default.contentsOfDirectory(at: work, includingPropertiesForKeys: nil).first else {
            throw ToolError("LibreOffice couldn't convert this file.")
        }
        let out = OutputPath.beside(url, suffix: "", ext: ext)
        try FileManager.default.moveItem(at: produced, to: out)
        return out
    }
}

/// One run over many files. Starting LibreOffice costs far more than converting a document, so a
/// group of files shares one process. FileBatchView still asks for them one at a time, and each is
/// handed over as soon as LibreOffice has moved on to a later one.
@MainActor
final class LibreOfficeRun {
    private final class Batch {
        let inputs: [URL], work: URL
        /// Nil while LibreOffice runs, then whether it exited cleanly.
        var exitedCleanly: Bool?
        var job: Task<Void, Never>?

        init(inputs: [URL], work: URL) { self.inputs = inputs; self.work = work }

        deinit {
            job?.cancel()
            Task { [job, work] in
                await job?.value
                try? FileManager.default.removeItem(at: work)
            }
        }
    }

    private let inputs: [URL], format: String, ext: String
    private var batch: Batch?

    private init(inputs: [URL], format: String, ext: String) {
        // HTML can come with picture files beside it, so it stays one file per process.
        self.inputs = ext == "html" ? [] : inputs
        self.format = format
        self.ext = ext
    }

    static func converter(for inputs: [URL], to format: String, ext: String) -> (URL) async throws -> URL {
        let run = LibreOfficeRun(inputs: inputs, format: format, ext: ext)
        return { try await run.convert($0) }
    }

    private func convert(_ url: URL) async throws -> URL {
        if batch?.inputs.contains(url) != true { batch = try await start(at: url) }
        if let batch, let produced = try await result(for: url, in: batch) {
            let out = OutputPath.beside(url, suffix: "", ext: ext)
            try FileManager.default.moveItem(at: produced, to: out)
            return out
        }
        // Alone, or the batch didn't deliver it: convert by itself, which also gets its own error.
        return try await LibreOffice.convert(url, to: format, ext: ext)
    }

    /// Fonts embedded in one document stay loaded in LibreOffice and change how later ones render,
    /// so a file only shares a process if it can be checked and has none. Legacy Office files,
    /// iWork files and anything unreadable run alone.
    private static func canShare(_ url: URL) async throws -> Bool {
        let file = url.resolvingSymlinksInPath()
        guard (try? file.resourceValues(forKeys: [.isRegularFileKey]))?.isRegularFile == true,
              let data = try? Data(contentsOf: file, options: .mappedIfSafe) else { return false }
        let ext = url.pathExtension.lowercased()
        func mentions(_ words: [String], in data: Data) -> Bool { words.contains { data.range(of: Data($0.utf8)) != nil } }
        if data.starts(with: Data("PK".utf8)) {
            guard ["docx", "odt", "pptx", "odp", "xlsx", "ods"].contains(ext) else { return false }
            // The parts where Word, PowerPoint and OpenDocument declare embedded fonts.
            let xml = try await Shell.capture("/usr/bin/unzip", ["-p", file.path, "*fontTable*.xml", "*presentation.xml",
                                                                 "*content.xml", "*styles.xml"], allowFailure: true).stdout
            return !xml.isEmpty && !mentions(["embedRegular", "embedBold", "embedItalic", "embeddedFont", "font-face-uri"], in: xml)
        }
        return ["txt", "md", "csv", "rtf", "html"].contains(ext) && !mentions(["\\fontemb", "\\fontfile", "@font-face"], in: data)
    }

    /// Takes files from `url` on while they can share a process and their names differ, because
    /// LibreOffice names each result after its input and they share one output folder.
    private func start(at url: URL) async throws -> Batch? {
        guard let first = inputs.firstIndex(of: url) else { return nil }
        var names = Set<String>(), members: [URL] = []
        for input in inputs[first...].prefix(50) {
            let name = input.deletingPathExtension().lastPathComponent
            guard names.insert(name.precomposedStringWithCanonicalMapping.lowercased()).inserted,
                  try await Self.canShare(input) else { break }
            members.append(input)
        }
        guard members.count > 1 else { return nil }
        let work = FileManager.default.temporaryDirectory.appendingPathComponent("toolshed-lo-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: work, withIntermediateDirectories: true)
        let batch = Batch(inputs: members, work: work)
        let args = LibreOffice.arguments(members, to: format, outdir: work)
        batch.job = Task { [weak batch] in
            let clean = (try? await Shell.run(LibreOffice.path, args, killAfter: 5)) != nil
            batch?.exitedCleanly = clean
        }
        return batch
    }

    /// Waits for one member's result. Nil means it has to be converted by itself, and is only
    /// returned once the batch's process has exited, so two never share the profile.
    private func result(for url: URL, in batch: Batch) async throws -> URL? {
        func output(_ input: URL) -> URL {
            batch.work.appendingPathComponent(input.deletingPathExtension().lastPathComponent + "." + ext)
        }
        func exists(_ input: URL) -> Bool { FileManager.default.fileExists(atPath: output(input).path) }
        let later = batch.inputs.drop { $0 != url }.dropFirst()
        // LibreOffice holds this lock file while it writes a result.
        let lock = batch.work.appendingPathComponent(".~lock." + output(url).lastPathComponent + "#")
        do {
            while true {
                try Task.checkCancellation()
                // Written and unlocked, or a later result on disk: LibreOffice is done with this one.
                if exists(url), !FileManager.default.fileExists(atPath: lock.path) || later.contains(where: exists) {
                    return output(url)
                }
                if let clean = batch.exitedCleanly { return clean && exists(url) ? output(url) : nil }
                try await Task.sleep(for: .milliseconds(50))
            }
        } catch {
            await stop()
            throw error
        }
    }

    /// Returns once the process is gone.
    private func stop() async {
        batch?.job?.cancel()
        await batch?.job?.value
        batch = nil
    }
}

struct OfficeToPDFTool: View {
    enum Kind { case word, powerpoint, excel }
    @State var files: [URL]
    let kind: Kind

    var accepted: [UTType] {
        let exts: [String] = switch kind {
        case .word: ["docx", "doc", "rtf", "odt", "pages"]
        case .powerpoint: ["pptx", "ppt", "odp", "key"]
        case .excel: ["xlsx", "xls", "csv", "ods", "numbers"]
        }
        return exts.compactMap { UTType(filenameExtension: $0) }
    }

    var body: some View {
        Requires(tool: "LibreOffice", package: "--cask libreoffice", path: LibreOffice.path) {
            FileBatchView(accepted: accepted, actionTitle: "Convert to PDF", files: $files,
                          perRun: { LibreOfficeRun.converter(for: $0, to: "pdf", ext: "pdf") })
        }
    }
}

struct ConvertDocumentsTool: View {
    @State var files: [URL]
    @AppStorage("ConvertDocumentsTool.format") private var format = "docx"
    static let accepted = ["docx", "doc", "odt", "rtf", "txt", "html", "pages", "md"].compactMap { UTType(filenameExtension: $0) }

    var body: some View {
        Requires(tool: "LibreOffice", package: "--cask libreoffice", path: LibreOffice.path) {
            FileBatchView(accepted: Self.accepted, actionTitle: "Convert", files: $files) {
                Picker("Convert to", selection: $format) {
                    Text("Word (.docx)").tag("docx"); Text("OpenDocument (.odt)").tag("odt"); Text("Rich Text (.rtf)").tag("rtf")
                    Text("Plain text (.txt)").tag("txt"); Text("Web page (.html)").tag("html"); Text("EPUB").tag("epub")
                }
            } perRun: { [format] inputs in
                let filter = format == "txt" ? "txt:Text (encoded):UTF8" : format
                return LibreOfficeRun.converter(for: inputs, to: filter, ext: format)
            }
        }
    }
}

// MARK: - Web page and Markdown to PDF (WebKit)

@MainActor
final class WebPDFRenderer: NSObject, WKNavigationDelegate {
    private var continuation: CheckedContinuation<Void, Error>?
    private let webView: WKWebView

    override init() {
        webView = WKWebView(frame: CGRect(x: 0, y: 0, width: 816, height: 1056))
        super.init()
        webView.navigationDelegate = self
    }

    func render(url: URL? = nil, html: String? = nil, baseURL: URL? = nil, paginate: Bool) async throws -> (Data, String) {
        try await withCheckedThrowingContinuation { (c: CheckedContinuation<Void, Error>) in
            continuation = c
            if let html { webView.loadHTMLString(html, baseURL: baseURL) }
            else if let url { webView.load(URLRequest(url: url, timeoutInterval: 30)) }
            // Give up if the page never finishes loading.
            Task { @MainActor [weak self] in
                try? await Task.sleep(for: .seconds(45))
                guard let self, let pending = self.continuation else { return }
                self.continuation = nil
                self.webView.stopLoading()
                pending.resume(throwing: ToolError("The page took too long to load."))
            }
        }
        try await Task.sleep(for: .seconds(html == nil ? 1.5 : 0.3))   // let late images and fonts settle
        let data = try await webView.pdf(configuration: WKPDFConfiguration())
        let title = webView.title ?? "Page"
        return (paginate ? Self.paginate(data) : data, title)
    }

    /// Slices one tall PDF page into US Letter-proportioned pages.
    static func paginate(_ data: Data) -> Data {
        guard let doc = PDFDocument(data: data), let page = doc.page(at: 0) else { return data }
        let full = page.bounds(for: .mediaBox)
        let pageHeight = full.width * 11 / 8.5
        let out = PDFDocument()
        var top = full.maxY
        while top > full.minY + 1 {
            guard let copy = page.copy() as? PDFPage else { break }
            let slice = CGRect(x: full.minX, y: max(full.minY, top - pageHeight), width: full.width, height: min(pageHeight, top - full.minY))
            copy.setBounds(slice, for: .mediaBox)
            copy.setBounds(slice, for: .cropBox)
            out.insert(copy, at: out.pageCount)
            top -= pageHeight
        }
        return out.dataRepresentation() ?? data
    }

    nonisolated func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
        Task { @MainActor in continuation?.resume(); continuation = nil }
    }
    nonisolated func webView(_ webView: WKWebView, didFail navigation: WKNavigation!, withError error: Error) {
        Task { @MainActor in continuation?.resume(throwing: error); continuation = nil }
    }
    nonisolated func webView(_ webView: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!, withError error: Error) {
        Task { @MainActor in continuation?.resume(throwing: error); continuation = nil }
    }
}

struct WebPageToPDFTool: View {
    @State private var link = ""
    @AppStorage("WebPageToPDFTool.paginate") private var paginate = true
    @State private var running = false
    @State private var saved: URL?
    @State private var error: String?

    var body: some View {
        ToolLayout {
            if saved != nil {
                PaneStage { SavedResult(url: $saved) }
            } else if running {
                ProgressView("Making the PDF…").frame(maxWidth: .infinity, maxHeight: .infinity)
            } else {
                EmptyStage(title: "Save a Web Page as PDF", symbol: "globe",
                           message: "Type the page's address, then press Save as PDF.")
            }
        } controls: {
            TextField("https://example.com/article", text: $link).textFieldStyle(.roundedBorder)
                .onSubmit { Task { await run() } }
                .accessibilityLabel("Web page address")
            Toggle("Split into Letter-size pages (off = one long page)", isOn: $paginate)
            Text("Pages behind a login won't render, since this browser isn't signed in.")
                .font(.caption).foregroundStyle(.secondary)
            if let error { Text(error).foregroundStyle(.red) }
        } actions: {
            Button("Save as PDF") { Task { await run() } }.buttonStyle(.glassProminent).keyboardShortcut(.return, modifiers: .command)
                .disabled(running || link.isEmpty)
        }
        .onAppear {
            // Only fills the field: a shared link is fetched when you press the button.
            if !Handoff.link.isEmpty { link = Handoff.link; Handoff.link = "" }
        }
    }

    private func run() async {
        guard !running else { return } // Return in the field also lands here
        var text = link.trimmingCharacters(in: .whitespaces)
        if !text.contains("://") { text = "https://" + text }
        guard let url = URL(string: text) else { error = "That isn't a valid link."; return }
        running = true
        defer { running = false }
        let choice = SaveLocation.defaultChoice
        error = nil; saved = nil
        do {
            let (data, title) = try await WebPDFRenderer().render(url: url, paginate: paginate)
            let safe = title.replacingOccurrences(of: "/", with: "-").replacingOccurrences(of: ":", with: " ").prefix(120)
            let out = OutputPath.named(String(safe.isEmpty ? "Web Page" : safe),
                                       in: SaveLocation.folder(for: choice, home: SaveLocation.downloads), ext: "pdf")
            try data.write(to: out)
            saved = out
            SaveUndo.shared.record([out])
        } catch { self.error = error.localizedDescription }
    }
}

struct MarkdownToPDFTool: View {
    @State var files: [URL]
    @AppStorage("MarkdownToPDFTool.style") private var style = "Clean"

    static func make(_ url: URL, style: String) async throws -> URL {
        let markdown = try String(contentsOf: url, encoding: .utf8)
        let html = Markdown.html(markdown, title: url.deletingPathExtension().lastPathComponent, style: style)
        let (data, _) = try await WebPDFRenderer().render(html: html, baseURL: url.deletingLastPathComponent(), paginate: true)
        let out = OutputPath.beside(url, suffix: "", ext: "pdf")
        try data.write(to: out)
        return out
    }

    var body: some View {
        FileBatchView(accepted: ["md", "markdown"].compactMap { UTType(filenameExtension: $0) } + [.plainText],
                      actionTitle: "Make PDF", files: $files) {
            Picker("Style", selection: $style) { Text("Clean").tag("Clean"); Text("Serif").tag("Serif"); Text("GitHub").tag("GitHub") }
                .pickerStyle(.segmented)
        } process: { [style] url in
            try await Self.make(url, style: style)
        }
    }
}

/// Small Markdown → HTML converter: headings, lists, quotes, code, tables, links, images, emphasis.
enum Markdown {
    static func html(_ md: String, title: String, style: String) -> String {
        var out: [String] = [], paragraph: [String] = [], list: String? = nil, inCode = false, code: [String] = []
        var table: [[String]] = []
        func flushParagraph() { if !paragraph.isEmpty { out.append("<p>\(inline(paragraph.joined(separator: " ")))</p>"); paragraph = [] } }
        func closeList() { if let l = list { out.append("</\(l)>"); list = nil } }
        func cells(_ line: String) -> [String] {
            line.trimmingCharacters(in: .whitespaces).trimmingCharacters(in: CharacterSet(charactersIn: "|"))
                .split(separator: "|", omittingEmptySubsequences: false).map { $0.trimmingCharacters(in: .whitespaces) }
        }
        func flushTable() {
            guard !table.isEmpty else { return }
            var h = "<table><thead><tr>" + table[0].map { "<th>\(inline($0))</th>" }.joined() + "</tr></thead><tbody>"
            // The second row is only a separator if it looks like one (|---|:--:|).
            let separated = table.count > 1 && table[1].allSatisfy { $0.contains("-") && $0.allSatisfy { "-: ".contains($0) } }
            for row in table.dropFirst(separated ? 2 : 1) { h += "<tr>" + row.map { "<td>\(inline($0))</td>" }.joined() + "</tr>" }
            out.append(h + "</tbody></table>"); table = []
        }

        for raw in md.components(separatedBy: .newlines) {
            let line = raw.trimmingCharacters(in: .whitespaces)
            if line.hasPrefix("```") {
                if inCode { out.append("<pre><code>\(escape(code.joined(separator: "\n")))</code></pre>"); code = []; inCode = false }
                else { flushParagraph(); closeList(); flushTable(); inCode = true }
                continue
            }
            if inCode { code.append(raw); continue }
            if line.hasPrefix("|") { flushParagraph(); closeList(); table.append(cells(line)); continue } else { flushTable() }
            if line.isEmpty { flushParagraph(); closeList(); continue }
            if let m = line.firstMatch(of: #/^(#{1,6})\s+(.*)$/#) {
                flushParagraph(); closeList()
                out.append("<h\(m.1.count)>\(inline(String(m.2)))</h\(m.1.count)>"); continue
            }
            if line.allSatisfy({ "-*_".contains($0) }) && line.count >= 3 { flushParagraph(); closeList(); out.append("<hr>"); continue }
            if line.hasPrefix(">") { flushParagraph(); closeList(); out.append("<blockquote>\(inline(String(line.dropFirst()).trimmingCharacters(in: .whitespaces)))</blockquote>"); continue }
            if let m = line.firstMatch(of: #/^[-*+]\s+(\[[ xX]\]\s+)?(.*)$/#) {
                flushParagraph()
                if list != "ul" { closeList(); out.append("<ul>"); list = "ul" }
                let box = m.1.map { $0.lowercased().contains("x") ? "☑ " : "☐ " } ?? ""
                out.append("<li>\(box)\(inline(String(m.2)))</li>"); continue
            }
            if let m = line.firstMatch(of: #/^\d+[.)]\s+(.*)$/#) {
                flushParagraph()
                if list != "ol" { closeList(); out.append("<ol>"); list = "ol" }
                out.append("<li>\(inline(String(m.1)))</li>"); continue
            }
            paragraph.append(line)
        }
        if inCode { out.append("<pre><code>\(escape(code.joined(separator: "\n")))</code></pre>") }
        flushParagraph(); closeList(); flushTable()

        let font = switch style {
        case "Serif": "font-family: 'New York', Georgia, serif; font-size: 12pt;"
        case "GitHub": "font-family: -apple-system, 'Helvetica Neue', sans-serif; font-size: 11pt;"
        default: "font-family: -apple-system, 'SF Pro Text', sans-serif; font-size: 11.5pt;"
        }
        return """
        <!doctype html><html><head><meta charset="utf-8"><title>\(escape(title))</title><style>
        body { \(font) line-height: 1.55; color: #1d1d1f; margin: 54px 64px; }
        h1, h2, h3 { line-height: 1.25; margin: 1.4em 0 0.5em; } h1 { font-size: 1.9em; } h2 { font-size: 1.45em; }
        \(style == "GitHub" ? "h1, h2 { border-bottom: 1px solid #ddd; padding-bottom: .3em; }" : "")
        code { font-family: 'SF Mono', Menlo, monospace; font-size: 0.9em; background: #f2f2f5; padding: 1px 4px; border-radius: 4px; }
        pre { background: #f5f5f7; padding: 12px 14px; border-radius: 8px; overflow-wrap: anywhere; white-space: pre-wrap; }
        pre code { background: none; padding: 0; }
        blockquote { border-left: 3px solid #c7c7cc; margin: 0; padding: 2px 14px; color: #555; }
        table { border-collapse: collapse; margin: 1em 0; } th, td { border: 1px solid #d2d2d7; padding: 6px 10px; } th { background: #f5f5f7; }
        img { max-width: 100%; } a { color: #0066cc; } hr { border: none; border-top: 1px solid #d2d2d7; margin: 2em 0; }
        </style></head><body>
        \(out.joined(separator: "\n"))
        </body></html>
        """
    }

    static func escape(_ s: String) -> String {
        s.replacingOccurrences(of: "&", with: "&amp;").replacingOccurrences(of: "<", with: "&lt;").replacingOccurrences(of: ">", with: "&gt;")
    }

    static func inline(_ text: String) -> String {
        var s = escape(text)
        // Code, images and link addresses are set aside first, so the emphasis rules can't rewrite them.
        var kept: [String] = []
        func keep(_ pattern: String, _ replacement: (_ group: (Int) -> String) -> String) {
            guard let regex = try? NSRegularExpression(pattern: pattern) else { return }
            for match in regex.matches(in: s, range: NSRange(s.startIndex..., in: s)).reversed() {
                guard let whole = Range(match.range, in: s) else { continue }
                s.replaceSubrange(whole, with: replacement { n in Range(match.range(at: n), in: s).map { String(s[$0]) } ?? "" })
            }
        }
        func hold(_ html: String) -> String { kept.append(html); return "\u{1}\(kept.count - 1)\u{1}" }
        keep(#"`([^`]+)`"#) { hold("<code>\($0(1))</code>") }
        keep(#"!\[([^\]]*)\]\(([^)\s]+)\)"#) { hold("<img alt=\"\($0(1))\" src=\"\($0(2))\">") }
        keep(#"\[([^\]]+)\]\(([^)\s]+)\)"#) { "<a href=\"\(hold($0(2)))\">\($0(1))</a>" }
        let rules: [(String, String)] = [
            (#"\*\*([^*]+)\*\*"#, "<strong>$1</strong>"), (#"__([^_]+)__"#, "<strong>$1</strong>"),
            (#"(?<![*\w])\*([^*]+)\*(?!\w)"#, "<em>$1</em>"), (#"(?<![_\w])_([^_]+)_(?!\w)"#, "<em>$1</em>"),
            (#"~~([^~]+)~~"#, "<del>$1</del>"),
        ]
        for (pattern, template) in rules {
            s = s.replacingOccurrences(of: pattern, with: template, options: .regularExpression)
        }
        // Newest first: an image or link can hold code set aside before it.
        for (n, html) in kept.enumerated().reversed() { s = s.replacingOccurrences(of: "\u{1}\(n)\u{1}", with: html) }
        return s
    }
}

// MARK: - Scan document (Continuity Camera from an iPhone or iPad)

final class ScanReceiverView: NSView, NSServicesMenuRequestor {
    var onImages: (([NSImage]) -> Void)?

    override var acceptsFirstResponder: Bool { true }

    override func validRequestor(forSendType sendType: NSPasteboard.PasteboardType?, returnType: NSPasteboard.PasteboardType?) -> Any? {
        if let returnType, NSImage.imageTypes.contains(returnType.rawValue) || returnType == .pdf { return self }
        return super.validRequestor(forSendType: sendType, returnType: returnType)
    }

    func readSelection(from pasteboard: NSPasteboard) -> Bool {
        if let data = pasteboard.data(forType: .pdf), let doc = PDFDocument(data: data) {
            let images = (0..<doc.pageCount).compactMap { doc.page(at: $0) }.compactMap { page -> NSImage? in
                (try? PDFToImagesTool.render(page, dpi: 200)).map { NSImage(cgImage: $0, size: .zero) }
            }
            onImages?(images); return !images.isEmpty
        }
        let images = (pasteboard.readObjects(forClasses: [NSImage.self]) as? [NSImage]) ?? []
        onImages?(images)
        return !images.isEmpty
    }

    func showImportMenu() {
        window?.makeFirstResponder(self)
        let menu = NSMenu()
        let item = NSMenuItem(title: "Import from iPhone or iPad", action: nil, keyEquivalent: "")
        item.identifier = NSMenuItem.importFromDeviceIdentifier
        menu.addItem(item)
        menu.popUp(positioning: nil, at: CGPoint(x: 0, y: bounds.height), in: self)
    }
}

struct ScanReceiver: NSViewRepresentable {
    let receiver: ScanReceiverView
    func makeNSView(context: Context) -> ScanReceiverView { receiver }
    func updateNSView(_ nsView: ScanReceiverView, context: Context) {}
}

struct ScanDocumentTool: View {
    @State private var receiver = ScanReceiverView()
    @State private var pages: [NSImage] = []
    @State private var saved: URL?

    var body: some View {
        ToolLayout {
            if pages.isEmpty && saved == nil {
                EmptyStage(title: "Scan With Your iPhone or iPad", symbol: "iphone.gen3.radiowaves.left.and.right",
                           message: "Click Scan, choose Scan Documents under your device, then photograph the pages on your phone. Needs the same Apple Account, Wi-Fi and Bluetooth on both.")
            } else {
                ScrollView {
                    VStack(spacing: 12) {
                        SavedResult(url: $saved)
                        LazyVGrid(columns: [GridItem(.adaptive(minimum: 140), spacing: 12)], spacing: 12) {
                            ForEach(Array(pages.enumerated()), id: \.offset) { i, img in
                                Image(nsImage: img).resizable().scaledToFit().frame(height: 180).clipShape(.rect(cornerRadius: 8))
                                    .accessibilityLabel("Page \(i + 1)")
                            }
                        }
                    }
                    .padding(16)
                }
            }
        } controls: {
            if !pages.isEmpty {
                Text("\(pages.count) page\(pages.count == 1 ? "" : "s")").font(.headline)
                Button("Clear Pages") { pages = []; saved = nil }
            }
        } actions: {
            // The import menu opens from this view, which has to be in the window.
            Button("Scan…") { receiver.showImportMenu() }.buttonStyle(.glassProminent).keyboardShortcut(.return, modifiers: .command)
                .background { ScanReceiver(receiver: receiver).frame(width: 1, height: 1) }
            if !pages.isEmpty {
                Button("Save Searchable PDF") { save(searchable: true) }
                Button("Save PDF") { save(searchable: false) }
            }
        }
        .onAppear { receiver.onImages = { pages += $0 } }
    }

    private func save(searchable: Bool) {
        Task {
            let documents = FileManager.default.urls(for: .documentDirectory, in: .userDomainMask)[0]
            let choice = SaveLocation.defaultChoice
            write(searchable: searchable, in: SaveLocation.folder(for: choice, home: documents))
        }
    }

    private func write(searchable: Bool, in dir: URL) {
        let doc = PDFDocument()
        for img in pages { if let p = PDFPage(image: img) { doc.insert(p, at: doc.pageCount) } }
        let name = "Scan \(Date.now.formatted(.iso8601.year().month().day()))"
        let out = OutputPath.named(name, in: dir, ext: "pdf")
        guard doc.write(to: out) else { return }
        if searchable, let ocr = try? OCRPDFTool.makeSearchable(out) {
            try? FileManager.default.removeItem(at: out)
            try? FileManager.default.moveItem(at: ocr, to: out)
        }
        saved = out
        SaveUndo.shared.record([out])
    }
}

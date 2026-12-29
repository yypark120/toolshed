import SwiftUI
import PDFKit
import UniformTypeIdentifiers

enum PDFFile {
    static func open(_ url: URL, password: String? = nil) throws -> PDFDocument {
        guard let doc = PDFDocument(url: url) else { throw ToolError("Can't open this PDF.") }
        if doc.isLocked {
            guard let password, doc.unlock(withPassword: password) else {
                throw ToolError(password == nil ? "This PDF is password-protected." : "Wrong password.")
            }
        }
        return doc
    }

    /// Writes these pages, in this order, as a new PDF (split, extract, delete, merge, reorder, unlock), with
    /// the bookmarks of the documents they came from. Pages with links inside the document are redrawn (see
    /// `PDFNavigation`); otherwise PDFKit copies them as they are.
    static func write(_ pages: [PDFPage], turning: [Int]? = nil, of docs: [PDFDocument], to url: URL) throws {
        let rotations = pages.indices.map { (pages[$0].rotation + (turning?[$0] ?? 0)) % 360 }
        // A link without a web address goes to a page. Don't look at where: PDFKit then saves it broken.
        let linked = pages.contains { $0.annotations.contains { $0.type == "Link" && $0.url == nil } }
        let attributes = docs.count == 1 ? docs[0].documentAttributes : nil
        if linked {
            try PageOverlay.write(pages, rotations: rotations, outlines: docs, attributes: attributes, to: url)
            return
        }
        let out = PDFDocument()
        for (page, rotation) in zip(pages, rotations) {
            guard let copy = page.copy() as? PDFPage else { continue }
            copy.rotation = rotation
            out.insert(copy, at: out.pageCount)
        }
        out.outlineRoot = PDFNavigation(pages: pages).outlineRoot(of: docs, in: out)
        if let attributes { out.documentAttributes = attributes }
        try save(out, to: url)
    }

    static func save(_ doc: PDFDocument, to url: URL, options: [PDFDocumentWriteOption: Any] = [:]) throws {
        guard doc.write(to: url, withOptions: options) else { throw ToolError("Couldn't save the PDF.") }
    }

    /// "1-3, 5, 8-" → zero-based indices (1-based in the UI, as people count pages).
    static func parseRanges(_ text: String, pageCount: Int) throws -> [Int] {
        var result: [Int] = []
        for part in text.split(separator: ",").map({ $0.trimmingCharacters(in: .whitespaces) }) where !part.isEmpty {
            let bounds = part.split(separator: "-", omittingEmptySubsequences: false).map { $0.trimmingCharacters(in: .whitespaces) }
            guard bounds.count <= 2 else { throw ToolError("Can't read “\(part)”.") }
            let lo = bounds[0].isEmpty ? 1 : Int(bounds[0])
            let hi = bounds.count == 1 ? lo : (bounds[1].isEmpty ? pageCount : Int(bounds[1]))
            guard let lo, let hi, lo >= 1, hi <= pageCount, lo <= hi else {
                throw ToolError("“\(part)” is outside pages 1–\(pageCount).")
            }
            result += (lo...hi).map { $0 - 1 }
        }
        guard !result.isEmpty else { throw ToolError("Enter pages, e.g. 1-3, 5") }
        return result
    }
}

/// The links and bookmarks of a set of pages about to be written, redrawn with CoreGraphics: PDFKit saves a
/// broken target for any in-document link it has had to read or create. Links to pages that aren't written are
/// left out. Reading targets here spoils the source document for saving with PDFKit, so don't save it after.
struct PDFNavigation {
    private let pages: [PDFPage]
    private let turns: [CGAffineTransform]
    private var targets: [[(name: String, point: CGPoint)]]
    private var links: [[(rect: CGRect, name: String?, url: URL?)]]

    /// - turns: page space → the space each page is written in.
    /// - keep: whether to carry a link, given its page, its rectangle there and its web address.
    init(pages: [PDFPage], turns: [CGAffineTransform]? = nil, keep: (Int, CGRect, URL?) -> Bool = { _, _, _ in true }) {
        self.pages = pages
        self.turns = turns ?? pages.map { _ in .identity }
        targets = pages.map { _ in [] }
        links = pages.map { _ in [] }
        for (i, page) in pages.enumerated() {
            for (n, note) in page.annotations.enumerated() where note.type == "Link" {
                let rect = note.bounds.applying(self.turns[i])
                if let address = note.url {
                    if keep(i, note.bounds, address) { links[i].append((rect, nil, address)) }
                } else if let destination = (note.action as? PDFActionGoTo)?.destination ?? note.destination,
                          let j = index(of: destination.page), keep(i, note.bounds, nil) {
                    let name = "link-\(i)-\(n)"
                    targets[j].append((name, point(destination, on: pages[j]).applying(self.turns[j])))
                    links[i].append((rect, name, nil))
                }
            }
        }
    }

    private func index(of target: PDFPage?) -> Int? {
        guard let target, let doc = target.document else { return nil }
        let number = doc.index(for: target)
        return pages.firstIndex { $0.document === doc && doc.index(for: $0) == number }
    }

    private func point(_ destination: PDFDestination, on page: PDFPage) -> CGPoint {
        let box = page.bounds(for: .mediaBox)
        var point = destination.point
        if point.x == kPDFDestinationUnspecifiedValue { point.x = box.minX }
        if point.y == kPDFDestinationUnspecifiedValue { point.y = box.maxY }
        return point
    }

    /// Call between `beginPDFPage` and `endPDFPage` for written page `i`.
    func write(page i: Int, into ctx: CGContext) {
        for target in targets[i] { ctx.addDestination(target.name as CFString, at: target.point) }
        for link in links[i] {
            if let name = link.name { ctx.setDestination(name as CFString, for: link.rect) }
            else if let address = link.url { ctx.setURL(address as CFURL, for: link.rect) }
        }
    }

    /// A bookmark, keeping only what still leads somewhere (children of a dropped one move up).
    private struct Mark { let title: String; var page: Int?; var destination: PDFDestination?; var url: URL?; var children: [Mark] }

    private func marks(under item: PDFOutline) -> [Mark] {
        (0..<item.numberOfChildren).compactMap { item.child(at: $0) }.flatMap { child -> [Mark] in
            let destination = child.destination ?? (child.action as? PDFActionGoTo)?.destination
            var mark = Mark(title: child.label ?? "", page: index(of: destination?.page), destination: destination,
                            url: (child.action as? PDFActionURL)?.url, children: marks(under: child))
            if mark.page == nil, mark.url == nil, destination != nil {
                if mark.children.isEmpty { return [] }
                mark.page = mark.children.first?.page
            }
            return [mark]
        }
    }

    private func marks(of docs: [PDFDocument]) -> [Mark] {
        docs.flatMap { $0.outlineRoot.map { marks(under: $0) } ?? [] }
    }

    /// For `CGPDFContextSetOutline`, once every page is written.
    func outline(of docs: [PDFDocument]) -> CFDictionary? {
        func entry(_ mark: Mark) -> [CFString: Any] {
            var result: [CFString: Any] = [kCGPDFOutlineTitle: mark.title]
            if let page = mark.page { result[kCGPDFOutlineDestination] = page + 1 }
            else if let url = mark.url { result[kCGPDFOutlineDestination] = url }
            if !mark.children.isEmpty { result[kCGPDFOutlineChildren] = mark.children.map(entry) }
            return result
        }
        let children = marks(of: docs).map(entry)
        return children.isEmpty ? nil : [kCGPDFOutlineChildren: children] as CFDictionary
    }

    /// The same bookmarks for a document PDFKit is building from copies of these pages.
    func outlineRoot(of docs: [PDFDocument], in out: PDFDocument) -> PDFOutline? {
        func item(_ mark: Mark) -> PDFOutline {
            let result = PDFOutline()
            result.label = mark.title
            if let i = mark.page, let page = out.page(at: i) {
                let at = mark.destination.map { point($0, on: pages[i]) } ?? CGPoint(x: 0, y: page.bounds(for: .mediaBox).maxY)
                result.destination = PDFDestination(page: page, at: at)
            } else if let url = mark.url { result.action = PDFActionURL(url: url) }
            for (n, child) in mark.children.enumerated() { result.insertChild(item(child), at: n) }
            return result
        }
        let top = marks(of: docs)
        guard !top.isEmpty else { return nil }
        let root = PDFOutline()
        for (n, mark) in top.enumerated() { root.insertChild(item(mark), at: n) }
        return root
    }
}

struct MergePDFsTool: View {
    @State var files: [URL]

    var body: some View {
        FileBatchView(accepted: [.pdf], mode: .combine, actionTitle: "Merge", files: $files, combine: { urls in
            try await offMain { try Self.merge(urls) }
        })
    }

    nonisolated static func merge(_ urls: [URL]) throws -> URL {
        let docs = try urls.map { try PDFFile.open($0) }
        let pages = docs.flatMap { doc in (0..<doc.pageCount).compactMap { doc.page(at: $0) } }
        let out = OutputPath.named("Merged", in: urls[0].deletingLastPathComponent(), ext: "pdf")
        try PDFFile.write(pages, of: docs, to: out)
        return out
    }
}

struct ImagesToPDFTool: View {
    @State var files: [URL]

    var body: some View {
        FileBatchView(accepted: [.image], mode: .combine, actionTitle: "Make PDF", files: $files, combine: { urls in
            // Not `offMain`: its detached task never sees Cancel, so pass that on by hand.
            let job = Task.detached(priority: .userInitiated) { try Self.make(urls) }
            return try await withTaskCancellationHandler { try await job.value } onCancel: { job.cancel() }
        })
    }

    nonisolated static func make(_ urls: [URL]) throws -> URL {
        let doc = PDFDocument()
        for url in urls {
            try Task.checkCancellation()
            let cg = try ImageFile.load(url)
            let image = NSImage(cgImage: cg, size: CGSize(width: cg.width, height: cg.height))
            guard let page = PDFPage(image: image) else { throw ToolError("Couldn't add \(url.lastPathComponent).") }
            doc.insert(page, at: doc.pageCount)
        }
        try Task.checkCancellation()
        let name = urls.count == 1 ? urls[0].deletingPathExtension().lastPathComponent : "Images"
        let out = OutputPath.named(name, in: urls[0].deletingLastPathComponent(), ext: "pdf")
        try PDFFile.save(doc, to: out)
        return out
    }
}

struct PDFToImagesTool: View {
    @State var files: [URL]
    @AppStorage("PDFToImagesTool.format") private var format: ImageFormat = .png
    @AppStorage("PDFToImagesTool.dpi") private var dpi = 150.0

    static func export(_ url: URL, format: ImageFormat, dpi: Double) async throws -> URL {
        try await offMain {
            let doc = try PDFFile.open(url)
            let folder = try OutputPath.folder(beside: url, suffix: " pages")
            let base = url.deletingPathExtension().lastPathComponent
            for i in 0..<doc.pageCount {
                guard let page = doc.page(at: i) else { continue }
                let image = try Self.render(page, dpi: dpi)
                let out = folder.appendingPathComponent("\(base) \(i + 1)")
                    .appendingPathExtension(format.type.preferredFilenameExtension ?? "png")
                try ImageFile.write(image, to: out, type: format.type, quality: 0.9)
            }
            return folder
        }
    }

    var body: some View {
        FileBatchView(accepted: [.pdf], actionTitle: "Export Pages", files: $files) {
            Picker("Format", selection: $format) {
                Text("PNG").tag(ImageFormat.png); Text("JPEG").tag(ImageFormat.jpeg)
            }.pickerStyle(.segmented)
            Slider(value: $dpi, in: 72...300, step: 1) { Text("\(Int(dpi)) DPI") }
        } process: { [format, dpi] url in
            try await Self.export(url, format: format, dpi: dpi)
        }
    }

    nonisolated static func render(_ page: PDFPage, dpi: Double) throws -> CGImage {
        let bounds = page.bounds(for: .mediaBox)
        let scale = dpi / 72
        // `draw` turns the page by its rotation, so a sideways page needs a sideways canvas.
        let turned = page.rotation % 180 != 0
        let w = Int((turned ? bounds.height : bounds.width) * scale), h = Int((turned ? bounds.width : bounds.height) * scale)
        guard let ctx = CGContext(data: nil, width: w, height: h, bitsPerComponent: 8, bytesPerRow: 0,
                                  space: CGColorSpace(name: CGColorSpace.sRGB)!,
                                  bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue) else { throw ToolError("Out of memory.") }
        ctx.setFillColor(.white)
        ctx.fill(CGRect(x: 0, y: 0, width: w, height: h))
        ctx.scaleBy(x: scale, y: scale)
        page.draw(with: .mediaBox, to: ctx)
        guard let image = ctx.makeImage() else { throw ToolError("Couldn't render page.") }
        return image
    }
}

struct SplitPDFTool: View {
    @State var files: [URL]
    @AppStorage("SplitPDFTool.every") private var every = 1

    nonisolated static func split(_ url: URL, every: Int) throws -> URL {
        let doc = try PDFFile.open(url)
        let folder = try OutputPath.folder(beside: url, suffix: " split")
        let base = url.deletingPathExtension().lastPathComponent
        do {
            for (n, start) in stride(from: 0, to: doc.pageCount, by: every).enumerated() {
                let part = (start..<min(start + every, doc.pageCount)).compactMap { doc.page(at: $0) }
                try PDFFile.write(part, of: [doc], to: folder.appendingPathComponent("\(base) part \(n + 1).pdf"))
            }
        } catch {
            try? FileManager.default.removeItem(at: folder) // ours, made above: don't leave half a split
            throw error
        }
        return folder
    }

    var body: some View {
        FileBatchView(accepted: [.pdf], actionTitle: "Split", files: $files) {
            Stepper("A new file every \(every) page\(every == 1 ? "" : "s")", value: $every, in: 1...500)
        } process: { [every] url in
            try await offMain {
                try Self.split(url, every: every)
            }
        }
    }
}

struct PageRangeTool: View {
    enum Mode { case delete, extract }
    @State var files: [URL]
    let mode: Mode
    @State private var ranges = ""

    nonisolated static func pages(_ url: URL, ranges: String, mode: Mode) throws -> URL {
        let doc = try PDFFile.open(url)
        let picked = try PDFFile.parseRanges(ranges, pageCount: doc.pageCount)
        let keep = mode == .extract ? picked : (0..<doc.pageCount).filter { !Set(picked).contains($0) }
        guard !keep.isEmpty else { throw ToolError("That would leave no pages.") }
        let out = OutputPath.beside(url, suffix: mode == .extract ? " extract" : " edited")
        try PDFFile.write(keep.compactMap { doc.page(at: $0) }, of: [doc], to: out)
        return out
    }

    var body: some View {
        FileBatchView(accepted: [.pdf], actionTitle: mode == .delete ? "Delete Pages" : "Extract Pages",
                      allowsMultiple: false, files: $files) {
            TextField(mode == .delete ? "Pages to delete, e.g. 1, 4-6" : "Pages to keep, e.g. 2-5, 9",
                      text: $ranges)
                .textFieldStyle(.roundedBorder)
            if let url = files.first, let count = PDFDocument(url: url)?.pageCount {
                Text("This PDF has \(count) pages.").font(.caption).foregroundStyle(.secondary)
            }
        } process: { [ranges, mode] url in
            try await offMain {
                try Self.pages(url, ranges: ranges, mode: mode)
            }
        }
    }
}

struct PDFPasswordTool: View {
    enum Mode { case add, remove }
    @State var files: [URL]
    let mode: Mode
    @State private var password = ""
    @State private var confirm = ""

    var body: some View {
        FileBatchView(accepted: [.pdf], actionTitle: mode == .add ? "Protect" : "Remove Password", files: $files) {
            SecureField(mode == .add ? "New password" : "Current password", text: $password)
                .textFieldStyle(.roundedBorder)
            if mode == .add {
                SecureField("Confirm password", text: $confirm).textFieldStyle(.roundedBorder)
                if !confirm.isEmpty && confirm != password {
                    Text("Passwords don't match.").font(.caption).foregroundStyle(.red)
                }
            } else {
                Text("You need to know the password. This removes it; it can't crack it.")
                    .font(.caption).foregroundStyle(.secondary)
            }
        } process: { [password, confirm, mode] url in
            try await offMain {
                switch mode {
                case .add:
                    guard !password.isEmpty, password == confirm else { throw ToolError("Enter matching passwords.") }
                    let doc = try PDFFile.open(url)
                    let out = OutputPath.beside(url, suffix: " protected")
                    try PDFFile.save(doc, to: out, options: [.userPasswordOption: password, .ownerPasswordOption: password])
                    return out
                case .remove:
                    let doc = try PDFFile.open(url, password: password)
                    let out = OutputPath.beside(url, suffix: " unlocked")
                    try PDFFile.write((0..<doc.pageCount).compactMap { doc.page(at: $0) }, of: [doc], to: out)
                    return out
                }
            }
        }
    }
}

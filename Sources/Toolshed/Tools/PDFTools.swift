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

    static func copy(pages indices: [Int], of doc: PDFDocument, into target: PDFDocument = PDFDocument()) -> PDFDocument {
        for i in indices {
            if let page = doc.page(at: i)?.copy() as? PDFPage { target.insert(page, at: target.pageCount) }
        }
        return target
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

struct MergePDFsTool: View {
    @State var files: [URL]

    var body: some View {
        FileBatchView(accepted: [.pdf], mode: .combine, actionTitle: "Merge", files: $files, combine: { urls in
            try await offMain {
                let merged = PDFDocument()
                for url in urls {
                    let doc = try PDFFile.open(url)
                    _ = PDFFile.copy(pages: Array(0..<doc.pageCount), of: doc, into: merged)
                }
                let out = OutputPath.named("Merged", in: urls[0].deletingLastPathComponent(), ext: "pdf")
                try PDFFile.save(merged, to: out)
                return out
            }
        })
    }
}

struct ImagesToPDFTool: View {
    @State var files: [URL]

    var body: some View {
        FileBatchView(accepted: [.image], mode: .combine, actionTitle: "Make PDF", files: $files, combine: { urls in
            // Not `offMain`: its detached task never sees Cancel, so pass that on by hand.
            let job = Task.detached(priority: .userInitiated) {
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
            return try await withTaskCancellationHandler { try await job.value } onCancel: { job.cancel() }
        })
    }
}

struct PDFToImagesTool: View {
    @State var files: [URL]
    @AppStorage("PDFToImagesTool.format") private var format: ImageFormat = .png
    @AppStorage("PDFToImagesTool.dpi") private var dpi = 150.0

    var body: some View {
        FileBatchView(accepted: [.pdf], actionTitle: "Export Pages", files: $files) {
            Picker("Format", selection: $format) {
                Text("PNG").tag(ImageFormat.png); Text("JPEG").tag(ImageFormat.jpeg)
            }.pickerStyle(.segmented)
            Slider(value: $dpi, in: 72...300, step: 1) { Text("\(Int(dpi)) DPI") }
        } process: { [format, dpi] url in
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

    var body: some View {
        FileBatchView(accepted: [.pdf], actionTitle: "Split", files: $files) {
            Stepper("A new file every \(every) page\(every == 1 ? "" : "s")", value: $every, in: 1...500)
        } process: { [every] url in
            try await offMain {
                let doc = try PDFFile.open(url)
                let folder = try OutputPath.folder(beside: url, suffix: " split")
                let base = url.deletingPathExtension().lastPathComponent
                for (n, start) in stride(from: 0, to: doc.pageCount, by: every).enumerated() {
                    let part = PDFFile.copy(pages: Array(start..<min(start + every, doc.pageCount)), of: doc)
                    try PDFFile.save(part, to: folder.appendingPathComponent("\(base) part \(n + 1).pdf"))
                }
                return folder
            }
        }
    }
}

struct PageRangeTool: View {
    enum Mode { case delete, extract }
    @State var files: [URL]
    let mode: Mode
    @State private var ranges = ""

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
                let doc = try PDFFile.open(url)
                let picked = try PDFFile.parseRanges(ranges, pageCount: doc.pageCount)
                let keep = mode == .extract ? picked : (0..<doc.pageCount).filter { !Set(picked).contains($0) }
                guard !keep.isEmpty else { throw ToolError("That would leave no pages.") }
                let out = OutputPath.beside(url, suffix: mode == .extract ? " extract" : " edited")
                try PDFFile.save(PDFFile.copy(pages: keep, of: doc), to: out)
                return out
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
                    let plain = PDFFile.copy(pages: Array(0..<doc.pageCount), of: doc)
                    let out = OutputPath.beside(url, suffix: " unlocked")
                    try PDFFile.save(plain, to: out)
                    return out
                }
            }
        }
    }
}

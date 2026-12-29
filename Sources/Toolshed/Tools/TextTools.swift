import SwiftUI
import PDFKit
import UniformTypeIdentifiers
import Vision

// MARK: - Extract text (OCR)

struct ExtractTextTool: View {
    @State var files: [URL]
    @State private var text = ""
    @State private var running = false
    @State private var error: String?

    var body: some View {
        VStack(spacing: 16) {
            GlassPanel {
                HStack {
                    Image(systemName: "text.viewfinder").font(.title).foregroundStyle(.secondary)
                    Text(files.isEmpty ? "Drop images or a PDF here" : files.map(\.lastPathComponent).joined(separator: ", "))
                        .font(.headline).lineLimit(1).truncationMode(.middle)
                    Spacer()
                    if running { ProgressView().controlSize(.small) }
                    Button("Choose…") {
                        let panel = NSOpenPanel()
                        panel.allowsMultipleSelection = true
                        panel.allowedContentTypes = [.image, .pdf]
                        if panel.runModal() == .OK { files = panel.urls }
                    }.buttonStyle(.bordered)
                }
                .padding(.vertical, 8)
            }
            .dropDestination(for: URL.self) { urls, _ in
                // Only images and PDFs can be read.
                let readable = urls.filter { url in
                    guard let t = try? url.resourceValues(forKeys: [.contentTypeKey]).contentType else { return false }
                    return t.conforms(to: .image) || t.conforms(to: .pdf)
                }
                if !readable.isEmpty { files = readable }
                return !readable.isEmpty
            }

            if files.count == 1, let url = files.first { GlassPanel(title: "Preview") { MediaPreview(url: url, height: 260) } }
            if let error { Text(error).foregroundStyle(.red) }
            GlassPanel {
                HStack {
                    Text("Text").font(.headline)
                    Spacer()
                    CopyButton(text: text).disabled(text.isEmpty)
                }
                CodeEditor(text: $text).frame(minHeight: 260)
            }
        }
        .task(id: files) {
            guard !files.isEmpty else { return }
            running = true
            do {
                var parts: [String] = []
                for url in files { parts.append(try await OCR.text(in: url)) }
                // Newer files replaced these while they were being read.
                guard !Task.isCancelled else { return }
                text = parts.joined(separator: "\n\n")
                error = nil
            } catch {
                guard !Task.isCancelled else { return }
                self.error = error.localizedDescription
            }
            running = false
        }
    }
}

enum OCR {
    static func text(in url: URL) async throws -> String {
        let type = try? url.resourceValues(forKeys: [.contentTypeKey]).contentType
        if type?.conforms(to: .pdf) == true {
            return try await offMain {
                let doc = try PDFFile.open(url)
                var pages: [String] = []
                for i in 0..<doc.pageCount {
                    guard let page = doc.page(at: i) else { continue }
                    // Use the PDF's own text when it has any; OCR only scanned pages.
                    if let s = page.string, s.trimmingCharacters(in: .whitespacesAndNewlines).count > 20 {
                        pages.append(s)
                    } else {
                        pages.append(try recognize(try PDFToImagesTool.render(page, dpi: 200)))
                    }
                }
                return pages.joined(separator: "\n\n")
            }
        }
        return try await offMain { try recognize(try ImageFile.load(url)) }
    }

    static func recognize(_ image: CGImage) throws -> String {
        let request = VNRecognizeTextRequest()
        request.recognitionLevel = .accurate
        request.usesLanguageCorrection = true
        request.automaticallyDetectsLanguage = true
        try VNImageRequestHandler(cgImage: image).perform([request])
        return (request.results ?? []).compactMap { $0.topCandidates(1).first?.string }.joined(separator: "\n")
    }
}

// MARK: - Word counter

struct WordCounterTool: View {
    @State private var text = ""

    var body: some View {
        let words = text.split { $0.isWhitespace || $0.isNewline }.filter { $0.contains { $0.isLetter || $0.isNumber } }.count
        var sentences = 0
        text.enumerateSubstrings(in: text.startIndex..., options: .bySentences) { s, _, _, _ in
            if s?.contains(where: \.isLetter) == true { sentences += 1 }
        }
        let paragraphs = text.components(separatedBy: .newlines).filter { !$0.trimmingCharacters(in: .whitespaces).isEmpty }.count
        let minutes = Double(words) / 238

        return VStack(spacing: 16) {
            GlassEffectContainer(spacing: 12) {
                HStack(spacing: 12) {
                    Stat(text: words.formatted(), label: "Words")
                    Stat(text: text.count.formatted(), label: "Characters")
                    Stat(text: text.filter { !$0.isWhitespace }.count.formatted(), label: "No spaces")
                    Stat(text: sentences.formatted(), label: "Sentences")
                    Stat(text: paragraphs.formatted(), label: "Paragraphs")
                    Stat(text: minutes < 1 ? "<1 min" : "\(Int(minutes.rounded())) min", label: "Reading time")
                }
            }
            GlassPanel(title: "Text") { CodeEditor(text: $text).frame(minHeight: 320) }
        }
    }

    struct Stat: View {
        let text: String
        let label: String
        var body: some View {
            VStack(spacing: 4) {
                Text(text).font(.title2.weight(.semibold)).monospacedDigit()
                Text(label).font(.caption).foregroundStyle(.secondary)
            }
            .frame(maxWidth: .infinity)
            .padding(.vertical, 14)
            .background(.quinary, in: .rect(cornerRadius: 12))
        }
    }
}

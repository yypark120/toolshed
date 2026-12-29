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
        ToolLayout(onDrop: add) {
            if files.isEmpty {
                EmptyStage(title: "Drop Images or a PDF Here", symbol: "text.viewfinder") {
                    Button("Choose…", action: choose)
                }
            } else {
                VStack(spacing: 12) {
                    if files.count == 1, let url = files.first { MediaPreview(url: url, height: nil) }
                    GlassPanel {
                        HStack {
                            Text("Text").font(.title3.weight(.semibold))
                            if running { ProgressView().controlSize(.small) }
                            Spacer()
                            CopyButton(text: text).disabled(text.isEmpty)
                        }
                        CodeEditor(text: $text).frame(minHeight: 100, maxHeight: .infinity)
                    }
                }
                .padding(16)
            }
        } controls: {
            ChosenItem(url: files.first, choose: choose)
            if files.count > 1 { Text("and \(files.count - 1) more").font(.caption).foregroundStyle(.secondary) }
            if let error { Text(error).foregroundStyle(.red) }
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

    private func choose() {
        let picked = ChosenItem.panel([.image, .pdf], multiple: true)
        if !picked.isEmpty { files = picked }
    }

    private func add(_ urls: [URL]) {
        // Only images and PDFs can be read.
        let readable = urls.filter { url in
            guard let t = try? url.resourceValues(forKeys: [.contentTypeKey]).contentType else { return false }
            return t.conforms(to: .image) || t.conforms(to: .pdf)
        }
        if !readable.isEmpty { files = readable }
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

        return ToolLayout {
            CodeEditor(text: $text)
                .background(.quinary, in: .rect(cornerRadius: 12))
                .padding(16)
                .accessibilityLabel("Text")
        } controls: {
            Stat(text: words.formatted(), label: "Words")
            Stat(text: text.count.formatted(), label: "Characters")
            Stat(text: text.filter { !$0.isWhitespace }.count.formatted(), label: "No spaces")
            Stat(text: sentences.formatted(), label: "Sentences")
            Stat(text: paragraphs.formatted(), label: "Paragraphs")
            Stat(text: minutes < 1 ? "<1 min" : "\(Int(minutes.rounded())) min", label: "Reading time")
        }
    }

    struct Stat: View {
        let text: String
        let label: String
        var body: some View {
            LabeledContent(label) { Text(text).monospacedDigit().font(.title3.weight(.semibold)) }
                .accessibilityElement(children: .combine)
        }
    }
}

import SwiftUI
import AppKit

/// One saved file: drag it out, show it in Finder, or move it somewhere else. Finder and the folder
/// picker only open from these buttons, so the result is seen in the app first.
struct SavedFileRow: View {
    @Binding var url: URL
    /// The folder of the file it was made from, if there is one.
    var originals: URL? = nil
    @State private var error: String?

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack {
                DrawnCheck()
                Text(url.lastPathComponent).lineLimit(1).truncationMode(.middle)
                    .draggable(url)
                Text("in \(FileManager.default.displayName(atPath: url.deletingLastPathComponent().path))")
                    .foregroundStyle(.secondary).lineLimit(1)
                Spacer()
                Button("Show in Finder") { NSWorkspace.shared.activateFileViewerSelecting([url]) }.buttonStyle(.bordered)
                Button("Move To…") { Task { await move() } }.buttonStyle(.bordered)
            }
            if let error { Text(error).font(.caption).foregroundStyle(.red) }
        }
        .contextMenu {
            Button("Quick Look") { QuickLookState.shared.open(url) }
            Button("Show in Finder") { NSWorkspace.shared.activateFileViewerSelecting([url]) }
        }
        .quickLookable(url, priority: 1)
    }

    private func move() async {
        let old = url
        let result = await SaveLocation.moveResults([old], originals: originals)
        if let new = result.moved[old] { url = new }
        error = result.error
    }
}

/// What a tool just made: a preview when the file has one, above its row.
struct SavedResult: View {
    @Binding var url: URL?
    var originals: URL? = nil
    /// Off where the page already shows the document, as the PDF editors do.
    var preview = true

    @Environment(\.madeFile) private var madeFile
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        Group { content }
            .animation(reduceMotion ? nil : .smooth(duration: 0.25), value: url == nil)
            .onChange(of: url, initial: true) { if let url { madeFile?(url) } }
    }

    @ViewBuilder private var content: some View {
        if let current = url {
            GlassPanel(title: preview ? "Result" : nil) {
                if preview, MediaPreview.canPreview(current) { MediaPreview(url: current, isResult: true) }
                SavedFileRow(url: Binding(get: { url ?? current }, set: { url = $0 }), originals: originals)
            }
            .transition(.move(edge: .top).combined(with: .opacity))
            .onChange(of: SaveUndo.shared.last) {
                if SaveUndo.shared.last?.trashed[current] != nil { url = nil }
            }
        }
    }
}

/// The "saved" tick, drawn on when it appears.
struct DrawnCheck: View {
    @State private var shown = false
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        ZStack {
            Image(systemName: "checkmark.circle.fill").hidden() // keeps its room
            if shown {
                Image(systemName: "checkmark.circle.fill").foregroundStyle(.green)
                    .transition(.symbolEffect(.drawOn))
            }
        }
        .onAppear { withAnimation(reduceMotion ? nil : .default) { shown = true } }
    }
}

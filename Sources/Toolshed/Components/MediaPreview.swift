import SwiftUI
import AVKit
import PDFKit
import QuickLookThumbnailing
import UniformTypeIdentifiers

/// How much of the Before/After preview a batch tool shows.
enum PreviewMode { case full, resultOnly, none }

/// A preview of any file a tool reads or writes: video and audio play, GIFs animate,
/// images and PDFs show, folders show a grid of what's inside.
struct MediaPreview: View {
    enum Kind { case video, audio, gif, image, pdf, folder, other }

    let url: URL
    /// nil fills the room there is.
    var height: CGFloat? = 230
    /// A file a tool made: it can be dragged out, and Space prefers it over the original.
    var isResult = false

    @State private var player: AVPlayer?
    @State private var image: NSImage?
    @State private var thumbnails: [NSImage] = []
    @State private var detail = ""

    static func kind(of url: URL) -> Kind {
        if url.hasDirectoryPath { return .folder }
        guard let type = try? url.resourceValues(forKeys: [.contentTypeKey]).contentType else { return .other }
        if type.conforms(to: .gif) { return .gif }
        if type.conforms(to: .movie) { return .video }
        if type.conforms(to: .audio) { return .audio }
        if type.conforms(to: .image) { return .image }
        if type.conforms(to: .pdf) { return .pdf }
        return .other
    }

    static func canPreview(_ url: URL) -> Bool { kind(of: url) != .other }

    var body: some View {
        let kind = Self.kind(of: url)
        VStack(alignment: .leading, spacing: 6) {
            ZStack {
                RoundedRectangle(cornerRadius: 12).fill(.quinary)
                content(kind)
            }
            .frame(height: height)
            .frame(minHeight: height == nil ? 80 : nil, maxHeight: height == nil ? .infinity : nil)
            .clipShape(.rect(cornerRadius: 12))
            // Players keep their own drags; the name below still drags them out.
            .draggableFile(url, enabled: isResult && kind != .video && kind != .audio)
            HStack(spacing: 6) {
                Text(url.lastPathComponent).lineLimit(1).truncationMode(.middle)
                Spacer(minLength: 4)
                Text(detail).foregroundStyle(.secondary).monospacedDigit()
            }
            .font(.caption)
            .contentShape(.rect)
            .draggableFile(url, enabled: isResult)
        }
        .frame(maxWidth: .infinity)
        .quickLookable(url, priority: isResult ? 1 : 0)
        .contextMenu {
            Button("Quick Look") { QuickLookState.shared.open(url) }
            Button("Show in Finder") { NSWorkspace.shared.activateFileViewerSelecting([url]) }
            Button("Open") { NSWorkspace.shared.open(url) }
        }
        .task(id: url) { await load(kind) }
        .onDisappear { player?.pause() }
    }

    @ViewBuilder private func content(_ kind: Kind) -> some View {
        switch kind {
        case .video:
            if let player { PlayerView(player: player) } else { ProgressView() }
        case .audio:
            VStack(spacing: 10) {
                Image(systemName: "waveform").font(.system(size: 44)).foregroundStyle(.secondary).accessibilityHidden(true)
                if let player { PlayerView(player: player, compact: true).frame(height: 44).padding(.horizontal) }
            }
        case .gif:
            AnimatedImage(url: url)
        case .image, .pdf, .other:
            if let image { Image(nsImage: image).resizable().scaledToFit().padding(6).accessibilityLabel(url.lastPathComponent) } else { ProgressView() }
        case .folder:
            if thumbnails.isEmpty {
                Image(systemName: "folder").font(.system(size: 44)).foregroundStyle(.secondary)
            } else {
                // Fewer columns for small folders, so one or two items fill the space.
                let columns = min(4, thumbnails.count)
                let rows = Int(ceil(Double(thumbnails.count) / Double(columns)))
                GeometryReader { geo in
                    LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: 6), count: columns), spacing: 6) {
                        ForEach(Array(thumbnails.enumerated()), id: \.offset) { _, t in
                            Image(nsImage: t).resizable().scaledToFit()
                                .frame(height: max((geo.size.height - 16) / CGFloat(rows) - 6, 20))
                                .accessibilityHidden(true)
                        }
                    }
                    .padding(8)
                    .frame(width: geo.size.width, height: geo.size.height)
                }
            }
        }
    }

    private func load(_ kind: Kind) async {
        player?.pause()
        player = nil; image = nil; thumbnails = []
        let size = FileSize.string(url)
        detail = url.hasDirectoryPath ? "" : size
        switch kind {
        case .video, .audio:
            let asset = AVURLAsset(url: url)
            player = AVPlayer(playerItem: AVPlayerItem(asset: asset))
            var parts = [size]
            // A slow load for a file that's no longer shown is cancelled; it mustn't write over the newer one.
            if let d = try? await asset.load(.duration), d.seconds.isFinite { parts.insert(Timecode.format(d.seconds), at: 0) }
            if kind == .video, let track = try? await asset.loadTracks(withMediaType: .video).first,
               let (natural, transform) = try? await track.load(.naturalSize, .preferredTransform) {
                let s = natural.applying(transform)
                parts.insert("\(Int(abs(s.width)))×\(Int(abs(s.height)))", at: 0)
            }
            guard !Task.isCancelled else { return }
            detail = parts.joined(separator: " · ")
        case .image, .gif:
            let u = url
            let cg = try? await offMain({ try ImageFile.load(u, maxPixel: 2400) })
            guard !Task.isCancelled else { return }
            image = cg.map { NSImage(cgImage: $0, size: .zero) }
                ?? NSImage(systemSymbolName: "exclamationmark.triangle", accessibilityDescription: "Can't read this image")
            if let src = CGImageSourceCreateWithURL(url as CFURL, nil),
               let p = CGImageSourceCopyPropertiesAtIndex(src, 0, nil) as? [CFString: Any],
               let w = p[kCGImagePropertyPixelWidth] as? Int, let h = p[kCGImagePropertyPixelHeight] as? Int {
                detail = "\(w)×\(h) · \(size)"
            }
        case .pdf:
            if let doc = PDFDocument(url: url), let page = doc.page(at: 0) {
                image = page.thumbnail(of: CGSize(width: 1400, height: 1800), for: .cropBox)
                detail = "\(doc.pageCount) page\(doc.pageCount == 1 ? "" : "s") · \(size)"
            } else if PDFDocument(url: url)?.isLocked == true || PDFDocument(url: url) == nil {
                image = NSImage(systemSymbolName: "lock.doc", accessibilityDescription: nil)
            }
        case .folder:
            // Off the main thread: sorting an unzipped folder's hundred thousand names takes seconds.
            let items = await Task.detached(priority: .userInitiated) {
                ((try? FileManager.default.contentsOfDirectory(at: url, includingPropertiesForKeys: nil,
                                                              options: [.skipsHiddenFiles])) ?? [])
                    .sorted { $0.lastPathComponent.localizedStandardCompare($1.lastPathComponent) == .orderedAscending }
            }.value
            guard !Task.isCancelled else { return }
            detail = "\(items.count) item\(items.count == 1 ? "" : "s")"
            var thumbs: [NSImage] = []
            for item in items.prefix(8) {
                if let t = await Self.thumbnail(item, side: 220) { thumbs.append(t) }
            }
            guard !Task.isCancelled else { return }
            thumbnails = thumbs
        case .other:
            let thumb = await Self.thumbnail(url, side: 600)
            guard !Task.isCancelled else { return }
            image = thumb ?? NSWorkspace.shared.icon(forFile: url.path)
        }
    }

    /// Quick Look thumbnail (works for images, PDFs, videos, documents…).
    static func thumbnail(_ url: URL, side: CGFloat) async -> NSImage? {
        let request = QLThumbnailGenerator.Request(fileAt: url, size: CGSize(width: side, height: side),
                                                   scale: 2, representationTypes: .thumbnail)
        return try? await QLThumbnailGenerator.shared.generateBestRepresentation(for: request).nsImage
    }
}

/// NSImageView plays animated GIFs; SwiftUI's Image doesn't.
struct AnimatedImage: NSViewRepresentable {
    let url: URL
    func makeNSView(context: Context) -> NSImageView {
        let view = NSImageView()
        view.animates = true
        view.imageScaling = .scaleProportionallyUpOrDown
        view.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        view.setContentCompressionResistancePriority(.defaultLow, for: .vertical)
        view.image = NSImage(contentsOf: url)
        return view
    }
    func updateNSView(_ view: NSImageView, context: Context) {
        if view.image == nil || context.coordinator.url != url {
            view.image = NSImage(contentsOf: url)
            context.coordinator.url = url
        }
    }
    func makeCoordinator() -> Coordinator { Coordinator(url: url) }
    final class Coordinator { var url: URL; init(url: URL) { self.url = url } }
}

/// Original next to result, for the selected file: side by side, or stacked where the room is tall and narrow.
struct BeforeAfter: View {
    let input: URL?
    let output: URL?

    static func shows(input: URL?, output: URL?) -> Bool {
        input.map(MediaPreview.canPreview) == true || output.map(MediaPreview.canPreview) == true
    }

    var body: some View {
        let showInput = input.map(MediaPreview.canPreview) == true
        let showOutput = output.map { $0 != input && MediaPreview.canPreview($0) } == true
        GeometryReader { geo in
            let stacked = geo.size.width < 480 && geo.size.height > geo.size.width * 0.8
            let layout = stacked ? AnyLayout(VStackLayout(spacing: 10)) : AnyLayout(HStackLayout(alignment: .top, spacing: 10))
            layout {
                if showInput, let input {
                    pane(showOutput ? "Original" : nil) { MediaPreview(url: input, height: nil) }
                }
                if showOutput, let output {
                    pane("Result") { MediaPreview(url: output, height: nil, isResult: true) }
                }
            }
        }
        .frame(minHeight: 100)
    }

    private func pane(_ title: String?, @ViewBuilder content: () -> some View) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            if let title { Text(title).font(.caption.weight(.semibold)).foregroundStyle(.secondary) }
            content()
        }
    }
}

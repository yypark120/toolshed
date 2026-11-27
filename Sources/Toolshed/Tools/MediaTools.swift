import SwiftUI
import AVFoundation
import UniformTypeIdentifiers

// MARK: - Media info

struct MediaInfoTool: View {
    @State var files: [URL]
    @State private var info: [(String, [(String, String)])] = []
    @State private var error: String?
    @State private var isTargeted = false

    var body: some View {
        VStack(spacing: 16) {
            GlassPanel {
                HStack {
                    Image(systemName: "film").font(.title).foregroundStyle(.secondary)
                    Text(files.first?.lastPathComponent ?? "Drop a video or audio file here")
                        .font(.headline).lineLimit(1).truncationMode(.middle)
                    Spacer()
                    Button("Choose…") {
                        let panel = NSOpenPanel()
                        panel.allowedContentTypes = [.movie, .audio]
                        if panel.runModal() == .OK, let url = panel.url { files = [url] }
                    }.buttonStyle(.glass)
                }
                .padding(.vertical, 8)
            }
            .dropDestination(for: URL.self) { urls, _ in
                if let url = urls.first { files = [url] }
                return true
            } isTargeted: { isTargeted = $0 }

            if let url = files.first { GlassPanel(title: "Preview") { MediaPreview(url: url, height: 280) } }
            if let error { Text(error).foregroundStyle(.red) }
            ForEach(info, id: \.0) { section in
                GlassPanel(title: section.0) {
                    ForEach(section.1, id: \.0) { ValueRow(label: $0.0, value: $0.1) }
                }
            }
        }
        .task(id: files.first) {
            guard let url = files.first else { return }
            do { info = try await Self.inspect(url); error = nil }
            catch { self.error = error.localizedDescription; info = [] }
        }
    }

    static func inspect(_ url: URL) async throws -> [(String, [(String, String)])] {
        let asset = AVURLAsset(url: url)
        let duration = try await asset.load(.duration)
        var sections: [(String, [(String, String)])] = []

        var general: [(String, String)] = [
            ("File", url.lastPathComponent),
            ("Size", FileSize.string(url)),
            ("Duration", Self.time(duration.seconds)),
        ]
        if let type = try? url.resourceValues(forKeys: [.contentTypeKey]).contentType {
            general.append(("Container", type.localizedDescription ?? type.identifier))
        }
        let bytes = Double(FileSize.bytes(url))
        if duration.seconds > 0 { general.append(("Overall bitrate", Self.rate(bytes * 8 / duration.seconds))) }
        sections.append(("General", general))

        for (n, track) in try await asset.load(.tracks).enumerated() {
            let (formats, rate) = try await track.load(.formatDescriptions, .estimatedDataRate)
            var rows: [(String, String)] = []
            if let f = formats.first { rows.append(("Codec", Self.fourCC(CMFormatDescriptionGetMediaSubType(f)))) }
            rows.append(("Bitrate", Self.rate(Double(rate))))
            switch track.mediaType {
            case .video:
                let (size, fps, transform) = try await track.load(.naturalSize, .nominalFrameRate, .preferredTransform)
                let shown = size.applying(transform)
                rows.append(("Resolution", "\(Int(abs(shown.width))) × \(Int(abs(shown.height)))"))
                rows.append(("Frame rate", String(format: "%.3g fps", fps)))
                if transform != .identity { rows.append(("Rotation", "\(Int(atan2(transform.b, transform.a) * 180 / .pi))°")) }
                sections.append(("Video track \(n + 1)", rows))
            case .audio:
                if let f = formats.first, let asbd = CMAudioFormatDescriptionGetStreamBasicDescription(f)?.pointee {
                    rows.append(("Sample rate", "\(Int(asbd.mSampleRate)) Hz"))
                    rows.append(("Channels", asbd.mChannelsPerFrame == 1 ? "Mono" : asbd.mChannelsPerFrame == 2 ? "Stereo" : "\(asbd.mChannelsPerFrame)"))
                }
                sections.append(("Audio track \(n + 1)", rows))
            default:
                sections.append(("\(track.mediaType.rawValue.capitalized) track \(n + 1)", rows))
            }
        }
        return sections
    }

    static func fourCC(_ code: FourCharCode) -> String {
        let chars = [24, 16, 8, 0].map { Character(UnicodeScalar(UInt8((code >> $0) & 0xFF))) }
        let raw = String(chars).trimmingCharacters(in: .whitespaces)
        let names = ["avc1": "H.264", "hvc1": "HEVC (H.265)", "hev1": "HEVC (H.265)", "ap4h": "ProRes 4444",
                     "apcn": "ProRes 422", "apch": "ProRes 422 HQ", "aac ": "AAC", "lpcm": "PCM", "mp4a": "AAC",
                     ".mp3": "MP3", "alac": "Apple Lossless", "av01": "AV1", "vp09": "VP9", "Opus": "Opus"]
        return names[String(chars)].map { "\($0) (\(raw))" } ?? raw
    }
    static func rate(_ bps: Double) -> String {
        bps >= 1_000_000 ? String(format: "%.2f Mbps", bps / 1_000_000) : String(format: "%.0f kbps", bps / 1000)
    }
    static func time(_ s: Double) -> String {
        guard s.isFinite else { return "–" }
        let t = Int(s.rounded())
        return t >= 3600 ? String(format: "%d:%02d:%02d", t / 3600, t / 60 % 60, t % 60) : String(format: "%d:%02d", t / 60, t % 60)
    }
}

// MARK: - Export helpers

enum MediaExport {
    static func export(_ asset: AVAsset, preset: String, to url: URL, as type: AVFileType) async throws {
        guard let session = AVAssetExportSession(asset: asset, presetName: preset) else {
            throw ToolError("This file can't be exported that way.")
        }
        try await session.export(to: url, as: type)
    }
}

struct MuteVideoTool: View {
    @State var files: [URL]

    var body: some View {
        FileBatchView(accepted: [.movie], actionTitle: "Remove Audio", files: $files) { url in
            let asset = AVURLAsset(url: url)
            let duration = try await asset.load(.duration)
            let composition = AVMutableComposition()
            let videoTracks = try await asset.loadTracks(withMediaType: .video)
            guard !videoTracks.isEmpty else { throw ToolError("No video track found.") }
            for track in videoTracks {
                let ct = composition.addMutableTrack(withMediaType: .video, preferredTrackID: kCMPersistentTrackID_Invalid)
                try ct?.insertTimeRange(CMTimeRange(start: .zero, duration: duration), of: track, at: .zero)
                ct?.preferredTransform = try await track.load(.preferredTransform)
            }
            let isMP4 = url.pathExtension.lowercased() == "mp4"
            let out = OutputPath.beside(url, suffix: " muted", ext: isMP4 ? "mp4" : "mov")
            try await MediaExport.export(composition, preset: AVAssetExportPresetPassthrough, to: out, as: isMP4 ? .mp4 : .mov)
            return out
        }
    }
}

struct ExtractAudioTool: View {
    @State var files: [URL]

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("Saves the soundtrack as an M4A (AAC) file. For MP3, use Convert Audio afterwards.")
                .foregroundStyle(.secondary)
            FileBatchView(accepted: [.movie], actionTitle: "Extract Audio", files: $files) { url in
                let asset = AVURLAsset(url: url)
                guard !(try await asset.loadTracks(withMediaType: .audio)).isEmpty else {
                    throw ToolError("This video has no audio track.")
                }
                let out = OutputPath.beside(url, suffix: "", ext: "m4a")
                try await MediaExport.export(asset, preset: AVAssetExportPresetAppleM4A, to: out, as: .m4a)
                return out
            }
        }
    }
}

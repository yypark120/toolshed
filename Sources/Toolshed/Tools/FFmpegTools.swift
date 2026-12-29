import SwiftUI
import AVKit
import UniformTypeIdentifiers

// Video and audio tools that use FFmpeg (brew install ffmpeg).

// MARK: - Compress video

struct CompressVideoTool: View {
    enum Mode: String, CaseIterable { case size = "Target size", quality = "Quality" }
    enum Quality: String, CaseIterable { case high = "High", medium = "Medium", small = "Smallest" }
    @State var files: [URL]
    @AppStorage("CompressVideoTool.mode") private var mode: Mode = .size
    @AppStorage("CompressVideoTool.targetMB") private var targetMB = 25.0
    @AppStorage("CompressVideoTool.quality") private var quality: Quality = .medium
    @AppStorage("CompressVideoTool.hevc") private var hevc = false

    nonisolated static func compress(_ url: URL, mode: Mode, targetMB: Double, quality: Quality, hevc: Bool) async throws -> URL {
        // The CLI, MCP and Shortcuts get here without the tool page's install prompt.
        guard FFmpeg.path != nil else { throw ToolError("FFmpeg isn't installed: brew install ffmpeg") }
        let out = OutputPath.beside(url, suffix: " compressed", ext: "mp4")
        var args = ["-i", url.path, "-c:v", hevc ? "libx265" : "libx264", "-preset", "medium"]
        if hevc { args += ["-tag:v", "hvc1"] }
        switch mode {
        case .size:
            let seconds = await FFmpeg.duration(url)
            guard seconds > 0 else { throw ToolError("Couldn't read the video's length.") }
            // Total bits ÷ seconds, minus 128 kbps for audio, with 5% headroom for the container.
            guard targetMB.isFinite, targetMB > 0, targetMB <= 100_000 else { throw ToolError("Enter a size between 1 and 100,000 MB.") }
            var videoKbps = Int(targetMB * 8192 * 0.95 / seconds) - 128
            guard videoKbps >= 80 else { throw ToolError("\(Int(targetMB)) MB is too small for a \(Timecode.format(seconds)) video.") }
            // Never ask for more than the original has; that would make the file bigger.
            let sourceKbps = Int(Double(FileSize.bytes(url)) * 8 / 1000 / seconds)
            if sourceKbps > 0 { videoKbps = min(videoKbps, max(80, sourceKbps * 7 / 10)) }
            args += ["-b:v", "\(videoKbps)k", "-maxrate", "\(videoKbps * 3 / 2)k", "-bufsize", "\(videoKbps * 2)k"]
        case .quality:
            let crf = switch quality { case .high: hevc ? 24 : 21; case .medium: hevc ? 28 : 25; case .small: hevc ? 32 : 30 }
            args += ["-crf", "\(crf)"]
        }
        args += ["-c:a", "aac", "-b:a", "128k", "-movflags", "+faststart", out.path]
        try await FFmpeg.run(args)
        if FileSize.bytes(out) >= FileSize.bytes(url) {
            try? FileManager.default.removeItem(at: out)
            throw ToolError("Already compact: compressing didn't make it smaller, so nothing was saved.")
        }
        return out
    }

    var body: some View {
        Requires(tool: "ffmpeg") {
            FileBatchView(accepted: [.movie], actionTitle: "Compress", files: $files) {
                Picker("Compress to", selection: $mode) { ForEach(Mode.allCases, id: \.self) { Text($0.rawValue) } }
                    .pickerStyle(.segmented)
                if mode == .size {
                    HStack {
                        Text("About")
                        TextField("MB", value: $targetMB, format: .number).frame(width: 70)
                        Text("MB")
                    }
                    HStack {
                        ForEach([8.0, 10, 25, 50], id: \.self) { mb in
                            Button("\(Int(mb)) MB") { targetMB = mb }.buttonStyle(.bordered)
                        }
                    }
                    Text("Discord: 10 MB · Email: about 20–25 MB").font(.caption).foregroundStyle(.secondary)
                } else {
                    Picker("Quality", selection: $quality) { ForEach(Quality.allCases, id: \.self) { Text($0.rawValue) } }
                        .pickerStyle(.segmented)
                }
                Toggle("Use HEVC (smaller, but older devices may not play it)", isOn: $hevc)
            } process: { [mode, targetMB, quality, hevc] url in
                try await Self.compress(url, mode: mode, targetMB: targetMB, quality: quality, hevc: hevc)
            }
        }
    }
}

// MARK: - Convert video

struct ConvertVideoTool: View {
    enum Target: String, CaseIterable, Identifiable {
        case mp4 = "MP4 (H.264)", mp4hevc = "MP4 (HEVC)", mov = "MOV (ProRes, for editing)", mkv = "MKV", webm = "WebM"
        var id: String { rawValue }
        var ext: String { switch self { case .mp4, .mp4hevc: "mp4"; case .mov: "mov"; case .mkv: "mkv"; case .webm: "webm" } }
        var args: [String] {
            switch self {
            case .mp4, .mkv: ["-c:v", "libx264", "-preset", "veryfast", "-crf", "20", "-pix_fmt", "yuv420p", "-c:a", "aac", "-b:a", "192k"]
            case .mp4hevc: ["-c:v", "libx265", "-crf", "24", "-tag:v", "hvc1", "-c:a", "aac", "-b:a", "192k"]
            case .mov: ["-c:v", "prores_ks", "-profile:v", "3", "-c:a", "pcm_s16le"]
            case .webm: ["-c:v", "libvpx-vp9", "-crf", "32", "-b:v", "0", "-c:a", "libopus", "-b:a", "128k"]
            }
        }
    }
    @State var files: [URL]
    @AppStorage("ConvertVideoTool.target") private var target: Target = .mp4
    @AppStorage("ConvertVideoTool.fast") private var fast = false

    static func convert(_ url: URL, target: Target, fast: Bool) async throws -> URL {
        let out = OutputPath.beside(url, suffix: url.pathExtension.lowercased() == target.ext ? " converted" : "", ext: target.ext)
        var args = ["-i", url.path]
        args += fast ? ["-c", "copy"] : target.args
        if target.ext == "mp4" || target.ext == "mov" { args += ["-movflags", "+faststart"] }
        try await FFmpeg.run(args + [out.path])
        return out
    }

    var body: some View {
        Requires(tool: "ffmpeg") {
            FileBatchView(accepted: [.movie], actionTitle: "Convert", files: $files) {
                Picker("Convert to", selection: $target) { ForEach(Target.allCases) { Text($0.rawValue).tag($0) } }
                Toggle("Fast: copy streams without re-encoding (only works if the codecs already fit)", isOn: $fast)
            } process: { [target, fast] url in
            try await Self.convert(url, target: target, fast: fast)
        }
        }
    }
}

// MARK: - Resize video

struct ResizeVideoTool: View {
    @State var files: [URL]
    @AppStorage("ResizeVideoTool.height") private var height = 1080

    static func resize(_ url: URL, height: Int) async throws -> URL {
        let out = OutputPath.beside(url, suffix: " \(height)p", ext: "mp4")
        // Scale the shorter side to `height`, whichever orientation the video has.
        let scale = "scale='if(gt(iw,ih),-2,\(height))':'if(gt(iw,ih),\(height),-2)'"
        try await FFmpeg.run(["-i", url.path, "-vf", scale, "-c:v", "libx264", "-preset", "veryfast", "-crf", "20", 
                              "-pix_fmt", "yuv420p", "-c:a", "aac", "-b:a", "192k", "-movflags", "+faststart", out.path])
        return out
    }

    var body: some View {
        Requires(tool: "ffmpeg") {
            FileBatchView(accepted: [.movie], actionTitle: "Resize", files: $files) {
                Picker("Resolution", selection: $height) {
                    ForEach([2160, 1440, 1080, 720, 480, 360], id: \.self) { h in
                        Text(h == 2160 ? "4K (2160p)" : "\(h)p").tag(h)
                    }
                }
                .pickerStyle(.segmented)
                Text("Sets the shorter side, keeping the aspect ratio (works for vertical videos too). For square or 9:16, use Crop & Rotate Video.")
                    .font(.caption).foregroundStyle(.secondary)
            } process: { [height] url in
            try await Self.resize(url, height: height)
        }
        }
    }
}

// MARK: - Crop & rotate video

struct CropRotateVideoTool: View {
    enum Turn: String, CaseIterable { case none = "None", right = "90° right", left = "90° left", half = "180°", flipH = "Flip H", flipV = "Flip V"
        var filter: String? {
            switch self { case .none: nil; case .right: "transpose=1"; case .left: "transpose=2"; case .half: "transpose=1,transpose=1"
            case .flipH: "hflip"; case .flipV: "vflip" }
        }
    }
    enum Crop: String, CaseIterable { case none = "None", bars = "Remove black bars", square = "1:1", vertical = "9:16", wide = "16:9", portrait = "4:5" }
    @State var files: [URL]
    @AppStorage("CropRotateVideoTool.turn") private var turn: Turn = .none
    @AppStorage("CropRotateVideoTool.crop") private var crop: Crop = .none

    static func apply(_ url: URL, turn: Turn, crop: Crop) async throws -> URL {
        var filters: [String] = []
        switch crop {
        case .none: break
        case .bars: filters.append(try await Self.detectBars(url))
        default:
            let r = switch crop { case .square: "1"; case .vertical: "9/16"; case .wide: "16/9"; default: "4/5" }
            filters.append("crop='trunc(min(iw,ih*\(r))/2)*2':'trunc(min(ih,iw/(\(r)))/2)*2'")
        }
        if let f = turn.filter { filters.append(f) }
        guard !filters.isEmpty else { throw ToolError("Choose a rotation or a crop.") }
        let out = OutputPath.beside(url, suffix: " edited", ext: "mp4")
        try await FFmpeg.run(["-i", url.path, "-vf", filters.joined(separator: ","), "-c:v", "libx264", "-preset", "veryfast", "-crf", "19",
                              "-pix_fmt", "yuv420p", "-c:a", "copy", "-movflags", "+faststart", out.path])
        return out
    }

    var body: some View {
        Requires(tool: "ffmpeg") {
            FileBatchView(accepted: [.movie], actionTitle: "Apply", files: $files) {
                Picker("Rotate", selection: $turn) { ForEach(Turn.allCases, id: \.self) { Text($0.rawValue) } }.pickerStyle(.menu)
                Picker("Crop", selection: $crop) { ForEach(Crop.allCases, id: \.self) { Text($0.rawValue) } }.pickerStyle(.menu)
                Text("Aspect-ratio crops keep the center of the frame.").font(.caption).foregroundStyle(.secondary)
            } process: { [turn, crop] url in
            try await Self.apply(url, turn: turn, crop: crop)
        }
        }
    }

    /// Samples the video with FFmpeg's cropdetect and returns the crop it settles on.
    static func detectBars(_ url: URL) async throws -> String {
        guard let ffmpeg = FFmpeg.path else { throw ToolError("FFmpeg missing.") }
        let start = max(0, await FFmpeg.duration(url) * 0.2)
        let result = try await Shell.capture(ffmpeg, ["-hide_banner", "-nostdin", "-ss", String(start), "-i", url.path,
                                                      "-t", "8", "-vf", "cropdetect=24:2:0", "-f", "null", "-"])
        guard let match = result.stderr.matches(of: #/crop=\d+:\d+:\d+:\d+/#).last else {
            throw ToolError("Couldn't detect black bars.")
        }
        return String(match.output)
    }
}

// MARK: - Native player (AVPlayerView)

/// AppKit's own player view: QuickTime-style controls with frame stepping.
struct PlayerView: NSViewRepresentable {
    let player: AVPlayer
    var compact = false

    func makeNSView(context: Context) -> AVPlayerView {
        let view = AVPlayerView()
        view.player = player
        view.controlsStyle = compact ? .inline : .floating
        view.showsFrameSteppingButtons = !compact
        view.videoGravity = .resizeAspect
        // Invisible until it has a frame, so it never flashes black over the still underneath.
        view.alphaValue = 0
        context.coordinator.ready = view.observe(\.isReadyForDisplay, options: [.initial, .new]) { view, _ in
            Task { @MainActor in if view.isReadyForDisplay { view.alphaValue = 1 } }
        }
        return view
    }

    func updateNSView(_ view: AVPlayerView, context: Context) {
        if view.player !== player { view.player = player }
    }

    func makeCoordinator() -> Coordinator { Coordinator() }
    final class Coordinator { var ready: NSKeyValueObservation? }
}

// MARK: - Trim (video and audio)

struct TrimTool: View {
    enum Kind { case video, audio }
    enum Mode: String, CaseIterable { case keep = "Keep the selection", remove = "Cut the selection out" }
    @State var files: [URL]
    let kind: Kind
    @State private var start = "0:00"
    @State private var end = ""
    @AppStorage("TrimTool.mode") private var mode: Mode = .keep
    @AppStorage("TrimTool.fast") private var fast = false
    @State private var player = AVPlayer()
    @State private var duration = 0.0
    private enum Field { case start, end }
    @FocusState private var typing: Field?

    private var trimPlayer: some View {
        VStack(spacing: 10) {
            Group {
                if kind == .audio {
                    AudioPlayerView(player: player, url: files.first).frame(maxHeight: 280)
                } else {
                    ZStack {
                        if let still = files.first.flatMap({ PreviewCache.still($0, kind: .video) }) {
                            Image(nsImage: still).resizable().scaledToFit()
                        }
                        PlayerView(player: player)
                    }
                    .clipShape(.rect(cornerRadius: 12))
                }
            }
            .onDisappear { player.pause() }
            HStack {
                Button("Set Start Here") { start = Timecode.format(player.currentTime().seconds) }
                Button("Set End Here") { end = Timecode.format(player.currentTime().seconds) }
                Spacer()
                Text("Length \(Timecode.format(duration))").foregroundStyle(.secondary).monospacedDigit()
            }
        }
    }

    var body: some View {
        Requires(tool: "ffmpeg") {
                FileBatchView(accepted: kind == .video ? [.movie] : [.audio], actionTitle: "Trim",
                              allowsMultiple: false, files: $files, preview: .resultOnly) {
                    HStack {
                        TextField("Start", text: $start).focused($typing, equals: .start).frame(maxWidth: 90)
                        Text("to")
                        TextField("End (blank = end)", text: $end).focused($typing, equals: .end).frame(maxWidth: 130)
                    }
                    .textFieldStyle(.roundedBorder)
                    Text("e.g. 1:05 or 65.5").font(.caption).foregroundStyle(.secondary)
                    Picker("Mode", selection: $mode) { ForEach(Mode.allCases, id: \.self) { Text($0.rawValue) } }.labelsHidden()
                        .pickerStyle(.segmented)
                    if mode == .keep {
                        Toggle("Fast: no re-encoding (cuts snap to the nearest keyframe)", isOn: $fast)
                    }
                } process: { [start, end, mode, fast, kind] url in
                    try await Self.trim(url, start: Timecode.parse(start) ?? 0, end: Timecode.parse(end),
                                        mode: mode, fast: fast, kind: kind)
                }
                .stage(key: "\(start)|\(end)|\(mode)", files.isEmpty ? nil : trimPlayer)
        }
        .task(id: files.first) {
            player.pause()
            guard let url = files.first else { player.replaceCurrentItem(with: nil); return }
            player.replaceCurrentItem(with: AVPlayerItem(url: url))
            // A new file gets a fresh selection: the whole clip.
            start = "0:00"
            end = ""
            duration = await FFmpeg.duration(url)
            end = Timecode.format(duration)
            // The window hands the first box the keyboard on its own; nobody has asked to type yet.
            NSApp.mainWindow?.makeFirstResponder(nil)
        }
        // A box left empty or unreadable goes back to the whole clip.
        .onChange(of: typing) { left, _ in
            if left == .start, Timecode.parse(start) == nil { start = "0:00" }
            if left == .end, Timecode.parse(end) == nil { end = Timecode.format(duration) }
        }
        .onDisappear { player.pause() }
    }

    static func trim(_ url: URL, start: Double, end: Double?, mode: Mode, fast: Bool, kind: Kind) async throws -> URL {
        let length = await FFmpeg.duration(url)
        let stop = min(end ?? length, length)
        guard stop > start else { throw ToolError("The end must come after the start.") }
        let source = url.pathExtension.lowercased()
        // A fast trim copies the streams, so it keeps the container: ProRes or VP9 can't always go into .mp4.
        let ext = kind == .video ? (fast && mode == .keep && ["mp4", "m4v", "mov", "mkv", "webm"].contains(source) ? source : "mp4")
                                 : (["mp3", "m4a", "wav", "flac", "aiff"].contains(source) ? source : "m4a")
        let out = OutputPath.beside(url, suffix: " trimmed", ext: ext)
        let audioCodec = AudioCodec.args(for: ext)

        if mode == .keep {
            var args = ["-ss", String(start), "-to", String(stop), "-i", url.path]
            if fast { args += ["-c", "copy"] }
            else if kind == .video { args += ["-c:v", "libx264", "-preset", "veryfast", "-crf", "18", "-pix_fmt", "yuv420p", "-c:a", "aac", "-b:a", "192k"] }
            else { args += audioCodec }
            try await FFmpeg.run(args + [out.path])
            return out
        }

        // Remove [start, stop]: keep what's before and after, then join.
        let s = String(start), e = String(stop)
        let graph: String, maps: [String]
        if kind == .video {
            let hasAudio = await FFmpeg.hasAudio(url)
            var g = "[0:v]trim=end=\(s),setpts=PTS-STARTPTS[v0];[0:v]trim=start=\(e),setpts=PTS-STARTPTS[v1];"
            if hasAudio {
                g += "[0:a]atrim=end=\(s),asetpts=PTS-STARTPTS[a0];[0:a]atrim=start=\(e),asetpts=PTS-STARTPTS[a1];"
                g += "[v0][a0][v1][a1]concat=n=2:v=1:a=1[v][a]"
                maps = ["-map", "[v]", "-map", "[a]", "-c:v", "libx264", "-preset", "veryfast", "-crf", "18", "-pix_fmt", "yuv420p", "-c:a", "aac"]
            } else {
                g += "[v0][v1]concat=n=2:v=1:a=0[v]"
                maps = ["-map", "[v]", "-c:v", "libx264", "-preset", "veryfast", "-crf", "18", "-pix_fmt", "yuv420p"]
            }
            graph = g
        } else {
            graph = "[0:a]atrim=end=\(s),asetpts=PTS-STARTPTS[a0];[0:a]atrim=start=\(e),asetpts=PTS-STARTPTS[a1];[a0][a1]concat=n=2:v=0:a=1[a]"
            maps = ["-map", "[a]"] + audioCodec
        }
        try await FFmpeg.run(["-i", url.path, "-filter_complex", graph] + maps + [out.path])
        return out
    }
}

enum AudioCodec {
    static func args(for ext: String, kbps: Int = 192) -> [String] {
        switch ext {
        case "mp3": ["-c:a", "libmp3lame", "-b:a", "\(kbps)k"]
        case "wav": ["-c:a", "pcm_s16le"]
        case "aiff": ["-c:a", "pcm_s16be"]
        case "flac": ["-c:a", "flac"]
        case "opus": ["-c:a", "libopus", "-b:a", "\(min(kbps, 256))k"] // libopus tops out at 256 for mono
        default: ["-c:a", "aac", "-b:a", "\(kbps)k"]
        }
    }
}

// MARK: - Merge videos

struct MergeVideosTool: View {
    @State var files: [URL]

    static func merge(_ urls: [URL]) async throws -> URL {
        guard urls.count >= 2 else { throw ToolError("Add at least two videos.") }
        let out = OutputPath.named("Merged", in: urls[0].deletingLastPathComponent(), ext: "mp4")
        let temp = FileManager.default.temporaryDirectory.appendingPathComponent("toolshed-concat-\(UUID().uuidString).txt")
        defer { try? FileManager.default.removeItem(at: temp) }
        let list = urls.map { "file '\($0.path.replacingOccurrences(of: "'", with: "'\\''"))'" }.joined(separator: "\n")
        try list.write(to: temp, atomically: true, encoding: .utf8)
        // Stream copy is only safe when every clip has the same codecs, size and frame rate;
        // otherwise FFmpeg can "succeed" and still write a broken file.
        if await Self.allCompatible(urls) {
            do {
                try await FFmpeg.run(["-f", "concat", "-safe", "0", "-i", temp.path, "-c", "copy", "-movflags", "+faststart", out.path])
            } catch {
                try await Self.reencode(urls, to: out)
            }
        } else {
            try await Self.reencode(urls, to: out)
        }
        return out
    }

    var body: some View {
        Requires(tool: "ffmpeg") {
            FileBatchView(accepted: [.movie], mode: .combine, actionTitle: "Merge", files: $files, combine: { urls in
            try await Self.merge(urls)
        })
            .note("Joins clips in the order shown. Clips from the same camera merge instantly; mixed sources get re-encoded to the first clip's size.")
        }
    }

    /// Codec, size, frame rate and audio layout of each clip, compared across clips.
    static func allCompatible(_ urls: [URL]) async -> Bool {
        guard let probe = FFmpeg.probe else { return false }
        var signatures = Set<String>()
        for url in urls {
            let video = (try? await Shell.run(probe, ["-v", "error", "-select_streams", "v:0", "-show_entries",
                                                      "stream=codec_name,width,height,r_frame_rate,pix_fmt:stream_side_data=rotation",
                                                      "-of", "csv=p=0", url.path]))
                .map { String(decoding: $0, as: UTF8.self) } ?? "?"
            let audio = (try? await Shell.run(probe, ["-v", "error", "-select_streams", "a:0", "-show_entries",
                                                      "stream=codec_name,sample_rate,channels", "-of", "csv=p=0", url.path]))
                .map { String(decoding: $0, as: UTF8.self) } ?? "?"
            signatures.insert(video.trimmingCharacters(in: .whitespacesAndNewlines) + "|" + audio.trimmingCharacters(in: .whitespacesAndNewlines))
        }
        return signatures.count == 1
    }

    /// The size a clip plays at (FFmpeg turns sideways phone video upright), rounded down to even for H.264.
    static func frameSize(_ url: URL, probe: String) async throws -> (Int, Int) {
        let out = try await Shell.run(probe, ["-v", "error", "-select_streams", "v:0", "-show_entries",
                                              "stream=width,height:stream_side_data=rotation", "-of", "json", url.path])
        guard let json = try JSONSerialization.jsonObject(with: out) as? [String: Any],
              let stream = (json["streams"] as? [[String: Any]])?.first,
              var w = stream["width"] as? Int, var h = stream["height"] as? Int else { throw ToolError("Couldn't read the first clip's size.") }
        let turns = (stream["side_data_list"] as? [[String: Any]])?.compactMap { $0["rotation"] as? Int }.first ?? 0
        if abs(turns) % 180 == 90 { swap(&w, &h) }
        return (w / 2 * 2, h / 2 * 2)
    }

    /// Scales every clip to the first clip's frame (letterboxing as needed) and concatenates.
    static func reencode(_ urls: [URL], to out: URL) async throws {
        guard let probe = FFmpeg.probe else { throw ToolError("ffprobe missing.") }
        let (w, h) = try await frameSize(urls[0], probe: probe)
        var inputs: [String] = [], graph = "", concatInputs = ""
        for (i, url) in urls.enumerated() {
            inputs += ["-i", url.path]
            graph += "[\(i):v]scale=\(w):\(h):force_original_aspect_ratio=decrease:force_divisible_by=2,pad=\(w):\(h):(ow-iw)/2:(oh-ih)/2,setsar=1,fps=30[v\(i)];"
            if await FFmpeg.hasAudio(url) {
                graph += "[\(i):a]aresample=48000[a\(i)];"
            } else {
                let seconds = await FFmpeg.duration(url)
                graph += "anullsrc=r=48000:cl=stereo,atrim=duration=\(seconds)[a\(i)];"
            }
            concatInputs += "[v\(i)][a\(i)]"
        }
        graph += "\(concatInputs)concat=n=\(urls.count):v=1:a=1[v][a]"
        try await FFmpeg.run(inputs + ["-filter_complex", graph, "-map", "[v]", "-map", "[a]", "-c:v", "libx264", "-preset", "veryfast", "-crf", "20",
                                       "-pix_fmt", "yuv420p", "-c:a", "aac", "-movflags", "+faststart", out.path])
    }
}

// MARK: - Replace audio

struct ReplaceAudioTool: View {
    enum Mode: String, CaseIterable { case replace = "Replace original sound", mix = "Mix with original" }
    @State var files: [URL]
    @AppStorage("ReplaceAudioTool.mode") private var mode: Mode = .replace
    @AppStorage("ReplaceAudioTool.originalVolume") private var originalVolume = 0.3
    @AppStorage("ReplaceAudioTool.loop") private var loop = true

    var body: some View {
        Requires(tool: "ffmpeg") {
            FileBatchView(accepted: [.movie, .audio], mode: .combine, actionTitle: "Add Audio", files: $files) {
                Picker("Mode", selection: $mode) { ForEach(Mode.allCases, id: \.self) { Text($0.rawValue) } }.labelsHidden().pickerStyle(.segmented)
                if mode == .mix {
                    Slider(value: $originalVolume, in: 0...1) { Text("Original volume \(Int(originalVolume * 100))%") }
                }
                Toggle("Loop the audio if it's shorter than the video", isOn: $loop)
            } combine: { [mode, originalVolume, loop] urls in
                let video = urls.first { (try? $0.resourceValues(forKeys: [.contentTypeKey]).contentType)?.conforms(to: .movie) == true }
                let audio = urls.first { (try? $0.resourceValues(forKeys: [.contentTypeKey]).contentType)?.conforms(to: .audio) == true }
                guard let video, let audio else { throw ToolError("Add one video and one audio file.") }
                let out = OutputPath.beside(video, suffix: " with audio", ext: "mp4")
                var args = ["-i", video.path]
                if loop { args += ["-stream_loop", "-1"] }
                args += ["-i", audio.path]
                let videoHasAudio = await FFmpeg.hasAudio(video)
                if mode == .mix, videoHasAudio {
                    args += ["-filter_complex", "[0:a]volume=\(originalVolume)[a0];[1:a]volume=1.0[a1];[a0][a1]amix=inputs=2:duration=first:normalize=0[a]",
                             "-map", "0:v", "-map", "[a]"]
                } else {
                    // Stop at the video's end when looping; otherwise keep the whole video
                    // (the new audio just ends early if it's shorter).
                    args += ["-map", "0:v", "-map", "1:a"] + (loop ? ["-shortest"] : [])
                }
                args += ["-c:v", "copy", "-c:a", "aac", "-b:a", "192k", "-movflags", "+faststart", out.path]
                try await FFmpeg.run(args)
                return out
            }
            .note("Drop one video and one audio file.")
        }
    }
}

// MARK: - Video to GIF

struct VideoToGIFTool: View {
    @State var files: [URL]
    @AppStorage("VideoToGIFTool.fps") private var fps = 15.0
    @AppStorage("VideoToGIFTool.width") private var width = 480.0
    @State private var start = ""
    @State private var length = ""

    static func gif(_ url: URL, fps: Double, width: Double, start: String, length: String) async throws -> URL {
        let out = OutputPath.beside(url, suffix: "", ext: "gif")
        var args: [String] = []
        if let s = Timecode.parse(start) { args += ["-ss", String(s)] }
        if let l = Timecode.parse(length) { args += ["-t", String(l)] }
        let filter = "fps=\(Int(fps)),scale=\(Int(width)):-1:flags=lanczos,split[a][b];[a]palettegen=stats_mode=diff[p];[b][p]paletteuse=dither=bayer:bayer_scale=5"
        try await FFmpeg.run(args + ["-i", url.path, "-filter_complex", filter, "-loop", "0", out.path])
        return out
    }

    var body: some View {
        Requires(tool: "ffmpeg") {
            FileBatchView(accepted: [.movie], actionTitle: "Make GIF", files: $files) {
                Slider(value: $width, in: 240...1080, step: 20) { Text("Width \(Int(width)) px") }
                Slider(value: $fps, in: 5...30, step: 1) { Text("\(Int(fps)) fps") }
                VStack {
                    TextField("Start (optional)", text: $start).frame(maxWidth: 130)
                    TextField("Length in seconds (optional)", text: $length).frame(maxWidth: 200)
                }.textFieldStyle(.roundedBorder)
                Text("Tip: GIFs get big fast. Under 10 seconds at 480 px is a good size for chat.")
                    .font(.caption).foregroundStyle(.secondary)
            } process: { [fps, width, start, length] url in
            try await Self.gif(url, fps: fps, width: width, start: start, length: length)
        }
        }
    }
}

// MARK: - Change speed

struct ChangeSpeedTool: View {
    @State var files: [URL]
    @AppStorage("ChangeSpeedTool.speed") private var speed = 2.0
    @AppStorage("ChangeSpeedTool.dropAudio") private var dropAudio = false

    static func change(_ url: URL, speed: Double, dropAudio: Bool) async throws -> URL {
        let out = OutputPath.beside(url, suffix: " \(speed.formatted())x", ext: "mp4")
        var args = ["-i", url.path, "-filter:v", "setpts=PTS/\(speed)"]
        let hasAudio = await FFmpeg.hasAudio(url)
        if dropAudio || !hasAudio {
            args += ["-an"]
        } else {
            args += ["-filter:a", Self.atempo(speed), "-c:a", "aac", "-b:a", "192k"]
        }
        try await FFmpeg.run(args + ["-c:v", "libx264", "-preset", "veryfast", "-crf", "20", "-pix_fmt", "yuv420p", "-movflags", "+faststart", out.path])
        return out
    }

    var body: some View {
        Requires(tool: "ffmpeg") {
            FileBatchView(accepted: [.movie], actionTitle: "Change Speed", files: $files) {
                LazyVGrid(columns: [GridItem(.adaptive(minimum: 58), spacing: 6)], alignment: .leading, spacing: 6) {
                    ForEach([0.25, 0.5, 0.75, 1.25, 1.5, 2, 4, 8], id: \.self) { s in
                        Button("\(s.formatted())×") { speed = s }
                            .buttonStyle(.bordered).tint(speed == s ? Color.app : nil)
                    }
                }
                Slider(value: $speed, in: 0.25...8) { Text("Speed \(speed.formatted(.number.precision(.fractionLength(0...2))))×") }
                Toggle("Remove audio (good for timelapses)", isOn: $dropAudio)
            } process: { [speed, dropAudio] url in
            try await Self.change(url, speed: speed, dropAudio: dropAudio)
        }
        }
    }

    /// atempo only accepts 0.5–2.0 per stage, so chain stages for bigger changes.
    static func atempo(_ speed: Double) -> String {
        var f = speed, parts: [String] = []
        while f > 2 { parts.append("atempo=2.0"); f /= 2 }
        while f < 0.5 { parts.append("atempo=0.5"); f /= 0.5 }
        parts.append("atempo=\(f)")
        return parts.joined(separator: ",")
    }
}

// MARK: - Extract frames

struct ExtractFramesTool: View {
    enum Mode: String, CaseIterable { case interval = "Every few seconds", count = "A set number", single = "One frame" }
    @State var files: [URL]
    @AppStorage("ExtractFramesTool.mode") private var mode: Mode = .interval
    @AppStorage("ExtractFramesTool.seconds") private var seconds = 1.0
    @AppStorage("ExtractFramesTool.count") private var count = 10
    @State private var at = "0:00"
    @AppStorage("ExtractFramesTool.jpeg") private var jpeg = false

    static func frames(_ url: URL, mode: Mode, seconds: Double, count: Int, at: String, jpeg: Bool) async throws -> URL {
        let ext = jpeg ? "jpg" : "png"
        let quality = jpeg ? ["-q:v", "2"] : []
        if mode == .single {
            let t = Timecode.parse(at) ?? 0
            let out = OutputPath.beside(url, suffix: " \(Timecode.format(t).replacingOccurrences(of: ":", with: "-"))", ext: ext)
            try await FFmpeg.run(["-ss", String(t), "-i", url.path, "-frames:v", "1"] + quality + [out.path])
            // Past the end FFmpeg writes nothing and still reports success.
            guard FileManager.default.fileExists(atPath: out.path) else {
                throw ToolError("There's no frame at \(Timecode.format(t)); the video is shorter than that.")
            }
            return out
        }
        let folder = try OutputPath.folder(beside: url, suffix: " frames")
        let rate: String
        if mode == .interval { rate = "fps=1/\(seconds)" }
        else {
            let d = await FFmpeg.duration(url)
            guard d > 0 else { throw ToolError("Couldn't read the video's length.") }
            rate = "fps=\(Double(count) / d)"
        }
        try await Self.extract(url, into: folder, rate: rate, ext: ext, quality: quality)
        return folder
    }

    var body: some View {
        Requires(tool: "ffmpeg") {
            FileBatchView(accepted: [.movie], actionTitle: "Extract Frames", files: $files) {
                Picker("Mode", selection: $mode) { ForEach(Mode.allCases, id: \.self) { Text($0.rawValue) } }.labelsHidden().pickerStyle(.segmented)
                switch mode {
                case .interval: Stepper("One frame every \(seconds.formatted()) s", value: $seconds, in: 0.1...600, step: 0.5)
                case .count: Stepper("\(count) frames, evenly spaced", value: $count, in: 1...1000)
                case .single: TextField("Time, e.g. 1:23", text: $at).textFieldStyle(.roundedBorder).frame(width: 160)
                }
                Toggle("Save as JPEG instead of PNG", isOn: $jpeg)
            } process: { [mode, seconds, count, at, jpeg] url in
            try await Self.frames(url, mode: mode, seconds: seconds, count: count, at: at, jpeg: jpeg)
        }
        }
    }

    /// Saves the frames `-vf fps=…` picks. Seeks to them when they're sparse, otherwise decodes the whole video.
    static func extract(_ url: URL, into folder: URL, rate: String, ext: String, quality: [String]) async throws {
        // If seeking gives up partway, the full decode carries the progress bar on from there instead of restarting it.
        let progress = RisingProgress(JobProgress.report)
        try await JobProgress.$report.withValue(progress.report) {
            if try await FrameSeek.extract(url, into: folder, rate: rate, ext: ext, quality: quality) { return }
            progress.startOver()
            try await FFmpeg.run(["-i", url.path, "-vf", rate] + quality + [folder.appendingPathComponent("frame %04d.\(ext)").path])
        }
    }
}

/// Progress that never goes backwards: a second attempt fills what's left of the bar.
final class RisingProgress: @unchecked Sendable {
    let report: (@Sendable (Double) -> Void)?
    private let state: State

    private final class State: @unchecked Sendable {
        let lock = NSLock()
        var floor = 0.0, shown = 0.0
    }

    init(_ target: (@Sendable (Double) -> Void)?) {
        let state = State()
        self.state = state
        report = target.map { target in
            { value in
                state.lock.lock(); defer { state.lock.unlock() }
                state.shown = max(state.shown, state.floor + (1 - state.floor) * value)
                target(state.shown)
            }
        }
    }

    func startOver() {
        state.lock.lock(); defer { state.lock.unlock() }
        state.floor = state.shown
    }
}

/// Gets the same files as `-vf fps=…` by seeking to each picked frame, so the frames in between aren't decoded.
/// Anything it can't predict or confirm returns false, and the caller decodes the whole video instead.
enum FrameSeek {
    struct Frame: Equatable {
        let time: String?  // -ss value; nil for the first frame
        let expected: Double  // the frame's timestamp after that seek
        let tolerance: Double
        let decoded: Int  // frames this seek has to decode
    }

    /// `always` skips the is-it-faster test, so checks can compare both ways on short clips.
    static func extract(_ url: URL, into folder: URL, rate: String, ext: String, quality: [String],
                        always: Bool = false) async throws -> Bool {
        // A "%" in the path would be read as a numbering pattern.
        guard let ffmpeg = FFmpeg.path, !folder.path.contains("%"),
              let frames = await plan(url, rate: rate, always: always) else {
            try Task.checkCancellation()
            return false
        }
        let report = JobProgress.report
        let files = frames.indices.map { folder.appendingPathComponent(String(format: "frame %04d.", $0 + 1) + ext) }
        @Sendable func save(_ i: Int) async throws {
            let frame = frames[i]
            let args = ["-hide_banner", "-loglevel", "level+info", "-nostats", "-nostdin", "-y", "-threads", "2"]
                + (frame.time.map { ["-ss", $0] } ?? [])
                + ["-i", url.path, "-vf", "showinfo", "-frames:v", "1"] + quality + [files[i].path]
            let log = try await Shell.capture(ffmpeg, args).stderr
            // Decoding from mid-file can differ from a full decode (damaged data, open GOPs, intra refresh).
            // Those show up as decoder errors or as landing on a different frame.
            guard !["[error]", "[fatal]", "conceal"].contains(where: log.contains) else { throw ToolError("Seek unclean.") }
            guard let line = log.split(separator: "\n").first(where: { $0.contains("Parsed_showinfo") && $0.contains("pts_time:") }),
                  let value = line.components(separatedBy: "pts_time:").last?.split(separator: " ").first,
                  let got = Double(value), abs(got - frame.expected) <= frame.tolerance,
                  FileManager.default.fileExists(atPath: files[i].path) else { throw ToolError("Seek missed.") }
        }
        // The last frame first, then the longest decodes: a file that can't be sought tends to show it there,
        // before much work is spent.
        let order = [frames.count - 1] + frames.indices.dropLast().sorted { frames[$0].decoded > frames[$1].decoded }
        do {
            try await withThrowingTaskGroup(of: Void.self) { group in
                let width = max(1, min(4, ProcessInfo.processInfo.activeProcessorCount / 2))
                var next = 0, done = 0
                while next < min(width, order.count) { let i = order[next]; group.addTask { try await save(i) }; next += 1 }
                while try await group.next() != nil {
                    done += 1
                    report?(Double(done) / Double(frames.count))
                    if next < order.count { let i = order[next]; group.addTask { try await save(i) }; next += 1 }
                }
            }
            try Task.checkCancellation()
            return true
        } catch {
            try Task.checkCancellation()
            for file in files { try? FileManager.default.removeItem(at: file) }
            return false
        }
    }

    /// Which frames to seek to, or nil when a full decode is safer or faster.
    static func plan(_ url: URL, rate: String, always: Bool = false) async -> [Frame]? {
        guard let probe = FFmpeg.probe, rate.hasPrefix("fps="),
              let info = try? await Shell.run(probe, ["-v", "error", "-select_streams", "v", "-show_entries",
                  "stream=codec_name,time_base,nb_frames,field_order:format=format_name,start_time", "-of", "json", url.path]),
              let json = try? JSONSerialization.jsonObject(with: info) as? [String: Any],
              let streams = json["streams"] as? [[String: Any]], streams.count == 1,
              let format = json["format"] as? [String: Any],
              let container = format["format_name"] as? String,
              container.hasPrefix("mov,") || container.hasPrefix("matroska,"),
              let codec = streams[0]["codec_name"] as? String, ["h264", "hevc"].contains(codec),
              // Interlaced video isn't covered.
              ["progressive", "unknown", nil].contains(streams[0]["field_order"] as? String),
              let base = (streams[0]["time_base"] as? String)?.split(separator: "/").compactMap({ Int($0) }),
              base.count == 2, base[0] > 0, base[1] > 0,
              let start = (format["start_time"] as? String).flatMap(Double.init), abs(start) < 1e8 else { return nil }
        let expression = rate.dropFirst(4)
        let value = expression.hasPrefix("1/") ? Double(expression.dropFirst(2)).map { 1 / $0 } : Double(expression)
        guard let value, value > 0, value <= 1000, let fps = rational(value),
              // Reading packet timestamps doesn't decode anything.
              let list = try? await Shell.run(probe, ["-v", "error", "-select_streams", "v", "-show_entries",
                  "packet=pts,duration,flags", "-of", "csv=p=0", url.path]) else { return nil }

        var packets: [(pts: Int, duration: Int, key: Bool)] = []  // in file (decode) order
        for line in String(decoding: list, as: UTF8.self).split(separator: "\n") {
            let fields = line.split(separator: ",", omittingEmptySubsequences: false)
            // Missing timestamps, or packets that are trimmed (D) or corrupt (C): not predictable.
            guard fields.count >= 3, let pts = Int(fields[0]), let duration = Int(fields[1]),
                  !fields[2].contains("D"), !fields[2].contains("C") else { return nil }
            packets.append((pts, duration, fields[2].hasPrefix("K")))
        }
        // Open GOP: a frame stored after a keyframe but shown before it leans on the previous group.
        var newestKey = Int.min
        for packet in packets {
            if packet.key { newestKey = packet.pts } else if packet.pts < newestKey { return nil }
        }
        // A cut-off file lists fewer packets than its header promises.
        if let promised = (streams[0]["nb_frames"] as? String).flatMap(Int.init), promised != packets.count { return nil }
        packets.sort { $0.pts < $1.pts }
        guard packets.count > 1, let last = packets.last, last.duration > 0 else { return nil }

        // FFmpeg shifts timestamps so the file starts at zero, then the fps filter rounds them to output frames.
        let shift = Int((start * Double(base[1]) / Double(base[0])).rounded())
        let pts = packets.map { $0.pts - shift }
        guard pts[0] >= 0, pts[pts.count - 1] < 1 << 50, zip(pts, pts.dropFirst()).allSatisfy({ $0 < $1 }) else { return nil }
        func slot(_ t: Int) -> Int {
            let n = Int128(t) * Int128(base[0]) * Int128(fps.num), d = Int128(base[1]) * Int128(fps.den)
            return Int((2 * n + d) / (2 * d))
        }
        let first = slot(pts[0]), end = slot(pts[pts.count - 1] + last.duration)
        guard end > first, end - first <= 2000 else { return nil }

        let seconds = Double(base[0]) / Double(base[1])
        var frames: [Frame] = [], i = 0, key = 0, scanned = 0, cost = 0
        for n in first..<end {
            while i + 1 < pts.count, slot(pts[i + 1]) <= n { i += 1 }
            while scanned <= i { if packets[scanned].key { key = scanned }; scanned += 1 }
            // Frames a seek decodes, plus about 30 frames' worth of time to start FFmpeg.
            cost += i - key + 30
            if i == 0 {
                frames.append(Frame(time: nil, expected: Double(pts[0]) * seconds, tolerance: Double(pts[1] - pts[0]) * seconds / 4, decoded: 1))
            } else {
                // Aim halfway after the previous frame, so this is the first one at or past the seek point.
                let micros = (Double(pts[i - 1] + pts[i]) / 2 * seconds * 1_000_000).rounded()
                let gap = Double(pts[i] - pts[i - 1]) * seconds
                frames.append(Frame(time: String(format: "%.6f", micros / 1_000_000),
                                    expected: Double(pts[i]) * seconds - micros / 1_000_000, tolerance: gap / 4,
                                    decoded: i - key + 1))
            }
        }
        // Only worth it when seeking decodes at most a quarter of the video. That also caps what a late
        // fallback adds to the full decode at about a quarter.
        let keys = packets.filter(\.key).count
        guard always || cost * 4 <= pts.count else { return nil }
        if codec == "h264" { guard await startsOnlyAtIDR(url, keys: keys) else { return nil } }
        guard await keepsOneFormat(url, probe: probe, keys: keys) else { return nil }
        return frames
    }

    /// H.264 can also be entered at "recovery points" (intra refresh, some open GOPs), where decoding isn't exact.
    /// Only an IDR picture is a clean start, so every keyframe has to be one. Copies packets; decodes nothing.
    private static func startsOnlyAtIDR(_ url: URL, keys: Int) async -> Bool {
        guard let ffmpeg = FFmpeg.path,
              let out = try? await Shell.run(ffmpeg, ["-v", "error", "-nostdin", "-i", url.path, "-map", "0:v:0", "-c", "copy",
                  "-bsf:v", "filter_units=pass_types=5", "-f", "framecrc", "-"]) else { return false }
        return String(decoding: out, as: UTF8.self).split(separator: "\n").filter { !$0.hasPrefix("#") }.count == keys
    }

    /// A full decode restarts the fps filter when the picture's size or format changes partway, which seeking can't
    /// copy. These codecs only change at keyframes, so decoding just those finds it.
    private static func keepsOneFormat(_ url: URL, probe: String, keys count: Int) async -> Bool {
        let keys = "width,height,pix_fmt,sample_aspect_ratio,color_range,color_space,color_primaries,color_transfer"
        guard let result = try? await Shell.capture(probe, ["-v", "error", "-skip_frame", "nokey", "-select_streams", "v",
                  "-show_entries", "frame=interlaced_frame,\(keys)", "-of", "compact=p=0", url.path]),
              result.stderr.isEmpty else { return false }
        // Frames with side data get extra fields, so compare only the ones asked for.
        let wanted = Set(("interlaced_frame," + keys).split(separator: ",").map(String.init))
        let formats = String(decoding: result.stdout, as: UTF8.self).split(separator: "\n").compactMap { line -> String? in
            let fields = line.split(separator: "|").filter { wanted.contains(String($0.prefix { $0 != "=" })) }
            return fields.isEmpty ? nil : fields.joined(separator: "|")
        }
        // Every keyframe has to decode, progressive and in one format.
        return formats.count == count && Set(formats).count == 1 && formats[0].contains("interlaced_frame=0")
    }

    /// The fraction FFmpeg turns a decimal frame rate into (av_d2q with a limit of 1001000).
    static func rational(_ value: Double) -> (num: Int, den: Int)? {
        guard value > 0, value.isFinite, value < 1e9 else { return nil }
        let scale = Int128(1) << (61 - max(Int(value.exponent), 0))
        var num = Int128((value * Double(scale) + 0.5).rounded(.down)), den = scale
        let limit: Int128 = 1_001_000
        var a = num, b = den
        while b != 0 { (a, b) = (b, a % b) }
        guard a > 0 else { return nil }
        num /= a; den /= a
        var p0: Int128 = 0, q0: Int128 = 1, p1: Int128 = 1, q1: Int128 = 0
        if num <= limit, den <= limit { p1 = num; q1 = den; den = 0 }
        while den != 0 {
            var x = num / den
            let rest = num - den * x
            let p2 = x * p1 + p0, q2 = x * q1 + q0
            if p2 > limit || q2 > limit {
                if p1 != 0 { x = (limit - p0) / p1 }
                if q1 != 0 { x = min(x, (limit - q0) / q1) }
                if den * (2 * x * q1 + q0) > num * q1 { p1 = x * p1 + p0; q1 = x * q1 + q0 }
                break
            }
            p0 = p1; q0 = q1; p1 = p2; q1 = q2
            num = den; den = rest
        }
        guard p1 > 0, q1 > 0 else { return nil }
        return (Int(p1), Int(q1))
    }
}

// MARK: - Convert audio

struct ConvertAudioTool: View {
    @State var files: [URL]
    @AppStorage("ConvertAudioTool.format") private var format = "mp3"
    @AppStorage("ConvertAudioTool.kbps") private var kbps = 192

    static func convert(_ url: URL, format: String, kbps: Int) async throws -> URL {
        let out = OutputPath.beside(url, suffix: url.pathExtension.lowercased() == format ? " converted" : "", ext: format)
        try await FFmpeg.run(["-i", url.path, "-vn"] + AudioCodec.args(for: format, kbps: kbps) + [out.path])
        return out
    }

    var body: some View {
        Requires(tool: "ffmpeg") {
            FileBatchView(accepted: [.audio, .movie], actionTitle: "Convert", files: $files) {
                Picker("Format", selection: $format) {
                    ForEach(["mp3", "m4a", "wav", "flac", "aiff", "opus"], id: \.self) { Text($0.uppercased()).tag($0) }
                }.pickerStyle(.menu)
                if ["mp3", "m4a", "opus"].contains(format) {
                    // Opus stops at 256, so 320 isn't offered for it.
                    Picker("Quality", selection: Binding(get: { format == "opus" ? min(kbps, 256) : kbps }, set: { kbps = $0 })) {
                        ForEach(format == "opus" ? [128, 192, 256] : [128, 192, 256, 320], id: \.self) { Text("\($0) kbps").tag($0) }
                    }.pickerStyle(.menu)
                }
            } process: { [format, kbps] url in
            try await Self.convert(url, format: format, kbps: kbps)
        }
        }
    }
}

// MARK: - Clean up audio

struct CleanAudioTool: View {
    enum Strength: String, CaseIterable { case light = "Light", medium = "Medium", strong = "Strong" }
    @State var files: [URL]
    @AppStorage("CleanAudioTool.strength") private var strength: Strength = .medium
    @AppStorage("CleanAudioTool.normalize") private var normalize = true
    @AppStorage("CleanAudioTool.cutRumble") private var cutRumble = true

    static func clean(_ url: URL, strength: Strength, normalize: Bool, cutRumble: Bool) async throws -> URL {
        let (nr, nf) = switch strength { case .light: (10, -25); case .medium: (18, -30); case .strong: (28, -35) }
        var chain: [String] = []
        if cutRumble { chain.append("highpass=f=80") }
        chain.append("afftdn=nr=\(nr):nf=\(nf):tn=1")
        if normalize { chain.append("loudnorm=I=-16:TP=-1.5:LRA=11") }
        let isVideo = (try? url.resourceValues(forKeys: [.contentTypeKey]).contentType)?.conforms(to: .movie) == true
        // Videos keep their container (ProRes can't go into .mp4); audio keeps common formats.
        let inExt = url.pathExtension.lowercased()
        let ext = isVideo ? (["mov", "mp4", "m4v", "mkv", "webm"].contains(inExt) ? inExt : "mov")
                          : (["mp3", "wav", "flac", "aiff"].contains(inExt) ? inExt : "m4a")
        let out = OutputPath.beside(url, suffix: " clean", ext: ext)
        var args = ["-i", url.path, "-af", chain.joined(separator: ",")]
        // WebM only takes Opus or Vorbis sound.
        args += isVideo ? ["-c:v", "copy", "-c:a", ext == "webm" ? "libopus" : "aac", "-b:a", "192k"] : AudioCodec.args(for: ext, kbps: 192)
        if normalize { args += ["-ar", "48000"] }
        try await FFmpeg.run(args + [out.path])
        return out
    }

    var body: some View {
        Requires(tool: "ffmpeg") {
            FileBatchView(accepted: [.audio, .movie], actionTitle: "Clean Up", files: $files) {
                Picker("Noise reduction", selection: $strength) { ForEach(Strength.allCases, id: \.self) { Text($0.rawValue) } }
                    .pickerStyle(.segmented)
                Toggle("Cut low rumble and hum (below 80 Hz)", isOn: $cutRumble)
                Toggle("Even out loudness (podcast level)", isOn: $normalize)
                Text("Works best on steady noise like fans, hiss and hum. Strong settings can make voices sound watery.")
                    .font(.caption).foregroundStyle(.secondary)
            } process: { [strength, normalize, cutRumble] url in
            try await Self.clean(url, strength: strength, normalize: normalize, cutRumble: cutRumble)
        }
        }
    }
}

// MARK: - Download video (yt-dlp)

struct DownloadVideoTool: View {
    enum Format: String, CaseIterable { case best = "Best quality (MP4)", p1080 = "1080p max", p720 = "720p max", audio = "Audio only (MP3)" }
    @State private var link = ""
    @AppStorage("DownloadVideoTool.format") private var format: Format = .best
    @AppStorage("DownloadVideoTool.playlist") private var playlist = false
    @State private var running = false
    @State private var saved: [URL] = []
    @State private var error: String?

    var body: some View {
        Requires(tool: "yt-dlp") {
            ToolLayout {
                if !saved.isEmpty {
                    PaneStage {
                        GlassPanel(title: "Saved") {
                            MediaPreview(url: saved[0], isResult: true)
                            ForEach($saved, id: \.self) { $url in SavedFileRow(url: $url) }
                        }
                    }
                    .onChange(of: SaveUndo.shared.last) { saved.removeAll { SaveUndo.shared.last?.trashed[$0] != nil } }
                } else if running {
                    ProgressView("Downloading…").frame(maxWidth: .infinity, maxHeight: .infinity)
                } else {
                    EmptyStage(title: "Download a Video", symbol: "arrow.down.circle", message: "Paste a link, then press Download.")
                }
            } controls: {
                TextField("https://www.youtube.com/watch?v=…", text: $link).textFieldStyle(.roundedBorder)
                    .onSubmit { Task { await download() } }
                    .accessibilityLabel("Link")
                Picker("Format", selection: $format) { ForEach(Format.allCases, id: \.self) { Text($0.rawValue) } }
                Toggle("Download the whole playlist if the link is one", isOn: $playlist)
                Text("Sites change often; if downloads start failing, run `brew upgrade yt-dlp`.")
                    .font(.caption).foregroundStyle(.secondary)
                if running && !saved.isEmpty { HStack { ProgressView().controlSize(.small); Text("Downloading…").foregroundStyle(.secondary) } }
                if let error { Text(error).foregroundStyle(.red).lineLimit(6).textSelection(.enabled) }
            } actions: {
                Button("Download") { Task { await download() } }
                    .buttonStyle(.glassProminent).keyboardShortcut(.return, modifiers: .command)
                    .disabled(running || URL(string: link)?.scheme?.hasPrefix("http") != true)
            }
        }
    }

    private func download() async {
        // Return in the field also lands here, so a running download must block a second one.
        guard !running, let ytdlp = Brew.path("yt-dlp") else { return }
        running = true
        defer { running = false }
        let choice = SaveLocation.defaultChoice
        error = nil
        let folder = SaveLocation.folder(for: choice, home: SaveLocation.downloads)
        var args = ["--newline", "--no-progress", "-o", folder.appendingPathComponent("%(title).150B [%(id)s].%(ext)s").path,
                    "--print", "after_move:filepath", playlist ? "--yes-playlist" : "--no-playlist"]
        if let ff = FFmpeg.path { args += ["--ffmpeg-location", ff] }
        switch format {
        case .best: args += ["-f", "bv*[ext=mp4]+ba[ext=m4a]/bv*+ba/b", "--merge-output-format", "mp4"]
        case .p1080: args += ["-f", "bv*[height<=1080][ext=mp4]+ba[ext=m4a]/bv*[height<=1080]+ba/b[height<=1080]", "--merge-output-format", "mp4"]
        case .p720: args += ["-f", "bv*[height<=720][ext=mp4]+ba[ext=m4a]/bv*[height<=720]+ba/b[height<=720]", "--merge-output-format", "mp4"]
        case .audio: args += ["-x", "--audio-format", "mp3", "--audio-quality", "0"]
        }
        do {
            let existing = Set((try? FileManager.default.contentsOfDirectory(atPath: folder.path)) ?? [])
            let out = try await Shell.run(ytdlp, args + ["--", link])
            let paths = String(decoding: out, as: UTF8.self).split(separator: "\n").map { URL(fileURLWithPath: String($0)) }
            let found = paths.filter { FileManager.default.fileExists(atPath: $0.path) }
            // yt-dlp dates files by upload, so what's new is told apart by name, not creation date.
            saved = found + saved
            SaveUndo.shared.record(found.filter { !existing.contains($0.lastPathComponent) })
            if found.isEmpty { error = "Nothing was downloaded." }
        } catch { self.error = error.localizedDescription }
    }
}

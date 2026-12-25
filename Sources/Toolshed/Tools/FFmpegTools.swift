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
                        ForEach([8.0, 10, 25, 50], id: \.self) { mb in
                            Button("\(Int(mb)) MB") { targetMB = mb }.buttonStyle(.glass)
                        }
                    }
                    Text("Discord: 10 MB · Email: about 20–25 MB").font(.caption).foregroundStyle(.secondary)
                } else {
                    Picker("Quality", selection: $quality) { ForEach(Quality.allCases, id: \.self) { Text($0.rawValue) } }
                        .pickerStyle(.segmented)
                }
                Toggle("Use HEVC (smaller, but older devices may not play it)", isOn: $hevc)
            } process: { [mode, targetMB, quality, hevc] url in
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

    var body: some View {
        Requires(tool: "ffmpeg") {
            FileBatchView(accepted: [.movie], actionTitle: "Convert", files: $files) {
                Picker("Convert to", selection: $target) { ForEach(Target.allCases) { Text($0.rawValue).tag($0) } }
                Toggle("Fast: copy streams without re-encoding (only works if the codecs already fit)", isOn: $fast)
            } process: { [target, fast] url in
                let out = OutputPath.beside(url, suffix: url.pathExtension.lowercased() == target.ext ? " converted" : "", ext: target.ext)
                var args = ["-i", url.path]
                args += fast ? ["-c", "copy"] : target.args
                if target.ext == "mp4" || target.ext == "mov" { args += ["-movflags", "+faststart"] }
                try await FFmpeg.run(args + [out.path])
                return out
            }
        }
    }
}

// MARK: - Resize video

struct ResizeVideoTool: View {
    @State var files: [URL]
    @AppStorage("ResizeVideoTool.height") private var height = 1080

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
                let out = OutputPath.beside(url, suffix: " \(height)p", ext: "mp4")
                // Scale the shorter side to `height`, whichever orientation the video has.
                let scale = "scale='if(gt(iw,ih),-2,\(height))':'if(gt(iw,ih),\(height),-2)'"
                try await FFmpeg.run(["-i", url.path, "-vf", scale, "-c:v", "libx264", "-preset", "veryfast", "-crf", "20", 
                                      "-pix_fmt", "yuv420p", "-c:a", "aac", "-b:a", "192k", "-movflags", "+faststart", out.path])
                return out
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

    var body: some View {
        Requires(tool: "ffmpeg") {
            FileBatchView(accepted: [.movie], actionTitle: "Apply", files: $files) {
                Picker("Rotate", selection: $turn) { ForEach(Turn.allCases, id: \.self) { Text($0.rawValue) } }.pickerStyle(.segmented)
                Picker("Crop", selection: $crop) { ForEach(Crop.allCases, id: \.self) { Text($0.rawValue) } }.pickerStyle(.segmented)
                Text("Aspect-ratio crops keep the center of the frame.").font(.caption).foregroundStyle(.secondary)
            } process: { [turn, crop] url in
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
        view.showsFrameSteppingButtons = true
        view.videoGravity = .resizeAspect
        return view
    }

    func updateNSView(_ view: AVPlayerView, context: Context) {
        if view.player !== player { view.player = player }
    }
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

    var body: some View {
        Requires(tool: "ffmpeg") {
            VStack(spacing: 16) {
                if files.first != nil {
                    GlassPanel {
                        PlayerView(player: player, compact: kind == .audio)
                            .frame(height: kind == .video ? 300 : 60)
                            .clipShape(.rect(cornerRadius: 12))
                        HStack {
                            Button("Set Start Here") { start = Timecode.format(player.currentTime().seconds) }.buttonStyle(.glass)
                            Button("Set End Here") { end = Timecode.format(player.currentTime().seconds) }.buttonStyle(.glass)
                            Spacer()
                            Text("Length \(Timecode.format(duration))").foregroundStyle(.secondary).monospacedDigit()
                        }
                    }
                }
                FileBatchView(accepted: kind == .video ? [.movie] : [.audio], actionTitle: "Trim",
                              allowsMultiple: false, files: $files, preview: .resultOnly) {
                    HStack {
                        TextField("Start", text: $start).frame(width: 90)
                        Text("to")
                        TextField("End (blank = end)", text: $end).frame(width: 130)
                        Text("e.g. 1:05 or 65.5").font(.caption).foregroundStyle(.secondary)
                    }
                    .textFieldStyle(.roundedBorder)
                    Picker("", selection: $mode) { ForEach(Mode.allCases, id: \.self) { Text($0.rawValue) } }
                        .pickerStyle(.segmented)
                    if mode == .keep {
                        Toggle("Fast: no re-encoding (cuts snap to the nearest keyframe)", isOn: $fast)
                    }
                } process: { [start, end, mode, fast, kind] url in
                    try await Self.trim(url, start: Timecode.parse(start) ?? 0, end: Timecode.parse(end),
                                        mode: mode, fast: fast, kind: kind)
                }
            }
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

    var body: some View {
        Requires(tool: "ffmpeg") {
            VStack(alignment: .leading, spacing: 12) {
                Text("Joins clips in the order shown. Clips from the same camera merge instantly; mixed sources get re-encoded to the first clip's size.")
                    .foregroundStyle(.secondary)
                FileBatchView(accepted: [.movie], mode: .combine, actionTitle: "Merge", files: $files, combine: { urls in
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
                })
            }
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
            VStack(alignment: .leading, spacing: 12) {
                Text("Drop one video and one audio file.").foregroundStyle(.secondary)
                FileBatchView(accepted: [.movie, .audio], mode: .combine, actionTitle: "Add Audio", files: $files) {
                    Picker("", selection: $mode) { ForEach(Mode.allCases, id: \.self) { Text($0.rawValue) } }.pickerStyle(.segmented)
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
            }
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

    var body: some View {
        Requires(tool: "ffmpeg") {
            FileBatchView(accepted: [.movie], actionTitle: "Make GIF", files: $files) {
                Slider(value: $width, in: 240...1080, step: 20) { Text("Width \(Int(width)) px") }
                Slider(value: $fps, in: 5...30, step: 1) { Text("\(Int(fps)) fps") }
                HStack {
                    TextField("Start (optional)", text: $start).frame(width: 130)
                    TextField("Length in seconds (optional)", text: $length).frame(width: 200)
                }.textFieldStyle(.roundedBorder)
                Text("Tip: GIFs get big fast. Under 10 seconds at 480 px is a good size for chat.")
                    .font(.caption).foregroundStyle(.secondary)
            } process: { [fps, width, start, length] url in
                let out = OutputPath.beside(url, suffix: "", ext: "gif")
                var args: [String] = []
                if let s = Timecode.parse(start) { args += ["-ss", String(s)] }
                if let l = Timecode.parse(length) { args += ["-t", String(l)] }
                let filter = "fps=\(Int(fps)),scale=\(Int(width)):-1:flags=lanczos,split[a][b];[a]palettegen=stats_mode=diff[p];[b][p]paletteuse=dither=bayer:bayer_scale=5"
                try await FFmpeg.run(args + ["-i", url.path, "-filter_complex", filter, "-loop", "0", out.path])
                return out
            }
        }
    }
}

// MARK: - Change speed

struct ChangeSpeedTool: View {
    @State var files: [URL]
    @AppStorage("ChangeSpeedTool.speed") private var speed = 2.0
    @AppStorage("ChangeSpeedTool.dropAudio") private var dropAudio = false

    var body: some View {
        Requires(tool: "ffmpeg") {
            FileBatchView(accepted: [.movie], actionTitle: "Change Speed", files: $files) {
                HStack {
                    ForEach([0.25, 0.5, 0.75, 1.25, 1.5, 2, 4, 8], id: \.self) { s in
                        Button("\(s.formatted())×") { speed = s }
                            .buttonStyle(.glass).tint(speed == s ? .accentColor : nil)
                    }
                }
                Slider(value: $speed, in: 0.25...8) { Text("Speed \(speed.formatted(.number.precision(.fractionLength(0...2))))×") }
                Toggle("Remove audio (good for timelapses)", isOn: $dropAudio)
            } process: { [speed, dropAudio] url in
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

    var body: some View {
        Requires(tool: "ffmpeg") {
            FileBatchView(accepted: [.movie], actionTitle: "Extract Frames", files: $files) {
                Picker("", selection: $mode) { ForEach(Mode.allCases, id: \.self) { Text($0.rawValue) } }.pickerStyle(.segmented)
                switch mode {
                case .interval: Stepper("One frame every \(seconds.formatted()) s", value: $seconds, in: 0.1...600, step: 0.5)
                case .count: Stepper("\(count) frames, evenly spaced", value: $count, in: 1...1000)
                case .single: TextField("Time, e.g. 1:23", text: $at).textFieldStyle(.roundedBorder).frame(width: 160)
                }
                Toggle("Save as JPEG instead of PNG", isOn: $jpeg)
            } process: { [mode, seconds, count, at, jpeg] url in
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
                try await FFmpeg.run(["-i", url.path, "-vf", rate] + quality + [folder.appendingPathComponent("frame %04d.\(ext)").path])
                return folder
            }
        }
    }
}

// MARK: - Convert audio

struct ConvertAudioTool: View {
    @State var files: [URL]
    @AppStorage("ConvertAudioTool.format") private var format = "mp3"
    @AppStorage("ConvertAudioTool.kbps") private var kbps = 192

    var body: some View {
        Requires(tool: "ffmpeg") {
            FileBatchView(accepted: [.audio, .movie], actionTitle: "Convert", files: $files) {
                Picker("Format", selection: $format) {
                    ForEach(["mp3", "m4a", "wav", "flac", "aiff", "opus"], id: \.self) { Text($0.uppercased()).tag($0) }
                }.pickerStyle(.segmented)
                if ["mp3", "m4a", "opus"].contains(format) {
                    // Opus stops at 256, so 320 isn't offered for it.
                    Picker("Quality", selection: Binding(get: { format == "opus" ? min(kbps, 256) : kbps }, set: { kbps = $0 })) {
                        ForEach(format == "opus" ? [128, 192, 256] : [128, 192, 256, 320], id: \.self) { Text("\($0) kbps").tag($0) }
                    }.pickerStyle(.segmented)
                }
            } process: { [format, kbps] url in
                let out = OutputPath.beside(url, suffix: url.pathExtension.lowercased() == format ? " converted" : "", ext: format)
                try await FFmpeg.run(["-i", url.path, "-vn"] + AudioCodec.args(for: format, kbps: kbps) + [out.path])
                return out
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
            VStack(spacing: 16) {
                GlassPanel(title: "Link") {
                    TextField("https://www.youtube.com/watch?v=…", text: $link).textFieldStyle(.roundedBorder)
                        .onSubmit { Task { await download() } }
                    Picker("Format", selection: $format) { ForEach(Format.allCases, id: \.self) { Text($0.rawValue) } }
                        .pickerStyle(.segmented)
                    Toggle("Download the whole playlist if the link is one", isOn: $playlist)
                    Text("Sites change often; if downloads start failing, run `brew upgrade yt-dlp`.")
                        .font(.caption).foregroundStyle(.secondary)
                }
                HStack {
                    if let error { Text(error).foregroundStyle(.red).lineLimit(3) }
                    Spacer()
                    if running { ProgressView().controlSize(.small); Text("Downloading…").foregroundStyle(.secondary) }
                    Button("Download") { Task { await download() } }
                        .buttonStyle(.glassProminent).controlSize(.large)
                        .disabled(running || URL(string: link)?.scheme?.hasPrefix("http") != true)
                }
                if !saved.isEmpty {
                    GlassPanel(title: "Saved") {
                        ForEach(saved, id: \.self) { url in
                            HStack {
                                Image(systemName: "checkmark.circle.fill").foregroundStyle(.green)
                                Text(url.lastPathComponent).lineLimit(1).truncationMode(.middle)
                                Spacer()
                                Button("Show in Finder") { NSWorkspace.shared.activateFileViewerSelecting([url]) }.buttonStyle(.glass)
                            }
                        }
                    }
                }
            }
        }
    }

    private func download() async {
        // Return in the field also lands here, so a running download must block a second one.
        guard !running, let ytdlp = Brew.path("yt-dlp") else { return }
        running = true
        defer { running = false }
        guard let choice = await SaveLocation.choose(for: [], home: SaveLocation.downloads) else { return }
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
            let out = try await Shell.run(ytdlp, args + ["--", link])
            let paths = String(decoding: out, as: UTF8.self).split(separator: "\n").map { URL(fileURLWithPath: String($0)) }
            let found = paths.filter { FileManager.default.fileExists(atPath: $0.path) }
            saved = found + saved
            if found.isEmpty { error = "Nothing was downloaded." }
        } catch { self.error = error.localizedDescription }
    }
}

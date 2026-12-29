import SwiftUI
import AVFoundation
import QuartzCore
import UniformTypeIdentifiers

// MARK: - Subtitles (shared by Transcribe and Add Subtitles)

enum Subtitles {
    struct Cue: Equatable, Sendable {
        var start: Double
        var end: Double
        var text: String
    }

    /// Groups timed words (start, duration, word) into cues of up to ~8 words / 4 seconds.
    static func cues(_ words: [(Double, Double, String)]) -> [Cue] {
        var cues: [(Double, Double, [String])] = []
        for (start, duration, word) in words {
            if var last = cues.last, last.2.count < 8, start + duration - last.0 < 4 {
                last.1 = start + duration; last.2.append(word); cues[cues.count - 1] = last
            } else {
                cues.append((start, start + duration, [word]))
            }
        }
        return cues.map { Cue(start: $0.0, end: $0.1, text: $0.2.joined(separator: " ")) }
    }

    static func srt(_ cues: [Cue], decimal: String = ",") -> String {
        func stamp(_ t: Double) -> String {
            let ms = Int((max(t, 0) * 1000).rounded())
            return String(format: "%02d:%02d:%02d%@%03d", ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60, decimal, ms % 1000)
        }
        return cues.enumerated().map { i, c in "\(i + 1)\n\(stamp(c.start)) --> \(stamp(c.end))\n\(c.text)\n" }
            .joined(separator: "\n")
    }

    /// Reads a subtitle file. Older SRTs often aren't UTF-8, so other encodings are detected.
    static func read(_ url: URL) throws -> [Cue] {
        let data = try Data(contentsOf: url)
        if let text = String(data: data, encoding: .utf8) { return parse(text) }
        var text: NSString?
        NSString.stringEncoding(for: data, encodingOptions: [.allowLossyKey: false], convertedString: &text, usedLossyConversion: nil)
        guard let text else { throw ToolError("The text in \(url.lastPathComponent) can't be read.") }
        return parse(text as String)
    }

    /// Reads SRT or WebVTT. Styling is dropped; cues without text are skipped.
    static func parse(_ content: String) -> [Cue] {
        let text = content.replacingOccurrences(of: "\u{FEFF}", with: "")
            .replacingOccurrences(of: "\r*\n|\r", with: "\n", options: .regularExpression)
        let isVTT = text.hasPrefix("WEBVTT")
        var cues: [Cue] = [], times: (start: Double, end: Double)?, body: [String] = []
        func finish() {
            let shown = plainText(body.joined(separator: "\n"))
            if let times, times.end > times.start, !shown.isEmpty { cues.append(Cue(start: times.start, end: times.end, text: shown)) }
            times = nil; body = []
        }
        for line in text.components(separatedBy: "\n").map({ $0.trimmingCharacters(in: .whitespacesAndNewlines) }) {
            // In SRT an arrow can also be dialogue; a line with a time before the arrow is a timing line, even a broken one.
            if line.contains("-->"), isVTT || line.range(of: #"\d[:.,]\d.*-->"#, options: .regularExpression) != nil {
                // The line above is this cue's number or name, not the end of the previous cue's text.
                if let last = body.last, !last.isEmpty, last.allSatisfy({ "0"..."9" ~= $0 }) || body.dropLast().last == "" { body.removeLast() }
                finish()
                times = timing(line)
            } else if isVTT, line.isEmpty {
                finish() // What follows may be a comment. In SRT it can only be more of the same cue.
            } else if times != nil {
                body.append(line)
            }
        }
        finish()
        return cues
    }

    private static func timing(_ line: String) -> (start: Double, end: Double)? {
        let parts = line.components(separatedBy: "-->")
        guard parts.count == 2, let start = time(parts[0]),
              let end = time(parts[1].split(whereSeparator: \.isWhitespace).first.map(String.init) ?? "") else { return nil }
        return (start, end) // Anything after the end time is position settings.
    }

    /// Cue text as a player shows it, without styling codes or blank lines.
    private static func plainText(_ s: String) -> String {
        let bare = [
            (#"\{\\[^}]*\}|\{[CcFfoPSsYy]:[^}\n]*\}"#, ""),                  // {\an8} from ASS, {y:i} from MicroDVD
            (#"(?i)<br\s*/?>"#, "\n"),
            (#"(?i)<\s*/?\s*(?:[bisu]|font(?:\s[^<>]*)?)\s*>"#, ""),         // also "< i >", which translation tools leave
            (#"</?[A-Za-z][A-Za-z0-9_]*(?:[\s./][^<>]*)?>|<\d+:[\d:.]+>"#, ""), // <v Ann>, <c.yellow>, <00:01.000>; not "<3"
        ].reduce(s) { $0.replacingOccurrences(of: $1.0, with: $1.1, options: .regularExpression) }
        // After the tags, so an escaped "&lt;i&gt;" stays as text. &amp; &lt; &gt; &quot; &apos; and &#39; are built in.
        let decoded = CFXMLCreateStringByUnescapingEntities(nil, bare as CFString, entities as CFDictionary) as String
        return decoded.components(separatedBy: "\n").map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
            .filter { !$0.isEmpty }.joined(separator: "\n")
    }

    private static let entities = [
        "nbsp": "\u{A0}", "lrm": "\u{200E}", "rlm": "\u{200F}", "hellip": "…", "ndash": "–", "mdash": "—",
        "lsquo": "‘", "rsquo": "’", "ldquo": "“", "rdquo": "”", "laquo": "«", "raquo": "»", "iexcl": "¡", "iquest": "¿",
        "copy": "©", "reg": "®", "trade": "™", "deg": "°",
    ]

    /// "00:01:02,500", "01:02.500" or "1:02" → seconds.
    static func time(_ s: String) -> Double? {
        let t = s.trimmingCharacters(in: .whitespaces).replacingOccurrences(of: ",", with: ".")
        guard !t.isEmpty, t.allSatisfy({ $0.isNumber || $0 == ":" || $0 == "." }) else { return nil }
        return Timecode.parse(t)
    }

    /// Draws the cues into the picture with AVFoundation (no FFmpeg needed).
    static func burn(_ cues: [Cue], into url: URL, to out: URL, textScale: Double) async throws {
        let asset = AVURLAsset(url: url)
        guard !(try await asset.loadTracks(withMediaType: .video)).isEmpty else { throw ToolError("No video track found.") }
        var config = try await AVVideoComposition.Configuration(for: asset)
        let size = config.renderSize
        let parent = CALayer(), video = CALayer()
        parent.frame = CGRect(origin: .zero, size: size)
        video.frame = parent.frame
        parent.addSublayer(video)
        for cue in cues { parent.addSublayer(layer(for: cue, in: size, scale: textScale)) }
        config.animationTool = AVVideoCompositionCoreAnimationTool(postProcessingAsVideoLayer: video, in: parent)
        guard let session = AVAssetExportSession(asset: asset, presetName: AVAssetExportPresetHighestQuality) else {
            throw ToolError("This video can't be exported with subtitles.")
        }
        session.videoComposition = AVVideoComposition(configuration: config)
        try await session.export(to: out, as: out.pathExtension.lowercased() == "mov" ? .mov : .mp4)
    }

    /// A caption box, invisible except while its cue is on screen. Drawn to an image up front:
    /// CATextLayer text doesn't reliably render in an offline export.
    private static func layer(for cue: Cue, in size: CGSize, scale: Double) -> CALayer {
        let fontSize = max(12, min(size.width, size.height) * 0.055 * scale)
        let paragraph = NSMutableParagraphStyle()
        paragraph.alignment = .center
        let text = NSAttributedString(string: cue.text, attributes: [
            .font: NSFont.systemFont(ofSize: fontSize, weight: .semibold),
            .foregroundColor: NSColor.white,
            .paragraphStyle: paragraph,
        ])
        let fitted = text.boundingRect(with: CGSize(width: size.width * 0.84, height: .greatestFiniteMagnitude),
                                       options: [.usesLineFragmentOrigin, .usesFontLeading]).integral
        let pad = ceil(fontSize * 0.4)
        let boxSize = CGSize(width: fitted.width + pad * 2, height: fitted.height + pad * 1.2)
        let box = CALayer()
        box.frame = CGRect(x: ((size.width - boxSize.width) / 2).rounded(), y: (size.height * 0.07).rounded(),
                           width: boxSize.width, height: boxSize.height)
        let image = NSImage(size: boxSize, flipped: false) { rect in
            NSColor(white: 0, alpha: 0.62).setFill()
            NSBezierPath(roundedRect: rect, xRadius: fontSize * 0.3, yRadius: fontSize * 0.3).fill()
            text.draw(with: CGRect(x: pad, y: pad * 0.6, width: fitted.width, height: fitted.height),
                      options: [.usesLineFragmentOrigin, .usesFontLeading])
            return true
        }
        box.contents = image.cgImage(forProposedRect: nil, context: nil, hints: nil)
        box.opacity = 0
        let show = CABasicAnimation(keyPath: "opacity")
        show.fromValue = 1
        show.toValue = 1
        show.beginTime = cue.start <= 0 ? AVCoreAnimationBeginTimeAtZero : cue.start
        show.duration = max(cue.end - max(cue.start, 0), 0.05)
        show.isRemovedOnCompletion = false
        box.add(show, forKey: "show")
        return box
    }

    /// Adds the cues as a subtitle track viewers can switch on and off (QuickTime, VLC, phones).
    static func embed(_ cues: [Cue], into url: URL, to out: URL) async throws {
        // Text can hold a plain "<", which FFmpeg and players would take for a tag. WebM stores WebVTT, which has
        // escapes for it; SRT has none, so an invisible word joiner after the "<" keeps FFmpeg from dropping it.
        let isWebM = out.pathExtension.lowercased() == "webm"
        let safe = cues.map { cue in
            Cue(start: cue.start, end: cue.end, text: isWebM
                ? cue.text.replacingOccurrences(of: "&", with: "&amp;").replacingOccurrences(of: "<", with: "&lt;").replacingOccurrences(of: ">", with: "&gt;")
                : cue.text.replacingOccurrences(of: #"<(?=\s*/?\w)"#, with: "<\u{2060}", options: .regularExpression))
        }
        let file = FileManager.default.temporaryDirectory.appendingPathComponent("toolshed-\(UUID().uuidString).\(isWebM ? "vtt" : "srt")")
        try (isWebM ? "WEBVTT\n\n" + srt(safe, decimal: ".") : srt(safe)).write(to: file, atomically: true, encoding: .utf8)
        defer { try? FileManager.default.removeItem(at: file) }
        try await FFmpeg.run(["-i", url.path, "-i", file.path, "-map", "0:v", "-map", "0:a?", "-map", "1:0",
                              "-c:v", "copy", "-c:a", "copy", "-c:s", isWebM ? "copy" : "mov_text",
                              "-metadata:s:s:0", "title=Subtitles",
                              "-disposition:s:0", "default", out.path])
    }
}

struct AddSubtitlesTool: View {
    enum Source: String, CaseIterable { case speech = "Transcribe the speech", file = "Use a subtitle file" }
    enum Style: String, CaseIterable {
        case burned = "Burned in", soft = "Can be turned on and off", srt = "Just save an .srt file"
    }
    enum Size: String, CaseIterable {
        case small = "Small", medium = "Medium", large = "Large"
        var scale: Double { switch self { case .small: 0.8; case .medium: 1; case .large: 1.3 } }
    }

    @State var files: [URL]
    @AppStorage("AddSubtitlesTool.source") private var source: Source = .speech
    @AppStorage("AddSubtitlesTool.style") private var style: Style = .burned
    @AppStorage("AddSubtitlesTool.size") private var size: Size = .medium
    @AppStorage("TranscribeTool.localeID") private var localeID = Locale.current.identifier
    @State private var subtitleFile: URL?

    static func subtitle(_ url: URL, source: Source, style: Style, size: Size, localeID: String, subtitleFile: URL?) async throws -> URL {
        let cues: [Subtitles.Cue]
        if source == .speech {
            let t = try await Speech.transcribe(url, localeID: localeID)
            cues = Subtitles.cues(t.segments.map { ($0.timestamp, $0.duration, $0.substring) })
        } else {
            let sibling = ["srt", "vtt"].map { url.deletingPathExtension().appendingPathExtension($0) }
                .first { FileManager.default.fileExists(atPath: $0.path) }
            guard let file = sibling ?? subtitleFile else { throw ToolError("Choose a subtitle file first.") }
            cues = try Subtitles.read(file)
        }
        guard !cues.isEmpty else { throw ToolError(source == .speech ? "No speech was recognized." : "No subtitles found in that file.") }
        switch style {
        case .srt:
            let out = OutputPath.beside(url, suffix: "", ext: "srt")
            try Subtitles.srt(cues).write(to: out, atomically: true, encoding: .utf8)
            return out
        case .burned:
            let out = OutputPath.beside(url, suffix: " subtitled", ext: url.pathExtension.lowercased() == "mov" ? "mov" : "mp4")
            try await Subtitles.burn(cues, into: url, to: out, textScale: size.scale)
            return out
        case .soft:
            guard FFmpeg.path != nil else { throw ToolError("Switchable subtitles need FFmpeg: brew install ffmpeg") }
            // The video is copied as it is, and WebM's VP8 can't go into .mp4.
            let ext = url.pathExtension.lowercased()
            let out = OutputPath.beside(url, suffix: " subtitled", ext: ["mov", "webm"].contains(ext) ? ext : "mp4")
            try await Subtitles.embed(cues, into: url, to: out)
            return out
        }
    }

    var body: some View {
        FileBatchView(accepted: [.movie], actionTitle: "Add Subtitles", files: $files) {
            Picker("Subtitles", selection: $source) { ForEach(Source.allCases, id: \.self) { Text($0.rawValue) } }
                .pickerStyle(.menu)
            if source == .speech {
                Picker("Language", selection: $localeID) {
                    ForEach(Speech.locales, id: \.identifier) { l in
                        Text(Locale.current.localizedString(forIdentifier: l.identifier) ?? l.identifier).tag(l.identifier)
                    }
                }
                .onAppear { localeID = Speech.supported(localeID) }
            } else {
                HStack {
                    Text(subtitleFile?.lastPathComponent ?? "No file chosen").lineLimit(1).truncationMode(.middle)
                    Button("Choose .srt or .vtt…") {
                        let panel = NSOpenPanel()
                        panel.allowedContentTypes = ["srt", "vtt"].compactMap { UTType(filenameExtension: $0) } + [.plainText]
                        if panel.runModal() == .OK { subtitleFile = panel.url }
                    }.buttonStyle(.bordered)
                }
                Text("A file with the same name as a video, next to it, is used for that video.")
                    .font(.caption).foregroundStyle(.secondary)
            }
            Picker("Style", selection: $style) { ForEach(Style.allCases, id: \.self) { Text($0.rawValue) } }
            if style == .burned {
                Picker("Text size", selection: $size) { ForEach(Size.allCases, id: \.self) { Text($0.rawValue) } }
                    .pickerStyle(.segmented)
            }
            if style == .soft, FFmpeg.path == nil {
                Text("Needs FFmpeg: brew install ffmpeg. Burned-in subtitles work without it.").font(.caption).foregroundStyle(.orange)
            }
        } process: { [source, style, size, localeID, subtitleFile] url in
            try await Self.subtitle(url, source: source, style: style, size: size, localeID: localeID, subtitleFile: subtitleFile)
        }
    }
}

// MARK: - Even out loudness

enum Loudness {
    /// Measures with FFmpeg's EBU R128 loudnorm filter. Returns its JSON report (input_i, input_tp…).
    static func measure(_ url: URL, filter: String) async throws -> [String: String] {
        guard let ffmpeg = FFmpeg.path else { throw ToolError("FFmpeg isn't installed: brew install ffmpeg") }
        let out = try await Shell.capture(ffmpeg, ["-hide_banner", "-nostdin", "-i", url.path, "-vn", "-af",
                                                   filter + ":print_format=json", "-f", "null", "-"])
        guard let open = out.stderr.range(of: "{", options: .backwards),
              let close = out.stderr.range(of: "}", options: .backwards), open.lowerBound < close.upperBound,
              let json = try? JSONSerialization.jsonObject(with: Data(out.stderr[open.lowerBound..<close.upperBound].utf8)) as? [String: String]
        else { throw ToolError("Couldn't measure the loudness.") }
        return json
    }

    static func chain(target: Double, evenOut: Bool) -> String {
        (evenOut ? "dynaudnorm=f=250:g=15:p=0.9," : "") + "loudnorm=I=\(target):TP=-1.5:LRA=11"
    }

    /// Two passes: measure, then correct with the measured values so the level lands on target.
    static func normalize(_ url: URL, to out: URL, target: Double, evenOut: Bool, isVideo: Bool) async throws {
        let base = chain(target: target, evenOut: evenOut)
        let m = try await measure(url, filter: base)
        guard let i = m["input_i"], let tp = m["input_tp"], let lra = m["input_lra"], let th = m["input_thresh"],
              let offset = m["target_offset"], Double(i)?.isFinite == true else { throw ToolError("There's no sound to level.") }
        let filter = base + ":measured_I=\(i):measured_TP=\(tp):measured_LRA=\(lra):measured_thresh=\(th):offset=\(offset):linear=true"
        let sound = out.pathExtension.lowercased() == "webm" ? "libopus" : "aac"
        let codec = isVideo ? ["-c:v", "copy", "-c:a", sound, "-b:a", "192k"] : AudioCodec.args(for: out.pathExtension.lowercased())
        try await FFmpeg.run(["-i", url.path, "-af", filter, "-ar", "48000"] + codec + [out.path])
    }
}

struct EvenLoudnessTool: View {
    enum Target: String, CaseIterable, Identifiable {
        case voice, streaming, broadcast
        var id: String { rawValue }
        var lufs: Double { switch self { case .voice: -16; case .streaming: -14; case .broadcast: -23 } }
        var title: String {
            switch self {
            case .voice: "Podcast & voice (−16 LUFS)"
            case .streaming: "Music & streaming (−14 LUFS)"
            case .broadcast: "Broadcast (−23 LUFS)"
            }
        }
    }
    @State var files: [URL]
    @AppStorage("EvenLoudnessTool.target") private var target: Target = .voice
    @AppStorage("EvenLoudnessTool.evenOut") private var evenOut = false

    static func level(_ url: URL, target: Target, evenOut: Bool) async throws -> URL {
        let isVideo = (try? url.resourceValues(forKeys: [.contentTypeKey]).contentType)?.conforms(to: .movie) == true
        let ext = url.pathExtension.lowercased()
        let outExt = isVideo ? (["mp4", "mov", "m4v", "webm"].contains(ext) ? ext : "mp4")
                             : (["mp3", "wav", "aiff", "flac", "m4a", "opus"].contains(ext) ? ext : "m4a")
        let out = OutputPath.beside(url, suffix: " leveled", ext: outExt)
        try await Loudness.normalize(url, to: out, target: target.lufs, evenOut: evenOut, isVideo: isVideo)
        return out
    }

    var body: some View {
        Requires(tool: "ffmpeg") {
            FileBatchView(accepted: [.audio, .movie], actionTitle: "Even Out Loudness", files: $files) {
                Picker("Target", selection: $target) { ForEach(Target.allCases) { Text($0.title).tag($0) } }
                Toggle("Also even out quiet and loud parts within the file (voices at different distances)", isOn: $evenOut)
                Text("Every file comes out at the same volume, so a batch of episodes or clips plays at one level.")
                    .font(.caption).foregroundStyle(.secondary)
            } process: { [target, evenOut] url in
            try await Self.level(url, target: target, evenOut: evenOut)
        }
        }
    }
}

// MARK: - Stabilize video

struct StabilizeVideoTool: View {
    enum Strength: String, CaseIterable {
        case gentle = "Gentle", medium = "Medium", strong = "Strong"
        var smoothing: Int { switch self { case .gentle: 10; case .medium: 30; case .strong: 60 } }
        var shift: Int { switch self { case .gentle: 16; case .medium: 32; case .strong: 64 } }
    }
    @State var files: [URL]
    @AppStorage("StabilizeVideoTool.strength") private var strength: Strength = .medium

    static func steady(_ url: URL, strength: Strength) async throws -> URL {
        let out = OutputPath.beside(url, suffix: " stabilized", ext: "mp4")
        try await Self.stabilize(url, to: out, strength: strength)
        return out
    }

    var body: some View {
        Requires(tool: "ffmpeg") {
            FileBatchView(accepted: [.movie], actionTitle: "Stabilize", files: $files) {
                Picker("Strength", selection: $strength) { ForEach(Strength.allCases, id: \.self) { Text($0.rawValue) } }
                    .pickerStyle(.segmented)
                Text("Zooms in slightly so the moving edges stay hidden. Stronger smoothing zooms more.")
                    .font(.caption).foregroundStyle(.secondary)
            } process: { [strength] url in
            try await Self.steady(url, strength: strength)
        }
        }
    }

    /// Uses vid.stab (two passes, in `ffmpeg-full`) when available, otherwise FFmpeg's built-in deshake.
    static func stabilize(_ url: URL, to out: URL, strength: Strength) async throws {
        let encode = ["-c:v", "libx264", "-preset", "veryfast", "-crf", "18", "-pix_fmt", "yuv420p", "-c:a", "aac", "-b:a", "192k", "-movflags", "+faststart"]
        if await FFmpeg.hasFilter("vidstabdetect") {
            let dir = FileManager.default.temporaryDirectory.appendingPathComponent("toolshed-stab-\(UUID().uuidString)")
            try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
            defer { try? FileManager.default.removeItem(at: dir) }
            try await JobProgress.$report.withValue(JobProgress.slice(0, 0.5)) {
                try await FFmpeg.run(["-i", url.path, "-vf", "vidstabdetect=shakiness=6:accuracy=15:result=motion.trf", "-f", "null", "-"], in: dir)
            }
            try await JobProgress.$report.withValue(JobProgress.slice(0.5, 1)) {
                try await FFmpeg.run(["-i", url.path, "-vf",
                                      "vidstabtransform=input=motion.trf:smoothing=\(strength.smoothing):optzoom=1,unsharp=5:5:0.6:3:3:0.3"]
                                     + encode + [out.path], in: dir)
            }
        } else {
            let zoom = 1 - Double(strength.shift) / 640
            try await FFmpeg.run(["-i", url.path, "-vf",
                                  "deshake=rx=\(strength.shift):ry=\(strength.shift):edge=mirror,crop=trunc(iw*\(zoom)/2)*2:trunc(ih*\(zoom)/2)*2,scale=trunc(iw/\(zoom)/2)*2:trunc(ih/\(zoom)/2)*2"]
                                 + encode + [out.path])
        }
    }
}

extension JobProgress {
    /// Reports a step's own 0…1 as the slice lo…hi of the whole job.
    static func slice(_ lo: Double, _ hi: Double) -> (@Sendable (Double) -> Void)? {
        guard let report else { return nil }
        return { @Sendable p in report(lo + (hi - lo) * p) }
    }
}

extension FFmpeg {
    static func hasVideo(_ url: URL) async -> Bool {
        guard let probe, let out = try? await Shell.run(probe, ["-v", "error", "-select_streams", "v", "-show_entries",
                                                               "stream=index", "-of", "csv=p=0", url.path]) else { return true }
        return !String(decoding: out, as: UTF8.self).trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

    static func hasFilter(_ name: String) async -> Bool {
        guard let path, let out = try? await Shell.run(path, ["-hide_banner", "-filters"]) else { return false }
        return String(decoding: out, as: UTF8.self).range(of: " \(name) ") != nil
    }
}

// MARK: - Reverse video

struct ReverseVideoTool: View {
    enum Audio: String, CaseIterable { case reverse = "Play it backwards too", remove = "Remove it" }
    @State var files: [URL]
    @AppStorage("ReverseVideoTool.audio") private var audio: Audio = .reverse
    @AppStorage("ReverseVideoTool.boomerang") private var boomerang = false

    static func flip(_ url: URL, audio: Audio, boomerang: Bool) async throws -> URL {
        let out = OutputPath.beside(url, suffix: boomerang ? " boomerang" : " reversed", ext: "mp4")
        try await Self.reverse(url, to: out, keepAudio: audio == .reverse && !boomerang, boomerang: boomerang)
        return out
    }

    var body: some View {
        Requires(tool: "ffmpeg") {
            FileBatchView(accepted: [.movie], actionTitle: "Reverse", files: $files) {
                Picker("Sound", selection: $audio) { ForEach(Audio.allCases, id: \.self) { Text($0.rawValue) } }
                    .pickerStyle(.menu).disabled(boomerang)
                Toggle("Boomerang: play forward, then backward (silent)", isOn: $boomerang)
            } process: { [audio, boomerang] url in
            try await Self.flip(url, audio: audio, boomerang: boomerang)
        }
        }
    }

    /// Reverses in short pieces (FFmpeg's reverse filter holds a whole clip in memory), then joins them
    /// back to front.
    private static let evenSize = "crop=trunc(iw/2)*2:trunc(ih/2)*2"

    static func reverse(_ url: URL, to out: URL, keepAudio: Bool, boomerang: Bool = false, chunk: Double = 10) async throws {
        let duration = await FFmpeg.duration(url)
        guard duration > 0 else { throw ToolError("Couldn't read the video's length.") }
        let withAudio = keepAudio ? await FFmpeg.hasAudio(url) : false
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("toolshed-rev-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }
        let pieces = Int((duration / chunk).rounded(.up))
        let steps = Double(pieces + (boomerang ? 1 : 0))
        var parts: [String] = []
        for i in 0..<pieces {
            try Task.checkCancellation()
            let part = "part\(i).mp4"
            let audioArgs = withAudio ? ["-af", "areverse", "-c:a", "aac", "-b:a", "192k"] : ["-an"]
            try await JobProgress.$report.withValue(JobProgress.slice(Double(i) / steps, Double(i + 1) / steps)) {
                // H.264 needs even sizes.
                try await FFmpeg.run(["-ss", "\(Double(i) * chunk)", "-t", "\(chunk)", "-i", url.path, "-vf", "reverse,\(evenSize)"] + audioArgs
                                     + ["-c:v", "libx264", "-preset", "veryfast", "-crf", "18", "-pix_fmt", "yuv420p", dir.appendingPathComponent(part).path])
            }
            // Sound can run a moment past the picture, leaving a last piece with no video. Joined first, it
            // would make the result sound only.
            if await FFmpeg.hasVideo(dir.appendingPathComponent(part)) { parts.append(part) }
        }
        let list = dir.appendingPathComponent("list.txt")
        try parts.reversed().map { "file '\($0)'" }.joined(separator: "\n").write(to: list, atomically: true, encoding: .utf8)
        let reversed = boomerang ? dir.appendingPathComponent("reversed.mp4") : out
        try await FFmpeg.run(["-f", "concat", "-safe", "0", "-i", list.path, "-c", "copy", "-movflags", "+faststart", reversed.path], in: dir)
        if boomerang {
            try await JobProgress.$report.withValue(JobProgress.slice(Double(pieces) / steps, 1)) {
                try await FFmpeg.run(["-i", url.path, "-i", reversed.path, "-filter_complex",
                                      "[0:v]\(evenSize),format=yuv420p,setsar=1[a];[1:v]format=yuv420p,setsar=1[b];[a][b]concat=n=2:v=1:a=0[v]",
                                      "-map", "[v]", "-c:v", "libx264", "-preset", "veryfast", "-crf", "18", "-movflags", "+faststart", out.path])
            }
        }
    }
}

import AVFoundation
import Accelerate

/// Tempo, beat position and musical key, estimated by signal processing. No models.
struct TrackAnalysis: Sendable, Equatable {
    var bpm: Double
    /// Seconds to the first beat.
    var firstBeat: Double
    /// Such as "A minor".
    var key: String
    /// The DJ wheel code for the key, such as "8A".
    var camelot: String
    var duration: Double

    static func make(_ url: URL) async throws -> TrackAnalysis {
        let samples = try await AudioSamples.mono(url)
        return try await offMain { try make(samples, rate: 22_050) }
    }

    static func make(_ samples: [Float], rate: Double) throws -> TrackAnalysis {
        guard samples.count > Int(rate * 3) else { throw ToolError("This is too short to find a tempo. It needs a few seconds.") }
        let (bpm, first) = try tempo(samples, rate: rate)
        let (key, camelot) = key(samples, rate: rate)
        return TrackAnalysis(bpm: bpm, firstBeat: first, key: key, camelot: camelot, duration: Double(samples.count) / rate)
    }

    /// The tempo is the beat spacing at which the track's onsets best line up with themselves.
    static func tempo(_ samples: [Float], rate: Double) throws -> (bpm: Double, firstBeat: Double) {
        let hop = 256, size = 1024, fps = rate / Double(hop)
        var onsets: [Float] = [], lows: [Float] = [], last = [Float](repeating: 0, count: size / 2)
        AudioSamples.spectra(samples, size: size, hop: hop) { _, magnitudes in
            var rise: Float = 0, low: Float = 0
            for i in 0..<magnitudes.count {
                let level = log(1 + magnitudes[i])
                let step = max(0, level - last[i])
                rise += step
                if i < 8 { low += step } // under about 170 Hz, where the kick is
                last[i] = level
            }
            onsets.append(rise)
            lows.append(low)
        }
        guard onsets.count > 8 else { throw ToolError("This is too short to find a tempo.") }
        onsets[0] = 0
        // Keep only what stands out from its surroundings.
        let radius = Int(fps * 0.2)
        var sums = [Float](repeating: 0, count: onsets.count + 1)
        for (i, v) in onsets.enumerated() { sums[i + 1] = sums[i] + v }
        let sharp = onsets.indices.map { i -> Float in
            let a = max(0, i - radius), b = min(onsets.count, i + radius + 1)
            return max(0, onsets[i] - (sums[b] - sums[a]) / Float(b - a))
        }
        guard (sharp.max() ?? 0) > 0.5 else { throw ToolError("There is no beat to measure here.") }

        let longest = min(sharp.count - 1, Int(fps * 60 / 60 * 4) + 2)
        var match = [Float](repeating: 0, count: longest + 1)
        sharp.withUnsafeBufferPointer { p in
            for lag in 1...longest {
                var dot: Float = 0
                vDSP_dotpr(p.baseAddress!, 1, p.baseAddress! + lag, 1, &dot, vDSP_Length(p.count - lag))
                match[lag] = dot / Float(p.count - lag)
            }
        }
        func at(_ lag: Double) -> Float {
            let i = Int(lag)
            guard i + 1 <= longest else { return 0 }
            let f = Float(lag - Double(i))
            return match[i] * (1 - f) + match[i + 1] * f
        }
        var best = 120.0, bestScore = -Float.infinity
        for bpm in stride(from: 60.0, through: 200.0, by: 0.1) {
            let lag = fps * 60 / bpm
            // Leans toward the middle of the range, where half and double tempo are told apart.
            let lean = Float(exp(-0.5 * pow(log2(bpm / 120) / 0.9, 2)))
            let score = (at(lag) + 0.5 * at(lag * 2) + 0.25 * at(lag * 4)) * lean
            if score > bestScore { bestScore = score; best = bpm }
        }
        // DJs count slow readings double (87 is 174) when the faster pulse is nearly as strong.
        if best < 90, at(fps * 30 / best) > 0.5 * at(fps * 60 / best) { best *= 2 }
        // A beat is only about forty steps long, so the exact tempo comes from how far apart beats many
        // beats from each other are.
        for beats in [8.0, 16, 32] {
            let guess = fps * 60 / best * beats
            let low = Int(guess * 0.99), high = Int((guess * 1.01).rounded(.up))
            guard low > 1, high < sharp.count / 2 else { break }
            let scores = sharp.withUnsafeBufferPointer { p in
                (low - 1...high + 1).map { lag -> Float in
                    var dot: Float = 0
                    vDSP_dotpr(p.baseAddress!, 1, p.baseAddress! + lag, 1, &dot, vDSP_Length(p.count - lag))
                    return dot / Float(p.count - lag)
                }
            }
            guard let top = (1..<scores.count - 1).max(by: { scores[$0] < scores[$1] }) else { break }
            let (before, peak, after) = (scores[top - 1], scores[top], scores[top + 1])
            let bend = before - 2 * peak + after
            let lag = Double(low - 1 + top) + (bend < 0 ? Double(0.5 * (before - after) / bend) : 0)
            best = fps * 60 * beats / lag
        }
        if abs(best - best.rounded()) < 0.15 { best.round() } else { best = (best * 10).rounded() / 10 }

        let period = fps * 60 / best
        // The beat falls where the kick does; off-beat hats would otherwise pull it half a beat over.
        lows[0] = 0
        let kicks = (lows.max() ?? 0) > 1 ? lows.indices.map { max(0, lows[$0] - (lows[max(0, $0 - 1)] + lows[min(lows.count - 1, $0 + 1)]) / 4) } : sharp
        var phase = 0, phaseScore = -Float.infinity
        for start in 0..<max(1, Int(period)) {
            var sum: Float = 0, t = Double(start)
            while Int(t) < kicks.count { sum += kicks[Int(t)]; t += period }
            if sum > phaseScore { phaseScore = sum; phase = start }
        }
        // An onset shows up when it enters the window, which is centred half a window later.
        var first = (Double(phase) * Double(hop) + Double(size) / 2) / rate
        let beat = 60 / best
        if first > beat - 0.06 { first -= beat }
        return (best, max(0, first))
    }

    /// How strongly each of the twelve notes sounds, matched against the usual shape of major and minor keys.
    static func key(_ samples: [Float], rate: Double) -> (String, String) {
        let size = 8192
        var chroma = [Float](repeating: 0, count: 12)
        AudioSamples.spectra(samples, size: size, hop: size / 2) { _, magnitudes in
            for bin in 1..<magnitudes.count {
                let hz = Double(bin) * rate / Double(size)
                guard hz >= 55, hz <= 2_000 else { continue }
                let note = Int((12 * log2(hz / 440)).rounded()) + 69
                chroma[((note % 12) + 12) % 12] += magnitudes[bin]
            }
        }
        let major: [Float] = [6.35, 2.23, 3.48, 2.33, 4.38, 4.09, 2.52, 5.19, 2.39, 3.66, 2.29, 2.88]
        let minor: [Float] = [6.33, 2.68, 3.52, 5.38, 2.60, 3.53, 2.54, 4.75, 3.98, 2.69, 3.34, 3.17]
        func correlation(_ a: [Float], _ b: [Float]) -> Float {
            let ma = vDSP.mean(a), mb = vDSP.mean(b)
            let x = a.map { $0 - ma }, y = b.map { $0 - mb }
            let d = sqrt(vDSP.sumOfSquares(x) * vDSP.sumOfSquares(y))
            return d > 0 ? vDSP.dot(x, y) / d : 0
        }
        var best = (score: -Float.infinity, root: 0, isMinor: false)
        for root in 0..<12 {
            let turned = (0..<12).map { chroma[($0 + root) % 12] }
            for (profile, isMinor) in [(major, false), (minor, true)] {
                let score = correlation(turned, profile)
                if score > best.score { best = (score, root, isMinor) }
            }
        }
        let names = ["C", "D♭", "D", "E♭", "E", "F", "F♯", "G", "A♭", "A", "B♭", "B"]
        return ("\(names[best.root]) \(best.isMinor ? "minor" : "major")", camelot(root: best.root, minor: best.isMinor))
    }

    /// A minor key shares its number with the major key three semitones up.
    static func camelot(root: Int, minor: Bool) -> String {
        let major = minor ? (root + 3) % 12 : root
        return "\((major * 7 % 12 + 7) % 12 + 1)\(minor ? "A" : "B")"
    }
}

/// What a track check measures.
struct AudioQuality: Sendable, Equatable {
    /// Integrated loudness, LUFS.
    var loudness: Double
    /// True peak, dBTP.
    var peak: Double
    /// Places where three or more samples in a row sit at full scale.
    var clipped: Int
    /// The highest frequency with real content, in Hz.
    var cutoff: Double
    var kilobits: Int
    /// Average level in dB across the spectrum, lowest frequency first, for the graph.
    var spectrum: [Float]

    enum Verdict: Sendable { case good, caution, poor }

    var bandwidth: (Verdict, String) {
        if cutoff < 16_500 { return (.poor, "Very little above \(Int(cutoff / 1000)) kHz. This sounds like a 128 kbps source or lower.") }
        if cutoff < 19_000 { return (.caution, "Content stops around \(Int(cutoff / 1000)) kHz, as a 192 kbps file or a filtered source would.") }
        return (.good, "Content reaches \(Int((cutoff / 1000).rounded())) kHz, the full range.")
    }
    var clipping: (Verdict, String) {
        if clipped > 100 { return (.poor, "Clips in \(clipped) places. Expect audible distortion on a loud system.") }
        if clipped > 0 { return (.caution, "Touches full scale in \(clipped) place\(clipped == 1 ? "" : "s").") }
        if peak > -0.1 { return (.caution, "No flat-topped samples, but the true peak is \(String(format: "%+.1f", peak)) dBTP.") }
        return (.good, "No clipping. True peak \(String(format: "%.1f", peak)) dBTP.")
    }
    var level: (Verdict, String) {
        let value = String(format: "%.1f LUFS", loudness)
        if loudness < -16 { return (.caution, "\(value) is quiet next to club tracks, which are usually around −9 to −6.") }
        if loudness > -5 { return (.caution, "\(value) is very loud and likely heavily limited.") }
        return (.good, "\(value) is a normal level.")
    }
    var overall: Verdict {
        let all = [bandwidth.0, clipping.0, level.0]
        return all.contains(.poor) ? .poor : all.contains(.caution) ? .caution : .good
    }

    static func make(_ url: URL) async throws -> AudioQuality {
        guard let ffmpeg = FFmpeg.path else { throw ToolError("FFmpeg isn't installed: brew install ffmpeg") }
        let report = try await Shell.capture(ffmpeg, ["-hide_banner", "-nostats", "-nostdin", "-i", url.path, "-vn",
                                                      "-af", "ebur128=peak=true", "-f", "null", "-"])
        // The summary comes last, after a running line for every moment of the track.
        let summary = report.stderr.components(separatedBy: "Summary:").last ?? ""
        func number(after label: String) -> Double? {
            summary.components(separatedBy: label).dropFirst().first?
                .split(whereSeparator: { $0.isWhitespace }).first.flatMap { Double($0) }
        }
        guard let loudness = number(after: "I:"), let peak = number(after: "Peak:") else {
            throw ToolError("Couldn't measure this file.")
        }
        let samples = try await AudioSamples.mono(url, rate: 44_100, limit: 600)
        let clipped = try await offMain { clippedRuns(url) }
        let (cutoff, spectrum) = try await offMain { bandwidth(samples, rate: 44_100) }
        let seconds = await FFmpeg.duration(url)
        let bytes = Double((try? url.resourceValues(forKeys: [.fileSizeKey]).fileSize) ?? 0)
        return AudioQuality(loudness: loudness, peak: peak, clipped: clipped, cutoff: cutoff,
                            kilobits: seconds > 0 ? Int(bytes * 8 / seconds / 1000) : 0, spectrum: spectrum)
    }

    static func bandwidth(_ samples: [Float], rate: Double) -> (cutoff: Double, spectrum: [Float]) {
        let size = 4096
        var sum = [Float](repeating: 0, count: size / 2)
        var frames = 0
        AudioSamples.spectra(samples, size: size, hop: size * 4) { _, magnitudes in
            vDSP.add(sum, magnitudes, result: &sum)
            frames += 1
        }
        guard frames > 0 else { return (0, []) }
        let levels = sum.map { 20 * log10($0 / Float(frames) / Float(size / 4) + 1e-9) }
        let perBin = rate / Double(size)
        let middle = levels[Int(1_000 / perBin)...Int(5_000 / perBin)].sorted()
        // Real content, even quiet cymbals, stays within 50 dB of the middle; an encoder's filter doesn't.
        let floor = middle[middle.count / 2] - 50
        let top = levels.indices.last { levels[$0] > floor } ?? 0
        let graph = stride(from: 0, to: levels.count, by: 16).map { levels[$0..<min($0 + 16, levels.count)].max() ?? -180 }
        return (Double(top) * perBin, graph)
    }

    /// Runs of full-scale samples, counted per channel. 0 for formats Core Audio can't open.
    static func clippedRuns(_ url: URL) -> Int {
        guard let file = try? AVAudioFile(forReading: url),
              let buffer = AVAudioPCMBuffer(pcmFormat: file.processingFormat, frameCapacity: 65_536) else { return 0 }
        var runs = [Int](repeating: 0, count: Int(file.processingFormat.channelCount))
        var total = 0
        while file.framePosition < file.length, (try? file.read(into: buffer)) != nil, buffer.frameLength > 0,
              let data = buffer.floatChannelData {
            for channel in runs.indices {
                for i in 0..<Int(buffer.frameLength) {
                    // A run is signed, so a jump from one extreme to the other starts a new one.
                    let sample = data[channel][i]
                    if abs(sample) >= 0.999 {
                        runs[channel] = sample > 0 ? max(0, runs[channel]) + 1 : min(0, runs[channel]) - 1
                        if abs(runs[channel]) == 3 { total += 1 }
                    } else { runs[channel] = 0 }
                }
            }
        }
        return total
    }
}

/// Speeds up, slows down and re-pitches audio with Apple's time-pitch unit.
enum TimePitch {
    /// An engine playing `file` through the unit, ready to start.
    static func chain(_ file: AVAudioFile, speed: Double, semitones: Double) -> (AVAudioEngine, AVAudioPlayerNode, AVAudioUnitTimePitch) {
        let engine = AVAudioEngine(), player = AVAudioPlayerNode(), unit = AVAudioUnitTimePitch()
        unit.rate = Float(speed)
        unit.pitch = Float(semitones * 100)
        unit.overlap = 16
        engine.attach(player)
        engine.attach(unit)
        engine.connect(player, to: unit, format: file.processingFormat)
        engine.connect(unit, to: engine.mainMixerNode, format: file.processingFormat)
        return (engine, player, unit)
    }

    static func render(_ url: URL, speed: Double, semitones: Double, to out: URL, settings: [String: Any]) throws {
        let file = try AVAudioFile(forReading: url)
        let (engine, player, _) = chain(file, speed: speed, semitones: semitones)
        try engine.enableManualRenderingMode(.offline, format: file.processingFormat, maximumFrameCount: 4096)
        try engine.start()
        player.scheduleFile(file, at: nil)
        player.play()
        defer { engine.stop() }
        guard let buffer = AVAudioPCMBuffer(pcmFormat: engine.manualRenderingFormat, frameCapacity: 4096) else {
            throw ToolError("Couldn't process this audio.")
        }
        let output = try AVAudioFile(forWriting: out, settings: settings, commonFormat: file.processingFormat.commonFormat,
                                     interleaved: file.processingFormat.isInterleaved)
        let total = AVAudioFramePosition(Double(file.length) / speed)
        while engine.manualRenderingSampleTime < total {
            try Task.checkCancellation()
            let wanted = AVAudioFrameCount(min(4096, total - engine.manualRenderingSampleTime))
            guard try engine.renderOffline(wanted, to: buffer) == .success else { throw ToolError("Couldn't process this audio.") }
            try output.write(from: buffer)
        }
    }
}

/// Cuts a track into loops of whole bars.
enum LoopCutter {
    /// Where each loop starts, in seconds: whole loops only, four beats to a bar.
    static func starts(bpm: Double, bars: Int, firstBeat: Double, duration: Double) -> [Double] {
        let length = Double(bars * 4) * 60 / bpm
        guard bpm > 0, length > 0, duration > 0 else { return [] }
        return Array(stride(from: firstBeat, to: duration - length + 0.05, by: length).prefix(500))
    }

    static func export(_ url: URL, bpm: Double, bars: Int, firstBeat: Double) throws -> URL {
        let file = try AVAudioFile(forReading: url)
        let rate = file.processingFormat.sampleRate
        let starts = starts(bpm: bpm, bars: bars, firstBeat: firstBeat, duration: Double(file.length) / rate)
        guard !starts.isEmpty else { throw ToolError("The track is shorter than one loop. Choose fewer bars.") }
        let frames = AVAudioFrameCount((Double(bars * 4) * 60 / bpm * rate).rounded())
        let folder = try OutputPath.folder(beside: url, suffix: " loops")
        do {
            let settings: [String: Any] = [AVFormatIDKey: kAudioFormatLinearPCM, AVSampleRateKey: rate,
                                           AVNumberOfChannelsKey: file.processingFormat.channelCount,
                                           AVLinearPCMBitDepthKey: 24, AVLinearPCMIsFloatKey: false]
            let name = url.deletingPathExtension().lastPathComponent
            let tempo = bpm == bpm.rounded() ? "\(Int(bpm))" : String(format: "%.1f", bpm)
            for (i, start) in starts.enumerated() {
                try Task.checkCancellation()
                guard let buffer = AVAudioPCMBuffer(pcmFormat: file.processingFormat, frameCapacity: frames) else { break }
                file.framePosition = AVAudioFramePosition((start * rate).rounded())
                try file.read(into: buffer, frameCount: frames)
                let out = folder.appendingPathComponent("\(name) \(tempo)bpm \(bars)bar \(String(format: "%02d", i + 1)).wav")
                let output = try AVAudioFile(forWriting: out, settings: settings, commonFormat: file.processingFormat.commonFormat,
                                             interleaved: file.processingFormat.isInterleaved)
                try output.write(from: buffer)
            }
        } catch {
            try? FileManager.default.removeItem(at: folder) // ours, made above
            throw error
        }
        return folder
    }
}

/// Reading and writing the tags players and DJ software show.
struct AudioTags: Sendable, Equatable {
    var title = "", artist = "", album = "", genre = "", year = "", bpm = "", key = "", comment = ""

    /// Each tag's name when reading, and what FFmpeg calls it when writing to this kind of file.
    private static func names(for ext: String) -> [(WritableKeyPath<AudioTags, String> & Sendable, read: [String], write: String)] {
        let id3 = ["mp3", "aif", "aiff"].contains(ext)
        return [(\.title, ["title"], "title"), (\.artist, ["artist"], "artist"), (\.album, ["album"], "album"),
                (\.genre, ["genre"], "genre"), (\.year, ["date", "year", "TYER"], "date"),
                (\.bpm, ["TBPM", "bpm", "tmpo"], id3 ? "TBPM" : "BPM"),
                (\.key, ["TKEY", "initialkey", "key"], id3 ? "TKEY" : "INITIALKEY"),
                (\.comment, ["comment"], "comment")]
    }

    /// MP4 audio keeps only the standard tags, so BPM and key can't be written there.
    static func keepsBPMAndKey(_ ext: String) -> Bool { ["mp3", "flac", "aif", "aiff", "ogg", "opus"].contains(ext.lowercased()) }
    static func keepsArtwork(_ ext: String) -> Bool { ["mp3", "flac", "m4a"].contains(ext.lowercased()) }

    static func read(_ url: URL) async -> AudioTags {
        guard let probe = FFmpeg.probe,
              let data = try? await Shell.run(probe, ["-v", "error", "-show_entries", "format_tags:stream_tags", "-of", "json", url.path]),
              let json = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else { return AudioTags() }
        var found: [String: String] = [:]
        // Ogg keeps its tags on the stream; everything else on the file, which wins.
        let streams = (json["streams"] as? [[String: Any]] ?? []).compactMap { $0["tags"] as? [String: String] }
        for tags in streams + [(json["format"] as? [String: Any])?["tags"] as? [String: String] ?? [:]] {
            for (k, v) in tags { found[k.lowercased()] = v }
        }
        var tags = AudioTags()
        for (path, read, _) in names(for: url.pathExtension.lowercased()) {
            tags[keyPath: path] = read.lazy.compactMap { found[$0.lowercased()] }.first ?? ""
        }
        return tags
    }

    /// A tagged copy beside the original. Empty fields keep what the file already has.
    static func write(_ tags: AudioTags, artwork: URL?, to url: URL, suffix: String = " tagged") async throws -> URL {
        let ext = url.pathExtension.lowercased()
        let out = OutputPath.beside(url, suffix: suffix)
        let art = keepsArtwork(ext) ? artwork : nil
        var args = ["-i", url.path]
        if let art { args += ["-i", art.path, "-map", "0:a", "-map", "1:v", "-disposition:v", "attached_pic",
                              "-metadata:s:v", "comment=Cover (front)"] }
        else { args += ["-map", "0"] }
        args += ["-c", "copy", "-map_metadata", "0"]
        for (path, _, write) in names(for: ext) {
            let value = tags[keyPath: path].trimmingCharacters(in: .whitespaces)
            guard !value.isEmpty else { continue }
            args += ["-metadata", "\(write)=\(value)"]
        }
        if ext == "mp3" { args += ["-id3v2_version", "3"] }
        if ["aif", "aiff"].contains(ext) { args += ["-write_id3v2", "1"] }
        try await FFmpeg.run(args + [out.path])
        return out
    }
}

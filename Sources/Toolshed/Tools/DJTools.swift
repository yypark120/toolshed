import SwiftUI
import AppKit
import AVFoundation
import UniformTypeIdentifiers

/// The player for a tool's chosen file, shown until the tool has results of its own.
private struct TrackStage: View {
    let url: URL
    @State private var player = AVPlayer()

    var body: some View {
        VStack(spacing: 12) {
            Text(url.lastPathComponent).font(.headline).lineLimit(1).truncationMode(.middle)
            AudioPlayerView(player: player, url: url).frame(maxHeight: 280)
        }
        .padding(24)
        .frame(maxWidth: 640)
        .task(id: url) { player.replaceCurrentItem(with: AVPlayerItem(url: url)) }
        .onDisappear { player.pause() }
    }
}

private extension AudioQuality.Verdict {
    var color: Color { switch self { case .good: .green; case .caution: .orange; case .poor: .red } }
    var symbol: String { switch self { case .good: "checkmark.circle.fill"; case .caution: "exclamationmark.triangle.fill"; case .poor: "xmark.octagon.fill" } }
    var title: String { switch self { case .good: "Ready to play"; case .caution: "Worth a listen"; case .poor: "Find a better copy" } }
}

/// Cards arrive one after another.
private struct Arrive: ViewModifier {
    let index: Int
    @State private var shown = false
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    func body(content: Content) -> some View {
        content
            .opacity(shown || reduceMotion ? 1 : 0)
            .offset(y: shown || reduceMotion ? 0 : 10)
            .onAppear { withAnimation(.smooth(duration: 0.4).delay(Double(min(index, 8)) * 0.06)) { shown = true } }
    }
}

// MARK: - BPM Finder

struct BPMFinderTool: View {
    @Environment(\.madeFile) private var madeFile
    @State var files: [URL]
    @State private var found: [URL: TrackAnalysis] = [:]
    @State private var tagged: String?
    @State private var tagging = false
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    private var rows: [(URL, TrackAnalysis)] { files.compactMap { url in found[url].map { (url, $0) } } }

    var body: some View {
        FileBatchView(accepted: [.audio, .movie], actionTitle: "Find BPM and Key", files: $files, savesNothing: true) {
            Button("Copy List", systemImage: "doc.on.doc") {
                NSPasteboard.general.clearContents()
                NSPasteboard.general.setString(rows.map { "\($0.0.lastPathComponent)\t\(Self.tempo($0.1.bpm))\t\($0.1.key)\t\($0.1.camelot)" }
                    .joined(separator: "\n"), forType: .string)
            }
            .disabled(rows.isEmpty)
            Button("Save Tagged Copies", systemImage: "tag") { Task { await tag() } }
                .disabled(rows.isEmpty || tagging)
            Text("Copies carry the BPM and key tags. MP3, FLAC and AIFF keep them; M4A and WAV don't.")
                .font(.caption).foregroundStyle(.secondary)
            if let tagged { Text(tagged).font(.caption) }
        } process: { url in
            found[url] = try await TrackAnalysis.make(url)
            return url
        }
        .stage(replacesResults: true, key: found.count, stage)
        .working("Listening…")
    }

    private var stage: AnyView? {
        if rows.isEmpty { return files.first.map { AnyView(TrackStage(url: $0)) } }
        return AnyView(ScrollView {
            VStack(spacing: 10) {
                ForEach(Array(rows.enumerated()), id: \.element.0) { index, row in
                    card(row.0, row.1).modifier(Arrive(index: index))
                }
                Text("Estimates from the audio. Half or double tempo is the usual miss, and keys are less certain than tempo.")
                    .font(.caption).foregroundStyle(.secondary).multilineTextAlignment(.center)
            }
            .padding(4)
        })
    }

    private func card(_ url: URL, _ track: TrackAnalysis) -> some View {
        HStack(spacing: 16) {
            BeatDot(bpm: track.bpm, reduceMotion: reduceMotion)
            VStack(alignment: .leading, spacing: 2) {
                Text(url.deletingPathExtension().lastPathComponent).font(.headline).lineLimit(1).truncationMode(.middle)
                Text("\(track.key) · \(Timecode.format(track.duration.rounded()))").font(.callout).foregroundStyle(.secondary)
            }
            Spacer()
            Text(track.camelot).font(.title2.bold()).monospacedDigit()
                .padding(.horizontal, 10).padding(.vertical, 4)
                .background(Color(hue: (Double(Int(track.camelot.dropLast()) ?? 1) - 1) / 12, saturation: 0.55, brightness: 0.75).opacity(0.35),
                            in: .rect(cornerRadius: 8))
                .help("Camelot key: neighbouring numbers mix well")
            VStack(alignment: .trailing, spacing: 0) {
                Text(Self.tempo(track.bpm)).font(.system(size: 30, weight: .bold, design: .rounded)).monospacedDigit()
                Text("BPM").font(.caption).foregroundStyle(.secondary)
            }
            .frame(minWidth: 76, alignment: .trailing)
        }
        .padding(14)
        .background(.quinary, in: .rect(cornerRadius: 14))
        .accessibilityElement(children: .combine)
    }

    static func tempo(_ bpm: Double) -> String { bpm == bpm.rounded() ? "\(Int(bpm))" : String(format: "%.1f", bpm) }

    private func tag() async {
        tagging = true
        defer { tagging = false }
        let started = Date()
        var made: [URL] = []
        var skipped = 0
        for (url, track) in rows {
            guard AudioTags.keepsBPMAndKey(url.pathExtension) else { skipped += 1; continue }
            var tags = AudioTags()
            tags.bpm = Self.tempo(track.bpm)
            tags.key = track.camelot
            if let out = try? await AudioTags.write(tags, artwork: nil, to: url) { made.append(out) } else { skipped += 1 }
        }
        SaveUndo.shared.record(made, since: started)
        // In a workspace the tagged copy is the file to go on with.
        if let first = made.first { madeFile?(first) }
        tagged = "Saved \(made.count) tagged cop\(made.count == 1 ? "y" : "ies") beside the originals."
            + (skipped > 0 ? " \(skipped) couldn't hold the tags." : "")
    }
}

/// Pulses at the track's tempo.
private struct BeatDot: View {
    let bpm: Double
    let reduceMotion: Bool

    var body: some View {
        TimelineView(.animation(minimumInterval: 1 / 30, paused: reduceMotion)) { context in
            let beat = context.date.timeIntervalSinceReferenceDate * bpm / 60
            let fade = reduceMotion ? 0 : pow(1 - (beat - beat.rounded(.down)), 3)
            Circle().fill(Color.app.opacity(0.35 + 0.65 * fade))
                .frame(width: 14, height: 14)
                .scaleEffect(1 + 0.45 * fade)
                .frame(width: 24, height: 24)
        }
        .accessibilityHidden(true)
    }
}

// MARK: - Quality Check

struct AudioQualityTool: View {
    @State var files: [URL]
    @State private var found: [URL: AudioQuality] = [:]

    var body: some View {
        Requires(tool: "ffmpeg") {
            FileBatchView(accepted: [.audio, .movie], actionTitle: "Check Quality", files: $files, savesNothing: true,
                          options: {
                Text("Measures loudness, clipping and how high the sound really goes. It can't tell how good a mix is.")
                    .font(.caption).foregroundStyle(.secondary)
            }, process: { url in
                found[url] = try await AudioQuality.make(url)
                return url
            })
            .stage(replacesResults: true, key: found.count, stage)
            .working("Measuring…")
        }
    }

    private var stage: AnyView? {
        let rows = files.compactMap { url in found[url].map { (url, $0) } }
        if rows.isEmpty { return files.first.map { AnyView(TrackStage(url: $0)) } }
        return AnyView(ScrollView {
            VStack(spacing: 12) {
                ForEach(Array(rows.enumerated()), id: \.element.0) { index, row in
                    QualityCard(url: row.0, quality: row.1).modifier(Arrive(index: index))
                }
            }
            .padding(4)
        })
    }
}

private struct QualityCard: View {
    let url: URL
    let quality: AudioQuality
    @State private var drawn = 0.0
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack {
                Image(systemName: quality.overall.symbol).font(.title2).foregroundStyle(quality.overall.color)
                    .symbolEffect(.bounce, value: drawn > 0)
                VStack(alignment: .leading) {
                    Text(quality.overall.title).font(.headline)
                    Text("\(url.lastPathComponent) · \(quality.kilobits) kbps").font(.callout).foregroundStyle(.secondary)
                        .lineLimit(1).truncationMode(.middle)
                }
            }
            Canvas { context, size in
                let values = quality.spectrum
                guard values.count > 1 else { return }
                let top = values.max() ?? 0
                func point(_ i: Int) -> CGPoint {
                    CGPoint(x: size.width * Double(i) / Double(values.count - 1),
                            y: size.height * Double(min(1, max(0, (top - values[i]) / 90))))
                }
                var line = Path()
                line.move(to: point(0))
                for i in 1..<values.count { line.addLine(to: point(i)) }
                context.stroke(line.trimmedPath(from: 0, to: drawn), with: .color(quality.bandwidth.0.color), lineWidth: 1.5)
                let x = size.width * quality.cutoff / 22_050
                context.stroke(Path { $0.move(to: CGPoint(x: x, y: 0)); $0.addLine(to: CGPoint(x: x, y: size.height)) },
                               with: .color(.secondary.opacity(drawn)), style: StrokeStyle(lineWidth: 1, dash: [4, 3]))
            }
            .frame(height: 70)
            .accessibilityHidden(true)
            HStack { Text("0 Hz"); Spacer(); Text("22 kHz") }.font(.caption2).foregroundStyle(.secondary)
            ForEach(Array([("Range", quality.bandwidth), ("Clipping", quality.clipping), ("Loudness", quality.level)].enumerated()), id: \.offset) { _, row in
                HStack(alignment: .firstTextBaseline, spacing: 8) {
                    Image(systemName: row.1.0.symbol).foregroundStyle(row.1.0.color)
                    Text(row.0).bold().frame(width: 70, alignment: .leading)
                    Text(row.1.1).fixedSize(horizontal: false, vertical: true)
                }
                .font(.callout)
            }
        }
        .padding(14)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(.quinary, in: .rect(cornerRadius: 14))
        .task {
            if reduceMotion { drawn = 1; return }
            // A Canvas doesn't animate by itself, so the line is drawn in steps.
            for step in 1...30 {
                try? await Task.sleep(for: .milliseconds(20))
                drawn = 1 - pow(1 - Double(step) / 30, 3)
            }
        }
    }
}

// MARK: - Tag Editor

struct TagEditorTool: View {
    @State var files: [URL]
    @State private var tags = AudioTags()
    @State private var artwork: URL?
    /// The file the fields were filled from, so reselecting doesn't throw away typing.
    @State private var loaded: URL?

    private var single: Bool { files.count == 1 }

    var body: some View {
        Requires(tool: "ffmpeg") {
            FileBatchView(accepted: [.audio], actionTitle: "Save Tagged Copies", files: $files, options: { fields },
                          process: { [tags, artwork, single] url in
                var tags = tags
                if !single { tags.title = "" }
                return try await AudioTags.write(tags, artwork: artwork, to: url)
            })
            .stage(key: "\(tags)", files.isEmpty ? nil : card)
        }
        .task(id: files) {
            // One file shows its own tags to edit; several start blank.
            guard files.first != loaded || !single else { return }
            loaded = single ? files.first : nil
            tags = if let url = loaded { await AudioTags.read(url) } else { AudioTags() }
        }
    }

    @ViewBuilder private var fields: some View {
        names
        numbers
        artworkButtons
        notes
    }

    @ViewBuilder private var names: some View {
        if single { TextField("Title", text: $tags.title) }
        TextField("Artist", text: $tags.artist)
        TextField("Album", text: $tags.album)
        TextField("Genre", text: $tags.genre)
    }

    @ViewBuilder private var numbers: some View {
        HStack {
            TextField("Year", text: $tags.year)
            TextField("BPM", text: $tags.bpm)
            TextField("Key", text: $tags.key)
        }
        TextField("Comment", text: $tags.comment)
    }

    private var artworkButtons: some View {
        HStack {
            Button("Cover Art…") { artwork = ChosenItem.panel([.jpeg, .png]).first ?? artwork }
            if artwork != nil { Button("Remove") { artwork = nil } }
        }
    }

    @ViewBuilder private var notes: some View {
        if !single { Text("Filled fields apply to every file. Empty ones keep what each file has.").font(.caption).foregroundStyle(.secondary) }
        if files.contains(where: { !AudioTags.keepsBPMAndKey($0.pathExtension) }) {
            Text("M4A and WAV files can't hold BPM and key tags.").font(.caption).foregroundStyle(.secondary)
        }
    }

    /// The track as a player would show it, updating as you type.
    private var card: some View {
        VStack(spacing: 14) {
            ZStack {
                RoundedRectangle(cornerRadius: 16).fill(.quaternary)
                if let artwork, let image = NSImage(contentsOf: artwork) {
                    Image(nsImage: image).resizable().scaledToFill().transition(.scale(scale: 0.9).combined(with: .opacity))
                } else {
                    Image(systemName: "music.note").font(.system(size: 56)).foregroundStyle(.secondary)
                }
            }
            .frame(width: 200, height: 200)
            .clipShape(.rect(cornerRadius: 16))
            .animation(.smooth(duration: 0.35), value: artwork)
            VStack(spacing: 4) {
                Text(single ? (tags.title.isEmpty ? files[0].deletingPathExtension().lastPathComponent : tags.title) : "\(files.count) tracks")
                    .font(.title2.bold())
                Text(tags.artist.isEmpty ? "Unknown artist" : tags.artist).foregroundStyle(.secondary)
                Text([tags.album, tags.genre, tags.year, tags.bpm.isEmpty ? "" : "\(tags.bpm) BPM", tags.key]
                    .filter { !$0.isEmpty }.joined(separator: " · ")).font(.callout).foregroundStyle(.secondary)
            }
            .contentTransition(.opacity)
            .animation(.smooth(duration: 0.2), value: tags)
            .multilineTextAlignment(.center)
        }
        .padding(24)
    }
}

// MARK: - Tempo and Pitch

/// Plays a file at the chosen speed and pitch while the sliders move.
@MainActor @Observable
private final class TempoPreview {
    private(set) var playing = false
    @ObservationIgnored private var engine: AVAudioEngine?
    @ObservationIgnored private var unit: AVAudioUnitTimePitch?
    @ObservationIgnored private var turn = 0

    func start(_ url: URL, speed: Double, semitones: Double) throws {
        stop()
        let file = try AVAudioFile(forReading: url)
        let (engine, player, unit) = TimePitch.chain(file, speed: speed, semitones: semitones)
        try engine.start()
        let mine = turn
        player.scheduleFile(file, at: nil, completionCallbackType: .dataPlayedBack) { [weak self] _ in
            Task { @MainActor in if self?.turn == mine { self?.stop() } }
        }
        player.play()
        self.engine = engine
        self.unit = unit
        playing = true
    }

    func update(speed: Double, semitones: Double) {
        unit?.rate = Float(speed)
        unit?.pitch = Float(semitones * 100)
    }

    func stop() {
        turn += 1
        engine?.stop()
        engine = nil
        unit = nil
        playing = false
    }
}

struct TempoPitchTool: View {
    enum Format: String, CaseIterable { case wav = "WAV", m4a = "M4A" }
    @State var files: [URL]
    @AppStorage("TempoPitchTool.format") private var format = Format.wav
    @State private var percent = 100.0
    @State private var semitones = 0.0
    @State private var sourceBPM: Double?
    @State private var targetBPM = ""
    @State private var preview = TempoPreview()
    @State private var failed: String?
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    static func change(_ url: URL, percent: Double, semitones: Double, format: Format) async throws -> URL {
        guard percent != 100 || semitones != 0 else { throw ToolError("Change the tempo or the pitch first.") }
        let out = OutputPath.beside(url, suffix: Self.suffix(percent: percent, semitones: semitones), ext: format.rawValue.lowercased())
        try await offMain {
            let file = try AVAudioFile(forReading: url)
            var settings: [String: Any] = [AVSampleRateKey: file.processingFormat.sampleRate,
                                           AVNumberOfChannelsKey: file.processingFormat.channelCount]
            if format == .wav {
                settings[AVFormatIDKey] = kAudioFormatLinearPCM
                settings[AVLinearPCMBitDepthKey] = 24
                settings[AVLinearPCMIsFloatKey] = false
            } else {
                settings[AVFormatIDKey] = kAudioFormatMPEG4AAC
                settings[AVEncoderBitRateKey] = 256_000
            }
            do { try TimePitch.render(url, speed: percent / 100, semitones: semitones, to: out, settings: settings) }
            catch { try? FileManager.default.removeItem(at: out); throw error }
        }
        return out
    }

    var body: some View {
        FileBatchView(accepted: [.audio], actionTitle: "Save", files: $files, options: {
            dial("Tempo", $percent, in: 50...150, snap: 0.5, unit: "%")
            dial("Pitch", $semitones, in: -12...12, snap: 1, unit: "st")
            if let sourceBPM {
                HStack {
                    TextField("Target BPM", text: $targetBPM).onSubmit { match(sourceBPM) }
                    Button("Match") { match(sourceBPM) }.disabled(Double(targetBPM) == nil)
                }
                if files.count > 1 { Text("The BPM shown is the first file's.").font(.caption).foregroundStyle(.secondary) }
            }
            Picker("Save as", selection: $format) { ForEach(Format.allCases, id: \.self) { Text($0.rawValue) } }.pickerStyle(.segmented)
            Button("Reset") { percent = 100; semitones = 0 }.disabled(percent == 100 && semitones == 0)
        }, process: { [percent, semitones, format] url in
            try await Self.change(url, percent: percent, semitones: semitones, format: format)
        })
        .stage(key: "\(percent)|\(semitones)", files.first.map(stage))
        .task(id: files.first) {
            preview.stop()
            sourceBPM = nil
            guard let url = files.first, let found = try? await TrackAnalysis.make(url), !Task.isCancelled else { return }
            sourceBPM = found.bpm
        }
        .onChange(of: percent) { preview.update(speed: percent / 100, semitones: semitones) }
        .onChange(of: semitones) { preview.update(speed: percent / 100, semitones: semitones) }
        .onDisappear { preview.stop() }
    }

    static func suffix(percent: Double, semitones: Double) -> String {
        var parts = ""
        if percent != 100 { parts += " \(percent.formatted())pct" }
        if semitones != 0 { parts += " \(semitones > 0 ? "+" : "")\(semitones.formatted())st" }
        return parts
    }

    /// A slider for dragging and a box for typing an exact value, with the name above both.
    private func dial(_ title: String, _ value: Binding<Double>, in range: ClosedRange<Double>, snap: Double, unit: String) -> some View {
        let kept = Binding(get: { value.wrappedValue }, set: { value.wrappedValue = min(range.upperBound, max(range.lowerBound, $0)) })
        // Dragging lands on round steps; typing can be as exact as it likes.
        let dragged = Binding(get: { value.wrappedValue }, set: { kept.wrappedValue = ($0 / snap).rounded() * snap })
        return VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 6) {
                Text(title)
                Spacer()
                TextField(title, value: kept, format: .number.precision(.fractionLength(0...2)))
                    .labelsHidden()
                    .textFieldStyle(.roundedBorder)
                    .multilineTextAlignment(.trailing)
                    .monospacedDigit()
                    .frame(width: 70)
                Text(unit).foregroundStyle(.secondary).frame(width: 18, alignment: .leading)
            }
            Slider(value: dragged, in: range) { Text(title) }.labelsHidden()
        }
        .padding(.bottom, 4)
    }

    private func match(_ source: Double) {
        guard let target = Double(targetBPM), target > 0 else { return }
        percent = min(150, max(50, (target / source * 10_000).rounded() / 100))
    }

    private func stage(_ url: URL) -> some View {
        VStack(spacing: 24) {
            Text(url.lastPathComponent).font(.headline).lineLimit(1).truncationMode(.middle)
            HStack(spacing: 16) {
                readout("\(percent.formatted())%", "tempo", percent)
                if let sourceBPM { readout(BPMFinderTool.tempo((sourceBPM * percent).rounded() / 100), "BPM", percent) }
                readout("\(semitones > 0 ? "+" : "")\(semitones.formatted())", "semitones", semitones)
            }
            Button {
                if preview.playing { return preview.stop() }
                do { try preview.start(url, speed: percent / 100, semitones: semitones); failed = nil }
                catch { failed = "Can't preview this format." }
            } label: {
                Label(preview.playing ? "Stop" : "Preview", systemImage: preview.playing ? "stop.fill" : "play.fill")
                    .contentTransition(.symbolEffect(.replace))
            }
            .buttonStyle(.glass)
            .controlSize(.large)
            Image(systemName: "waveform")
                .font(.system(size: 40))
                .foregroundStyle(preview.playing ? Color.app : .secondary)
                .symbolEffect(.variableColor.iterative, options: .speed(percent / 100), isActive: preview.playing && !reduceMotion)
                .accessibilityHidden(true)
            if let failed { Text(failed).foregroundStyle(.red) }
        }
        .padding(24)
    }

    private func readout(_ value: String, _ label: String, _ number: Double) -> some View {
        VStack(spacing: 2) {
            Text(value).font(.system(size: 34, weight: .bold, design: .rounded)).monospacedDigit()
                .contentTransition(.numericText(value: number))
                .animation(reduceMotion ? nil : .snappy, value: value)
            Text(label).font(.caption).foregroundStyle(.secondary)
        }
        .frame(minWidth: 110)
        .padding(.vertical, 12)
        .background(.quinary, in: .rect(cornerRadius: 14))
    }
}

// MARK: - Loop Chopper

struct LoopChopperTool: View {
    @State var files: [URL]
    @State private var url: URL?
    @State private var player = AVPlayer()
    @State private var bpm = 0.0
    @State private var firstBeat = 0.0
    @State private var duration = 0.0
    @AppStorage("LoopChopperTool.bars") private var bars = 4
    @State private var listening = false
    @State private var message: String?
    @State private var saved: URL?
    @State private var saving = false
    @State private var auditioning: Int?
    @State private var stopObserver: Any?

    init(files: [URL]) {
        _files = State(initialValue: files)
        _url = State(initialValue: files.first)
    }

    private var starts: [Double] { LoopCutter.starts(bpm: bpm, bars: bars, firstBeat: firstBeat, duration: duration) }
    private var length: Double { bpm > 0 ? Double(bars * 4) * 60 / bpm : 0 }

    var body: some View {
        ToolLayout(onDrop: { urls in if let audio = urls.first(where: Self.isAudio) { url = audio } }) {
            if let url {
                VStack(spacing: 12) {
                    SavedResult(url: $saved, originals: url.deletingLastPathComponent(), preview: false)
                    AudioPlayerView(player: player, url: url, marks: duration > 0 ? (starts + [starts.last.map { $0 + length }].compactMap { $0 }).map { $0 / duration } : [])
                        .frame(maxHeight: 250)
                    if listening { ProgressView("Finding the beat…").controlSize(.small) }
                    ScrollView {
                        LazyVGrid(columns: [GridItem(.adaptive(minimum: 84), spacing: 8)], spacing: 8) {
                            ForEach(Array(starts.enumerated()), id: \.offset) { i, start in
                                Button { audition(i, start) } label: {
                                    VStack(spacing: 4) {
                                        Image(systemName: auditioning == i ? "speaker.wave.2.fill" : "repeat")
                                            .contentTransition(.symbolEffect(.replace))
                                        Text("Loop \(i + 1)").font(.caption)
                                    }
                                    .frame(maxWidth: .infinity).padding(.vertical, 8)
                                    .background(auditioning == i ? AnyShapeStyle(Color.app.opacity(0.3)) : AnyShapeStyle(.quinary), in: .rect(cornerRadius: 10))
                                    .contentShape(.rect)
                                }
                                .buttonStyle(.plain)
                                .help("Play \(Timecode.format(start.rounded()))")
                                .modifier(Arrive(index: i))
                            }
                        }
                        .id("\(bars)|\(bpm)")
                    }
                }
                .padding(16)
            } else {
                EmptyStage(title: "Drop a Track Here", symbol: "repeat") { Button("Choose…", action: choose) }
            }
        } controls: {
            ChosenItem(url: url, prompt: "No track chosen", choose: choose)
            Picker("Bars per loop", selection: $bars) { ForEach([1, 2, 4, 8, 16], id: \.self) { Text("\($0)").tag($0) } }
                .pickerStyle(.segmented)
            HStack {
                Text("BPM")
                TextField("BPM", value: $bpm, format: .number.precision(.fractionLength(0...2))).textFieldStyle(.roundedBorder)
                Button("½") { bpm /= 2 }.help("Half tempo")
                Button("×2") { bpm *= 2 }.help("Double tempo")
            }
            Stepper("First beat at \(firstBeat, format: .number.precision(.fractionLength(2))) s", value: $firstBeat, in: 0...max(0, duration), step: 0.01)
            Text("\(starts.count) loop\(starts.count == 1 ? "" : "s") of \(length, format: .number.precision(.fractionLength(1))) s, saved as 24-bit WAV.")
                .font(.caption).foregroundStyle(.secondary)
            if let message { Text(message).foregroundStyle(.red) }
        } actions: {
            Button(saving ? "Saving…" : "Export Loops") { Task { await export() } }
                .buttonStyle(.glassProminent).keyboardShortcut(.return, modifiers: .command)
                .disabled(starts.isEmpty || saving)
        }
        .task(id: url) { await open() }
        .onChange(of: bars) { stopAudition() }
        .onDisappear { stopAudition() }
    }

    private static func isAudio(_ url: URL) -> Bool { UTType(filenameExtension: url.pathExtension)?.conforms(to: .audio) == true }

    private func choose() { url = ChosenItem.panel([.audio]).first ?? url }

    private func open() async {
        stopAudition()
        saved = nil; message = nil; bpm = 0; firstBeat = 0; duration = 0
        guard let url else { return }
        player.replaceCurrentItem(with: AVPlayerItem(url: url))
        listening = true
        defer { listening = false }
        do {
            let found = try await TrackAnalysis.make(url)
            guard !Task.isCancelled else { return }
            bpm = found.bpm; firstBeat = (found.firstBeat * 100).rounded() / 100; duration = found.duration
        } catch {
            guard !Task.isCancelled else { return }
            message = "\(error.localizedDescription) Type the BPM to cut anyway."
            duration = (try? await AVURLAsset(url: url).load(.duration).seconds) ?? 0
        }
    }

    private func stopAudition() {
        if let stopObserver { player.removeTimeObserver(stopObserver) }
        stopObserver = nil
        auditioning = nil
        player.pause()
    }

    private func audition(_ index: Int, _ start: Double) {
        let again = auditioning == index
        stopAudition()
        if again { return }
        auditioning = index
        let end = CMTime(seconds: start + length, preferredTimescale: 600)
        let from = CMTime(seconds: start, preferredTimescale: 600)
        // Loops until clicked again, which is how a loop is judged.
        stopObserver = player.addBoundaryTimeObserver(forTimes: [NSValue(time: end)], queue: .main) { [player] in
            player.seek(to: from, toleranceBefore: .zero, toleranceAfter: .zero)
        }
        player.seek(to: from, toleranceBefore: .zero, toleranceAfter: .zero)
        player.play()
    }

    private func export() async {
        guard let url else { return }
        saving = true
        defer { saving = false }
        let choice = SaveLocation.defaultChoice
        let started = Date()
        do {
            let (bpm, bars, firstBeat) = (bpm, bars, firstBeat)
            let folder = try await offMain { try LoopCutter.export(url, bpm: bpm, bars: bars, firstBeat: firstBeat) }
            saved = try SaveLocation.move(folder, to: choice)
            SaveUndo.shared.record([saved].compactMap { $0 }, since: started)
            message = nil
        } catch { message = error.localizedDescription }
    }
}

import SwiftUI
import AVFoundation
import ScreenCaptureKit
import Speech
import Translation
import UniformTypeIdentifiers

// MARK: - Beautify screenshot

struct BeautifyScreenshotTool: View {
    nonisolated static let backgrounds: [(String, [NSColor])] = [
        ("Sky", [.systemBlue, .systemTeal]), ("Sunset", [.systemOrange, .systemPink]), ("Grape", [.systemPurple, .systemIndigo]),
        ("Mint", [.systemMint, .systemGreen]), ("Graphite", [NSColor(white: 0.25, alpha: 1), NSColor(white: 0.08, alpha: 1)]),
        ("Paper", [NSColor(white: 0.97, alpha: 1), NSColor(white: 0.88, alpha: 1)]),
    ]
    @State var files: [URL]
    @AppStorage("BeautifyScreenshotTool.background") private var background = 0
    @AppStorage("BeautifyScreenshotTool.padding") private var padding = 0.08
    @AppStorage("BeautifyScreenshotTool.radius") private var radius = 14.0
    @AppStorage("BeautifyScreenshotTool.shadow") private var shadow = true
    @State private var preview: NSImage?
    /// The preview-sized decode, reused while only the settings change.
    @State private var source: (url: URL, modified: Date?, image: CGImage)?

    static func beautify(_ url: URL, background: Int, padding: Double, radius: Double, shadow: Bool) async throws -> URL {
        try await offMain {
            let out = OutputPath.beside(url, suffix: " pretty", ext: "png")
            try ImageFile.write(try Self.render(try ImageFile.load(url), background: background, padding: padding,
                                                radius: radius, shadow: shadow), to: out, type: .png)
            return out
        }
    }

    var body: some View {
            FileBatchView(accepted: [.image], actionTitle: "Beautify", files: $files, preview: .resultOnly) {
                HStack {
                    ForEach(Self.backgrounds.indices, id: \.self) { i in
                        Button { background = i } label: {
                            Circle().fill(LinearGradient(colors: Self.backgrounds[i].1.map(Color.init), startPoint: .topLeading, endPoint: .bottomTrailing))
                                .frame(width: 30, height: 30)
                                .overlay(Circle().strokeBorder(background == i ? Color.app : .clear, lineWidth: 3))
                        }.buttonStyle(.plain).help(Self.backgrounds[i].0)
                    }
                }
                Slider(value: $padding, in: 0.02...0.25) { Text("Padding") }
                Slider(value: $radius, in: 0...40) { Text("Corners") }
                Toggle("Shadow", isOn: $shadow)
            } process: { [background, padding, radius, shadow] url in
            try await Self.beautify(url, background: background, padding: padding, radius: radius, shadow: shadow)
        }
            .stage(key: "\(background)\(padding)\(radius)\(shadow)", preview.map { Image(nsImage: $0).resizable().scaledToFit().accessibilityLabel("Preview") })
        .task(id: "\(files.first?.path ?? "")\(background)\(padding)\(radius)\(shadow)") {
            let url = files.first
            let modified = url.flatMap { try? FileManager.default.attributesOfItem(atPath: $0.path)[.modificationDate] as? Date }
            if source?.url != url || source?.modified != modified {
                source = url.flatMap { url in (try? ImageFile.load(url, maxPixel: 1600)).map { (url, modified, $0) } }
            }
            guard let image = source?.image,
                  let cg = try? Self.render(image, background: background, padding: padding, radius: radius * 1600 / Double(max(image.width, image.height, 1600)), shadow: shadow)
            else { preview = nil; return }
            preview = NSImage(cgImage: cg, size: .zero)
        }
    }

    nonisolated static func render(_ image: CGImage, background: Int, padding: Double, radius: Double, shadow: Bool) throws -> CGImage {
        let w = Double(image.width), h = Double(image.height)
        let pad = max(w, h) * padding
        let size = CGSize(width: w + 2 * pad, height: h + 2 * pad)
        guard let ctx = CGContext(data: nil, width: Int(size.width), height: Int(size.height), bitsPerComponent: 8, bytesPerRow: 0,
                                  space: CGColorSpace(name: CGColorSpace.sRGB)!, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)
        else { throw ToolError("Image too large.") }
        let colors = backgrounds[min(max(background, 0), backgrounds.count - 1)].1.map { $0.usingColorSpace(.sRGB)!.cgColor } as CFArray
        let gradient = CGGradient(colorsSpace: CGColorSpace(name: CGColorSpace.sRGB), colors: colors, locations: [0, 1])!
        ctx.drawLinearGradient(gradient, start: CGPoint(x: 0, y: size.height), end: CGPoint(x: size.width, y: 0), options: [])
        let rect = CGRect(x: pad, y: pad, width: w, height: h)
        let r = min(radius * max(w, h) / 900, min(w, h) / 2)
        let path = CGPath(roundedRect: rect, cornerWidth: r, cornerHeight: r, transform: nil)
        if shadow {
            ctx.saveGState()
            ctx.setShadow(offset: CGSize(width: 0, height: -pad * 0.12), blur: pad * 0.45, color: CGColor(gray: 0, alpha: 0.4))
            ctx.addPath(path); ctx.setFillColor(.white); ctx.fillPath()
            ctx.restoreGState()
        }
        ctx.addPath(path); ctx.clip()
        ctx.draw(image, in: rect)
        guard let out = ctx.makeImage() else { throw ToolError("Couldn't render.") }
        return out
    }
}

// MARK: - Transcribe (on-device speech recognition)

struct TranscribeTool: View {
    @State var files: [URL]
    @AppStorage("TranscribeTool.localeID") private var localeID = Locale.current.identifier
    @State private var text = ""
    @State private var segments: [SFTranscriptionSegment] = []
    /// The transcript as recognized, and the file it came from (a newer drop replaces `files`).
    @State private var recognized = ""
    @State private var source: URL?
    @State private var saved: URL?
    @State private var running = false
    @State private var error: String?

    var body: some View {
            FileBatchView(accepted: [.audio, .movie], actionTitle: "Transcribe", allowsMultiple: false, files: $files, savesNothing: true) {
                Picker("Language", selection: $localeID) {
                    ForEach(Speech.locales, id: \.identifier) { l in
                        Text(Locale.current.localizedString(forIdentifier: l.identifier) ?? l.identifier).tag(l.identifier)
                    }
                }
                Text("Runs on this Mac when the language supports on-device recognition (most major languages do).")
                    .font(.caption).foregroundStyle(.secondary)
            } process: { url in
                try await transcribe(url)
                return url
            }
            .working("Transcribing… long recordings take a while")
            .stage(replacesResults: true, text.isEmpty && saved == nil && error == nil ? nil : transcript)
            .onAppear { localeID = Speech.supported(localeID) }
    }

    private var transcript: some View {
        VStack(spacing: 10) {
            if let error { Text(error).foregroundStyle(.red) }
            SavedResult(url: $saved, originals: source?.deletingLastPathComponent())
            if !text.isEmpty {
                ViewThatFits(in: .horizontal) {
                    transcriptActions.labelStyle(.titleAndIcon)
                    transcriptActions.labelStyle(.iconOnly)
                }
                CodeEditor(text: $text).frame(minHeight: 100, maxHeight: .infinity)
                // Still playable, for checking the words against the recording.
                if let source { MediaPreview(url: source, height: 110) }
            }
        }
    }

    private var transcriptActions: some View {
        HStack {
            Text("Transcript").font(.headline).fixedSize()
            Spacer()
            CopyButton(text: text)
            Button("Save .txt") { save(text, ext: "txt") }
            Button("Save Subtitles (.srt)") { save(srt(), ext: "srt") }
                .disabled(segments.isEmpty)
        }
        .fixedSize(horizontal: true, vertical: false)
    }

    private func transcribe(_ url: URL) async throws {
        running = true; error = nil
        defer { running = false }
        let transcription = try await Speech.transcribe(url, localeID: localeID)
        text = transcription.formattedString
        segments = transcription.segments
        recognized = text
        source = url
        saved = nil
        files = [url]
    }

    private func save(_ content: String, ext: String) {
        guard let url = source else { return }
        Task {
            let choice = SaveLocation.defaultChoice
            let out = OutputPath.beside(url, suffix: "", ext: ext)
            do {
                try content.write(to: out, atomically: true, encoding: .utf8)
                saved = try SaveLocation.move(out, to: choice)
                SaveUndo.shared.record([saved].compactMap { $0 })
            } catch { self.error = error.localizedDescription }
        }
    }

    private func srt() -> String {
        var words = segments.map { ($0.timestamp, $0.duration, $0.substring) }
        if text != recognized { words = Self.retimed(words, to: text) }
        return Subtitles.srt(Subtitles.cues(words))
    }

    /// Gives the edited transcript the original timings. Characters are matched rather than words,
    /// so it works for languages written without spaces; new text takes the timing of what it replaced.
    static func retimed(_ words: [(Double, Double, String)], to edited: String) -> [(Double, Double, String)] {
        guard !words.isEmpty else { return [] }
        let old = words.enumerated().flatMap { i, w in w.2.filter { !$0.isWhitespace }.map { (c: $0, word: i) } }
        let new = Array(edited)
        var removed = Set<Int>(), inserted = Set<Int>()
        for change in new.difference(from: old.map(\.c)) {
            switch change {
            case .remove(let i, _, _): removed.insert(i)
            case .insert(let j, _, _): inserted.insert(j)
            }
        }
        var texts = [String](repeating: "", count: words.count)
        var i = 0, j = 0, word = 0
        while i < old.count || j < new.count {
            var gone: [Int] = [], added: [Character] = []
            while removed.contains(i) || inserted.contains(j) {
                if removed.contains(i) { gone.append(old[i].word); i += 1 } else { added.append(new[j]); j += 1 }
            }
            for (k, c) in added.enumerated() { texts[gone.isEmpty ? word : gone[k * gone.count / added.count]].append(c) }
            guard i < old.count, j < new.count else { continue }
            word = old[i].word
            texts[word].append(new[j])
            i += 1; j += 1
        }
        return zip(words, texts).compactMap { w, t in
            let t = t.split(whereSeparator: \.isWhitespace).joined(separator: " ")
            return t.isEmpty ? nil : (w.0, w.1, t)
        }
    }
}

/// On-device speech recognition, shared by Transcribe and Add Subtitles.
enum Speech {
    /// The supported language nearest `id`. The system's own identifier ("en_US") is written
    /// differently from the recognizer's ("en-US"), which left the Language pop-up blank.
    static func supported(_ id: String, among ids: [String] = locales.map(\.identifier)) -> String {
        if ids.contains(id) { return id }
        let parts = id.split { $0 == "-" || $0 == "_" || $0 == "@" }.map(String.init)
        guard let language = parts.first else { return ids.first ?? id }
        let region = parts.dropFirst().first { $0.count == 2 } ?? ""
        for wanted in ["\(language)-\(region)", "\(language)-US"] where ids.contains(wanted) { return wanted }
        return ids.first { $0.hasPrefix(language + "-") } ?? (ids.contains("en-US") ? "en-US" : ids.first ?? id)
    }

    static func transcribe(_ url: URL, localeID: String) async throws -> SFTranscription {
        let status = await withCheckedContinuation { c in SFSpeechRecognizer.requestAuthorization { c.resume(returning: $0) } }
        guard status == .authorized else {
            throw ToolError("Allow Speech Recognition for Toolshed in System Settings → Privacy & Security.")
        }
        guard let recognizer = SFSpeechRecognizer(locale: Locale(identifier: localeID)), recognizer.isAvailable else {
            throw ToolError("Speech recognition isn't available for that language right now.")
        }
        // Speech wants an audio file; pull the soundtrack out of videos first.
        var audio = url
        var temp: URL?
        if (try? url.resourceValues(forKeys: [.contentTypeKey]).contentType)?.conforms(to: .movie) == true {
            let t = FileManager.default.temporaryDirectory.appendingPathComponent("toolshed-\(UUID().uuidString).m4a")
            try await MediaExport.export(AVURLAsset(url: url), preset: AVAssetExportPresetAppleM4A, to: t, as: .m4a)
            audio = t; temp = t
        }
        defer { if let temp { try? FileManager.default.removeItem(at: temp) } }

        let request = SFSpeechURLRecognitionRequest(url: audio)
        request.requiresOnDeviceRecognition = recognizer.supportsOnDeviceRecognition
        request.addsPunctuation = true
        request.shouldReportPartialResults = false
        let result: SFSpeechRecognitionResult = try await withCheckedThrowingContinuation { c in
            var done = false
            recognizer.recognitionTask(with: request) { result, error in
                guard !done else { return }
                if let error { done = true; c.resume(throwing: error) }
                else if let result, result.isFinal { done = true; c.resume(returning: result) }
            }
        }
        return result.bestTranscription
    }

    static var locales: [Locale] { SFSpeechRecognizer.supportedLocales().sorted { $0.identifier < $1.identifier } }
}

// MARK: - Capture text from screen

struct CaptureTextTool: View {
    @State private var text = ""
    @State private var error: String?
    @State private var running = false

    var body: some View {
        ToolLayout {
            if text.isEmpty {
                EmptyStage(title: "Drag Over Any Part of the Screen", symbol: "text.viewfinder",
                           message: error ?? "The text in that area is copied to your clipboard. Press Esc to cancel.") {
                    selectButton
                }
            } else {
                VStack(spacing: 12) {
                    HStack {
                        Label("Copied to clipboard", systemImage: "checkmark.circle.fill").foregroundStyle(.green)
                        Spacer()
                        CopyButton(text: text)
                        selectButton
                    }
                    if let error { Text(error).foregroundStyle(.red) }
                    CodeEditor(text: $text).background(.quinary, in: .rect(cornerRadius: 12))
                }
                .padding(16)
            }
        }
    }

    private var selectButton: some View {
        Button("Select Area", systemImage: "rectangle.dashed") { Task { await capture() } }
            .buttonStyle(.glassProminent).disabled(running)
    }

    private func capture() async {
        running = true; error = nil
        defer { running = false }
        let file = FileManager.default.temporaryDirectory.appendingPathComponent("toolshed-capture-\(UUID().uuidString).png")
        defer { try? FileManager.default.removeItem(at: file) }
        do {
            // macOS's own selection UI. Needs Screen Recording permission the first time.
            try await Shell.run("/usr/sbin/screencapture", ["-i", "-x", file.path])
            guard FileManager.default.fileExists(atPath: file.path) else { return }   // cancelled
            let found = try await offMain { try OCR.recognize(try ImageFile.load(file)) }
            guard !found.isEmpty else { error = "No text found in that area."; return }
            text = found
            NSPasteboard.general.clearContents()
            NSPasteboard.general.setString(found, forType: .string)
        } catch { self.error = error.localizedDescription }
    }
}

// MARK: - Translate (Apple's on-device Translation framework)

struct TranslateTool: View {
    @State private var input = ""
    @State private var output = ""
    @AppStorage("TranslateTool.source") private var source = ""          // "" = detect
    @AppStorage("TranslateTool.target") private var target = Locale.current.language.languageCode?.identifier ?? "en"
    @State private var languages: [Locale.Language] = []
    @State private var config: TranslationSession.Configuration?
    @State private var error: String?

    var body: some View {
        TextIOView(input: $input, output: output, inputLabel: "Text", outputLabel: "Translation", isError: error != nil) {
            Picker("From", selection: $source) {
                Text("Detect").tag("")
                ForEach(languages, id: \.minimalIdentifier) { Text(name($0)).tag($0.minimalIdentifier) }
            }
            Picker("To", selection: $target) {
                ForEach(languages, id: \.minimalIdentifier) { Text(name($0)).tag($0.minimalIdentifier) }
            }
            Text("Runs on this Mac. The first time you use a language pair, macOS offers to download it.")
                .font(.caption).foregroundStyle(.secondary)
            if let error { Text(error).foregroundStyle(.red) }
        } actions: {
            Button("Translate") { translate() }.buttonStyle(.glassProminent).keyboardShortcut(.return, modifiers: .command)
                .disabled(input.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
        }
        .translationTask(config) { session in
            do { output = try await session.translate(input).targetText; error = nil }
            catch { self.error = error.localizedDescription }
        }
        .task {
            languages = await LanguageAvailability().supportedLanguages.sorted { name($0) < name($1) }
        }
    }

    private func name(_ l: Locale.Language) -> String {
        Locale.current.localizedString(forIdentifier: l.minimalIdentifier) ?? l.minimalIdentifier
    }

    private func translate() {
        let src = source.isEmpty ? nil : Locale.Language(identifier: source)
        let dst = Locale.Language(identifier: target)
        if config?.source == src, config?.target == dst { config?.invalidate() }
        else { config = TranslationSession.Configuration(source: src, target: dst) }
    }
}

// MARK: - Text to speech

@MainActor @Observable
final class Speaker: NSObject, AVSpeechSynthesizerDelegate {
    let synth = AVSpeechSynthesizer()
    var speaking = false
    override init() { super.init(); synth.delegate = self }
    nonisolated func speechSynthesizer(_ s: AVSpeechSynthesizer, didFinish u: AVSpeechUtterance) { Task { @MainActor in speaking = false } }
    nonisolated func speechSynthesizer(_ s: AVSpeechSynthesizer, didCancel u: AVSpeechUtterance) { Task { @MainActor in speaking = false } }
}

struct TextToSpeechTool: View {
    @State private var text = ""
    @AppStorage("TextToSpeechTool.voiceID") private var voiceID = AVSpeechSynthesisVoice(language: Locale.current.identifier.replacingOccurrences(of: "_", with: "-"))?.identifier ?? ""
    @AppStorage("TextToSpeechTool.rate") private var rate = 0.5
    @State private var speaker = Speaker()
    @State private var message: String?
    @State private var saved: URL?

    @State private var voices: [AVSpeechSynthesisVoice] = []

    /// `speechVoices()` isn't cached by the system and takes tens of milliseconds, so it stays out of `body` and off the main thread.
    private func loadVoices() async {
        let lang = Locale.current.language.languageCode?.identifier ?? "en"
        voices = await Task.detached(priority: .userInitiated) {
            AVSpeechSynthesisVoice.speechVoices().sorted {
                ($0.language.hasPrefix(lang) ? 0 : 1, $0.quality == .premium ? 0 : $0.quality == .enhanced ? 1 : 2, $0.name)
                    < ($1.language.hasPrefix(lang) ? 0 : 1, $1.quality == .premium ? 0 : $1.quality == .enhanced ? 1 : 2, $1.name)
            }
        }.value
    }

    var body: some View {
        ToolLayout {
            VStack(spacing: 12) {
                CodeEditor(text: $text).background(.quinary, in: .rect(cornerRadius: 12))
                SavedResult(url: $saved)
            }
            .padding(16)
        } controls: {
            Picker("Voice", selection: $voiceID) {
                ForEach(voices, id: \.identifier) { v in
                    Text("\(v.name) (\(v.language))\(v.quality == .premium ? " · Premium" : v.quality == .enhanced ? " · Enhanced" : "")").tag(v.identifier)
                }
            }
            Text("Speed")
            Slider(value: $rate, in: 0.2...0.7) { Text("Speed") }.labelsHidden()
            Text("More natural voices: System Settings → Accessibility → Spoken Content → System Voice → Manage Voices.")
                .font(.caption).foregroundStyle(.secondary)
            if let message { Text(message).foregroundStyle(.secondary) }
        } actions: {
            Button(speaker.speaking ? "Stop" : "Speak", systemImage: speaker.speaking ? "stop.fill" : "play.fill") { toggle() }
                .buttonStyle(.glassProminent).keyboardShortcut(.return, modifiers: .command).disabled(text.isEmpty)
            Button("Save as Audio…") { Task { await export() } }.disabled(text.isEmpty)
        }
        .task { await loadVoices() }
        // Voices can be added or removed in System Settings while the tool is open.
        .onReceive(NotificationCenter.default.publisher(for: AVSpeechSynthesizer.availableVoicesDidChangeNotification).receive(on: RunLoop.main)) { _ in
            Task { await loadVoices() }
        }
        .onReceive(NotificationCenter.default.publisher(for: NSApplication.didBecomeActiveNotification)) { _ in
            Task { await loadVoices() }
        }
    }

    private func toggle() {
        if speaker.speaking { speaker.synth.stopSpeaking(at: .immediate); return }
        let u = AVSpeechUtterance(string: text)
        u.voice = AVSpeechSynthesisVoice(identifier: voiceID)
        u.rate = Float(rate)
        speaker.speaking = true
        speaker.synth.speak(u)
    }

    /// `say` lists a name shared between languages as "Eddy (German (Germany))", and given just
    /// "Eddy" picks one of them itself. `listing` is the output of `say -v ?`.
    static func sayName(_ name: String, language: String, in listing: String) -> String {
        let locale = language.replacingOccurrences(of: "-", with: "_")
        let names = listing.split(separator: "\n").compactMap { line -> String? in
            let fields = line.prefix { $0 != "#" }.split(separator: " ")
            guard fields.count > 1, fields.last.map(String.init) == locale else { return nil }
            return fields.dropLast().joined(separator: " ")
        }
        return names.first { $0 == name } ?? names.first { $0.hasPrefix(name + " (") } ?? name
    }

    /// Uses macOS's `say` to render the same voice to an .m4a file.
    private func export() async {
        let panel = NSSavePanel()
        panel.allowedContentTypes = [.mpeg4Audio]
        panel.nameFieldStringValue = "Speech.m4a"
        guard panel.runModal() == .OK, let out = panel.url else { return }
        let input = FileManager.default.temporaryDirectory.appendingPathComponent("toolshed-tts-\(UUID().uuidString).txt")
        defer { try? FileManager.default.removeItem(at: input) }
        // The save panel can replace a file, and undo mustn't throw away a name the user already had.
        let replacing = FileManager.default.fileExists(atPath: out.path)
        saved = nil // same name again: the preview has to reload
        do {
            try text.write(to: input, atomically: true, encoding: .utf8)
            let voice = AVSpeechSynthesisVoice(identifier: voiceID)
            let listing = try await Shell.run("/usr/bin/say", ["-v", "?"])
            let name = voice.map { Self.sayName($0.name, language: $0.language, in: String(decoding: listing, as: UTF8.self)) } ?? "Samantha"
            let wpm = Int(90 + rate * 300)   // AVSpeech 0.5 ≈ 240 wpm
            try await Shell.run("/usr/bin/say", ["-v", name, "-r", "\(wpm)", "-o", out.path, "--data-format=aac", "-f", input.path])
            message = nil
            saved = out
            if replacing { SaveUndo.shared.forget() } else { SaveUndo.shared.record([out]) }
        } catch { message = error.localizedDescription }
    }
}

// MARK: - Record audio

@MainActor @Observable
final class AudioRecorderModel {
    var recorder: AVAudioRecorder?
    var level: Float = 0
    var elapsed: TimeInterval = 0
    var lastFile: URL?
    private var timer: Timer?

    var isRecording: Bool { recorder?.isRecording == true }

    static var folder: URL {
        let dir = FileManager.default.urls(for: .musicDirectory, in: .userDomainMask)[0].appendingPathComponent("Toolshed Recordings")
        try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        return dir
    }

    func start() async throws {
        guard await AVCaptureDevice.requestAccess(for: .audio) else {
            throw ToolError("Allow Microphone access for Toolshed in System Settings → Privacy & Security.")
        }
        let name = "Recording \(Date.now.formatted(.iso8601.year().month().day().time(includingFractionalSeconds: false)).replacingOccurrences(of: ":", with: "."))"
        let url = OutputPath.named(name, in: SaveLocation.folderWithoutAsking(home: Self.folder), ext: "m4a")
        let r = try AVAudioRecorder(url: url, settings: [AVFormatIDKey: kAudioFormatMPEG4AAC, AVSampleRateKey: 48000,
                                                         AVNumberOfChannelsKey: 1, AVEncoderBitRateKey: 128000])
        r.isMeteringEnabled = true
        guard r.record() else { throw ToolError("Couldn't start recording.") }
        recorder = r; lastFile = url
        timer = Timer.scheduledTimer(withTimeInterval: 0.05, repeats: true) { [weak self] _ in
            Task { @MainActor [weak self] in
                guard let self, let r = self.recorder, r.isRecording else { return }
                r.updateMeters()
                self.level = max(0, (r.averagePower(forChannel: 0) + 60) / 60)
                self.elapsed = r.currentTime
            }
        }
    }

    func stop() {
        if recorder != nil, let lastFile { recorder?.stop(); SaveUndo.shared.record([lastFile]) }
        recorder = nil
        timer?.invalidate(); timer = nil
        level = 0
    }
}

struct RecordAudioTool: View {
    @State private var model = AudioRecorderModel()
    @State private var error: String?

    var body: some View {
        @Bindable var model = model
        ToolLayout {
            ScrollView {
                VStack(spacing: 16) {
                    Button {
                        if model.isRecording { model.stop() }
                        else { Task { do { try await model.start(); error = nil } catch { self.error = error.localizedDescription } } }
                    } label: {
                        Image(systemName: model.isRecording ? "stop.fill" : "mic.fill")
                            .font(.system(size: 28)).frame(width: 70, height: 70)
                    }
                    .buttonStyle(.glassProminent).buttonBorderShape(.circle).tint(model.isRecording ? .red : Color.app)
                    .accessibilityLabel(model.isRecording ? "Stop recording" : "Start recording")
                    Text(model.isRecording ? Timecode.format(model.elapsed) : "Ready")
                        .font(.system(size: 30, weight: .semibold, design: .rounded)).monospacedDigit()
                    ProgressView(value: Double(model.level)).frame(width: 260).accessibilityLabel("Input level")
                    if let error { Text(error).foregroundStyle(.red) }
                    Text("Saved to \(SaveLocation.defaultFolder.map { FileManager.default.displayName(atPath: $0.path) } ?? "Music → Toolshed Recordings")")
                        .font(.caption).foregroundStyle(.secondary)
                    if !model.isRecording, model.lastFile != nil {
                        SavedResult(url: $model.lastFile).frame(maxWidth: 520)
                    }
                }
                .frame(maxWidth: .infinity)
                .padding(16)
            }
            .defaultScrollAnchor(.center, for: .alignment)
            .multilineTextAlignment(.center)
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .background(.quinary, in: .rect(cornerRadius: 12))
            .padding(16)
        }
        .onDisappear { model.stop() }
    }
}

// MARK: - Record screen (ScreenCaptureKit)

@MainActor @Observable
final class ScreenRecorderModel: NSObject, SCRecordingOutputDelegate, SCStreamDelegate {
    enum Source: String, CaseIterable { case display = "Whole display", window = "One window" }
    var source: Source = .display
    var displays: [SCDisplay] = []
    var displayID: CGDirectDisplayID = 0
    var windows: [SCWindow] = []
    var windowID: CGWindowID = 0
    var systemAudio = true
    var microphone = false
    var showCursor = true
    var recording = false
    /// The recorder that is recording, so the Control Center button can stop it.
    static var active: ScreenRecorderModel?
    var started: Date?
    var lastFile: URL?
    var error: String?
    private var stream: SCStream?

    func load() async {
        do {
            let content = try await SCShareableContent.excludingDesktopWindows(false, onScreenWindowsOnly: true)
            displays = content.displays
            // Real app windows only: on screen, normal level, a reasonable size, not Toolshed itself.
            windows = content.windows.filter { w in
                w.isOnScreen && w.windowLayer == 0 && w.frame.width >= 120 && w.frame.height >= 80
                    && w.owningApplication?.bundleIdentifier != Bundle.main.bundleIdentifier
                    && w.owningApplication != nil
            }.sorted { ($0.owningApplication?.applicationName ?? "") < ($1.owningApplication?.applicationName ?? "") }
            if !windows.contains(where: { $0.windowID == windowID }) { windowID = windows.first?.windowID ?? 0 }
            if !displays.contains(where: { $0.displayID == displayID }) { displayID = displays.first?.displayID ?? 0 }
            error = nil
        } catch {
            self.error = "Allow Screen Recording for Toolshed in System Settings → Privacy & Security → Screen & System Audio Recording, then reopen Toolshed."
        }
    }

    func start() async {
        let window = windows.first { $0.windowID == windowID }
        let display = displays.first { $0.displayID == displayID }
        if source == .window, window == nil { error = "Choose a window to record."; return }
        if source == .display, display == nil {
            await load()
            if error == nil { error = "That display isn't connected any more. Choose a display, then start again." }
            return
        }
        do {
            let me = try await SCShareableContent.excludingDesktopWindows(false, onScreenWindowsOnly: true)
                .applications.filter { $0.bundleIdentifier == Bundle.main.bundleIdentifier }
            let filter: SCContentFilter
            let size: CGSize
            if source == .window, let window {
                filter = SCContentFilter(desktopIndependentWindow: window)
                size = window.frame.size
            } else {
                filter = SCContentFilter(display: display!, excludingApplications: me, exceptingWindows: [])
                size = CGSize(width: display!.width, height: display!.height)
            }
            let config = SCStreamConfiguration()
            // Record at Retina resolution; sizes must be even for the video encoder.
            config.width = Int(size.width) * 2
            config.height = Int(size.height) * 2
            config.minimumFrameInterval = CMTime(value: 1, timescale: 60)
            config.showsCursor = showCursor
            config.capturesAudio = systemAudio
            config.captureMicrophone = microphone
            let dir = SaveLocation.folderWithoutAsking(home: FileManager.default.urls(for: .moviesDirectory, in: .userDomainMask)[0])
            let name = "Screen Recording \(Date.now.formatted(.iso8601.year().month().day().time(includingFractionalSeconds: false)).replacingOccurrences(of: ":", with: "."))"
            let url = OutputPath.named(name, in: dir, ext: "mov")
            let outConfig = SCRecordingOutputConfiguration()
            outConfig.outputURL = url
            outConfig.outputFileType = .mov
            let output = SCRecordingOutput(configuration: outConfig, delegate: self)
            let s = SCStream(filter: filter, configuration: config, delegate: self)
            try s.addRecordingOutput(output)
            try await s.startCapture()
            stream = s; lastFile = url; recording = true; started = .now; error = nil
            Self.active = self
        } catch { self.error = error.localizedDescription }
    }

    func stop() async {
        let wasRecording = stream != nil
        try? await stream?.stopCapture()
        stream = nil; recording = false; started = nil
        if Self.active === self { Self.active = nil }
        if wasRecording, let lastFile { SaveUndo.shared.record([lastFile]) }
    }

    nonisolated func recordingOutputDidFinishRecording(_ recordingOutput: SCRecordingOutput) {
        Task { @MainActor in if let lastFile { SaveUndo.shared.restamp(lastFile) } }
    }

    nonisolated func recordingOutput(_ recordingOutput: SCRecordingOutput, didFailWithError error: any Error) {
        let message = error.localizedDescription
        Task { @MainActor in await failed(message) }
    }

    nonisolated func stream(_ stream: SCStream, didStopWithError error: any Error) {
        let message = error.localizedDescription
        Task { @MainActor in await failed(message) }
    }

    private func failed(_ message: String) async {
        guard recording else { return }
        await stop()
        error = "Recording stopped: \(message)"
    }
}

struct RecordScreenTool: View {
    @State private var model = ScreenRecorderModel()

    var body: some View {
        @Bindable var model = model
        ToolLayout {
            if model.lastFile != nil, !model.recording {
                ScrollView {
                    VStack(spacing: 12) {
                        if let error = model.error { Text(error).foregroundStyle(.red) }
                        SavedResult(url: $model.lastFile)
                    }
                    .padding(16)
                }
                .defaultScrollAnchor(.center, for: .alignment)
            } else {
                VStack(spacing: 12) {
                    if let started = model.started {
                        Image(systemName: "record.circle").font(.system(size: 48)).foregroundStyle(.red).symbolEffect(.pulse)
                        Text(started, style: .timer).monospacedDigit().font(.system(size: 30, weight: .semibold, design: .rounded))
                    } else {
                        Image(systemName: "record.circle").font(.system(size: 48)).foregroundStyle(.secondary).accessibilityHidden(true)
                        Text("Ready to Record").font(.title2.weight(.semibold))
                    }
                    if let error = model.error { Text(error).foregroundStyle(.red) }
                }
                .multilineTextAlignment(.center)
                .padding(16)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .background(.quinary, in: .rect(cornerRadius: 12))
                .padding(16)
            }
        } controls: {
            Group {
                Picker("Record", selection: $model.source) {
                    ForEach(ScreenRecorderModel.Source.allCases, id: \.self) { Text($0.rawValue) }
                }.pickerStyle(.segmented).labelsHidden()
                if model.source == .window {
                    Picker("Window", selection: $model.windowID) {
                        ForEach(model.windows, id: \.windowID) { w in
                            Text("\(w.owningApplication?.applicationName ?? "App") — \(w.title?.isEmpty == false ? w.title! : "Untitled")")
                                .tag(w.windowID)
                        }
                    }
                    Button("Refresh Windows", systemImage: "arrow.clockwise") { Task { await model.load() } }
                    if model.windows.isEmpty { Text("No windows found. Open the window you want, then refresh.").font(.caption).foregroundStyle(.secondary) }
                } else {
                    Picker("Display", selection: $model.displayID) {
                        ForEach(model.displays, id: \.displayID) { d in Text("Display \(d.displayID) · \(d.width)×\(d.height)").tag(d.displayID) }
                    }
                }
                Toggle("Record system audio", isOn: $model.systemAudio)
                Toggle("Record microphone", isOn: $model.microphone)
                Toggle("Show the pointer", isOn: $model.showCursor)
                Text("Toolshed's own window is hidden from recordings. Files are saved to \(SaveLocation.defaultFolder.map { FileManager.default.displayName(atPath: $0.path) } ?? "your Movies folder").")
                    .font(.caption).foregroundStyle(.secondary)
            }
            .disabled(model.recording)
        } actions: {
            Button(model.recording ? "Stop Recording" : "Start Recording") {
                Task { model.recording ? await model.stop() : await model.start() }
            }
            .buttonStyle(.glassProminent).keyboardShortcut(.return, modifiers: .command).tint(model.recording ? .red : Color.app)
        }
        .task {
            await model.load()
            if Handoff.recordRequested {
                Handoff.recordRequested = false
                await model.start()
            }
        }
        // Nothing could stop it once this page is gone.
        .onDisappear { Task { await model.stop() } }
    }
}

import SwiftUI
import AppKit
import UniformTypeIdentifiers

/// Drop files → set options → run. Each input becomes one output next to the original
/// (`.each`), or all inputs become one output (`.combine`, e.g. Merge PDFs).
struct FileBatchView<Options: View>: View {
    enum Mode { case each, combine }

    let accepted: [UTType]
    var mode: Mode = .each
    var actionTitle = "Run"
    var allowsMultiple = true
    @Binding var files: [URL]
    /// Before/After preview of the selected file (`.resultOnly` when the tool shows its own input).
    var preview: PreviewMode = .full
    /// The results are the inputs themselves under new names, so there is nothing extra to throw away.
    var movesInputs = false
    /// The tool only reads the file (its output is on screen), so there is nothing to ask where to save.
    var savesNothing = false
    @ViewBuilder var options: Options
    var process: (URL) async throws -> URL = { $0 }
    var combine: ([URL]) async throws -> URL = { $0[0] }
    /// Makes `process` afresh for one run, for tools that share work between the files.
    var perRun: (@MainActor ([URL]) -> (URL) async throws -> URL)? = nil

    @State private var running = false
    @State private var job: Task<Void, Never>?
    @State private var progress: Double?
    @State private var current = 0
    @State private var outputs: [FileOutcome] = []
    @State private var isTargeted = false
    @State private var selectedInput: URL?
    @State private var selectedOutput: URL?
    @Environment(\.toolName) private var toolName
    /// Results moved to the Trash, with where each one went, so Put Back can return them.
    @State private var trashed: [(input: URL, saved: URL, inTrash: URL)] = []
    @State private var moveError: String?

    /// The file shown as "Original": the one clicked in the list, else the first with a result, else the first.
    private var shownInput: URL? {
        selectedInput.flatMap { files.contains($0) ? $0 : nil } ?? files.first { outputFor($0) != nil } ?? files.first
    }
    /// The result shown: with one result per file, the shown original's own (none if it failed); for a combined
    /// result, the one clicked in Results or the first.
    private var shownOutput: URL? {
        if mode == .each { return shownInput.flatMap(outputFor) }
        return selectedOutput.flatMap { successes.contains($0) ? $0 : nil } ?? successes.first
    }
    /// Tools that change the files themselves: there is no new result, so nothing to ask where to save.
    /// (The tools that take apps, Reset Permissions and Remove Quarantine, work on the app where it is.)
    private var changesInPlace: Bool { movesInputs || savesNothing || accepted == [.applicationBundle] }

    var body: some View {
        VStack(spacing: 16) {
            GlassPanel {
                if files.isEmpty {
                    dropPrompt
                } else {
                    fileList
                }
            }
            .overlay {
                if isTargeted {
                    RoundedRectangle(cornerRadius: 20)
                        .strokeBorder(Color.accentColor, style: StrokeStyle(lineWidth: 2, dash: [8, 5]))
                }
            }
            .dropDestination(for: URL.self) { urls, _ in
                add(urls); return true
            } isTargeted: { isTargeted = $0 }

            if !(Options.self == EmptyView.self) {
                GlassPanel(title: "Options") { options }
            }

            HStack(spacing: 12) {
                if running {
                    VStack(alignment: .leading, spacing: 4) {
                        if let progress {
                            ProgressView(value: progress)
                        } else {
                            ProgressView().progressViewStyle(.linear)
                        }
                        Text(statusText).font(.caption).foregroundStyle(.secondary).monospacedDigit()
                    }
                    Button("Cancel") { job?.cancel() }
                        .buttonStyle(.glass)
                        .controlSize(.large)
                        .keyboardShortcut(.escape, modifiers: [])
                } else {
                    // One clear call to action, centered, like a product page's Buy button.
                    Spacer()
                    Button { job = Task { await run() } } label: {
                        Text(actionTitle).frame(minWidth: 160)
                    }
                    .buttonStyle(.glassProminent)
                    .controlSize(.large)
                    .keyboardShortcut(.return, modifiers: .command)
                    .disabled(files.isEmpty)
                    Spacer()
                }
            }

            if preview != .none, !running || shownOutput == nil {
                BeforeAfter(input: shownInput, output: running ? nil : shownOutput, mode: preview)
            }

            if !trashed.isEmpty {
                GlassPanel {
                    HStack {
                        Image(systemName: "trash").foregroundStyle(.secondary)
                        Text("Moved \(trashed.count == 1 ? "the result" : "\(trashed.count) results") to the Trash.")
                        Spacer()
                        Button("Put Back", action: putBack).buttonStyle(.glass)
                    }
                }
            }

            if !outputs.isEmpty {
                GlassPanel {
                    HStack {
                        Text("Results").font(.title3.weight(.semibold))
                        Spacer()
                        if !trashable.isEmpty {
                            Button(trashable.count == 1 ? "Move To…" : "Move All To…", systemImage: "folder") { Task { await moveResults() } }
                                .buttonStyle(.glass)
                                .disabled(running)
                            Button(trashable.count == 1 ? "Move to Trash" : "Move All to Trash", systemImage: "trash", action: trashResults)
                                .buttonStyle(.glass)
                                .help("Throw away \(trashable.count == 1 ? "this result" : "these results"); the originals aren't touched")
                        }
                        if successes.count > 1 { SendToMenu(files: successes, label: "Send All To") }
                    }
                    // Lazy: an eager stack re-lays-out every row after each file, which stalls large batches.
                    LazyVStack(alignment: .leading, spacing: 14) {
                        ForEach(outputs) { outcome in
                            OutcomeRow(outcome: outcome)
                                .padding(.vertical, 2).padding(.horizontal, 6)
                                .background(isShown(outcome) ? Color.accentColor.opacity(0.14) : .clear, in: .rect(cornerRadius: 8))
                                .contentShape(.rect)
                                .onTapGesture {
                                    if case .success(let u) = outcome.result { selectedOutput = u }
                                    selectedInput = outcome.input
                                }
                        }
                    }
                    if let moveError { Text(moveError).font(.caption).foregroundStyle(.red) }
                    if let saved = trashable.first {
                        Text("Saved in \(FileManager.default.displayName(atPath: saved.deletingLastPathComponent().path)).")
                            .font(.caption).foregroundStyle(.secondary)
                    }
                    Text(outputs.count > 1 ? "Click a result to preview it, or drag it to Finder or another app."
                                            : "Drag the result to Finder or another app.")
                        .font(.caption).foregroundStyle(.secondary)
                }
            }
        }
        .onChange(of: SaveUndo.shared.last) {
            // ⌘Z trashed some of these results: offer the same Put Back as the Trash button.
            guard let undone = SaveUndo.shared.last?.trashed else { return }
            let back = trashablePairs.compactMap { pair in undone[pair.saved].map { (pair.input, pair.saved, $0) } }
            guard !back.isEmpty else { return }
            outputs.removeAll { if case .success(let u) = $0.result { undone[u] != nil } else { false } }
            selectedOutput = nil
            trashed += back.map { (input: $0.0, saved: $0.1, inTrash: $0.2) }
        }
        .quickLookable(shownOutput ?? shownInput, in: shownOutput == nil ? files : successes, priority: 2)
        .task {
            // Developer self-test (TOOLSHED_SELFTEST_RUN): press the main button by itself.
            guard !files.isEmpty, AutoRunHook.shouldRun() else { return }
            job = Task { await run(in: .besideOriginals); AutoRunHook.report(outputs) }
        }
    }

    private var dropPrompt: some View {
        VStack(spacing: 10) {
            Image(systemName: "arrow.down.document")
                .font(.system(size: 34, weight: .light))
                .symbolRenderingMode(.hierarchical)
                .foregroundStyle(Color.accentColor)
            Text(allowsMultiple ? "Drop files here" : "Drop a file here").font(.title3.weight(.semibold))
            Button(allowsMultiple ? "Choose Files…" : "Choose File…", action: choose)
                .buttonStyle(.glass)
        }
        .frame(maxWidth: .infinity)
        .padding(.vertical, 28)
    }

    private var fileList: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack {
                Text("\(files.count) file\(files.count == 1 ? "" : "s")").font(.headline)
                if mode == .combine { Text("· drag to reorder").foregroundStyle(.secondary) }
                Spacer()
                Button("Add…", action: choose).buttonStyle(.glass).disabled(running)
                Button("Clear") { files = []; outputs = [] }.buttonStyle(.glass).disabled(running)
            }
            List {
                ForEach(files, id: \.self) { url in
                    HStack {
                        Image(nsImage: NSWorkspace.shared.icon(forFile: url.path))
                            .resizable().frame(width: 20, height: 20)
                            .onTapGesture { selectedInput = url }
                        Text(url.lastPathComponent).lineLimit(1).truncationMode(.middle)
                            .fontWeight(files.count > 1 && url == shownInput ? .semibold : .regular)
                            .onTapGesture { selectedInput = url; selectedOutput = outputFor(url) }
                        Spacer()
                        Text(FileSize.string(url)).foregroundStyle(.secondary).monospacedDigit()
                        Button { files.removeAll { $0 == url } } label: { Image(systemName: "xmark") }
                            .buttonStyle(.borderless).disabled(running)
                    }
                }
                .onMove { files.move(fromOffsets: $0, toOffset: $1) }
            }
            .scrollContentBackground(.hidden)
            .frame(height: min(CGFloat(files.count) * 32 + 12, 220))
        }
    }

    private var successes: [URL] {
        outputs.compactMap { if case .success(let u) = $0.result { u } else { nil } }
    }

    /// Results that are new files (never an original a tool changed in place), with their inputs.
    private var trashablePairs: [(input: URL, saved: URL)] {
        if movesInputs { return [] }
        return outputs.compactMap { if case .success(let u) = $0.result, u != $0.input { ($0.input, u) } else { nil } }
    }
    private var trashable: [URL] { trashablePairs.map(\.saved) }

    private func trashResults() {
        var moved: [(input: URL, saved: URL, inTrash: URL)] = []
        for (input, url) in trashablePairs {
            var inTrash: NSURL?
            if (try? FileManager.default.trashItem(at: url, resultingItemURL: &inTrash)) != nil, let inTrash {
                moved.append((input, url, inTrash as URL))
            }
        }
        let gone = Set(moved.map(\.saved))
        outputs.removeAll { if case .success(let u) = $0.result { gone.contains(u) } else { false } }
        selectedOutput = nil
        trashed += moved // keeps Put Back for anything an earlier press moved
    }

    private func putBack() {
        for (input, saved, inTrash) in trashed where !FileManager.default.fileExists(atPath: saved.path) {
            if (try? FileManager.default.moveItem(at: inTrash, to: saved)) != nil {
                outputs.append(FileOutcome(input: input, result: .success(saved)))
            }
        }
        trashed = []
    }

    private func moveResults() async {
        let result = await SaveLocation.moveResults(trashable, originals: files.first?.deletingLastPathComponent())
        outputs = outputs.map { o in
            guard let old = try? o.result.get(), let new = result.moved[old] else { return o }
            return FileOutcome(input: o.input, result: .success(new))
        }
        selectedOutput = selectedOutput.map { result.moved[$0] ?? $0 }
        moveError = result.error
    }

    private func isShown(_ o: FileOutcome) -> Bool {
        if case .success(let u) = o.result { return u == shownOutput }
        return false
    }

    private func outputFor(_ input: URL) -> URL? { outputs.first { $0.input == input }.flatMap { try? $0.result.get() } }

    private func add(_ urls: [URL]) {
        guard !running else { return }
        let ok = urls.filter { url in
            guard let type = try? url.resourceValues(forKeys: [.contentTypeKey]).contentType else { return false }
            return accepted.isEmpty || accepted.contains { type.conforms(to: $0) }
        }
        guard !ok.isEmpty else { return } // an unsupported drop leaves what's loaded alone
        files = allowsMultiple ? files + ok.filter { !files.contains($0) } : Array(ok.prefix(1))
        outputs = []
    }

    private func choose() {
        let panel = NSOpenPanel()
        panel.allowsMultipleSelection = allowsMultiple
        panel.allowedContentTypes = accepted
        if panel.runModal() == .OK { add(panel.urls) }
    }

    private var statusText: String {
        var parts: [String] = []
        if mode == .each, files.count > 1 { parts.append("File \(min(current + 1, files.count)) of \(files.count)") }
        if let progress { parts.append("\(Int(progress * 100))%") }
        return parts.isEmpty ? "Working…" : parts.joined(separator: " · ")
    }

    /// Runs one unit of work with progress reporting wired to the bar above.
    private func tracked<T>(_ work: () async throws -> T) async throws -> T {
        progress = nil
        JobActivity.report(nil)
        let update: @Sendable (Double) -> Void = { p in Task { @MainActor in progress = p; JobActivity.report(p) } }
        return try await JobProgress.$report.withValue(update) { try await work() }
    }

    /// Saves to the default location unless `override` says otherwise. Nothing is asked before the run.
    private func run(in override: SaveLocation.Choice? = nil) async {
        // Work from a snapshot: the list can't change mid-run, and the first file is always there.
        let inputs = files
        guard let first = inputs.first else { return }
        let destination = override ?? (changesInPlace ? .besideOriginals : SaveLocation.defaultChoice)

        running = true
        outputs = []
        trashed = []
        moveError = nil
        selectedOutput = nil
        current = 0
        let started = Date()
        var stopped = false
        JobActivity.begin()
        defer {
            SaveUndo.shared.record(trashable, since: started)
            if movesInputs, !successes.isEmpty { SaveUndo.shared.forget() }
            running = false; progress = nil; job = nil
            let failed = outputs.filter { if case .failure = $0.result { true } else { false } }.count
            JobActivity.end(tool: toolName, saved: successes, failed: failed - (stopped ? 1 : 0),
                            cancelled: stopped || Task.isCancelled, started: started)
        }
        /// Runs one unit and moves its result to the chosen folder.
        func produce(_ input: URL, _ work: () async throws -> URL) async throws -> URL {
            let out = try await tracked(work)
            return try SaveLocation.place(out, from: input, in: destination)
        }
        switch mode {
        case .combine:
            do { outputs = [FileOutcome(input: first, result: .success(try await produce(first) { try await combine(inputs) }))] }
            catch is CancellationError { stopped = true; outputs = [FileOutcome(input: first, result: .failure(FileOutcome.cancelled))] }
            catch { outputs = [FileOutcome(input: first, result: .failure(error))] }
        case .each:
            let process = perRun?(inputs) ?? self.process
            for (i, url) in inputs.enumerated() {
                current = i
                if Task.isCancelled { break }
                do { outputs.append(FileOutcome(input: url, result: .success(try await produce(url) { try await process(url) }))) }
                catch is CancellationError { stopped = true; outputs.append(FileOutcome(input: url, result: .failure(FileOutcome.cancelled))); break }
                catch { outputs.append(FileOutcome(input: url, result: .failure(error))) }
            }
        }
        if movesInputs {
            // The files now go by their new names, in the list and in the results.
            let renamed = Dictionary(outputs.compactMap { o in (try? o.result.get()).map { (o.input, $0) } },
                                     uniquingKeysWith: { first, _ in first })
            files = files.map { renamed[$0] ?? $0 }
            outputs = outputs.map { o in (try? o.result.get()).map { FileOutcome(input: $0, result: .success($0)) } ?? o }
        }
    }
}

extension FileBatchView where Options == EmptyView {
    init(accepted: [UTType], mode: Mode = .each, actionTitle: String = "Run", allowsMultiple: Bool = true,
         files: Binding<[URL]>, preview: PreviewMode = .full,
         process: @escaping (URL) async throws -> URL = { $0 },
         combine: @escaping ([URL]) async throws -> URL = { $0[0] },
         perRun: (@MainActor ([URL]) -> (URL) async throws -> URL)? = nil) {
        self.init(accepted: accepted, mode: mode, actionTitle: actionTitle, allowsMultiple: allowsMultiple,
                  files: files, preview: preview, options: { EmptyView() }, process: process, combine: combine, perRun: perRun)
    }
}

/// Lets the developer self-test drive batch tools without the tool code depending on it.
@MainActor
enum AutoRunHook {
    static var shouldRun: () -> Bool = { false }
    static var report: ([FileOutcome]) -> Void = { _ in }
}

/// Hands results straight to another tool ("screen recording → trim → compress → GIF").
/// The app fills these in at launch, since components can't see the catalog.
@MainActor
enum SendTo {
    struct Target: Identifiable { let id: String; let name: String; let symbol: String }
    static var targets: ([URL]) -> [Target] = { _ in [] }
    static var open: (String, [URL]) -> Void = { _, _ in }
}

struct SendToMenu: View {
    let files: [URL]
    var label = "Send To"

    var body: some View {
        let targets = SendTo.targets(files)
        if !targets.isEmpty {
            Menu {
                ForEach(targets) { t in
                    Button { SendTo.open(t.id, files) } label: { Label(t.name, systemImage: t.symbol) }
                }
            } label: {
                Label(label, systemImage: "arrow.turn.up.right")
            }
            .menuStyle(.button)
            .buttonStyle(.glass)
            .fixedSize()
            .help("Open \(files.count == 1 ? "this file" : "these files") in another tool")
        }
    }
}

struct FileOutcome: Identifiable {
    static let cancelled = ToolError("Cancelled")
    let id = UUID()
    let input: URL
    let result: Result<URL, Error>
}

private struct OutcomeRow: View {
    let outcome: FileOutcome
    private var input: URL { outcome.input }

    var body: some View {
        HStack {
            switch outcome.result {
            case .success(let out):
                // The icon and name are a handle: drag them out like a file in Finder.
                HStack {
                    Image(nsImage: NSWorkspace.shared.icon(forFile: out.path)).resizable().frame(width: 20, height: 20)
                    Text(out.lastPathComponent).lineLimit(1).truncationMode(.middle)
                }
                .draggable(out) {
                    Label(out.lastPathComponent, systemImage: "doc")
                        .padding(6).background(.regularMaterial, in: .rect(cornerRadius: 6))
                }
                .contextMenu {
                    Button("Quick Look") { QuickLookState.shared.open(out) }
                    Button("Show in Finder") { NSWorkspace.shared.activateFileViewerSelecting([out]) }
                }
                Text(sizeChange(out)).foregroundStyle(.secondary).monospacedDigit()
                Spacer()
                Button("Show in Finder") { NSWorkspace.shared.activateFileViewerSelecting([out]) }
                    .buttonStyle(.glass)
                SendToMenu(files: [out])
            case .failure(let error):
                Image(systemName: "exclamationmark.triangle.fill").foregroundStyle(.orange)
                Text(input.lastPathComponent).lineLimit(1)
                Text(error.localizedDescription).foregroundStyle(.secondary).lineLimit(2)
                Spacer()
            }
        }
    }

    private func sizeChange(_ out: URL) -> String {
        guard !out.hasDirectoryPath else { return "" }
        let before = FileSize.bytes(input), after = FileSize.bytes(out)
        guard before > 0, after > 0, input != out else { return FileSize.string(out) }
        let pct = Int((Double(after) / Double(before) - 1) * 100)
        return "\(FileSize.string(input)) → \(FileSize.string(out)) (\(pct > 0 ? "+" : "")\(pct)%)"
    }
}

enum FileSize {
    static func bytes(_ url: URL) -> Int64 {
        Int64((try? url.resourceValues(forKeys: [.fileSizeKey]).fileSize) ?? 0)
    }
    static func string(_ url: URL) -> String {
        ByteCountFormatter.string(fromByteCount: bytes(url), countStyle: .file)
    }
}

/// Picks an output path next to the input that never overwrites anything.
enum OutputPath {
    static func beside(_ input: URL, suffix: String, ext: String? = nil) -> URL {
        let dir = input.deletingLastPathComponent()
        let base = input.deletingPathExtension().lastPathComponent
        return unique(dir.appendingPathComponent(base + suffix)
            .appendingPathExtension(ext ?? input.pathExtension))
    }

    static func named(_ name: String, in dir: URL, ext: String) -> URL {
        unique(dir.appendingPathComponent(name).appendingPathExtension(ext))
    }

    static func folder(beside input: URL, suffix: String) throws -> URL {
        let url = URL(fileURLWithPath: input.deletingPathExtension().path.trimmingCharacters(in: CharacterSet(charactersIn: ".")) + suffix,
                      isDirectory: true)
        var candidate = url, n = 2
        while FileManager.default.fileExists(atPath: candidate.path) {
            candidate = URL(fileURLWithPath: url.path + " \(n)", isDirectory: true); n += 1
        }
        try FileManager.default.createDirectory(at: candidate, withIntermediateDirectories: true)
        return candidate
    }

    static func unique(_ url: URL) -> URL {
        var candidate = url, n = 2
        // A plain folder's dot is part of its name ("site v1.2"), so the number goes at the end.
        let values = try? url.resourceValues(forKeys: [.isDirectoryKey, .isPackageKey])
        let folder = values?.isDirectory == true && values?.isPackage != true
        let base = folder ? url.lastPathComponent : url.deletingPathExtension().lastPathComponent
        let ext = folder ? "" : url.pathExtension
        while FileManager.default.fileExists(atPath: candidate.path) {
            candidate = url.deletingLastPathComponent().appendingPathComponent("\(base) \(n)")
            if !ext.isEmpty { candidate.appendPathExtension(ext) }
            n += 1
        }
        return candidate
    }
}

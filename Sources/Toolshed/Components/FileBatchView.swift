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
    /// A line or two about this tool, shown with its controls (see `note`).
    private var noteText: (text: String, symbol: String?)? = nil
    /// The tool's own main-area content, shown instead of the file preview (see `stage`).
    private var ownStage: AnyView? = nil
    private var stageReplacesResults = false
    private var stageKey: AnyHashable?
    private var workingText = "Working…"
    /// How many files may be processed at once (see `parallel`).
    private var atOnce = 1

    @State private var width = CGFloat.infinity
    @State private var showingResult = true
    @State private var running = false
    @State private var job: Task<Void, Never>?
    @State private var progress: Double?
    @State private var current = 0
    @State private var outputs: [FileOutcome] = []
    @State private var isTargeted = false
    @State private var selectedInput: URL?
    @State private var selectedOutput: URL?
    @Environment(\.toolName) private var toolName
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.madeFile) private var madeFile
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

    /// Below this width of the page there's no room for a column beside the main area.
    private static var columnBreakpoint: CGFloat { 640 }
    private var wide: Bool { width >= Self.columnBreakpoint }
    private var hasOptions: Bool { !(Options.self == EmptyView.self) }

    /// One screen, nothing scrolls as a whole: the main area (drop, preview, progress, result) with
    /// an inspector holding the action, the files and the options. Narrow pages stack them instead.
    var body: some View {
        mainArea
            .safeAreaInset(edge: .top, spacing: 0) {
                if !wide { actionBar.padding(.horizontal, 16).padding(.top, 12) }
            }
            .safeAreaInset(edge: .bottom, spacing: 0) {
                if !wide { bottomTray }
            }
            .inspector(isPresented: .constant(wide)) {
                column
                    .inspectorColumnWidth(min: 260, ideal: 300, max: 380)
                    // Holds the main action, so dragging the divider can't close it.
                    .interactiveDismissDisabled()
            }
            .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { width = $0 }
            .onChange(of: SaveUndo.shared.last) {
                // ⌘Z trashed some of these results: offer the same Put Back as the Trash button.
                guard let undone = SaveUndo.shared.last?.trashed else { return }
                let back = trashablePairs.compactMap { pair in undone[pair.saved].map { (pair.input, pair.saved, $0) } }
                guard !back.isEmpty else { return }
                outputs.removeAll { if case .success(let u) = $0.result { undone[u] != nil } else { false } }
                selectedOutput = nil
                trashed += back.map { (input: $0.0, saved: $0.1, inTrash: $0.2) }
            }
            .focusedSceneValue(\.chooseFiles, running ? nil : choose)
            .onChange(of: stageKey) { showingResult = false }
            .onChange(of: selectedInput) {
                if let selectedInput { selectedOutput = outputFor(selectedInput) }
            }
            .quickLookable(shownOutput ?? shownInput, in: shownOutput == nil ? files : successes, priority: 2)
            .task {
                // Developer self-test (TOOLSHED_SELFTEST_RUN): press the main button by itself.
                guard !files.isEmpty, AutoRunHook.shouldRun() else { return }
                job = Task { await run(in: .besideOriginals); AutoRunHook.report(outputs) }
            }
    }

    // MARK: Main area

    /// A tool's own stage that stands for the result (a transcript) stays up unless something failed.
    private var ownStageIsResult: Bool { stageReplacesResults && ownStage != nil && failures == 0 }
    private var failures: Int { outputs.filter { if case .failure = $0.result { true } else { false } }.count }

    private var showsInputPreview: Bool {
        if running { return ownStage == nil || stageReplacesResults }
        return outputs.isEmpty && !files.isEmpty && ownStage == nil
    }

    private var mainArea: some View {
        VStack(spacing: 12) {
            if !trashed.isEmpty { trashBanner }
            if running { progressBlock.transition(.opacity) }
            // One place in the view tree for the input preview, so starting a run doesn't reload it.
            if showsInputPreview {
                inputPreview(running && mode == .each && files.indices.contains(current) ? files[current] : shownInput)
            } else if let ownStage, running || ownStageIsResult {
                ownStage
            } else if !outputs.isEmpty {
                Group {
                    if let ownStage, !stageReplacesResults {
                        Picker("Show", selection: $showingResult) {
                            Text("Preview").tag(false)
                            Text("Result").tag(true)
                        }
                        .pickerStyle(.segmented)
                        .labelsHidden()
                        .fixedSize()
                        if showingResult { results } else { ownStage }
                    } else {
                        results
                    }
                }
                .transition(.opacity)
            } else if files.isEmpty {
                dropPrompt
            } else if let ownStage {
                ownStage
            }
        }
        .animation(reduceMotion ? nil : .smooth(duration: 0.3), value: running)
        .padding(16)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .contentShape(.rect)
        .overlay { dropHighlight }
        .dropFiles(isTargeted: { isTargeted = $0 }) { urls in
            // A result dragged out and let go over the page isn't a new input.
            add(urls.filter { url in !successes.contains { $0.path == url.path } })
        }
    }

    @ViewBuilder private var dropHighlight: some View {
        if isTargeted {
            RoundedRectangle(cornerRadius: 12)
                .strokeBorder(Color.accentColor, lineWidth: 3)
                .padding(8)
                .allowsHitTesting(false)
        }
    }

    private var dropPrompt: some View {
        ContentUnavailableView {
            Label(allowsMultiple ? "Drop Files Here" : "Drop a File Here", systemImage: "arrow.down.document")
        } actions: {
            Button(allowsMultiple ? "Choose Files…" : "Choose File…", action: choose)
                .controlSize(.large)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(.quinary, in: .rect(cornerRadius: 12))
    }

    @ViewBuilder private func inputPreview(_ url: URL?) -> some View {
        if preview != .none, let url {
            MediaPreview(url: url, height: nil)
        } else {
            Spacer(minLength: 0)
        }
    }

    private var progressBlock: some View {
        VStack(alignment: .leading, spacing: 4) {
            if let progress {
                ProgressView(value: progress)
            } else {
                ProgressView().progressViewStyle(.linear)
            }
            HStack {
                Text(statusText).monospacedDigit()
                Spacer()
                if mode == .each, files.indices.contains(current) {
                    Text(files[current].lastPathComponent).lineLimit(1).truncationMode(.middle)
                }
            }
            .font(.callout).foregroundStyle(.secondary)
        }
        .accessibilityElement(children: .combine)
    }

    private var trashBanner: some View {
        HStack {
            Image(systemName: "trash").foregroundStyle(.secondary)
            Text("Moved \(trashed.count == 1 ? "the result" : "\(trashed.count) results") to the Trash.")
            Spacer()
            Button("Put Back", action: putBack)
        }
        .padding(10)
        .background(.quinary, in: .rect(cornerRadius: 10))
    }

    private var results: some View {
        VStack(spacing: 10) {
            if !trashable.isEmpty || successes.count > 1 {
                // Full titles where they fit, then short ones, then icons.
                ViewThatFits(in: .horizontal) {
                    resultActions(short: false).labelStyle(.titleAndIcon)
                    resultActions(short: true).labelStyle(.titleAndIcon)
                    resultActions(short: false).labelStyle(.iconOnly)
                }
            }
            let input = preview == .full ? shownInput : nil
            if preview != .none, BeforeAfter.shows(input: input, output: shownOutput) {
                BeforeAfter(input: input, output: shownOutput)
            }
            outcomeList
            if let moveError { Text(moveError).font(.caption).foregroundStyle(.red) }
            if !successes.isEmpty {
                Text([trashable.first.map { "Saved in \(FileManager.default.displayName(atPath: $0.deletingLastPathComponent().path))." },
                      outputs.count > 1 ? "Click a result to preview it, or drag it out." : "Drag the result to Finder or another app."]
                    .compactMap { $0 }.joined(separator: " "))
                    .font(.caption).foregroundStyle(.secondary).multilineTextAlignment(.center)
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
    }

    private func resultActions(short: Bool) -> some View {
        let all = trashable.count > 1 && !short
        return HStack {
            if !trashable.isEmpty {
                Button(all ? "Move All To…" : "Move To…", systemImage: "folder") { Task { await moveResults() } }
                    .disabled(running)
                    .help("Move \(trashable.count == 1 ? "the result" : "all \(trashable.count) results") to another folder")
                Button(all ? "Move All to Trash" : short && successes.count > 1 ? "Trash" : "Move to Trash", systemImage: "trash", action: trashResults)
                    .help("Throw away \(trashable.count == 1 ? "this result" : "these results"); the originals aren't touched")
            }
            if successes.count > 1 { SendToMenu(files: successes, label: short ? "Send To" : "Send All To") }
        }
        .fixedSize()
    }

    /// Scrolls on its own past a few files, so the preview keeps its room.
    private var outcomeList: some View {
        ScrollView {
            // Lazy: an eager stack re-lays-out every row after each file, which stalls large batches.
            LazyVStack(alignment: .leading, spacing: 4) {
                ForEach(outputs) { outcome in
                    OutcomeRow(outcome: outcome)
                        .frame(minHeight: OutcomeRow.height - 8)
                        .padding(.vertical, 2).padding(.horizontal, 8)
                        .background(isShown(outcome) && outputs.count > 1 ? Color.accentColor.opacity(0.14) : .clear, in: .rect(cornerRadius: 8))
                        .contentShape(.rect)
                        .onTapGesture {
                            if case .success(let u) = outcome.result { selectedOutput = u }
                            selectedInput = outcome.input
                        }
                }
            }
            .padding(4)
        }
        .frame(height: min(CGFloat(outputs.count), wide ? 3.5 : 1.5) * (OutcomeRow.height + 4) + 4)
        .background(.quinary, in: .rect(cornerRadius: 10))
    }

    // MARK: Controls

    /// The one prominent button, at the top where it can't slide off the screen with the window's edge.
    private var actionBar: some View {
        Group {
            if running {
                Button { job?.cancel() } label: { Text("Cancel").frame(maxWidth: .infinity) }
                    .buttonStyle(.bordered)
                    .keyboardShortcut(.escape, modifiers: [])
            } else {
                Button { job = Task { await run() } } label: { Text(actionTitle).frame(maxWidth: .infinity) }
                    .buttonStyle(.glassProminent)
                    .keyboardShortcut(.return, modifiers: .command)
                    .disabled(files.isEmpty)
                    .help("\(actionTitle) (⌘Return)")
            }
        }
        .controlSize(.large)
    }

    /// A workspace edits one file, already named in its title, unless the tool joins several.
    private var listsFiles: Bool { madeFile == nil || mode == .combine }

    private var column: some View {
        VStack(alignment: .leading, spacing: 0) {
            if wide { actionBar.padding(12) }
            noteView
            if listsFiles { filesSection }
            if hasOptions {
                if listsFiles { Divider() }
                optionsSection
            }
        }
        .frame(maxHeight: .infinity, alignment: .top)
        .dropFiles(isTargeted: { isTargeted = $0 }) { add($0) }
    }

    /// The narrow layout: files and options side by side under the main area.
    private var bottomTray: some View {
        VStack(spacing: 0) {
            Divider()
            HStack(alignment: .top, spacing: 0) {
                VStack(alignment: .leading, spacing: 0) {
                    noteView.padding(.top, 8)
                    if listsFiles { filesSection }
                }
                if hasOptions {
                    Divider()
                    optionsSection
                }
            }
            .frame(height: 220, alignment: .top)
        }
        .dropFiles(isTargeted: { isTargeted = $0 }) { add($0) }
    }

    @ViewBuilder private var noteView: some View {
        if let noteText {
            HStack(alignment: .firstTextBaseline, spacing: 6) {
                if let symbol = noteText.symbol { Image(systemName: symbol).accessibilityHidden(true) }
                Text(noteText.text)
            }
            .font(.callout).foregroundStyle(.secondary)
            .padding(.horizontal, 12).padding(.bottom, 10)
        }
    }

    private var filesSection: some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack {
                Text(files.isEmpty ? "Files" : "\(files.count) file\(files.count == 1 ? "" : "s")").font(.headline)
                Spacer()
                Button("Add…", action: choose).disabled(running)
                Button("Clear") { files = []; outputs = [] }.disabled(running || files.isEmpty)
            }
            .padding(.horizontal, 12)
            if files.isEmpty {
                Text("No files yet").font(.callout).foregroundStyle(.secondary).padding(.horizontal, 12).padding(.bottom, 10)
            } else {
                if mode == .combine, files.count > 1 {
                    Text("Drag to reorder.").font(.caption).foregroundStyle(.secondary).padding(.horizontal, 12)
                }
                // Selecting a row (click or arrow keys) shows that file in the main area.
                List(selection: $selectedInput) {
                    ForEach(files, id: \.self) { url in
                        HStack {
                            Image(nsImage: NSWorkspace.shared.icon(forFile: url.path))
                                .resizable().frame(width: 18, height: 18)
                                .accessibilityHidden(true)
                            Text(url.lastPathComponent).lineLimit(1).truncationMode(.middle).help(url.path)
                            Spacer(minLength: 4)
                            Text(FileSize.string(url)).font(.callout).foregroundStyle(.secondary).monospacedDigit()
                                .lineLimit(1).fixedSize()
                            Button { files.removeAll { $0 == url } } label: { Image(systemName: "xmark") }
                                .buttonStyle(.borderless).disabled(running)
                                .help("Remove from the list")
                                .accessibilityLabel("Remove \(url.lastPathComponent)")
                        }
                        .tag(url)
                    }
                    .onMove { files.move(fromOffsets: $0, toOffset: $1) }
                }
                .listStyle(.inset)
                .scrollContentBackground(.hidden)
                .frame(minHeight: 40, maxHeight: hasOptions && wide ? min(CGFloat(files.count) * 28 + 20, 180) : .infinity)
            }
        }
        .padding(.bottom, 4)
    }

    private var optionsSection: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 12) {
                Text("Options").font(.headline).accessibilityAddTraits(.isHeader)
                options
            }
            .padding(12)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .frame(maxHeight: .infinity)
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
        if !moved.isEmpty { SaveUndo.shared.forget() }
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
        return parts.isEmpty ? workingText : parts.joined(separator: " · ")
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
        showingResult = false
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
            showingResult = true
            let failed = outputs.filter { if case .failure = $0.result { true } else { false } }.count
            JobActivity.end(tool: toolName, saved: successes, failed: failed - (stopped ? 1 : 0),
                            cancelled: stopped || Task.isCancelled, started: started)
            if let out = successes.first { madeFile?(out) }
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
            if atOnce > 1, inputs.count > 1, FileBatch.distinctNames(inputs) {
                stopped = await FileBatch.each(inputs, atOnce: atOnce) { url in
                    try SaveLocation.place(try await process(url), from: url, in: destination)
                } finished: { done, results in
                    current = min(done, inputs.count - 1)
                    progress = Double(done) / Double(inputs.count)
                    JobActivity.report(progress)
                    outputs = results
                }
                break
            }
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

/// What a tool adds to the one-screen layout.
extension FileBatchView {
    /// A line or two about the tool, shown above its files.
    func note(_ text: String, symbol: String? = nil) -> Self {
        var copy = self
        copy.noteText = (text, symbol)
        return copy
    }

    /// Shows `content` in the main area in place of the file preview, unless it is nil. With
    /// `replacesResults` it also stands in for the result, unless a file failed. A change to `key`
    /// (the options the content previews) brings it back over a finished result.
    func stage<V: View>(replacesResults: Bool = false, key: AnyHashable? = nil, _ content: V?) -> Self {
        var copy = self
        copy.stageKey = key
        copy.ownStage = content.map { AnyView($0.frame(maxWidth: .infinity, maxHeight: .infinity)) }
        copy.stageReplacesResults = replacesResults
        return copy
    }

    /// Lets several files run at once. Only for tools whose work on one file is independent of the others
    /// and leaves the main actor (`offMain`).
    func parallel() -> Self {
        var copy = self
        copy.atOnce = min(6, max(2, ProcessInfo.processInfo.activeProcessorCount - 2))
        return copy
    }

    /// What the progress bar says when there is no percentage.
    func working(_ text: String) -> Self {
        var copy = self
        copy.workingText = text
        return copy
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
            .buttonStyle(.bordered)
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
    static let height: CGFloat = 40
    let outcome: FileOutcome
    private var input: URL { outcome.input }

    var body: some View {
        HStack {
            switch outcome.result {
            case .success(let out):
                // The icon and name are a handle: drag them out like a file in Finder.
                HStack {
                    Image(nsImage: NSWorkspace.shared.icon(forFile: out.path)).resizable().frame(width: 24, height: 24)
                        .accessibilityHidden(true)
                    VStack(alignment: .leading, spacing: 1) {
                        Text(out.lastPathComponent).lineLimit(1).truncationMode(.middle)
                        Text(sizeChange(out)).font(.caption).foregroundStyle(.secondary).monospacedDigit().lineLimit(1)
                    }
                }
                // The name and sizes come first; the buttons drop to icons before these truncate.
                .layoutPriority(1)
                .draggable(out) {
                    Label(out.lastPathComponent, systemImage: "doc")
                        .padding(6).background(.regularMaterial, in: .rect(cornerRadius: 6))
                }
                .contextMenu {
                    Button("Quick Look") { QuickLookState.shared.open(out) }
                    Button("Show in Finder") { NSWorkspace.shared.activateFileViewerSelecting([out]) }
                }
                Spacer(minLength: 4)
                ViewThatFits(in: .horizontal) {
                    actions(out).labelStyle(.titleAndIcon)
                    actions(out).labelStyle(.iconOnly)
                }
            case .failure(let error):
                Image(systemName: "exclamationmark.triangle.fill").foregroundStyle(.orange)
                    .frame(width: 24)
                    .accessibilityLabel("Failed")
                VStack(alignment: .leading, spacing: 1) {
                    Text(input.lastPathComponent).lineLimit(1).truncationMode(.middle)
                    Text(error.localizedDescription).font(.caption).foregroundStyle(.secondary).lineLimit(2)
                        .help(error.localizedDescription)
                        .textSelection(.enabled)
                }
                Spacer(minLength: 0)
            }
        }
    }

    private func actions(_ out: URL) -> some View {
        HStack {
            Button("Show in Finder", systemImage: "magnifyingglass") { NSWorkspace.shared.activateFileViewerSelecting([out]) }
                .help("Show in Finder")
            SendToMenu(files: [out])
        }
        .fixedSize()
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

/// Running a batch several files at a time.
@MainActor
enum FileBatch {
    /// Outputs are named after their input, so two inputs with one name could pick the same output
    /// at the same moment. Those batches run one at a time.
    nonisolated static func distinctNames(_ inputs: [URL]) -> Bool {
        Set(inputs.map { $0.deletingPathExtension().lastPathComponent.lowercased() }).count == inputs.count
    }

    /// Runs `work` on every input, `atOnce` at a time, and reports the outcomes so far in the inputs'
    /// order. Returns true if it was cancelled before every file had been started.
    static func each(_ inputs: [URL], atOnce: Int, work: @escaping (URL) async throws -> URL,
                     finished: (Int, [FileOutcome]) -> Void) async -> Bool {
        var slots = [FileOutcome?](repeating: nil, count: inputs.count)
        var next = 0, done = 0
        await withTaskGroup(of: (Int, Result<URL, Error>).self) { group in
            func start() {
                guard next < inputs.count, !Task.isCancelled else { return }
                let i = next
                next += 1
                group.addTask { @MainActor in
                    do { return (i, .success(try await work(inputs[i]))) }
                    catch { return (i, .failure(error)) }
                }
            }
            for _ in 0..<atOnce { start() }
            while let (i, result) = await group.next() {
                slots[i] = FileOutcome(input: inputs[i], result: result)
                done += 1
                finished(done, slots.compactMap { $0 })
                start()
            }
        }
        guard next < inputs.count else { return false }
        finished(done, slots.compactMap { $0 } + [FileOutcome(input: inputs[next], result: .failure(FileOutcome.cancelled))])
        return true
    }
}

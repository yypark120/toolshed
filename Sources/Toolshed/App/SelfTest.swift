import AppKit
import ToolshedCore
import UniformTypeIdentifiers

/// Developer self-test: opens every tool page in turn, pre-loaded with matching sample files,
/// and logs each one that loads. A crash leaves the culprit as the last "opening" line.
///
///     open --env TOOLSHED_SELFTEST=/path/to/samples /Applications/Toolshed.app
///
/// Add `--env TOOLSHED_SELFTEST_RUN=1` to also press each file tool's main button and log
/// whether it produced output ("RESULT … ✓") or an error ("RESULT … ✗"). Outputs are written
/// next to the samples. Results go to <samples>/selftest.log.
@MainActor
enum SelfTest {
    static let samplesDir = ProcessInfo.processInfo.environment["TOOLSHED_SELFTEST"]
    static let runTools = samplesDir != nil && ProcessInfo.processInfo.environment["TOOLSHED_SELFTEST_RUN"] == "1"

    // Handshake with FileBatchView while a tool is auto-running.
    static var started = false
    static var finished = false
    private static var autoRunArmed = false

    static func runIfRequested() {
        openRequestedTool()
        guard let dir = samplesDir else { return }
        AutoRunHook.shouldRun = { shouldAutoRun() }
        AutoRunHook.report = { report($0) }
        Task { await run(URL(fileURLWithPath: dir)) }
    }

    /// Developer aid for screenshots: `TOOLSHED_OPEN="tool-id|/path/a|/path/b"` opens that tool
    /// with those files; add `TOOLSHED_OPEN_RUN=1` to press its main button too.
    /// `TOOLSHED_OPEN="search:shrink this video"` types a search on the home page instead,
    /// and `TOOLSHED_OPEN="category:video"` opens a category page.
    static func openRequestedTool() {
        applyScreenshotSettings()
        guard let spec = ProcessInfo.processInfo.environment["TOOLSHED_OPEN"] else { return }
        if spec.hasPrefix("search:") {
            Task { try? await Task.sleep(for: .seconds(1)); AppModel.shared.query = String(spec.dropFirst(7)) }
            return
        }
        if spec.hasPrefix("category:"), let category = ToolCategory(rawValue: String(spec.dropFirst(9))) {
            Task { try? await Task.sleep(for: .seconds(1)); AppModel.shared.sidebarClicked(.category(category)) }
            return
        }
        let parts = spec.split(separator: "|").map(String.init)
        guard let id = parts.first else { return }
        let files = parts.dropFirst().map { URL(fileURLWithPath: $0) }
        if ProcessInfo.processInfo.environment["TOOLSHED_OPEN_RUN"] == "1" {
            autoRunArmed = true
            AutoRunHook.shouldRun = { shouldAutoRun() }
            AutoRunHook.report = { _ in }
        }
        Task { try? await Task.sleep(for: .seconds(1)); AppModel.shared.openTool(id: id, files: files) }
    }

    /// `TOOLSHED_APPEARANCE=light|dark` and `TOOLSHED_WINDOW=900x600`, also for screenshots.
    private static func applyScreenshotSettings() {
        let env = ProcessInfo.processInfo.environment
        if let look = env["TOOLSHED_APPEARANCE"] { NSApp.appearance = NSAppearance(named: look == "dark" ? .darkAqua : .aqua) }
        let size = (env["TOOLSHED_WINDOW"] ?? "").split(separator: "x").compactMap { Double($0) }
        guard size.count == 2 else { return }
        Task {
            try? await Task.sleep(for: .seconds(0.5))
            guard let window = NSApp.windows.first(where: { $0.identifier?.rawValue.hasPrefix("main") == true }) else { return }
            var frame = window.frame
            frame.origin.y += frame.height - size[1]
            frame.size = CGSize(width: size[0], height: size[1])
            window.setFrame(frame, display: true)
            window.center()
        }
    }

    /// Pages that would scan personal folders or prompt for access just by opening.
    static let skipped: Set<String> = ["organize-downloads", "storage-explorer"]
    /// Tools not auto-run: they change system state, rename samples, or ask for permissions.
    static let notRun: Set<String> = ["transcribe", "add-subtitles", "fix-damaged-app", "reset-permissions", "uninstall-app", "batch-rename"]
    /// Tools that need two inputs of the same kind.
    static let needsTwo: Set<String> = ["merge-pdfs", "merge-videos", "images-to-pdf"]

    /// Called by FileBatchView when it appears with files: should it run itself?
    static func shouldAutoRun() -> Bool {
        guard autoRunArmed else { return false }
        autoRunArmed = false
        started = true
        return true
    }

    static func report(_ outcomes: [FileOutcome]) {
        for o in outcomes {
            switch o.result {
            case .success(let url): log("RESULT \(current) ✓ \(url.lastPathComponent)")
            case .failure(let error): log("RESULT \(current) ✗ \(error.localizedDescription.replacingOccurrences(of: "\n", with: " "))")
            }
        }
        if outcomes.isEmpty { log("RESULT \(current) ✗ no outcome") }
        finished = true
    }

    private static var current = ""
    private static var logURL: URL?
    private static func log(_ line: String) {
        guard let logURL, let h = try? FileHandle(forWritingTo: logURL) else { return }
        _ = try? h.seekToEnd(); try? h.write(contentsOf: Data((line + "\n").utf8)); try? h.close()
    }

    static func run(_ dir: URL) async {
        let log = dir.appendingPathComponent("selftest.log")
        try? "".write(to: log, atomically: true, encoding: .utf8)
        logURL = log
        let files = ((try? FileManager.default.contentsOfDirectory(at: dir, includingPropertiesForKeys: [.contentTypeKey])) ?? [])
            .filter { $0.lastPathComponent.hasPrefix("sample") }
            .sorted { $0.lastPathComponent < $1.lastPathComponent }
        func type(_ url: URL) -> UTType? { try? url.resourceValues(forKeys: [.contentTypeKey]).contentType }
        let model = AppModel.shared
        try? await Task.sleep(for: .seconds(2))

        for tool in model.catalog.tools {
            current = tool.id
            if skipped.contains(tool.id) { self.log("skip \(tool.id)"); continue }
            let accepts = tool.accepts.compactMap { UTType($0) }
            // One file per accepted kind (so Replace Audio gets a video and an audio file),
            // or two of the same kind for merging tools.
            var picked: [URL] = []
            for kind in accepts {
                if let match = files.first(where: { u in type(u).map { $0.conforms(to: kind) } == true && !picked.contains(u) }) {
                    picked.append(match)
                }
            }
            if needsTwo.contains(tool.id), let first = picked.first,
               let second = files.first(where: { $0 != first && type($0) != nil && type($0) == type(first) }) {
                picked = [first, second]
            }
            if !(tool.id == "replace-audio") && !needsTwo.contains(tool.id) { picked = Array(picked.prefix(1)) }

            self.log("opening \(tool.id) with \(picked.map(\.lastPathComponent).joined(separator: ", ").isEmpty ? "no file" : picked.map(\.lastPathComponent).joined(separator: ", "))")
            started = false; finished = false
            autoRunArmed = runTools && !picked.isEmpty && !notRun.contains(tool.id)
            model.openTool(id: tool.id, files: picked)
            // Give the page time to appear (and to crash, if it's going to). A tool that runs itself
            // gets up to 2.5 s to start, and the wait ends as soon as it does.
            for _ in 0..<(autoRunArmed ? 50 : 8) where !started { try? await Task.sleep(for: .seconds(0.05)) }
            if started {
                // Wait for the tool to finish (generous for video encodes and LibreOffice).
                for _ in 0..<1200 where !finished { try? await Task.sleep(for: .seconds(0.1)) }
                if !finished { self.log("RESULT \(tool.id) ✗ timed out") }
            }
            autoRunArmed = false
            self.log("ok \(tool.id)")
        }
        model.sidebar = .home
        self.log("DONE")
    }
}

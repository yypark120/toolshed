import AppKit
import UniformTypeIdentifiers

/// Developer self-test: opens every tool page in turn, pre-loaded with a matching sample file,
/// and logs each one that loads. A crash leaves the culprit as the last "opening" line.
///
///     open --env TOOLSHED_SELFTEST=/path/to/samples /Applications/Toolshed.app
///
/// The samples folder holds one file per kind (video, audio, image, PDF, documents…).
/// Results go to <samples>/selftest.log. Nothing is processed; pages only load.
@MainActor
enum SelfTest {
    static func runIfRequested() {
        guard let dir = ProcessInfo.processInfo.environment["TOOLSHED_SELFTEST"] else { return }
        let samples = URL(fileURLWithPath: dir)
        Task { await run(samples) }
    }

    /// Tools whose pages would scan personal folders or prompt for access on open.
    static let skipped: Set<String> = ["organize-downloads", "storage-explorer"]

    static func run(_ dir: URL) async {
        let log = dir.appendingPathComponent("selftest.log")
        try? "".write(to: log, atomically: true, encoding: .utf8)
        func write(_ line: String) {
            guard let h = try? FileHandle(forWritingTo: log) else { return }
            _ = try? h.seekToEnd(); try? h.write(contentsOf: Data((line + "\n").utf8)); try? h.close()
        }
        let files = ((try? FileManager.default.contentsOfDirectory(at: dir, includingPropertiesForKeys: [.contentTypeKey])) ?? [])
            .filter { $0.lastPathComponent != "selftest.log" }
        let model = AppModel.shared
        try? await Task.sleep(for: .seconds(2))
        for tool in model.catalog.tools {
            if skipped.contains(tool.id) { write("skip \(tool.id)"); continue }
            let accepts = tool.accepts.compactMap { UTType($0) }
            let match = files.first { url in
                guard let t = try? url.resourceValues(forKeys: [.contentTypeKey]).contentType else { return false }
                return accepts.contains { t.conforms(to: $0) }
            }
            write("opening \(tool.id) with \(match?.lastPathComponent ?? "no file")")
            model.openTool(id: tool.id, files: match.map { [$0] } ?? [])
            try? await Task.sleep(for: .seconds(2.5))
            write("ok \(tool.id)")
        }
        model.sidebar = .home
        write("DONE")
    }
}

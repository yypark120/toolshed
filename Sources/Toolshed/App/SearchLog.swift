import AppKit
import Foundation

/// Local-only log of searches that missed or needed a non-top pick.
/// Read it now and then and add the phrasings to Catalog/*.json. Nothing leaves the Mac.
enum SearchLog {
    static var fileURL: URL {
        let dir = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
            .appendingPathComponent("Toolshed", isDirectory: true)
        try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        return dir.appendingPathComponent("search-log.jsonl")
    }

    static func record(query: String, picked: String?, rank: Int?, suggestions: [String]) {
        var entry: [String: Any] = [
            "date": ISO8601DateFormatter().string(from: .now),
            "query": query,
            "suggestions": suggestions,
        ]
        entry["picked"] = picked ?? NSNull()
        entry["rank"] = rank ?? NSNull()
        guard var line = try? JSONSerialization.data(withJSONObject: entry, options: [.sortedKeys]) else { return }
        line.append(0x0A)
        if let handle = try? FileHandle(forWritingTo: fileURL) {
            defer { try? handle.close() }
            _ = try? handle.seekToEnd()
            try? handle.write(contentsOf: line)
        } else {
            try? line.write(to: fileURL)
        }
    }

    static func revealInFinder() {
        if !FileManager.default.fileExists(atPath: fileURL.path) { try? Data().write(to: fileURL) }
        NSWorkspace.shared.activateFileViewerSelecting([fileURL])
    }
}

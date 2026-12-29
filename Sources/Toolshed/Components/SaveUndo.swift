import AppKit

/// ⌘Z: moves the files the last save made to the Trash. Only files that tool code records here, that
/// were created by that save and haven't changed since, so originals are never touched.
@MainActor @Observable
final class SaveUndo {
    static let shared = SaveUndo()

    /// The files the last undo moved, and where in the Trash each one went. Views that list results watch this.
    struct Undone: Equatable {
        let id = UUID()
        let trashed: [URL: URL]
    }
    private(set) var last: Undone?

    private struct File {
        var url: URL
        let stamp: Stamp
    }
    private struct Stamp: Equatable {
        let size: Int
        let modified: Date?

        init?(_ url: URL) {
            guard let values = try? URL(fileURLWithPath: url.path)
                .resourceValues(forKeys: [.fileSizeKey, .contentModificationDateKey]) else { return nil }
            size = values.fileSize ?? 0
            modified = values.contentModificationDate
        }
    }
    @ObservationIgnored private var saves: [[File]] = []

    /// Call with what a tool just wrote. `since` drops anything that existed before the save began.
    func record(_ urls: [URL], since start: Date? = nil) {
        let files = urls.compactMap { url -> File? in
            if let start {
                guard let created = try? URL(fileURLWithPath: url.path).resourceValues(forKeys: [.creationDateKey]).creationDate,
                      created >= start.addingTimeInterval(-1) else { return nil }
            }
            return Stamp(url).map { File(url: url, stamp: $0) }
        }
        if !files.isEmpty { saves.append(files) }
    }

    /// Keeps undo pointing at a result after "Move To…".
    func moved(_ old: URL, to new: URL) {
        saves = saves.map { $0.map { var f = $0; if f.url.path == old.path { f.url = new }; return f } }
    }

    /// Returns false when there is no save left to undo.
    @discardableResult func undo() -> Bool {
        while let files = saves.popLast() {
            let present = files.filter { FileManager.default.fileExists(atPath: $0.url.path) }
            if present.isEmpty { continue } // already thrown away by hand
            var trashed: [URL: URL] = [:]
            for file in present where Stamp(file.url) == file.stamp {
                var inTrash: NSURL?
                if (try? FileManager.default.trashItem(at: file.url, resultingItemURL: &inTrash)) != nil, let inTrash {
                    trashed[file.url] = inTrash as URL
                }
            }
            if trashed.count < present.count { NSSound.beep() } // changed since it was saved: left alone
            last = Undone(trashed: trashed)
            return true
        }
        return false
    }
}

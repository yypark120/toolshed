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
        /// Taken off the main thread: an unzipped folder can hold hundreds of thousands of files.
        var stamp: Task<Stamp?, Never>
    }
    private struct Stamp: Equatable {
        var size = 0
        var count = 0
        var modified: Date?

        /// A folder is stamped by what's inside it: editing a file in place doesn't change the folder's date.
        init?(_ url: URL) {
            let keys: Set<URLResourceKey> = [.isDirectoryKey, .fileSizeKey, .contentModificationDateKey]
            let root = URL(fileURLWithPath: url.path)
            guard let values = try? root.resourceValues(forKeys: keys) else { return nil }
            guard values.isDirectory == true else {
                size = values.fileSize ?? 0
                modified = values.contentModificationDate
                return
            }
            let inside = FileManager.default.enumerator(at: root, includingPropertiesForKeys: Array(keys))
            while let file = inside?.nextObject() as? URL {
                // Finder writes .DS_Store just by showing a folder.
                guard file.lastPathComponent != ".DS_Store", let v = try? file.resourceValues(forKeys: keys) else { continue }
                count += 1
                if v.isDirectory == true { continue }
                size += v.fileSize ?? 0
                if let date = v.contentModificationDate { modified = max(modified ?? date, date) }
            }
        }
    }
    @ObservationIgnored private var saves: [[File]] = []

    /// Call with what a tool just wrote. `since` drops anything that existed before the save began.
    func record(_ urls: [URL], since start: Date? = nil) {
        let files = urls.compactMap { url -> File? in
            if WorkspaceFiles.contains(url) { return nil }
            if let start {
                guard let created = try? URL(fileURLWithPath: url.path).resourceValues(forKeys: [.creationDateKey]).creationDate,
                      created >= start.addingTimeInterval(-1) else { return nil }
            }
            return File(url: url, stamp: Self.stamp(url))
        }
        if !files.isEmpty { saves.append(files) }
    }

    private static func stamp(_ url: URL) -> Task<Stamp?, Never> {
        Task.detached(priority: .userInitiated) { Stamp(url) }
    }

    /// Call after a save that can't be undone (it replaced or renamed a file), so ⌘Z doesn't reach
    /// past it to something older.
    func forget() { saves = [] }

    /// Call when a recorded file has finished being written after all.
    func restamp(_ url: URL) {
        let stamp = Self.stamp(url)
        saves = saves.map { $0.map { var f = $0; if f.url.path == url.path { f.stamp = stamp }; return f } }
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
            Task { await trash(present) }
            return true
        }
        return false
    }

    private func trash(_ files: [File]) async {
        var trashed: [URL: URL] = [:]
        for file in files {
            let url = file.url
            guard let saved = await file.stamp.value, await Self.stamp(url).value == saved else { continue }
            var inTrash: NSURL?
            if (try? FileManager.default.trashItem(at: url, resultingItemURL: &inTrash)) != nil, let inTrash {
                trashed[url] = inTrash as URL
            }
        }
        if trashed.count < files.count { NSSound.beep() } // changed since it was saved: left alone
        last = Undone(trashed: trashed)
    }
}

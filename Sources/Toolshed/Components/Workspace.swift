import SwiftUI
import UniformTypeIdentifiers

/// The three places where one file gets several edits before it is saved.
enum WorkspaceKind: String, CaseIterable, Identifiable {
    case pdf, video, audio

    var id: String { rawValue }
    var title: String { switch self { case .pdf: "PDF"; case .video: "Video"; case .audio: "Audio" } }
    var symbol: String { switch self { case .pdf: "doc.richtext"; case .video: "film"; case .audio: "waveform" } }
    var summary: String {
        switch self {
        case .pdf: "Reorder, sign, fill, redact and more"
        case .video: "Trim, crop, speed up, subtitle and more"
        case .audio: "Trim, clean up, level and join"
        }
    }
    var type: UTType { switch self { case .pdf: .pdf; case .video: .movie; case .audio: .audio } }

    /// The tools offered as edits, by catalog id.
    var tools: [String] {
        switch self {
        case .pdf: ["organize-pdf", "sign-pdf", "fill-forms", "redact-pdf", "crop-pdf", "page-numbers", "watermark-pdf",
                    "merge-pdfs", "ocr-pdf", "compress-pdf", "add-password"]
        case .video: ["trim-video", "crop-rotate-video", "change-speed", "resize-video", "mute-video",
                      "replace-audio", "add-subtitles", "stabilize-video", "reverse-video", "compress-video", "convert-video"]
        case .audio: ["trim-audio", "clean-audio", "even-loudness", "merge-audio", "convert-audio"]
        }
    }

    func accepts(_ url: URL) -> Bool { UTType(filenameExtension: url.pathExtension)?.conforms(to: type) == true }

    /// The id its page has in the navigation path.
    var pageID: String { "workspace." + rawValue }
    init?(pageID: String) {
        guard pageID.hasPrefix("workspace.") else { return nil }
        self.init(rawValue: String(pageID.dropFirst("workspace.".count)))
    }
}

/// Where workspaces keep their copies. What tools write in here stays here: it isn't moved to the
/// default save folder and ⌘Z doesn't record it.
enum WorkspaceFiles {
    static var root: URL {
        FileManager.default.temporaryDirectory.appendingPathComponent("toolshed-workspaces", isDirectory: true)
    }
    static func contains(_ url: URL) -> Bool {
        url.resolvingSymlinksInPath().path.hasPrefix(root.resolvingSymlinksInPath().path + "/")
    }
}

/// One file being edited: the original, and a copy for each edit so far.
struct WorkspaceSession: Equatable {
    let original: URL
    private(set) var versions: [URL]
    /// The version last written out by Save.
    private(set) var savedVersion: URL?

    var current: URL { versions[versions.count - 1] }
    var canUndo: Bool { versions.count > 1 }
    var unsaved: Bool { canUndo && savedVersion != current }

    init(opening original: URL) throws {
        let folder = WorkspaceFiles.root.appendingPathComponent(UUID().uuidString, isDirectory: true)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        let copy = folder.appendingPathComponent(original.lastPathComponent)
        try FileManager.default.copyItem(at: original, to: copy)
        self.original = original
        versions = [copy]
    }

    /// Takes what a tool just made as the file to go on with. Anything written elsewhere is ignored.
    mutating func apply(_ made: URL) {
        var isFolder: ObjCBool = false
        guard WorkspaceFiles.contains(made), made != current,
              FileManager.default.fileExists(atPath: made.path, isDirectory: &isFolder), !isFolder.boolValue else { return }
        // Each version gets a short name of its own, so names don't grow with every edit.
        let folder = WorkspaceFiles.root.appendingPathComponent(UUID().uuidString, isDirectory: true)
        let next = folder.appendingPathComponent(original.deletingPathExtension().lastPathComponent)
            .appendingPathExtension(made.pathExtension)
        do {
            try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
            try FileManager.default.moveItem(at: made, to: next)
            versions.append(next)
        } catch { versions.append(made) }
    }

    mutating func undo() { if canUndo { versions.removeLast() } }

    /// Writes the current version into `folder`, never over anything.
    mutating func save(into folder: URL) throws -> URL {
        let name = original.deletingPathExtension().lastPathComponent + " edited"
        let out = OutputPath.named(name, in: folder, ext: current.pathExtension)
        try FileManager.default.copyItem(at: current, to: out)
        savedVersion = current
        return out
    }
}

/// Sessions outlive their page, so going to another tool and back loses nothing.
@MainActor @Observable
final class WorkspaceStore {
    static let shared = WorkspaceStore()
    var sessions: [WorkspaceKind: WorkspaceSession] = [:]
    private(set) var error: String?

    private init() {
        // Copies left by the last run.
        try? FileManager.default.removeItem(at: WorkspaceFiles.root)
    }

    /// Starts on a file, asking first if that would throw away unsaved edits.
    func open(_ url: URL, in kind: WorkspaceKind) {
        error = nil
        guard kind.accepts(url) else { error = "\(url.lastPathComponent) doesn't open in the \(kind.title) workspace."; return }
        if let session = sessions[kind] {
            if session.original == url { return }
            if session.unsaved, !confirmDiscard(session) { return }
        }
        do { sessions[kind] = try WorkspaceSession(opening: url) }
        catch { self.error = error.localizedDescription }
    }

    func close(_ kind: WorkspaceKind) {
        error = nil
        if let session = sessions[kind], session.unsaved, !confirmDiscard(session) { return }
        sessions[kind] = nil
    }

    private func confirmDiscard(_ session: WorkspaceSession) -> Bool {
        let alert = NSAlert()
        alert.messageText = "Discard your edits to “\(session.original.lastPathComponent)”?"
        alert.informativeText = "They haven't been saved. The original file is unchanged."
        alert.addButton(withTitle: "Discard")
        alert.addButton(withTitle: "Cancel")
        return alert.runModal() == .alertFirstButtonReturn
    }
}

extension EnvironmentValues {
    /// Set inside a workspace: tools report the file they just made to it.
    @Entry var madeFile: ((URL) -> Void)? = nil
}

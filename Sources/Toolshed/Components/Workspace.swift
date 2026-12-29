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

    /// The tools offered, by catalog id: every one that takes this kind of file. What one makes of the same
    /// kind becomes the next version; anything else (pictures, a transcript) is saved beside the original.
    var tools: [String] {
        switch self {
        case .pdf: ["organize-pdf", "delete-pages", "extract-pages", "split-pdf", "merge-pdfs", "sign-pdf", "fill-forms",
                    "redact-pdf", "crop-pdf", "page-numbers", "watermark-pdf", "ocr-pdf", "compress-pdf", "add-password",
                    "remove-password", "pdf-to-images", "extract-text", "pdf-to-csv", "compare-pdfs"]
        case .video: ["trim-video", "split-media", "merge-videos", "crop-rotate-video", "resize-video", "change-speed",
                      "reverse-video", "stabilize-video", "mute-video", "replace-audio", "clean-audio", "even-loudness",
                      "add-subtitles", "transcribe", "compress-video", "convert-video", "extract-audio", "convert-audio",
                      "extract-frames", "video-to-gif", "bpm-finder", "audio-quality", "media-info"]
        case .audio: ["trim-audio", "split-media", "loop-chopper", "merge-audio", "clean-audio", "even-loudness",
                      "tempo-pitch", "bpm-finder", "audio-quality", "audio-tags", "transcribe", "convert-audio", "media-info"]
        }
    }

    /// A tool's name in the strip, where the workspace already says what kind of file it is.
    func shortName(_ id: String) -> String? {
        ["organize-pdf": "Organize", "delete-pages": "Delete", "extract-pages": "Extract", "split-pdf": "Split",
         "merge-pdfs": "Merge", "sign-pdf": "Sign", "fill-forms": "Forms", "redact-pdf": "Redact", "crop-pdf": "Crop",
         "page-numbers": "Numbers", "watermark-pdf": "Watermark", "ocr-pdf": "OCR", "compress-pdf": "Compress",
         "add-password": "Password", "remove-password": "Unlock", "pdf-to-images": "Images", "extract-text": "Text",
         "pdf-to-csv": "Tables", "compare-pdfs": "Compare", "trim-video": "Trim", "split-media": "Split",
         "merge-videos": "Merge", "crop-rotate-video": "Crop", "resize-video": "Resize", "change-speed": "Speed",
         "reverse-video": "Reverse", "stabilize-video": "Stabilize", "mute-video": "Mute", "replace-audio": "Soundtrack",
         "clean-audio": "Clean Up", "even-loudness": "Loudness", "add-subtitles": "Subtitles", "transcribe": "Transcribe",
         "compress-video": "Compress", "convert-video": "Convert", "extract-audio": "Audio", "extract-frames": "Frames",
         "video-to-gif": "GIF", "bpm-finder": "BPM", "audio-quality": "Quality", "media-info": "Info",
         "trim-audio": "Trim", "loop-chopper": "Loops", "merge-audio": "Merge", "tempo-pitch": "Tempo",
         "audio-tags": "Tags", "convert-audio": self == .video ? "To Audio" : "Convert"][id]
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
    /// This process's own folder. Every copy of Toolshed shares `root`, so each keeps to its own.
    static var mine: URL { root.appendingPathComponent(String(getpid()), isDirectory: true) }

    /// Clears what earlier runs left, and leaves alone anything a running copy may be using.
    static func sweep() {
        let files = FileManager.default
        for folder in (try? files.contentsOfDirectory(at: root, includingPropertiesForKeys: nil)) ?? [] {
            // Signal 0 only asks whether the process is still running.
            if let pid = pid_t(folder.lastPathComponent), kill(pid, 0) == 0 { continue }
            try? files.removeItem(at: folder)
        }
    }
    static func contains(_ url: URL) -> Bool {
        url.resolvingSymlinksInPath().path.hasPrefix(root.resolvingSymlinksInPath().path + "/")
    }
}

/// One file being edited: the original, and a copy for each edit so far.
struct WorkspaceSession: Equatable {
    let original: URL
    private(set) var versions: [URL]
    /// Edits taken back, newest last, until a new edit replaces them.
    private var undone: [URL] = []
    /// The version last written out by Save.
    private(set) var savedVersion: URL?

    var current: URL { versions[versions.count - 1] }
    var canUndo: Bool { versions.count > 1 }
    var canRedo: Bool { !undone.isEmpty }
    var unsaved: Bool { canUndo && savedVersion != current }

    init(opening original: URL) throws {
        let folder = WorkspaceFiles.mine.appendingPathComponent(UUID().uuidString, isDirectory: true)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        let copy = folder.appendingPathComponent(original.lastPathComponent)
        try FileManager.default.copyItem(at: original, to: copy)
        self.original = original
        versions = [copy]
    }

    /// Writes a copy of something a tool made that the workspace can't go on editing, such as a folder of
    /// pictures or a transcript, into `folder`. Returns nil for anything that isn't in the workspace's copies.
    static func export(_ made: URL, into folder: URL) throws -> URL? {
        guard WorkspaceFiles.contains(made), FileManager.default.fileExists(atPath: made.path) else { return nil }
        let out = OutputPath.unique(folder.appendingPathComponent(made.lastPathComponent))
        try FileManager.default.copyItem(at: made, to: out)
        return out
    }

    /// Takes what a tool just made as the file to go on with. Anything written elsewhere is ignored.
    mutating func apply(_ made: URL) {
        var isFolder: ObjCBool = false
        guard WorkspaceFiles.contains(made), made != current,
              FileManager.default.fileExists(atPath: made.path, isDirectory: &isFolder), !isFolder.boolValue else { return }
        // Each version gets a short name of its own, so names don't grow with every edit.
        let folder = WorkspaceFiles.mine.appendingPathComponent(UUID().uuidString, isDirectory: true)
        let next = folder.appendingPathComponent(original.deletingPathExtension().lastPathComponent)
            .appendingPathExtension(made.pathExtension)
        undone = []
        do {
            try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
            try FileManager.default.moveItem(at: made, to: next)
            versions.append(next)
        } catch { versions.append(made) }
    }

    mutating func undo() { if canUndo { undone.append(versions.removeLast()) } }
    mutating func redo() { if let next = undone.popLast() { versions.append(next) } }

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
    /// The workspace on screen, which ⌘Z belongs to.
    var active: WorkspaceKind?

    /// Undoes or redoes an edit in the workspace on screen. False when none is open on a file.
    func step(redo: Bool) -> Bool {
        guard let active, sessions[active] != nil else { return false }
        if redo { sessions[active]?.redo() } else { sessions[active]?.undo() }
        return true
    }

    private init() {
        WorkspaceFiles.sweep()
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

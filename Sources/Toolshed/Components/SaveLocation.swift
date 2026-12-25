import AppKit

/// Where results are saved. Tools write next to the original; when you pick somewhere else,
/// the finished files are moved there.
///
/// By default each run asks with the standard Mac folder sheet, opened on the default location.
/// Its "Always save here" box makes that the default and stops asking (Setup turns it back on).
@MainActor
enum SaveLocation {
    enum Choice: Equatable {
        case besideOriginals
        case folder(URL)
    }

    static let askKey = "Save.askEachTime"
    static let folderKey = "Save.defaultFolder"

    static var asksEachTime: Bool {
        get { UserDefaults.standard.object(forKey: askKey) as? Bool ?? true }
        set { UserDefaults.standard.set(newValue, forKey: askKey) }
    }

    /// The saved default: a folder, or nil for "next to the originals".
    static var defaultFolder: URL? {
        get {
            guard let path = UserDefaults.standard.string(forKey: folderKey), !path.isEmpty,
                  FileManager.default.fileExists(atPath: path) else { return nil }
            return URL(fileURLWithPath: path, isDirectory: true)
        }
        set { UserDefaults.standard.set(newValue?.path ?? "", forKey: folderKey) }
    }

    static var defaultChoice: Choice { defaultFolder.map(Choice.folder) ?? .besideOriginals }

    /// Asks where to save (or uses the default without asking). Nil means the sheet was cancelled.
    /// Tools with no input file (downloads, scans) pass the folder they normally use as `home`;
    /// for them "next to the originals" means that folder.
    static func choose(for inputs: [URL], home: URL? = nil) async -> Choice? {
        guard asksEachTime else { return defaultChoice }
        let originals = inputs.first?.deletingLastPathComponent() ?? home

        let panel = NSOpenPanel()
        panel.canChooseDirectories = true
        panel.canChooseFiles = false
        panel.canCreateDirectories = true
        panel.allowsMultipleSelection = false
        panel.prompt = "Save Here"
        panel.message = inputs.count == 1 ? "Where should the result be saved?" : "Where should the results be saved?"
        panel.directoryURL = defaultFolder ?? originals
        let always = NSButton(checkboxWithTitle: "Always save here and don't ask again", target: nil, action: nil)
        let accessory = NSView(frame: NSRect(x: 0, y: 0, width: 320, height: 36))
        always.frame.origin = NSPoint(x: 12, y: 9)
        accessory.addSubview(always)
        panel.accessoryView = accessory
        panel.isAccessoryViewDisclosed = true

        let response: NSApplication.ModalResponse
        if let window = NSApp.keyWindow ?? NSApp.mainWindow {
            response = await withCheckedContinuation { c in panel.beginSheetModal(for: window) { c.resume(returning: $0) } }
        } else {
            response = panel.runModal()
        }
        guard response == .OK, let folder = panel.url else { return nil }

        // Picking the originals' own folder means "next to the originals", for this run and as a default.
        let choice: Choice = same(folder, originals) ? .besideOriginals : .folder(folder)
        if always.state == .on {
            if case .folder(let f) = choice { defaultFolder = f } else { defaultFolder = nil }
            asksEachTime = false
        }
        return choice
    }

    /// Moves a finished result from next to its original into the chosen folder. Results the
    /// tool put anywhere else (or wrote over the original) stay where they are.
    static func place(_ output: URL, from input: URL, in choice: Choice) throws -> URL {
        guard case .folder(let folder) = choice, output != input,
              same(output.deletingLastPathComponent(), input.deletingLastPathComponent()),
              !same(folder, output.deletingLastPathComponent()) else { return output }
        let target = OutputPath.unique(folder.appendingPathComponent(output.lastPathComponent))
        try FileManager.default.moveItem(at: output, to: target)
        return target
    }

    /// The folder to write into directly: the chosen one, or the tool's usual `home`.
    static func folder(for choice: Choice, home: URL) -> URL {
        if case .folder(let f) = choice { return f }
        return home
    }

    /// Where tools that can't stop to ask (recordings) save: the default folder, or their usual `home`.
    /// `home` is only worked out if it's needed, since doing so can create the folder.
    static func folderWithoutAsking(home: @autoclosure () -> URL) -> URL { defaultFolder ?? home() }

    /// Moves a file a tool already wrote into the chosen folder (no-op for "next to the originals").
    static func move(_ output: URL, to choice: Choice) throws -> URL {
        guard case .folder(let folder) = choice, !same(folder, output.deletingLastPathComponent()) else { return output }
        let target = OutputPath.unique(folder.appendingPathComponent(output.lastPathComponent))
        try FileManager.default.moveItem(at: output, to: target)
        return target
    }

    static var downloads: URL { FileManager.default.urls(for: .downloadsDirectory, in: .userDomainMask)[0] }

    private static func same(_ a: URL?, _ b: URL?) -> Bool {
        guard let a, let b else { return false }
        return a.standardizedFileURL.resolvingSymlinksInPath().path == b.standardizedFileURL.resolvingSymlinksInPath().path
    }
}

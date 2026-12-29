import AppKit

/// Where results are saved. Tools save to the default location without asking, so the result shows
/// in the app first; "Move To…" on the result sends it somewhere else. Its "Always save here" box
/// makes that folder the default.
@MainActor
enum SaveLocation {
    enum Choice: Equatable {
        case besideOriginals
        case folder(URL)
    }

    static let folderKey = "Save.defaultFolder"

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

    /// "Move To…": asks for a folder and moves finished results there. `moved` maps each old location
    /// to its new one; it is empty if the sheet was cancelled.
    static func moveResults(_ files: [URL], originals: URL?) async -> (moved: [URL: URL], error: String?) {
        guard let first = files.first else { return ([:], nil) }
        let panel = NSOpenPanel()
        panel.canChooseDirectories = true
        panel.canChooseFiles = false
        panel.canCreateDirectories = true
        panel.allowsMultipleSelection = false
        panel.prompt = "Move Here"
        panel.message = files.count == 1 ? "Where should the result go?" : "Where should the results go?"
        panel.directoryURL = first.deletingLastPathComponent()
        let always = NSButton(checkboxWithTitle: "Always save here from now on", target: nil, action: nil)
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
        guard response == .OK, let folder = panel.url else { return ([:], nil) }

        // Picking the originals' own folder as the default means "next to the originals".
        if always.state == .on { defaultFolder = same(folder, originals) ? nil : folder }
        var moved: [URL: URL] = [:]
        do {
            for file in files {
                let new = try move(file, to: .folder(folder))
                moved[file] = new
                SaveUndo.shared.moved(file, to: new)
            }
        } catch { return (moved, error.localizedDescription) }
        return (moved, nil)
    }

    /// Moves a finished result from next to its original into the chosen folder. Results the
    /// tool put anywhere else (or wrote over the original) stay where they are.
    static func place(_ output: URL, from input: URL, in choice: Choice) throws -> URL {
        guard case .folder(let folder) = choice, output != input, !WorkspaceFiles.contains(output),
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
        guard case .folder(let folder) = choice, !WorkspaceFiles.contains(output),
              !same(folder, output.deletingLastPathComponent()) else { return output }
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

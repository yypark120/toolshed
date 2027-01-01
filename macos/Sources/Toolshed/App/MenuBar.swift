import SwiftUI
import ServiceManagement

/// Toolshed in the menu bar: quick access to the window, pinned tools, clipboard history and Keep Awake.
struct MenuBarContent: View {
    @Environment(AppModel.self) private var model
    @Environment(\.openWindow) private var openWindow
    @State private var clipboard = ClipboardHistory.shared
    @State private var awake = KeepAwake.shared
    @State private var loginItem = LoginItem.shared

    var body: some View {
        Button("Open Toolshed") { model.showMainWindow() }
        Button("Find a Tool…") { model.focusSearch() }
        Divider()

        if !model.pinnedTools.isEmpty {
            Section("Pinned") {
                ForEach(model.pinnedTools) { tool in
                    Button { model.openTool(id: tool.id) } label: { Label(tool.name, systemImage: tool.symbol) }
                }
            }
            Divider()
        }

        Menu("Clipboard History") {
            let recent = clipboard.items.prefix(12)
            if recent.isEmpty { Text("Nothing copied yet") }
            ForEach(Array(recent)) { item in
                Button(Self.preview(item.text)) { clipboard.copy(item) }
            }
            Divider()
            Button("Show All…") { model.openTool(id: "clipboard-history") }
        }

        Menu(awake.isOn ? "Keep Awake: On" : "Keep Awake") {
            if awake.isOn { Button("Turn Off") { awake.stop() } ; Divider() }
            Button("15 Minutes") { awake.start(for: 900) }
            Button("1 Hour") { awake.start(for: 3600) }
            Button("2 Hours") { awake.start(for: 7200) }
            Button("Until I Turn It Off") { awake.start(for: nil) }
        }

        if !model.recentTools.isEmpty {
            Menu("Recent Tools") {
                ForEach(model.recentTools) { tool in Button(tool.name) { model.openTool(id: tool.id) } }
            }
        }

        Divider()
        Toggle("Launch at Login", isOn: Binding(get: { loginItem.isEnabled }, set: { on in
            loginItem.set(on)
            if let error = loginItem.error {
                let alert = NSAlert()
                alert.messageText = "Couldn't change Launch at Login"
                alert.informativeText = error
                NSApp.activate()
                alert.runModal()
            }
        }))
        SettingsLink { Text("Setup…") }
        Divider()
        Button("Quit Toolshed") { NSApp.terminate(nil) }.keyboardShortcut("q")
            .onAppear { model.openMainWindow = { openWindow(id: "main") } }
    }

    /// The first non-empty line, trimmed and cut to 48 characters. It reads only as far as it has to:
    /// a clip can be many megabytes, and this runs for twelve of them when the menu is built.
    static func preview(_ text: String) -> String {
        let spaces = CharacterSet.whitespaces
        let start = text.drop(while: \.isNewline)
        // Nothing but line breaks (never recorded, but keep it as it was).
        if start.isEmpty { return text.dropFirst(48).isEmpty ? text : String(text.prefix(47)) + "…" }
        let body = Substring(start.unicodeScalars.drop(while: spaces.contains))
        // More than 48 characters follow only if something other than a space does, before the line ends.
        let rest = body.dropFirst(48).unicodeScalars.first { !spaces.contains($0) }
        if let rest, !Character(rest).isNewline, !body.prefix(48).contains(where: \.isNewline) {
            return String(body.prefix(47)) + "…"
        }
        return body.prefix(48).prefix { !$0.isNewline }.trimmingCharacters(in: spaces)
    }
}

/// Launch at login through macOS's own Login Items (System Settings → General → Login Items).
@MainActor @Observable
final class LoginItem {
    static let shared = LoginItem()
    private(set) var status = SMAppService.mainApp.status
    var error: String?

    /// It can be turned off in System Settings, so look again whenever a menu opens.
    private init() {
        NotificationCenter.default.addObserver(forName: NSMenu.didBeginTrackingNotification, object: nil, queue: .main) { _ in
            MainActor.assumeIsolated { LoginItem.shared.refresh() }
        }
    }

    var isEnabled: Bool { status == .enabled }
    var needsApproval: Bool { status == .requiresApproval }

    func set(_ on: Bool) {
        do {
            if on { try SMAppService.mainApp.register() } else { try SMAppService.mainApp.unregister() }
            error = nil
        } catch { self.error = error.localizedDescription }
        refresh()
    }

    func refresh() { status = SMAppService.mainApp.status }
}

/// Finder right-click actions (macOS Services). Each one is declared in Info.plist (NSServices);
/// `userData` is the tool id, or empty for "Open in Toolshed".
final class FinderServices: NSObject {
    @objc func openTool(_ pboard: NSPasteboard, userData: String?, error: AutoreleasingUnsafeMutablePointer<NSString?>) {
        let urls = (pboard.readObjects(forClasses: [NSURL.self], options: [.urlReadingFileURLsOnly: true]) as? [URL]) ?? []
        let id = userData ?? ""
        Task { @MainActor in
            if id.isEmpty { AppModel.shared.suggestTools(for: urls) }
            else { AppModel.shared.openTool(id: id, files: urls) }
        }
    }
}

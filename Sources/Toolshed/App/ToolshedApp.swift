import SwiftUI
import CoreSpotlight
import ToolshedCore

/// The app, or with no UI: with `--mcp` an MCP server on stdin/stdout, and with `--cli` (what the
/// `toolshed` command passes) a command line tool. Anything else is a normal launch.
@main
enum ToolshedMain {
    @MainActor static func main() {
        let arguments = Array(CommandLine.arguments.dropFirst())
        if arguments.first == "--cli" { CLI.run(Array(arguments.dropFirst())) }
        else if arguments.contains("--mcp") { MCPServer.run() }
        else { ToolshedApp.main() }
    }
}

struct ToolshedApp: App {
    @NSApplicationDelegateAdaptor private var delegate: AppDelegate
    @State private var model = AppModel.shared
    @AppStorage("showMenuBarIcon") private var showMenuBarIcon = true

    var body: some Scene {
        Window("Toolshed", id: "main") {
            ContentView()
                .environment(model)
                .modifier(Accented())
                .frame(minWidth: 900, minHeight: 600)
        }
        .defaultSize(width: 1180, height: 780)
        .commands {
            // ⌘Z undoes typing where there is typing to undo, and otherwise the last save.
            CommandGroup(replacing: .undoRedo) {
                Button("Undo") { AppDelegate.undo() }
                    .keyboardShortcut("z", modifiers: .command)
                Button("Redo") { AppDelegate.redo() }
                    .keyboardShortcut("z", modifiers: [.command, .shift])
            }
            CommandGroup(after: .newItem) {
                OpenFilesButton()
                Button("Find a Tool…") { model.focusSearch() }
                    .keyboardShortcut("k", modifiers: .command)
            }
            CommandMenu("Go") {
                Button("All Tools") { model.showMainWindow(); model.sidebarClicked(.home) }
                    .keyboardShortcut("1", modifiers: .command)
                ForEach(Array(ToolCategory.allCases.enumerated()), id: \.element) { i, category in
                    Button(category.title) { model.showMainWindow(); model.sidebarClicked(.category(category)) }
                        .keyboardShortcut(KeyEquivalent(Character("\(i + 2)")), modifiers: .command)
                }
                Divider()
                Button("Back") { model.goBack() }
                    .keyboardShortcut("[", modifiers: .command)
                    .disabled(model.history.past.isEmpty)
                Button("Forward") { model.goForward() }
                    .keyboardShortcut("]", modifiers: .command)
                    .disabled(model.history.future.isEmpty)
            }
            CommandGroup(after: .help) {
                Button("Welcome to Toolshed") { model.showMainWindow(); model.showWelcome = true }
                Button("Show Search Log in Finder") { SearchLog.revealInFinder() }
            }
        }

        MenuBarExtra("Toolshed", systemImage: "wrench.and.screwdriver", isInserted: $showMenuBarIcon) {
            MenuBarContent().environment(model)
        }

        Settings {
            SetupView().frame(width: 640, height: 720).environment(model).modifier(Accented())
        }
    }
}

/// ⌘O: what the open tool's "Choose…" button does.
private struct OpenFilesButton: View {
    @FocusedValue(\.chooseFiles) private var choose

    var body: some View {
        Button("Open…") { choose?() }
            .keyboardShortcut("o", modifiers: .command)
            .disabled(choose == nil)
    }
}

final class AppDelegate: NSObject, NSApplicationDelegate {
    /// The main window with no sheet or text field in the way, where ⌘Z means the page's own undo.
    @MainActor private static var onPage: Bool {
        let window = NSApp.keyWindow
        return window?.identifier?.rawValue.hasPrefix("main") == true && window?.attachedSheet == nil
            && !(window?.firstResponder is NSText)
    }

    @MainActor static func undo() {
        // In a workspace ⌘Z is about its edits only, so it can't throw away a file saved from it.
        if onPage, WorkspaceStore.shared.step(redo: false) || SaveUndo.shared.undo() { return }
        NSApp.sendAction(Selector(("undo:")), to: nil, from: nil)
    }

    @MainActor static func redo() {
        if onPage, WorkspaceStore.shared.step(redo: true) { return }
        NSApp.sendAction(Selector(("redo:")), to: nil, from: nil)
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        // A SwiftPM executable isn't launched as a regular app until we ask for it.
        NSApp.setActivationPolicy(.regular)
        NSApp.activate()
        NSApp.servicesProvider = FinderServices()
        NotificationHandler.install()
        QuickLookState.shared.install()
        // Widgets and controls: replace whatever the last run left behind. A control that launched the
        // app may already have turned Keep Awake on.
        ControlState.publish(keepAwake: KeepAwake.shared.isOn)
        AppModel.shared.publishRecentTools()
        // Background helpers that work while Toolshed is open.
        ClipboardHistory.shared.start()
        RecipeStore.shared.startWatching()
        if ScrollReverser.enabled, Accessibility.isTrusted { ScrollReverser.start() }
        Task { await SpotlightIndex.updateIfNeeded(AppModel.shared.catalog) }
        // Trace card symbols ahead of time so scrolling never waits on Vision.
        SymbolOutline.prepare(AppModel.shared.catalog.tools.map(\.symbol), side: ToolArtCard.symbolSide)
        SelfTest.runIfRequested()
    }

    /// Workspace edits live in temporary copies, so quitting with some unsaved asks first.
    func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        let unsaved = WorkspaceStore.shared.sessions.values.filter(\.unsaved).map(\.original.lastPathComponent)
        guard !unsaved.isEmpty else { return .terminateNow }
        let alert = NSAlert()
        alert.messageText = "Quit and discard unsaved edits?"
        alert.informativeText = "Not saved: \(unsaved.sorted().joined(separator: ", ")). The original files are unchanged."
        alert.addButton(withTitle: "Quit")
        alert.addButton(withTitle: "Cancel")
        NSApp.activate()
        return alert.runModal() == .alertFirstButtonReturn ? .terminateNow : .terminateCancel
    }

    func applicationWillTerminate(_ notification: Notification) {
        AppModel.shared.settleRecent()
        ControlState.publish(keepAwake: false)
    }

    /// Keep running in the menu bar when the window closes.
    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool { false }

    /// Clicking the Dock icon with no window open brings the window back.
    func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows: Bool) -> Bool {
        if !hasVisibleWindows { Task { @MainActor in AppModel.shared.showMainWindow() } }
        return true
    }

    /// A Toolshed result was picked in Spotlight.
    func application(_ application: NSApplication, continue userActivity: NSUserActivity,
                     restorationHandler: @escaping ([any NSUserActivityRestoring]) -> Void) -> Bool {
        guard let id = SpotlightIndex.toolID(from: userActivity) else { return false }
        Task { @MainActor in AppModel.shared.openTool(id: id) }
        return true
    }

    /// `toolshed://` links, used by the Raycast extension (and anything else that can open a URL):
    ///   toolshed://tool/<id>          opens that tool
    ///   toolshed://search?q=<text>    opens the home search with that text typed
    ///   toolshed://category/<name>    opens a category page (video, audio, images, …)
    /// Files arrive the same way, from a drop on the Dock icon or Finder's "Open With".
    func application(_ application: NSApplication, open urls: [URL]) {
        let files = urls.filter(\.isFileURL)
        if !files.isEmpty { Task { @MainActor in AppModel.shared.suggestTools(for: files) } }
        for url in urls where url.scheme?.lowercased() == "toolshed" {
            let target = url.host()?.lowercased() ?? ""
            let arg = url.pathComponents.dropFirst().first ?? ""
            Task { @MainActor in
                let model = AppModel.shared
                switch target {
                case "files": // from the Share menu, for types the app doesn't declare
                    let paths = URLComponents(url: url, resolvingAgainstBaseURL: false)?
                        .queryItems?.filter { $0.name == "path" }.compactMap(\.value) ?? []
                    model.suggestTools(for: paths.map { URL(fileURLWithPath: $0) })
                case "tool":
                    let link = URLComponents(url: url, resolvingAgainstBaseURL: false)?
                        .queryItems?.first { $0.name == "link" }?.value
                    if let link { Handoff.link = link }
                    model.openTool(id: arg)
                case "search":
                    let q = URLComponents(url: url, resolvingAgainstBaseURL: false)?
                        .queryItems?.first { $0.name == "q" }?.value ?? ""
                    model.search(q)
                case "category":
                    model.showMainWindow()
                    if let category = ToolCategory(rawValue: arg) { model.sidebarClicked(.category(category)) }
                default: model.showMainWindow()
                }
            }
        }
    }
}

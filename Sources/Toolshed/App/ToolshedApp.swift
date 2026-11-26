import SwiftUI
import ToolshedCore

@main
struct ToolshedApp: App {
    @NSApplicationDelegateAdaptor private var delegate: AppDelegate
    @State private var model = AppModel()

    var body: some Scene {
        WindowGroup("Toolshed") {
            ContentView()
                .environment(model)
                .frame(minWidth: 900, minHeight: 600)
                // Translucent window: the desktop wallpaper shows through, blurred, like Finder.
                .containerBackground(.ultraThinMaterial, for: .window)
        }
        .defaultSize(width: 1180, height: 780)
        .commands {
            CommandGroup(after: .newItem) {
                Button("Find a Tool…") { model.focusSearch() }
                    .keyboardShortcut("k", modifiers: .command)
            }
            CommandGroup(after: .help) {
                Button("Show Search Log in Finder") { SearchLog.revealInFinder() }
            }
        }
    }
}

/// A SwiftPM executable isn't launched as a regular app until we ask for it.
final class AppDelegate: NSObject, NSApplicationDelegate {
    func applicationDidFinishLaunching(_ notification: Notification) {
        NSApp.setActivationPolicy(.regular)
        NSApp.activate()
        // Background helpers that work while Toolshed is open.
        ClipboardHistory.shared.start()
        if ScrollReverser.enabled, Accessibility.isTrusted { ScrollReverser.start() }
    }
    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool { true }
}

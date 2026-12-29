import Foundation
#if !WIDGET_EXTENSION
import WidgetKit
#endif

/// What the app tells the widget extension, through the app group named in both Info.plists.
enum ControlState {
    struct RecentTool: Codable, Hashable { let id, name, symbol: String }

    static var defaults: UserDefaults? {
        (Bundle.main.object(forInfoDictionaryKey: "ToolshedAppGroup") as? String).flatMap(UserDefaults.init(suiteName:))
    }
    static var keepAwake: Bool { defaults?.bool(forKey: "keepAwake") == true }
    static var recentTools: [RecentTool] {
        (defaults?.data(forKey: "recentTools")).flatMap { try? JSONDecoder().decode([RecentTool].self, from: $0) } ?? []
    }

    #if !WIDGET_EXTENSION
    static func publish(keepAwake: Bool) {
        defaults?.set(keepAwake, forKey: "keepAwake")
        reload()
    }
    static func publish(recentTools: [RecentTool]) {
        defaults?.set(try? JSONEncoder().encode(recentTools), forKey: "recentTools")
        reload()
    }
    private static func reload() {
        WidgetCenter.shared.reloadAllTimelines()
        ControlCenter.shared.reloadAllControls()
    }
    #endif
}

#if !WIDGET_EXTENSION
/// What was asked for from outside a tool page, waiting for that page to load. Lives here because
/// tool code can't see the app's model.
@MainActor
enum Handoff {
    /// A web link for Web Page to PDF, from the Share menu.
    static var link = ""
    /// Set by the Record Screen control.
    static var recordRequested = false
}
#endif

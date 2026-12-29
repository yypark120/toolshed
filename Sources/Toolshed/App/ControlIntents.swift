import AppIntents
#if !WIDGET_EXTENSION
import WidgetKit
#endif

// This file is compiled into both the app and the widget extension, as App Intents used by controls
// and widgets must be. `openAppWhenRun` makes each one run in the app, so the extension's copy of
// `perform` does nothing.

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

struct SetKeepAwakeIntent: SetValueIntent {
    static let title: LocalizedStringResource = "Set Keep Awake"
    static let isDiscoverable = false
    static let openAppWhenRun = true

    @Parameter(title: "Keep Awake") var value: Bool

    @MainActor func perform() async throws -> some IntentResult {
        #if !WIDGET_EXTENSION
        if value { KeepAwake.shared.start(for: nil) } else { KeepAwake.shared.stop() }
        #endif
        return .result()
    }
}

/// Starts recording the screen, or stops the recording Toolshed is making.
struct RecordScreenControlIntent: AppIntent {
    static let title: LocalizedStringResource = "Start or Stop Screen Recording"
    static let isDiscoverable = false
    static let openAppWhenRun = true

    @MainActor func perform() async throws -> some IntentResult {
        #if !WIDGET_EXTENSION
        if let recorder = ScreenRecorderModel.active, recorder.recording {
            await recorder.stop()
        } else {
            AppModel.shared.recordRequested = true
            AppModel.shared.openTool(id: "record-screen")
        }
        #endif
        return .result()
    }
}

struct OpenRecentToolIntent: AppIntent {
    static let title: LocalizedStringResource = "Open a Recent Toolshed Tool"
    static let isDiscoverable = false
    static let openAppWhenRun = true

    @Parameter(title: "Tool") var toolID: String

    init() {}
    init(toolID: String) { self.toolID = toolID }

    @MainActor func perform() async throws -> some IntentResult {
        #if !WIDGET_EXTENSION
        AppModel.shared.openTool(id: toolID)
        #endif
        return .result()
    }
}

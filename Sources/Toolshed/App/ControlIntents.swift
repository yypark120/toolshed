import AppIntents

// This file is compiled into both the app and the widget extension, as App Intents used by controls
// and widgets must be. `openAppWhenRun` makes each one run in the app, so the extension's copy of
// `perform` does nothing.

struct SetKeepAwakeIntent: SetValueIntent {
    static let title: LocalizedStringResource = "Set Keep Awake"
    static let isDiscoverable = false
    static let openAppWhenRun = true

    @Parameter(title: "Keep Awake") var value: Bool

    init() {}
    init(value: Bool) { self.value = value }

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
            Handoff.recordRequested = true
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

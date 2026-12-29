import SwiftUI
import WidgetKit
import AppIntents

@main
struct ToolshedWidgets: WidgetBundle {
    var body: some Widget {
        ToolshedWidget()
        KeepAwakeControl()
        RecordScreenControl()
        RecentToolControl()
    }
}

// MARK: - Control Center

struct KeepAwakeControl: ControlWidget {
    struct Value: ControlValueProvider {
        let previewValue = false
        func currentValue() async throws -> Bool { ControlState.keepAwake }
    }

    var body: some ControlWidgetConfiguration {
        StaticControlConfiguration(kind: "local.toolshed.app.keep-awake", provider: Value()) { awake in
            ControlWidgetToggle("Keep Awake", isOn: awake, action: SetKeepAwakeIntent()) { on in
                Label(on ? "On" : "Off", systemImage: on ? "cup.and.saucer.fill" : "moon.zzz")
            }
        }
        .displayName("Keep Awake")
        .description("Keeps the Mac and display from sleeping while Toolshed is open.")
    }
}

struct RecordScreenControl: ControlWidget {
    var body: some ControlWidgetConfiguration {
        StaticControlConfiguration(kind: "local.toolshed.app.record-screen") {
            ControlWidgetButton(action: RecordScreenControlIntent()) {
                Label("Record Screen", systemImage: "record.circle")
            }
        }
        .displayName("Record Screen")
        .description("Starts or stops a Toolshed screen recording.")
    }
}

struct RecentToolControl: ControlWidget {
    struct Value: ControlValueProvider {
        let previewValue = ControlState.RecentTool(id: "", name: "Recent Tool", symbol: "wrench.and.screwdriver")
        func currentValue() async throws -> ControlState.RecentTool { ControlState.recentTools.first ?? previewValue }
    }

    var body: some ControlWidgetConfiguration {
        StaticControlConfiguration(kind: "local.toolshed.app.recent-tool", provider: Value()) { tool in
            ControlWidgetButton(action: OpenRecentToolIntent(toolID: tool.id)) {
                Label(tool.name, systemImage: tool.symbol)
            }
        }
        .displayName("Last Toolshed Tool")
        .description("Opens the tool you used last.")
    }
}

// MARK: - Widget

struct Snapshot: TimelineEntry {
    var date = Date.now
    var keepAwake = ControlState.keepAwake
    var recent = ControlState.recentTools
}

struct Snapshots: TimelineProvider {
    func placeholder(in context: Context) -> Snapshot { Snapshot(keepAwake: false, recent: []) }
    func getSnapshot(in context: Context, completion: @escaping (Snapshot) -> Void) { completion(Snapshot()) }
    // The app reloads the timeline whenever this changes.
    func getTimeline(in context: Context, completion: @escaping (Timeline<Snapshot>) -> Void) {
        completion(Timeline(entries: [Snapshot()], policy: .never))
    }
}

struct ToolshedWidget: Widget {
    var body: some WidgetConfiguration {
        StaticConfiguration(kind: "local.toolshed.app.widget", provider: Snapshots()) { entry in
            WidgetBody(entry: entry).containerBackground(.fill.tertiary, for: .widget)
        }
        .configurationDisplayName("Toolshed")
        .description("Keep Awake, Record Screen and your recent tools.")
        .supportedFamilies([.systemSmall, .systemMedium])
    }
}

struct WidgetBody: View {
    @Environment(\.widgetFamily) private var family
    let entry: Snapshot

    var body: some View {
        HStack(alignment: .top, spacing: 12) {
            VStack(spacing: 8) {
                Toggle(isOn: entry.keepAwake, intent: SetKeepAwakeIntent(value: !entry.keepAwake)) {
                    row("Keep Awake", entry.keepAwake ? "cup.and.saucer.fill" : "moon.zzz")
                }
                .toggleStyle(.button)
                Button(intent: RecordScreenControlIntent()) { row("Record", "record.circle") }
            }
            if family == .systemMedium {
                VStack(spacing: 8) {
                    ForEach(entry.recent.prefix(3), id: \.self) { tool in
                        Button(intent: OpenRecentToolIntent(toolID: tool.id)) { row(tool.name, tool.symbol) }
                    }
                    if entry.recent.isEmpty {
                        Text("Tools you use appear here.").font(.caption).foregroundStyle(.secondary)
                    }
                }
            }
        }
        .frame(maxHeight: .infinity, alignment: .top)
    }

    private func row(_ title: String, _ symbol: String) -> some View {
        Label(title, systemImage: symbol).font(.caption).lineLimit(1).frame(maxWidth: .infinity, alignment: .leading)
    }
}

import SwiftUI
import ToolshedCore

struct ToolPage: View {
    let tool: Tool
    @Environment(AppModel.self) private var model
    /// Files handed to this page, tagged with the exact tool and visit they were sent for.
    /// SwiftUI can reuse a page's state when you jump from one tool straight to another, so
    /// the tag stops a tool from ever showing (or running on) the previous tool's files.
    @State private var loaded: (key: String, files: [URL])?

    private var visitKey: String { "\(tool.id)|\(model.pageToken)" }

    @ViewBuilder private var toolView: some View {
        if let loaded, loaded.key == visitKey {
            if let view = ToolRegistry.view(for: tool.id, files: loaded.files) {
                // A fresh identity per visit, so the tool's own state starts clean too.
                view.id(visitKey).environment(\.toolName, tool.name)
            } else {
                NotBuiltView(tool: tool)
            }
        }
    }

    var body: some View {
        // One screen: the window's title bar carries the name and the one-line description.
        // A ZStack, so the page exists (and runs its `.task`) before the tool is loaded into it.
        ZStack { toolView }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .navigationSubtitle(tool.summary)
        .navigationTitle(tool.name)
        .toolbar {
            ToolbarItem(placement: .primaryAction) {
                let pinned = model.isPinned(tool)
                Button(pinned ? "Unpin from Quick Start" : "Pin to Quick Start",
                       systemImage: pinned ? "pin.fill" : "pin") { model.togglePin(tool) }
                    .help(pinned ? "Remove from Quick Start" : "Add to Quick Start on the home page")
            }
        }
        .onChange(of: visitKey, initial: true) { loaded = (visitKey, model.takePendingFiles(for: tool.id)) }
    }
}

struct NotBuiltView: View {
    let tool: Tool

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            Label("Not built yet", systemImage: "hammer")
                .font(.headline)
            Text("This tool is in the catalog and search already finds it. Its implementation comes in a later batch.")
                .foregroundStyle(.secondary)
        }
        .padding(20)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(.quinary, in: .rect(cornerRadius: 12))
    }
}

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

    /// Text and editor tools: a header, then the tool, scrolling as one page.
    private var scrollingPage: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 22) {
                // A System Settings pane header: the icon, the name, one line on what it does.
                VStack(spacing: 8) {
                    ToolIcon(tool: tool, size: 64, drawsIn: true)
                        .padding(.bottom, 4)
                    Text(tool.name).font(.system(size: 26, weight: .bold))
                        .multilineTextAlignment(.center)
                    Text(tool.summary)
                        .font(.body)
                        .foregroundStyle(AppleType.gray)
                        .multilineTextAlignment(.center)
                        .frame(maxWidth: 520)
                }
                .frame(maxWidth: .infinity)
                .padding(.top, 8)
                .padding(.bottom, 6)

                toolView
            }
            .padding(32)
            .frame(maxWidth: 960, alignment: .leading)
            .frame(maxWidth: .infinity)
        }
    }

    var body: some View {
        Group {
            if ToolRegistry.isOnePage(tool.id) {
                // One screen: the window's title bar carries the name and the one-line description.
                // A ZStack, so the page exists (and runs its `.task`) before the tool is loaded into it.
                ZStack { toolView }
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                    .navigationSubtitle(tool.summary)
                    .environment(\.onePage, true)
            } else {
                scrollingPage
            }
        }
        .navigationTitle(tool.name)
        .toolbar {
            ToolbarItem(placement: .primaryAction) {
                let pinned = model.isPinned(tool)
                Button(pinned ? "Unpin from Quick Start" : "Pin to Quick Start",
                       systemImage: pinned ? "pin.fill" : "pin") { model.togglePin(tool) }
                    .help(pinned ? "Remove from Quick Start" : "Add to Quick Start on the home page")
            }
        }
        .task(id: visitKey) { loaded = (visitKey, model.takePendingFiles(for: tool.id)) }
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
        .glassEffect(.regular, in: .rect(cornerRadius: 20))
    }
}

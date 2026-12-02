import SwiftUI
import CoreSpotlight
import ToolshedCore

struct ContentView: View {
    @Environment(AppModel.self) private var model
    @Environment(\.openWindow) private var openWindow

    var body: some View {
        @Bindable var model = model
        NavigationSplitView {
            Sidebar()
                .navigationSplitViewColumnWidth(min: 200, ideal: 220, max: 280)
        } detail: {
            NavigationStack(path: $model.path) {
                Group {
                    switch model.sidebar ?? .home {
                    case .home: HomeView()
                    case .category(let c): CategoryView(category: c)
                    case .setup: SetupView()
                    }
                }
                .navigationDestination(for: String.self) { id in
                    if let tool = model.catalog.tool(id: id) { ToolPage(tool: tool).id(model.pageToken) }
                }
            }
        }
        .toolbar {
            // Away from the home screen, search lives in the toolbar, like Finder and Mail.
            if model.sidebar != .home || !model.path.isEmpty {
                ToolbarItem(placement: .primaryAction) {
                    Button("Find a Tool", systemImage: "magnifyingglass") { model.focusSearch() }
                        .help("Find a Tool (⌘K)")
                }
            }
        }
        .onAppear { model.openMainWindow = { openWindow(id: "main") } }
        .onContinueUserActivity(CSSearchableItemActionType) { activity in
            if let id = SpotlightIndex.toolID(from: activity) { model.openTool(id: id) }
        }
    }
}

struct Sidebar: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        @Bindable var model = model
        List(selection: $model.sidebar) {
            Label("All Tools", systemImage: "square.grid.2x2").tag(SidebarItem.home)
                .contentShape(.rect)
                .simultaneousGesture(TapGesture().onEnded { model.sidebarClicked(.home) })

            Section("Categories") {
                ForEach(ToolCategory.allCases) { category in
                    Label(category.title, systemImage: category.symbol)
                        .badge(model.catalog.tools(in: category).count)
                        .tag(SidebarItem.category(category))
                        .contentShape(.rect)
                        .simultaneousGesture(TapGesture().onEnded { model.sidebarClicked(.category(category)) })
                }
            }

            if !model.recentTools.isEmpty {
                Section("Recent") {
                    ForEach(model.recentTools) { tool in
                        Button { model.open(tool) } label: {
                            Label(tool.name, systemImage: tool.symbol)
                        }
                        .buttonStyle(.plain)
                    }
                }
            }

            Section {
                Label("Setup", systemImage: "gearshape").tag(SidebarItem.setup)
                    .contentShape(.rect)
                    .simultaneousGesture(TapGesture().onEnded { model.sidebarClicked(.setup) })
            }
        }
        .listStyle(.sidebar)
    }
}

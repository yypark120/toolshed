import SwiftUI
import ToolshedCore

struct ContentView: View {
    @Environment(AppModel.self) private var model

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
                    }
                }
                .navigationDestination(for: String.self) { id in
                    if let tool = model.catalog.tool(id: id) { ToolPage(tool: tool) }
                }
            }
        }
    }
}

struct Sidebar: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        @Bindable var model = model
        List(selection: $model.sidebar) {
            Label("All Tools", systemImage: "square.grid.2x2").tag(SidebarItem.home)

            Section("Categories") {
                ForEach(ToolCategory.allCases) { category in
                    Label(category.title, systemImage: category.symbol)
                        .badge(model.catalog.tools(in: category).count)
                        .tag(SidebarItem.category(category))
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
        }
        .listStyle(.sidebar)
    }
}

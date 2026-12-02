import SwiftUI
import CoreSpotlight
import ToolshedCore

struct ContentView: View {
    @Environment(AppModel.self) private var model
    @Environment(\.openWindow) private var openWindow

    var body: some View {
        if ProcessInfo.processInfo.environment["TOOLSHED_DRAWTEST"] != nil { DrawTestGrid() } else { main }
    }
    @ViewBuilder var main: some View {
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

/// Developer aid (`TOOLSHED_DRAWTEST=1`): every catalog symbol drawing itself in slow motion
/// with Apple's Draw On. Symbols still mid-stroke after the others finish have Apple's own draw
/// data; they belong in `SymbolOutline.nativeDraw`.
struct DrawTestGrid: View {
    @Environment(AppModel.self) private var model
    @State private var hidden = true
    var body: some View {
        // TOOLSHED_DRAWTEST=1 shows every catalog symbol; a comma list shows just those, bigger.
        let list = ProcessInfo.processInfo.environment["TOOLSHED_DRAWTEST"] ?? "1"
        let names = list == "1" ? Array(Set(model.catalog.tools.map(\.symbol))).sorted() : list.split(separator: ",").map(String.init)
        let size: CGFloat = list == "1" ? 34 : 64
        LazyVGrid(columns: Array(repeating: GridItem(.fixed(size * 3.4)), count: 9), spacing: 2) {
            ForEach(names, id: \.self) { n in
                VStack(spacing: 2) {
                    Image(systemName: n).font(.system(size: size, weight: .medium))
                        .symbolEffect(.drawOff, options: .speed(0.1), isActive: hidden)
                        .frame(height: size * 1.3)
                    Text(n).font(.system(size: 8)).lineLimit(1)
                }
            }
        }
        .padding()
        .task { try? await Task.sleep(for: .seconds(2)); hidden = false }
    }
}

import SwiftUI
import QuickLook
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
                    case .home, .recent, .pinned: HomeView()
                    case .category(let c): CategoryView(category: c)
                    case .recipes: RecipesView()
                    case .setup: SetupView()
                    }
                }
                .navigationDestination(for: String.self) { id in
                    if let kind = WorkspaceKind(pageID: id) { WorkspaceView(kind: kind).id(kind) }
                    else if let tool = model.catalog.tool(id: id) { ToolPage(tool: tool).id(model.pageToken) }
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
        .modifier(SwipeNavigation(canBack: { !model.history.past.isEmpty }, canForward: { !model.history.future.isEmpty },
                                  back: model.goBack, forward: model.goForward))
        .modifier(ClickAway())
        .onChange(of: model.place, initial: true) { _, place in model.visited(place) }
        .onAppear { model.openMainWindow = { openWindow(id: "main") } }
        .quickLookPreview(Bindable(QuickLookState.shared).shown, in: QuickLookState.shared.items)
        .sheet(isPresented: $model.showWelcome) { WelcomeView().environment(model) }
        .onContinueUserActivity(CSSearchableItemActionType) { activity in
            if let id = SpotlightIndex.toolID(from: activity) { model.openTool(id: id) }
        }
    }
}

struct Sidebar: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        // While a tool page is open, no row shows as selected. Clicking the row you came from
        // is then a real selection change, which takes you back to it (a re-click on an
        // already-selected row reports nothing).
        let selection = Binding<SidebarItem?>(
            get: { model.path.isEmpty ? model.sidebar : nil },
            set: { if let item = $0 { model.sidebarClicked(item) } })
        List(selection: selection) {
            // Sidebar icons follow the Mac's accent unless each row is told otherwise.
            Group {
                Label("All Tools", systemImage: "square.grid.2x2").tag(SidebarItem.home)
                Label("Recipes", systemImage: RecipesView.symbol).tag(SidebarItem.recipes)

                Section("Categories") {
                    ForEach(ToolCategory.allCases) { category in
                        Label(category.title, systemImage: category.symbol)
                            .tag(SidebarItem.category(category))
                    }
                }

                if !model.pinnedTools.isEmpty {
                    Section("Pinned") {
                        ForEach(model.pinnedTools) { tool in
                            Label(tool.name, systemImage: tool.symbol)
                                .tag(SidebarItem.pinned(tool.id))
                                .contextMenu { Button("Unpin") { model.togglePin(tool) } }
                        }
                    }
                }

                if !model.recentTools.isEmpty {
                    Section("Recent") {
                        ForEach(model.recentTools) { tool in
                            Label(tool.name, systemImage: tool.symbol)
                                .tag(SidebarItem.recent(tool.id))
                                .contextMenu {
                                    Button(model.isPinned(tool) ? "Unpin" : "Pin") { model.togglePin(tool) }
                                    Button("Remove from Recent") { model.removeRecent(tool) }
                                    Divider()
                                    Button("Clear Recents") { model.removeRecent() }
                                }
                        }
                    }
                }

                Section {
                    Label("Setup", systemImage: "gearshape").tag(SidebarItem.setup)
                }
            }
            .listItemTint(Accent.color(AccentStore.shared.stored).map(ListItemTint.fixed))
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

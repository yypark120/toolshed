import SwiftUI
import ToolshedCore
import UniformTypeIdentifiers

enum SidebarItem: Hashable {
    case home
    case workspaces
    case recipes
    case category(ToolCategory)
    /// A row under Recent. Choosing one opens the tool; the sidebar never stays on it.
    case recent(String)
    /// The same for a row under Pinned (its own case: a tool can be in both lists).
    case pinned(String)
    case setup
}

@MainActor @Observable
final class AppModel {
    /// One model for the whole app, so Spotlight, Finder actions and the menu bar can open tools.
    static let shared = AppModel()

    let catalog: Catalog
    let engine: IntentSearch

    var sidebar: SidebarItem? = .home {
        didSet {
            guard oldValue != sidebar else { return }
            path = []
            // Going home should put the cursor in "I need to…", not leave it in the sidebar list.
            if sidebar == .home { searchFocusRequest += 1 }
        }
    }
    var path: [String] = []                 // tool ids pushed in the detail NavigationStack
    var query = ""
    var highlighted = 0
    /// Files dropped on the search bar: they steer suggestions and are handed to the chosen tool.
    var droppedFiles: [URL] = [] {
        // Fewer files can mean fewer results than the highlighted row.
        didSet { highlighted = 0 }
    }
    /// The Recent or Pinned row last clicked, so a tool listed in both highlights where you chose it.
    private(set) var clickedRow: SidebarItem?
    /// The sidebar row for what the window shows: the open tool's, or the section you're in.
    var currentRow: SidebarItem? {
        guard let id = path.last else { return sidebar }
        if clickedRow == .pinned(id), pinnedIDs.contains(id) { return clickedRow }
        if recentIDs.contains(id) { return .recent(id) }
        return pinnedIDs.contains(id) ? .pinned(id) : nil
    }
    /// Files waiting to be picked up by a tool page when it appears.
    var pendingFiles: [String: [URL]] = [:]
    /// Changes on every open so a tool page reloads even when it's already showing.
    var pageToken = UUID()
    var searchFocusRequest = 0
    /// Bumped by ↓ in an empty search field: moves the keyboard into the All Tools list.
    var indexFocusRequest = 0
    /// The first-launch welcome sheet. Skipped when a developer aid opens the app on its own.
    var showWelcome: Bool = {
        let env = ProcessInfo.processInfo.environment
        return !UserDefaults.standard.bool(forKey: WelcomeView.seenKey)
            && env["TOOLSHED_SELFTEST"] == nil && env["TOOLSHED_OPEN"] == nil && env["TOOLSHED_DRAWTEST"] == nil
    }()

    /// What the window is showing, as far as Back and Forward care.
    struct Place: Equatable {
        var sidebar: SidebarItem?
        var path: [String]
    }
    var place: Place { Place(sidebar: sidebar, path: path) }
    private(set) var history = History(Place(sidebar: .home, path: []))

    func visited(_ place: Place) {
        if let heldRecent, place.path.last != heldRecent { settleRecent() }
        history.visit(place)
    }
    /// ⌘[ or a swipe right.
    func goBack() { if let place = history.back() { show(place) } }
    /// ⌘] or a swipe left.
    func goForward() { if let place = history.forward() { show(place) } }

    private func show(_ place: Place) {
        // A tool page is made afresh, the same as opening it.
        if place.path != path { pageToken = UUID() }
        sidebar = place.sidebar
        path = place.path
    }
    private(set) var recentIDs: [String]
    /// Tools you pinned to Quick Start, in the order you pinned them.
    private(set) var pinnedIDs: [String] = UserDefaults.standard.stringArray(forKey: "pinnedTools") ?? []
    /// Captured from SwiftUI so AppKit code (menu bar, Spotlight, services) can reopen the window.
    var openMainWindow: (() -> Void)?

    private init() {
        let catalog: Catalog
        do { catalog = try Catalog.load(from: Catalog.defaultDirectory()) }
        catch { fatalError("Couldn't load tool catalog: \(error)") }
        self.catalog = catalog
        engine = IntentSearch(catalog: catalog)
        recentIDs = UserDefaults.standard.stringArray(forKey: "recentTools") ?? []
        SendTo.targets = { [catalog] files in Self.sendTargets(for: files, in: catalog) }
        SendTo.open = { id, files in AppModel.shared.openTool(id: id, files: files) }
    }

    nonisolated static func sendTargets(for files: [URL], in catalog: Catalog) -> [SendTo.Target] {
        let types = files.compactMap { try? $0.resourceValues(forKeys: [.contentTypeKey]).contentType }
        guard types.count == files.count else { return [] }
        return catalog.tools(accepting: types).map { SendTo.Target(id: $0.id, name: $0.name, symbol: $0.symbol) }
    }

    var droppedTypes: [UTType] {
        droppedFiles.compactMap { try? $0.resourceValues(forKeys: [.contentTypeKey]).contentType }
    }

    var results: [SearchResult] {
        engine.search(query, fileTypes: droppedTypes, limit: droppedFiles.isEmpty ? 6 : 12)
    }

    func publishRecentTools() {
        ControlState.publish(recentTools: recentTools.prefix(3).map { .init(id: $0.id, name: $0.name, symbol: $0.symbol) })
    }

    var recentTools: [Tool] { recentIDs.compactMap(catalog.tool(id:)) }
    var pinnedTools: [Tool] { pinnedIDs.compactMap(item(id:)) }

    /// A tool, or a saved recipe dressed as one so it can be pinned and listed like the rest.
    func item(id: String) -> Tool? { catalog.tool(id: id) ?? Self.recipe(pageID: id).map(Self.item(for:)) }

    static func pageID(for recipe: Recipe) -> String { "recipe.\(recipe.id.uuidString)" }
    static func recipe(pageID: String) -> Recipe? { RecipeStore.shared.recipes.first { Self.pageID(for: $0) == pageID } }
    static func item(for recipe: Recipe) -> Tool {
        Tool(id: pageID(for: recipe), name: recipe.name, symbol: RecipesView.symbol, summary: recipe.summary, category: .files)
    }

    func isPinned(_ tool: Tool) -> Bool { pinnedIDs.contains(tool.id) }

    func togglePin(_ tool: Tool) {
        if isPinned(tool) { pinnedIDs.removeAll { $0 == tool.id } } else { pinnedIDs.append(tool.id) }
        UserDefaults.standard.set(pinnedIDs, forKey: "pinnedTools")
    }

    /// Forgets one recently used tool, or all of them.
    func removeRecent(_ tool: Tool? = nil) {
        if let tool { recentIDs.removeAll { $0 == tool.id } } else { recentIDs = [] }
        UserDefaults.standard.set(recentIDs, forKey: "recentTools")
        publishRecentTools()
    }

    /// A tool picked under Recent keeps its place in the list until you go somewhere else.
    private var heldRecent: String?

    /// Moves the held tool to the top, now that you've left it.
    func settleRecent() {
        guard let id = heldRecent else { return }
        heldRecent = nil
        if recentIDs.contains(id) { moveToTop(id) }
    }

    private func moveToTop(_ id: String) {
        recentIDs.removeAll { $0 == id }
        recentIDs.insert(id, at: 0)
        recentIDs = Array(recentIDs.prefix(6))
        UserDefaults.standard.set(recentIDs, forKey: "recentTools")
        publishRecentTools()
    }

    func open(_ tool: Tool, keepingPlace: Bool = false) {
        if heldRecent != tool.id { settleRecent() }
        // A recipe has a page of its own, and isn't one of the recent tools.
        if Self.recipe(pageID: tool.id) != nil { return path = [tool.id] }
        if !droppedFiles.isEmpty { pendingFiles[tool.id] = droppedFiles }
        if keepingPlace, recentIDs.contains(tool.id) {
            heldRecent = tool.id
        } else {
            heldRecent = nil
            moveToTop(tool.id)
        }
        // Usage signals for Spotlight and Siri Suggestions.
        SpotlightIndex.markUsed(tool)
        ToolIntentDonation.donate(tool.id)
        pageToken = UUID()
        path = [tool.id]
    }

    func openWorkspace(_ kind: WorkspaceKind) {
        path = [kind.pageID]
    }

    /// Opens a tool from outside the window (Spotlight, Finder, menu bar), optionally with files.
    func openTool(id: String, files: [URL] = []) {
        if let kind = WorkspaceKind(pageID: id) {
            showMainWindow()
            sidebar = .home
            if let file = files.first { WorkspaceStore.shared.open(file, in: kind) }
            return openWorkspace(kind)
        }
        guard let tool = item(id: id) else { return showMainWindow() }
        showMainWindow()
        if sidebar != .home { sidebar = .home }
        query = ""
        droppedFiles = []
        if !files.isEmpty { pendingFiles[tool.id] = files }
        open(tool)
    }

    /// Shows the home screen with a search typed in (from a `toolshed://search` link).
    func search(_ text: String) {
        showMainWindow()
        sidebar = .home
        path = []
        droppedFiles = []
        query = text
        highlighted = 0
        searchFocusRequest += 1
    }

    /// Shows the home screen with files attached, so search suggests tools that fit them.
    func suggestTools(for files: [URL]) {
        showMainWindow()
        sidebar = .home
        path = []
        query = ""
        droppedFiles = files
        highlighted = 0
        searchFocusRequest += 1
    }

    func showMainWindow() {
        NSApp.activate()
        if let window = NSApp.windows.first(where: { $0.identifier?.rawValue.hasPrefix("main") == true && $0.canBecomeMain }) {
            window.makeKeyAndOrderFront(nil)
        } else {
            openMainWindow?()
        }
    }

    /// Open a search result and record how the search did, so the phrase database can be improved.
    func openFromSearch(at index: Int) {
        let results = self.results
        guard results.indices.contains(index) else {
            if !query.isEmpty { SearchLog.record(query: query, picked: nil, rank: nil, suggestions: []) }
            return
        }
        let tool = results[index].tool
        if index > 0 {
            SearchLog.record(query: query, picked: tool.id, rank: index, suggestions: results.map(\.tool.id))
        }
        if sidebar != .home { sidebar = .home }
        open(tool)
        query = ""
        droppedFiles = []
        highlighted = 0
    }

    /// Clicking a sidebar row always lands on that row's top level, even if it's already
    /// selected and a tool is open on top of it. "All Tools" also resets the search (home button).
    func sidebarClicked(_ item: SidebarItem) {
        switch item {
        case .recent(let id), .pinned(let id):
            clickedRow = item
            if let tool = self.item(id: id) { open(tool, keepingPlace: item == .recent(id)) }
            return
        default: break
        }
        if sidebar != item { sidebar = item }
        path = []
        if item == .home {
            query = ""
            droppedFiles = []
            highlighted = 0
            searchFocusRequest += 1
        }
    }

    func focusSearch() {
        showMainWindow()
        sidebar = .home
        path = []
        searchFocusRequest += 1
    }

    func takePendingFiles(for id: String) -> [URL] {
        defer { pendingFiles[id] = nil }
        return pendingFiles[id] ?? []
    }
}

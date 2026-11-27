import SwiftUI
import ToolshedCore
import UniformTypeIdentifiers

enum SidebarItem: Hashable {
    case home
    case category(ToolCategory)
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
    var droppedFiles: [URL] = []
    /// Files waiting to be picked up by a tool page when it appears.
    var pendingFiles: [String: [URL]] = [:]
    /// Changes on every open so a tool page reloads even when it's already showing.
    var pageToken = UUID()
    var searchFocusRequest = 0
    private(set) var recentIDs: [String]
    /// Captured from SwiftUI so AppKit code (menu bar, Spotlight, services) can reopen the window.
    var openMainWindow: (() -> Void)?

    private init() {
        let catalog: Catalog
        do { catalog = try Catalog.load(from: Catalog.defaultDirectory()) }
        catch { fatalError("Couldn't load tool catalog: \(error)") }
        self.catalog = catalog
        engine = IntentSearch(catalog: catalog)
        recentIDs = UserDefaults.standard.stringArray(forKey: "recentTools") ?? []
    }

    var droppedTypes: [UTType] {
        droppedFiles.compactMap { try? $0.resourceValues(forKeys: [.contentTypeKey]).contentType }
    }

    var results: [SearchResult] {
        engine.search(query, fileTypes: droppedTypes, limit: droppedFiles.isEmpty ? 6 : 12)
    }

    var recentTools: [Tool] { recentIDs.compactMap(catalog.tool(id:)) }

    func open(_ tool: Tool) {
        if !droppedFiles.isEmpty { pendingFiles[tool.id] = droppedFiles }
        recentIDs.removeAll { $0 == tool.id }
        recentIDs.insert(tool.id, at: 0)
        recentIDs = Array(recentIDs.prefix(6))
        UserDefaults.standard.set(recentIDs, forKey: "recentTools")
        // Usage signals for Spotlight and Siri Suggestions.
        SpotlightIndex.markUsed(tool)
        ToolIntentDonation.donate(tool.id)
        pageToken = UUID()
        path = [tool.id]
    }

    /// Opens a tool from outside the window (Spotlight, Finder, menu bar), optionally with files.
    func openTool(id: String, files: [URL] = []) {
        guard let tool = catalog.tool(id: id) else { return showMainWindow() }
        showMainWindow()
        if sidebar != .home { sidebar = .home }
        query = ""
        droppedFiles = []
        if !files.isEmpty { pendingFiles[tool.id] = files }
        open(tool)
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

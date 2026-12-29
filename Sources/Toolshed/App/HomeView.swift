import SwiftUI
import ToolshedCore

/// The home screen, laid out like Apple's own Mac apps: a bold title and search at the top,
/// a System Settings-style grouped list for getting started quickly, then every tool in a
/// compact, sortable list. The art cards live on the category pages, where there are few
/// enough of them to scroll smoothly.
struct HomeView: View {
    @Environment(AppModel.self) private var model
    @State private var isDropTargeted = false

    /// Tools that are always one click away in Quick Start.
    static let essentialIDs = ["compress-video", "remove-background", "convert-images", "merge-pdfs",
                               "download-video", "blur-faces", "extract-audio", "transcribe"]

    var body: some View {
        ScrollViewReader { proxy in
        ScrollView {
            // A plain stack on purpose: the page is a few big blocks, and a lazy stack re-measures
            // the whole All Tools block on every scroll step. Laid out once, scrolling just moves it.
            VStack(alignment: .leading, spacing: 40) {
                VStack(alignment: .leading, spacing: 16) {
                    HStack(spacing: 10) {
                        Image(nsImage: NSApp.applicationIconImage).resizable().frame(width: 48, height: 48)
                            .padding(.leading, -4) // the icon's own margin
                            .accessibilityHidden(true)
                        Text("Toolshed").font(.system(size: 34, weight: .bold))
                    }
                    SearchPanel()
                        .frame(maxWidth: 720)
                }
                .padding(.horizontal, 32)
                .padding(.top, 20)

                if !SearchPanel.isActive(model) {
                    // Side by side where there is room, so Quick Start and All Tools start higher.
                    ViewThatFits(in: .horizontal) {
                        HStack(alignment: .top, spacing: 20) {
                            WorkspaceCards(column: true).frame(minWidth: 390, idealWidth: 390, maxWidth: .infinity)
                            RecipeShelf(column: true).frame(minWidth: 390, idealWidth: 390, maxWidth: .infinity)
                        }
                        VStack(alignment: .leading, spacing: 32) {
                            WorkspaceCards()
                            RecipeShelf()
                        }
                    }
                    .padding(.horizontal, 32)

                    QuickStart()
                        .padding(.horizontal, 32)

                    AllToolsList()
                        .padding(.horizontal, 32)
                }
            }
            .padding(.bottom, 40)
            .frame(maxWidth: 1240, alignment: .leading)
            .frame(maxWidth: .infinity)
        }
        .environment(\.revealTool, RevealTool(proxy: proxy))
        }
        .navigationTitle("Toolshed")
        // The page shows its own title, so the toolbar doesn't repeat it (like the App Store).
        .toolbar(removing: .title)
        .dropDestination(for: URL.self) { urls, _ in
            model.droppedFiles = urls
            model.highlighted = 0
            return true
        } isTargeted: { targeted in withAnimation(.smooth(duration: 0.2)) { isDropTargeted = targeted } }
        .overlay {
            if isDropTargeted {
                ZStack {
                    RoundedRectangle(cornerRadius: 24, style: .continuous)
                        .strokeBorder(Color.app, style: StrokeStyle(lineWidth: 2, dash: [8, 6]))
                    Label("Drop to see tools for these files", systemImage: "arrow.down.document")
                        .font(.title3.weight(.medium))
                        .padding(.horizontal, 20).padding(.vertical, 12)
                        .glassEffect(.regular, in: .capsule)
                }
                .padding(12)
                .allowsHitTesting(false)
                .transition(.opacity)
            }
        }
    }
}

// MARK: - Quick Start (System Settings style)

/// Two grouped lists side by side, like System Settings: what you used last, and the tools
/// most people need. Dense, scannable, one click to open.
struct QuickStart: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        let essentials = HomeView.essentialIDs.compactMap(model.catalog.tool(id:))
        let recents = Array(model.recentTools.prefix(4))
        let pinned = model.pinnedTools
        VStack(alignment: .leading, spacing: 14) {
            HStack(alignment: .firstTextBaseline) {
                Text("Quick Start").font(.title2.bold())
                Spacer()
                if pinned.isEmpty {
                    Text("Right-click any tool to pin it here.").font(.callout).foregroundStyle(AppleType.gray)
                }
            }
            ViewThatFits(in: .horizontal) {
                HStack(alignment: .top, spacing: 20) { groups(recents: recents, pinned: pinned, essentials: essentials) }
                VStack(alignment: .leading, spacing: 20) { groups(recents: recents, pinned: pinned, essentials: essentials) }
            }
        }
    }

    @ViewBuilder
    private func groups(recents: [Tool], pinned: [Tool], essentials: [Tool]) -> some View {
        if !pinned.isEmpty {
            // Your pins replace the built-in Essentials once you have any.
            if recents.isEmpty {
                GroupedList(title: "Pinned", tools: pinned).frame(minWidth: 340)
                GroupedList(title: "Essentials",
                            tools: Array(essentials.filter { !pinned.contains($0) }.prefix(4))).frame(minWidth: 340)
            } else {
                GroupedList(title: "Recent", tools: recents).frame(minWidth: 340)
                GroupedList(title: "Pinned", tools: pinned).frame(minWidth: 340)
            }
        } else if recents.isEmpty {
            // No history yet: show the essentials across both columns.
            let half = (essentials.count + 1) / 2
            GroupedList(title: "Essentials", tools: Array(essentials.prefix(half))).frame(minWidth: 340)
            GroupedList(title: " ", tools: Array(essentials.dropFirst(half))).frame(minWidth: 340)
        } else {
            GroupedList(title: "Recent", tools: recents).frame(minWidth: 340)
            GroupedList(title: "Essentials",
                        tools: Array(essentials.filter { e in !recents.contains { $0.id == e.id } }.prefix(4)))
                .frame(minWidth: 340)
        }
    }
}

/// A System Settings grouped box: a small gray header, then rounded rows with hairline
/// separators, each a colored icon, a name and a chevron.
struct GroupedList: View {
    let title: String
    let tools: [Tool]
    @Environment(AppModel.self) private var model

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(title)
                .font(.subheadline.weight(.semibold))
                .foregroundStyle(AppleType.gray)
                .padding(.leading, 12)
            VStack(spacing: 0) {
                ForEach(Array(tools.enumerated()), id: \.element.id) { index, tool in
                    if index > 0 { Divider().padding(.leading, 48) }
                    SettingsRow(tool: tool) { model.open(tool, keepingPlace: title == "Recent") }
                        .contextMenu { PinButton(tool: tool) }
                }
            }
            .padding(4)
            .background(.primary.opacity(0.045), in: .rect(cornerRadius: 14, style: .continuous))
            .overlay {
                RoundedRectangle(cornerRadius: 14, style: .continuous)
                    .strokeBorder(.primary.opacity(0.07), lineWidth: 0.5)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

struct SettingsRow: View {
    let tool: Tool
    let action: () -> Void
    @State private var hovering = false

    var body: some View {
        Button(action: action) {
            HStack(spacing: 12) {
                ToolIcon(tool: tool, size: 28, active: hovering)
                Text(tool.name).font(.body).lineLimit(1)
                Spacer(minLength: 8)
                Image(systemName: "chevron.right")
                    .font(.footnote.weight(.semibold))
                    .foregroundStyle(.tertiary)
            }
            .padding(.horizontal, 8)
            .padding(.vertical, 6)
            .help(tool.summary)
            .background(hovering ? Color.primary.opacity(0.06) : .clear, in: .rect(cornerRadius: 10, style: .continuous))
            .contentShape(.rect)
        }
        .buttonStyle(.plain)
        .onHover { hovering = $0 }
        .animation(.smooth(duration: 0.15), value: hovering)
    }
}

// MARK: - All tools

/// Every tool as a quiet index: sorted A–Z or grouped by category, and filterable by category.
struct AllToolsList: View {
    enum Order: String, CaseIterable { case category = "By Category", name = "A–Z" }
    @Environment(AppModel.self) private var model
    @AppStorage("AllTools.order") private var order: Order = .category
    @AppStorage("AllTools.filter") private var filter = ""
    /// Which grid the keyboard should move into (the A–Z list is one grid; By Category is one per category).
    @State private var keyboardTarget: ToolIndex.Entry?

    private var categories: [ToolCategory] {
        ToolCategory(rawValue: filter).map { [$0] } ?? ToolCategory.allCases
    }

    var body: some View {
        let shown = model.catalog.tools.filter { categories.contains($0.category) }
        VStack(alignment: .leading, spacing: 14) {
            HStack(alignment: .firstTextBaseline) {
                Text("All Tools").font(.title2.bold())
                Text("\(shown.count)").font(.title3).foregroundStyle(AppleType.gray).monospacedDigit()
                Spacer(minLength: 16)
                Picker("Sort", selection: $order) { ForEach(Order.allCases, id: \.self) { Text($0.rawValue) } }
                    .pickerStyle(.segmented).labelsHidden().fixedSize()
            }
            filterChips
            if order == .name {
                ToolIndex(tools: shown.sorted { $0.name.localizedStandardCompare($1.name) == .orderedAscending },
                          grid: 0, target: $keyboardTarget, lastGrid: 0)
            } else {
                ForEach(Array(categories.enumerated()), id: \.element) { index, category in
                    VStack(alignment: .leading, spacing: 6) {
                        Button { model.sidebarClicked(.category(category)) } label: {
                            HStack(spacing: 4) {
                                Text(category.title).font(.subheadline.weight(.semibold))
                                Image(systemName: "chevron.right").font(.caption.weight(.bold))
                            }
                            .foregroundStyle(AppleType.gray)
                        }
                        .buttonStyle(.plain)
                        .padding(.leading, 12)
                        .help("Open the \(category.title) page")
                        ToolIndex(tools: model.catalog.tools(in: category),
                                  grid: index, target: $keyboardTarget, lastGrid: categories.count - 1)
                    }
                }
            }
        }
        .onChange(of: model.indexFocusRequest) { keyboardTarget = .init(grid: 0, atEnd: false) }
    }

    private var filterChips: some View {
        HStack(spacing: 6) {
            chip("All", value: "")
            ForEach(ToolCategory.allCases) { chip($0.title, value: $0.rawValue) }
        }
    }

    private func chip(_ title: String, value: String) -> some View {
        let on = filter == value
        return Button { filter = value } label: {
            Text(title)
                .font(.callout.weight(on ? .semibold : .regular))
                .padding(.horizontal, 11).padding(.vertical, 5)
                .foregroundStyle(on ? Color.white : .primary)
                .background(on ? Color.app : Color.primary.opacity(0.06), in: .capsule)
                .contentShape(.capsule)
        }
        .buttonStyle(.plain)
    }
}

/// Every tool as a quiet index, like a Finder sidebar: a small gray symbol and the name, in as
/// many columns as fit. Color is saved for Quick Start and the tool pages, where it helps.
///
/// Built to be cheap, since the home page is rebuilt each time you return to it: an eager grid
/// (laid out once, never re-measured while scrolling), and plain rows rather than buttons, with
/// one hover tracker for the whole grid instead of one per row. (No tooltips: a single shared
/// one can't change while it's showing, so it kept the first row's description.)
struct ToolIndex: View {
    /// Where the keyboard enters a grid: its first row, or its last when coming up from below.
    struct Entry: Equatable {
        let grid: Int
        let atEnd: Bool
        var token = UUID()
    }

    let tools: [Tool]
    let grid: Int
    @Binding var target: Entry?
    let lastGrid: Int
    @Environment(AppModel.self) private var model
    @Environment(\.revealTool) private var reveal
    @State private var columns = 4
    @State private var width: CGFloat = 0
    /// The highlighted row: under the pointer, or picked with the arrow keys.
    @State private var hovered: Int?
    @FocusState private var focused: Bool

    static let minColumnWidth: CGFloat = 220
    static let spacing: CGFloat = 8
    static let rowHeight: CGFloat = 26

    var body: some View {
        // Filled down each column first, like a dictionary index: A–C in the first column, and so on.
        let rowCount = rows
        Grid(alignment: .leading, horizontalSpacing: Self.spacing, verticalSpacing: 0) {
            ForEach(0..<rowCount, id: \.self) { r in
                GridRow {
                    ForEach(0..<columns, id: \.self) { c in
                        let i = c * rowCount + r
                        if i < tools.count {
                            IndexRow(tool: tools[i], hovering: hovered == i, keyboard: focused && hovered == i) {
                                model.open(tools[i])
                            }
                            .id(tools[i].id)
                        } else {
                            Color.clear.frame(height: 1)
                        }
                    }
                }
            }
        }
        .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { w in
            width = w
            columns = max(1, Int((w + Self.spacing) / (Self.minColumnWidth + Self.spacing)))
        }
        .contentShape(.rect)
        .onContinuousHover(coordinateSpace: .local) { phase in
            if case .active(let p) = phase { hovered = index(at: p) } else if !focused { hovered = nil }
        }
        .gesture(SpatialTapGesture().onEnded { tap in
            if let i = index(at: tap.location) { model.open(tools[i]) }
        })
        // One menu for the whole grid, for the row under the pointer.
        .contextMenu { if let hovered, hovered < tools.count { PinButton(tool: tools[hovered]) } }
        .focusable()
        .focused($focused)
        .focusEffectDisabled()
        .onKeyPress(keys: [.upArrow, .downArrow, .leftArrow, .rightArrow, .return, .space]) { press in
            handle(press.key)
        }
        .onChange(of: target) {
            guard let target, target.grid == grid, !tools.isEmpty else { return }
            hovered = target.atEnd ? rows - 1 : 0
            focused = true
            if let hovered { reveal(tools[hovered].id) }
        }
        .onChange(of: focused) { if !focused { hovered = nil } else if hovered == nil { hovered = 0 } }
    }

    /// Arrows move the highlight (and on into the next or previous category); Return opens it.
    /// Up and down walk a column; left and right jump between columns.
    private func handle(_ key: KeyEquivalent) -> KeyPress.Result {
        guard !tools.isEmpty else { return .ignored }
        // A filter chip can shrink the list under the highlight.
        let i = min(hovered ?? 0, tools.count - 1), rows = rows
        hovered = i
        switch key {
        case .return, .space:
            model.open(tools[i]); return .handled
        case .leftArrow:
            if i - rows >= 0 { hovered = i - rows }
        case .rightArrow:
            if i + rows < tools.count { hovered = i + rows }
            else if i / rows < (tools.count - 1) / rows { hovered = tools.count - 1 }
        case .upArrow:
            if i % rows != 0 { hovered = i - 1 }
            else if grid > 0 { target = Entry(grid: grid - 1, atEnd: true); return .handled }
            else { focused = false; model.searchFocusRequest += 1; return .handled }
        case .downArrow:
            if i % rows != rows - 1, i + 1 < tools.count { hovered = i + 1 }
            else if grid < lastGrid { target = Entry(grid: grid + 1, atEnd: false); return .handled }
        default:
            return .ignored
        }
        if let hovered { reveal(tools[hovered].id) }
        return .handled
    }

    /// Which tool is under a point, from the fixed row height and the column width.
    private func index(at p: CGPoint) -> Int? {
        guard width > 0 else { return nil }
        let column = min(Int(p.x / (columnWidth + Self.spacing)), columns - 1)
        let row = Int(p.y / Self.rowHeight)
        let i = column * rows + row
        return p.x >= 0 && p.y >= 0 && row < rows && i < tools.count ? i : nil
    }

    private var rows: Int { max(1, (tools.count + columns - 1) / max(columns, 1)) }

    private var columnWidth: CGFloat { (width - Self.spacing * CGFloat(columns - 1)) / CGFloat(columns) }
}

/// Scrolls the home page so a tool's row is visible (keyboard selection in the All Tools list).
/// A value that always compares equal: the page's scroll proxy never changes, so handing it
/// down doesn't make SwiftUI redraw the list on every update the way a bare closure would.
struct RevealTool: Equatable {
    var proxy: ScrollViewProxy?
    func callAsFunction(_ id: String) { proxy?.scrollTo(id) }
    static func == (a: Self, b: Self) -> Bool { true }
}

extension EnvironmentValues {
    @Entry var revealTool = RevealTool()
}

private struct IndexRow: View {
    let tool: Tool
    let hovering: Bool
    /// Picked with the arrow keys: drawn like a selected sidebar row.
    var keyboard = false
    let open: () -> Void

    var body: some View {
        HStack(spacing: 8) {
            Image(systemName: tool.symbol)
                .font(.system(size: 13))
                .foregroundStyle(hovering ? Color.app : AppleType.gray)
                .frame(width: 20)
            Text(tool.name).lineLimit(1)
            Spacer(minLength: 0)
        }
        .padding(.horizontal, 8)
        .frame(maxWidth: .infinity, minHeight: ToolIndex.rowHeight, maxHeight: ToolIndex.rowHeight, alignment: .leading)
        .background(keyboard ? Color.app.opacity(0.22) : hovering ? Color.primary.opacity(0.06) : .clear,
                    in: .rect(cornerRadius: 7, style: .continuous))
        // VoiceOver still reads each tool as a button.
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(.isButton)
        .accessibilityAction(.default, open)
    }
}

/// "Add to Quick Start" / "Remove from Quick Start", for a tool's right-click menu.
struct PinButton: View {
    let tool: Tool
    @Environment(AppModel.self) private var model

    var body: some View {
        let pinned = model.isPinned(tool)
        Button(pinned ? "Remove from Quick Start" : "Add to Quick Start",
               systemImage: pinned ? "pin.slash" : "pin") { model.togglePin(tool) }
    }
}

// MARK: - Search

/// The search field and its results as one piece of glass, like Spotlight: the field is the
/// top of the panel, and results open beneath a hairline instead of floating in a second box.
struct SearchPanel: View {
    @Environment(AppModel.self) private var model

    /// Results show once there's something worth matching: two letters, or a dropped file.
    static func isActive(_ model: AppModel) -> Bool {
        model.query.trimmingCharacters(in: .whitespaces).count >= 2 || !model.droppedFiles.isEmpty
    }

    var body: some View {
        let active = Self.isActive(model)
        VStack(spacing: 0) {
            IntentSearchBar()
            if active {
                Divider().padding(.horizontal, 18)
                SearchResultsList()
                    .transition(.opacity)
            }
        }
        .glassEffect(.regular, in: .rect(cornerRadius: active ? 22 : 29, style: .continuous))
        .animation(.smooth(duration: 0.25), value: active)
    }
}

struct IntentSearchBar: View {
    @Environment(AppModel.self) private var model
    @FocusState private var focused: Bool

    var body: some View {
        @Bindable var model = model
        HStack(spacing: 12) {
            Image(systemName: "magnifyingglass")
                .font(.system(size: 19, weight: .medium))
                .foregroundStyle(.secondary)

            TextField("What do you need to do?", text: $model.query)
                .textFieldStyle(.plain)
                .font(.system(size: 20))
                .focused($focused)
                .onSubmit { if SearchPanel.isActive(model) { model.openFromSearch(at: model.highlighted) } }
                .onKeyPress(.downArrow) {
                    // Nothing typed: ↓ walks into the All Tools list below.
                    if !SearchPanel.isActive(model) { model.indexFocusRequest += 1 } else { move(1) }
                    return .handled
                }
                .onKeyPress(.upArrow) { move(-1); return .handled }
                .onKeyPress(.escape) {
                    model.query = ""; model.droppedFiles = []
                    return .handled
                }
                .onChange(of: model.query) { model.highlighted = 0 }

            ForEach(model.droppedFiles.prefix(2), id: \.self) { url in
                FileChip(url: url) { model.droppedFiles.removeAll { $0 == url } }
            }
            if model.droppedFiles.count > 2 {
                Text("+\(model.droppedFiles.count - 2)").foregroundStyle(.secondary)
            }
            if !model.query.isEmpty || !model.droppedFiles.isEmpty {
                Button {
                    model.query = ""; model.droppedFiles = []; focused = true
                } label: {
                    Image(systemName: "xmark.circle.fill").font(.system(size: 16))
                }
                .buttonStyle(.plain)
                .foregroundStyle(.tertiary)
                .help("Clear")
            }
        }
        .padding(.horizontal, 20)
        .frame(height: 58)
        .contentShape(.rect)
        .onTapGesture { focused = true }
        .onAppear { focused = true }
        .onChange(of: model.searchFocusRequest) { focused = true }
    }

    private func move(_ delta: Int) {
        guard SearchPanel.isActive(model) else { return }
        let count = model.results.count
        guard count > 0 else { return }
        model.highlighted = (model.highlighted + delta + count) % count
    }
}

struct FileChip: View {
    let url: URL
    let remove: () -> Void

    var body: some View {
        HStack(spacing: 6) {
            Image(nsImage: NSWorkspace.shared.icon(forFile: url.path))
                .resizable().frame(width: 18, height: 18)
            Text(url.lastPathComponent).lineLimit(1).truncationMode(.middle)
                .frame(maxWidth: 140)
            Button(action: remove) { Image(systemName: "xmark.circle.fill") }
                .buttonStyle(.plain)
                .foregroundStyle(.secondary)
        }
        .font(.callout)
        .padding(.horizontal, 10).padding(.vertical, 5)
        .background(.primary.opacity(0.08), in: .capsule)
    }
}

struct SearchResultsList: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        let results = model.results
        VStack(alignment: .leading, spacing: 2) {
            if results.isEmpty {
                HStack(spacing: 10) {
                    Text("No matching tool")
                        .foregroundStyle(.secondary)
                    Spacer()
                    Text("Press Return to save this search for later")
                        .font(.callout)
                        .foregroundStyle(.tertiary)
                }
                .padding(.horizontal, 12)
                .padding(.vertical, 12)
            } else {
                if model.query.isEmpty {
                    Text("Tools for \(model.droppedFiles.count == 1 ? "this file" : "these files")")
                        .font(.subheadline.weight(.semibold))
                        .foregroundStyle(.secondary)
                        .padding(.horizontal, 12)
                        .padding(.top, 4).padding(.bottom, 2)
                }
                ForEach(Array(results.enumerated()), id: \.element.id) { index, result in
                    ResultRow(tool: result.tool, isHighlighted: index == model.highlighted)
                        .contentShape(.rect)
                        .onTapGesture { model.openFromSearch(at: index) }
                        .onHover { if $0 { model.highlighted = index } }
                }
            }
        }
        .padding(8)
    }
}

/// A Spotlight-style row: the selected row is a solid accent highlight with white text.
struct ResultRow: View {
    let tool: Tool
    let isHighlighted: Bool

    var body: some View {
        HStack(spacing: 12) {
            ToolIcon(tool: tool, size: 28, active: isHighlighted)
            Text(tool.name).font(.body.weight(.medium)).layoutPriority(1)
            Text(tool.summary)
                .font(.callout)
                .foregroundStyle(isHighlighted ? AnyShapeStyle(.white.opacity(0.8)) : AnyShapeStyle(AppleType.gray))
                .lineLimit(1)
            Spacer(minLength: 8)
            if !ToolRegistry.isBuilt(tool.id) {
                Text("Not built yet").font(.caption).foregroundStyle(.secondary)
            }
            Text(tool.category.title)
                .font(.callout)
                .foregroundStyle(isHighlighted ? AnyShapeStyle(.white.opacity(0.8)) : AnyShapeStyle(.tertiary))
            Image(systemName: "return")
                .font(.callout.weight(.semibold))
                .opacity(isHighlighted ? 1 : 0)
        }
        .foregroundStyle(isHighlighted ? .white : .primary)
        .padding(.horizontal, 10)
        .padding(.vertical, 7)
        .background {
            if isHighlighted {
                RoundedRectangle(cornerRadius: 10, style: .continuous).fill(Color.app)
            }
        }
    }
}

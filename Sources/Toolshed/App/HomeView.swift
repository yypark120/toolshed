import SwiftUI
import ToolshedCore
import UniformTypeIdentifiers

/// The home screen, laid out like Apple's own Mac apps: a bold title and search at the top,
/// a System Settings-style grouped list for getting started quickly, then App Store-style
/// shelves for each category. No marketing copy: the app just gets out of the way.
struct HomeView: View {
    @Environment(AppModel.self) private var model
    @State private var isDropTargeted = false

    /// Tools that are always one click away in Quick Start.
    static let essentialIDs = ["compress-video", "remove-background", "convert-images", "merge-pdfs",
                               "download-video", "blur-faces", "extract-audio", "transcribe"]

    private var isSearching: Bool { SearchPanel.isActive(model) }

    var body: some View {
        ScrollView {
            // Lazy, so only the shelves on screen exist while scrolling.
            LazyVStack(alignment: .leading, spacing: 40) {
                VStack(alignment: .leading, spacing: 16) {
                    Text("Toolshed").font(.system(size: 34, weight: .bold))
                    SearchPanel()
                        .frame(maxWidth: 720)
                }
                .padding(.horizontal, 32)
                .padding(.top, 20)

                if !isSearching {
                    QuickStart()
                        .padding(.horizontal, 32)

                    ForEach(ToolCategory.allCases) { category in
                        ToolSection(category: category, tools: model.catalog.tools(in: category))
                    }
                }
            }
            .padding(.bottom, 40)
            .frame(maxWidth: 1240, alignment: .leading)
            .frame(maxWidth: .infinity, alignment: .leading)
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
                        .strokeBorder(Color.accentColor, style: StrokeStyle(lineWidth: 2, dash: [8, 6]))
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
        VStack(alignment: .leading, spacing: 14) {
            Text("Quick Start").font(.title2.bold())
            ViewThatFits(in: .horizontal) {
                HStack(alignment: .top, spacing: 20) { groups(recents: recents, essentials: essentials) }
                VStack(alignment: .leading, spacing: 20) { groups(recents: recents, essentials: essentials) }
            }
        }
    }

    @ViewBuilder
    private func groups(recents: [Tool], essentials: [Tool]) -> some View {
        if recents.isEmpty {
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
                    SettingsRow(tool: tool) { model.open(tool) }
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
                Text(tool.name).font(.body)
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
                .onKeyPress(.downArrow) { move(1); return .handled }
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
                RoundedRectangle(cornerRadius: 10, style: .continuous).fill(Color.accentColor)
            }
        }
    }
}

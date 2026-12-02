import SwiftUI
import ToolshedCore
import UniformTypeIdentifiers

struct HomeView: View {
    @Environment(AppModel.self) private var model
    @State private var isDropTargeted = false
    @Namespace private var glassSpace

    private var isSearching: Bool { !model.query.isEmpty || !model.droppedFiles.isEmpty }

    var body: some View {
        ScrollView {
            VStack(spacing: 28) {
                VStack(spacing: 6) {
                    Text("What do you need to do?")
                        .font(.system(size: 30, weight: .semibold, design: .rounded))
                    Text("Type it in plain words, or drop a file. Everything runs on this Mac.")
                        .foregroundStyle(.secondary)
                }
                .padding(.top, 36)

                // One glass container, so the results pour out of the search bar and melt back
                // into it as you type and clear, instead of popping in as a separate panel.
                GlassEffectContainer(spacing: 18) {
                    VStack(spacing: 12) {
                        IntentSearchBar()
                            .glassEffectID("search", in: glassSpace)
                        if isSearching {
                            SearchResultsPanel()
                                .glassEffectID("results", in: glassSpace)
                        }
                    }
                }
                .frame(maxWidth: 640)
                .animation(.smooth(duration: 0.35), value: isSearching)

                if !isSearching {
                    ForEach(ToolCategory.allCases) { category in
                        ToolSection(category: category, tools: model.catalog.tools(in: category))
                    }
                }
            }
            .padding(.horizontal, 32)
            .padding(.bottom, 40)
            .frame(maxWidth: .infinity)
        }
        .navigationTitle("Toolshed")
        .navigationSubtitle("\(model.catalog.tools.count) tools")
        .dropDestination(for: URL.self) { urls, _ in
            model.droppedFiles = urls
            model.highlighted = 0
            return true
        } isTargeted: { targeted in withAnimation(.smooth(duration: 0.2)) { isDropTargeted = targeted } }
        .overlay {
            if isDropTargeted {
                ZStack {
                    RoundedRectangle(cornerRadius: 28)
                        .strokeBorder(Color.accentColor, style: StrokeStyle(lineWidth: 2.5, dash: [10, 6]))
                    Label("Drop to see tools for these files", systemImage: "arrow.down.doc")
                        .font(.title3.weight(.medium))
                        .padding(.horizontal, 22).padding(.vertical, 14)
                        .glassEffect(.regular.tint(.accentColor.opacity(0.25)), in: .capsule)
                }
                .padding(12)
                .allowsHitTesting(false)
                .transition(.opacity)
            }
        }
    }
}

struct IntentSearchBar: View {
    @Environment(AppModel.self) private var model
    @FocusState private var focused: Bool

    var body: some View {
        @Bindable var model = model
        HStack(spacing: 12) {
            Image(systemName: "sparkle.magnifyingglass")
                .font(.title2)
                .foregroundStyle(.secondary)

            TextField("I need to…", text: $model.query)
                .textFieldStyle(.plain)
                .font(.title2)
                .focused($focused)
                .onSubmit { model.openFromSearch(at: model.highlighted) }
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
        }
        .padding(.horizontal, 22)
        .padding(.vertical, 16)
        .glassEffect(.regular.interactive(), in: .capsule)
        .onAppear { focused = true }
        .onChange(of: model.searchFocusRequest) { focused = true }
    }

    private func move(_ delta: Int) {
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
        .glassEffect(.regular, in: .capsule)
    }
}

struct SearchResultsPanel: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        let results = model.results
        VStack(alignment: .leading, spacing: 4) {
            if results.isEmpty {
                VStack(spacing: 8) {
                    Image(systemName: "questionmark.circle").font(.largeTitle).foregroundStyle(.secondary)
                    Text("No tool matches that yet.").font(.headline)
                    Text("Press Return to log it, so the phrase list can learn it.")
                        .font(.callout).foregroundStyle(.secondary)
                }
                .frame(maxWidth: .infinity)
                .padding(28)
            } else {
                if model.query.isEmpty {
                    Text("Tools that can open \(model.droppedFiles.count == 1 ? "this file" : "these files")")
                        .font(.caption).foregroundStyle(.secondary)
                        .padding(.horizontal, 12).padding(.top, 6)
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
        .glassEffect(.regular, in: .rect(cornerRadius: 24))
    }
}

struct ResultRow: View {
    let tool: Tool
    let isHighlighted: Bool

    var body: some View {
        HStack(spacing: 14) {
            ToolIcon(tool: tool, size: 36)
            VStack(alignment: .leading, spacing: 2) {
                HStack(spacing: 6) {
                    Text(tool.name).font(.headline)
                    if !ToolRegistry.isBuilt(tool.id) {
                        Text("Not built yet").font(.caption2).foregroundStyle(.secondary)
                            .padding(.horizontal, 6).padding(.vertical, 1)
                            .background(.quaternary, in: .capsule)
                    }
                }
                Text(tool.summary).font(.callout).foregroundStyle(.secondary).lineLimit(1)
            }
            Spacer()
            Text(tool.category.title).font(.caption).foregroundStyle(.tertiary)
            if isHighlighted { Image(systemName: "return").foregroundStyle(.secondary) }
        }
        .padding(.horizontal, 12).padding(.vertical, 9)
        .background {
            if isHighlighted {
                RoundedRectangle(cornerRadius: 16).fill(Color.accentColor.opacity(0.18))
            }
        }
    }
}

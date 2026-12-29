import SwiftUI
import ToolshedCore

struct WorkspaceView: View {
    let kind: WorkspaceKind
    @Environment(AppModel.self) private var model
    @State private var store = WorkspaceStore.shared
    @State private var tool: String
    @State private var saved: URL?
    @State private var error: String?
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var hovered: String?
    /// How often each tool has been picked, so only the one just picked bounces.
    @State private var picks: [String: Int] = [:]

    init(kind: WorkspaceKind) {
        self.kind = kind
        _tool = State(initialValue: kind.tools[0])
    }

    private var session: WorkspaceSession? { store.sessions[kind] }

    var body: some View {
        Group {
            if let session {
                editor(session)
            } else {
                VStack(spacing: 0) {
                    toolStrip
                    Divider()
                    EmptyStage(title: "Drop \(kind == .audio ? "an Audio File" : "a \(kind.title)\(kind == .video ? "" : " File")") Here",
                               symbol: model.catalog.tool(id: tool)?.symbol ?? kind.symbol,
                               message: store.error ?? "\(model.catalog.tool(id: tool)?.summary ?? kind.summary)\nEdits happen on a copy. Your original stays as it is.") {
                        Button("Choose File…", action: choose).buttonStyle(.glassProminent)
                    }
                    .contentShape(.rect)
                    .dropFiles(isTargeted: { _ in }) { open($0) }
                    .focusedSceneValue(\.chooseFiles, choose)
                }
            }
        }
        // Like a document window: the file is the title.
        .navigationTitle(session?.original.lastPathComponent ?? "\(kind.title) Workspace")
        .navigationSubtitle(subtitle)
        .toolbar {
            if let session {
                ToolbarItemGroup(placement: .primaryAction) {
                    Button("Undo Edit", systemImage: "arrow.uturn.backward") { saved = nil; store.sessions[kind]?.undo() }
                        .disabled(!session.canUndo).help("Undo the last edit (⌘Z)")
                    Button("Redo Edit", systemImage: "arrow.uturn.forward") { saved = nil; store.sessions[kind]?.redo() }
                        .disabled(!session.canRedo).help("Redo the edit (⇧⌘Z)")
                }
                ToolbarSpacer(.fixed, placement: .primaryAction)
                ToolbarItem(placement: .primaryAction) {
                    Button("Close File", systemImage: "xmark") { saved = nil; store.close(kind) }
                        .help("Close this file")
                }
                ToolbarSpacer(.fixed, placement: .primaryAction)
                ToolbarItem(placement: .primaryAction) {
                    Button("Save", action: save)
                        .buttonStyle(.glassProminent)
                        .keyboardShortcut("s", modifiers: .command)
                        .disabled(!session.unsaved).help("Save the edited file next to the original (⌘S)")
                }
            }
        }
        .onAppear { store.active = kind }
        .onDisappear { if store.active == kind { store.active = nil } }
        .onChange(of: session?.current) { if session?.unsaved == true { saved = nil } }
    }

    private var subtitle: String {
        guard let session else { return kind.summary }
        let name = "\(kind.title) Workspace"
        return session.unsaved ? "\(name) — Edited" : name
    }

    private func editor(_ session: WorkspaceSession) -> some View {
        VStack(spacing: 0) {
            toolStrip
            VStack(spacing: 0) { status }
                .animation(reduceMotion ? nil : .smooth(duration: 0.25), value: saved)
            Divider()
            // A new identity for each tool and version, so the tool starts on the current file.
            if let view = ToolRegistry.view(for: tool, files: [session.current]) {
                view.id("\(tool)|\(session.current.path)")
                    .environment(\.toolName, model.catalog.tool(id: tool)?.name ?? "")
                    .environment(\.madeFile) { made in
                        saved = nil
                        store.sessions[kind]?.apply(made)
                    }
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
    }

    /// Icon over name, centered; scrolls sideways only when the window is too narrow for all of them.
    private var toolStrip: some View {
        ViewThatFits(in: .horizontal) {
            toolButtons(roomy: true)
            toolButtons(roomy: false)
            ScrollView(.horizontal) { toolButtons(roomy: false) }
        }
        .padding(.vertical, 6)
        .frame(maxWidth: .infinity)
    }

    private func toolButtons(roomy: Bool) -> some View {
        HStack(spacing: roomy ? 2 : 0) {
            ForEach(kind.tools.compactMap(model.catalog.tool(id:))) { item in
                let selected = tool == item.id
                Button { tool = item.id; picks[item.id, default: 0] += 1 } label: {
                    VStack(spacing: 4) {
                        Image(systemName: item.symbol).font(.system(size: 17))
                            .frame(height: 22)
                            .symbolEffect(.bounce, value: picks[item.id])
                        Text(kind.shortName(item.id) ?? item.name).font(.caption).lineLimit(1).fixedSize()
                    }
                    .frame(minWidth: roomy ? 50 : 40)
                    .padding(.horizontal, roomy ? 6 : 2).padding(.vertical, 6)
                    .foregroundStyle(selected ? Color.app : Color.secondary)
                    .background(selected ? AnyShapeStyle(.quaternary) : hovered == item.id ? AnyShapeStyle(Color.primary.opacity(0.06)) : AnyShapeStyle(.clear),
                                in: .rect(cornerRadius: 10))
                    .contentShape(.rect)
                }
                .buttonStyle(.plain)
                .onHover { inside in
                    if inside { hovered = item.id } else if hovered == item.id { hovered = nil }
                }
                .help("\(item.name): \(item.summary)")
                .accessibilityLabel(item.name)
                .accessibilityAddTraits(selected ? .isSelected : [])
            }
        }
        .padding(.horizontal, roomy ? 10 : 4)
    }

    /// Only takes room when there is something to say.
    @ViewBuilder private var status: some View {
        if saved != nil || error != nil {
            HStack(spacing: 8) {
                if let saved {
                    Label("Saved \(saved.lastPathComponent)", systemImage: "checkmark.circle.fill")
                        .lineLimit(1).truncationMode(.middle)
                    Button("Show in Finder") { NSWorkspace.shared.activateFileViewerSelecting([saved]) }
                } else if let error {
                    Label(error, systemImage: "exclamationmark.triangle").foregroundStyle(.red)
                }
            }
            .font(.callout)
            .padding(.horizontal, 16).padding(.bottom, 6)
            .transition(.move(edge: .top).combined(with: .opacity))
        }
    }

    private func choose() {
        open(ChosenItem.panel([kind.type]))
    }

    private func open(_ urls: [URL]) {
        guard let url = urls.first(where: kind.accepts) ?? urls.first else { return }
        saved = nil; error = nil
        store.open(url, in: kind)
    }

    private func save() {
        guard var session else { return }
        do {
            let folder = SaveLocation.folder(for: SaveLocation.defaultChoice, home: session.original.deletingLastPathComponent())
            let out = try session.save(into: folder)
            store.sessions[kind] = session
            SaveUndo.shared.record([out])
            saved = out
            error = nil
        } catch { self.error = error.localizedDescription }
    }
}

/// The three large cards at the top of the home screen.
struct WorkspaceCards: View {
    /// One card per row, for when this is a column beside the recipes.
    var column = false
    @Environment(AppModel.self) private var model

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            HStack(alignment: .firstTextBaseline) {
                Text("Workspaces").font(.title2.bold())
                Spacer()
                Button("Show All") { model.sidebarClicked(.workspaces) }.buttonStyle(.plain).foregroundStyle(Color.app)
            }
            let layout = column ? AnyLayout(VStackLayout(spacing: 12)) : AnyLayout(HStackLayout(spacing: 12))
            layout {
                ForEach(WorkspaceKind.allCases) { WorkspaceCard(kind: $0) }
            }
        }
    }
}

/// The Workspaces page: each workspace as a card that lists what it can do.
struct WorkspacesView: View {
    static let symbol = "rectangle.3.group"

    var body: some View {
        ScrollView {
            LazyVGrid(columns: [GridItem(.adaptive(minimum: 250), spacing: 16, alignment: .top)], spacing: 16) {
                ForEach(WorkspaceKind.allCases) { WorkspaceCard(kind: $0, listsTools: true) }
            }
            .padding(24)
        }
        .navigationTitle("Workspaces")
    }
}

private struct WorkspaceCard: View {
    let kind: WorkspaceKind
    /// The taller card of the Workspaces page, with every tool named under the title.
    var listsTools = false
    @Environment(AppModel.self) private var model
    @State private var targeted = false
    @State private var hovering = false

    var body: some View {
        Button { model.openWorkspace(kind) } label: {
            VStack(alignment: .leading, spacing: 12) {
                HStack(spacing: 12) {
                    Image(systemName: kind.symbol).font(.system(size: 24, weight: .medium)).foregroundStyle(Color.app)
                        .frame(width: 34)
                    VStack(alignment: .leading, spacing: 3) {
                        Text(kind.title).font(.headline)
                        Text(WorkspaceStore.shared.sessions[kind]?.original.lastPathComponent ?? kind.summary)
                            .font(.callout).foregroundStyle(.secondary).lineLimit(2)
                    }
                }
                if listsTools {
                    Divider()
                    ForEach(kind.tools.compactMap(model.catalog.tool(id:))) { tool in
                        HStack(spacing: 10) {
                            Image(systemName: tool.symbol).foregroundStyle(Color.app).frame(width: 34)
                            Text(tool.name).font(.callout)
                        }
                    }
                }
            }
            .padding(.horizontal, 14).padding(.vertical, listsTools ? 14 : 0)
            .frame(maxWidth: .infinity, minHeight: homeCardHeight, maxHeight: listsTools ? nil : homeCardHeight,
                   alignment: .leading)
            .background(.quinary, in: .rect(cornerRadius: 16))
            .background(hovering ? Color.primary.opacity(0.06) : .clear, in: .rect(cornerRadius: 16))
            .overlay {
                if targeted { RoundedRectangle(cornerRadius: 16).strokeBorder(Color.app, lineWidth: 3) }
            }
            .contentShape(.rect)
        }
        .buttonStyle(.plain)
        .onHover { hovering = $0 }
        .animation(.smooth(duration: 0.15), value: hovering)
        .dropFiles(isTargeted: { targeted = $0 }) { urls in
            guard let url = urls.first(where: kind.accepts) ?? urls.first else { return }
            WorkspaceStore.shared.open(url, in: kind)
            model.openWorkspace(kind)
        }
        .accessibilityLabel("\(kind.title) workspace")
    }
}

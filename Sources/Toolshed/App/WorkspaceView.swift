import SwiftUI
import ToolshedCore

struct WorkspaceView: View {
    let kind: WorkspaceKind
    @Environment(AppModel.self) private var model
    @State private var store = WorkspaceStore.shared
    @State private var tool: String
    @State private var saved: URL?
    @State private var error: String?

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
                EmptyStage(title: "Drop \(kind == .audio ? "an Audio File" : "a \(kind.title)\(kind == .video ? "" : " File")") Here",
                           symbol: kind.symbol, message: store.error ?? "Edits happen on a copy. Your original stays as it is.") {
                    Button("Choose File…", action: choose).buttonStyle(.glassProminent)
                }
                .contentShape(.rect)
                .dropFiles(isTargeted: { _ in }) { open($0) }
                .focusedSceneValue(\.chooseFiles, choose)
            }
        }
        .navigationTitle("\(kind.title) Workspace")
        .navigationSubtitle(session?.original.lastPathComponent ?? kind.summary)
        .toolbar {
            if let session {
                ToolbarItemGroup(placement: .primaryAction) {
                    Button("Undo Edit", systemImage: "arrow.uturn.backward") { saved = nil; store.sessions[kind]?.undo() }
                        .disabled(!session.canUndo).help("Go back to the file before the last edit")
                    Button("Close File", systemImage: "xmark") { saved = nil; store.close(kind) }
                        .help("Close this file")
                    Button("Save", systemImage: "square.and.arrow.down", action: save)
                        .keyboardShortcut("s", modifiers: .command)
                        .disabled(!session.unsaved).help("Save the edited file next to the original (⌘S)")
                }
            }
        }
    }

    private func editor(_ session: WorkspaceSession) -> some View {
        VStack(spacing: 0) {
            ScrollView(.horizontal) {
                HStack(spacing: 6) {
                    ForEach(kind.tools.compactMap(model.catalog.tool(id:))) { item in
                        Toggle(isOn: Binding(get: { tool == item.id }, set: { if $0 { tool = item.id } })) {
                            Label(item.name, systemImage: item.symbol)
                        }
                        .toggleStyle(.button)
                        .help(item.summary)
                    }
                }
                .padding(.horizontal, 16).padding(.vertical, 8)
            }
            .scrollIndicators(.never)
            status(session)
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

    @ViewBuilder private func status(_ session: WorkspaceSession) -> some View {
        let edits = session.versions.count - 1
        HStack(spacing: 8) {
            if let saved {
                Label("Saved \(saved.lastPathComponent)", systemImage: "checkmark.circle.fill")
                    .lineLimit(1).truncationMode(.middle)
                Button("Show in Finder") { NSWorkspace.shared.activateFileViewerSelecting([saved]) }
            } else if let error {
                Label(error, systemImage: "exclamationmark.triangle").foregroundStyle(.red)
            } else {
                Text(edits == 0 ? "Each tool’s button applies its edit here. Save writes the result."
                     : "\(edits) edit\(edits == 1 ? "" : "s") applied\(session.unsaved ? ", not saved yet" : "")")
                    .foregroundStyle(.secondary)
            }
            Spacer()
        }
        .font(.callout)
        .padding(.horizontal, 16).padding(.bottom, 6)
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
    @Environment(AppModel.self) private var model

    var body: some View {
        HStack(spacing: 16) {
            ForEach(WorkspaceKind.allCases) { WorkspaceCard(kind: $0) }
        }
    }
}

private struct WorkspaceCard: View {
    let kind: WorkspaceKind
    @Environment(AppModel.self) private var model
    @State private var targeted = false

    var body: some View {
        Button { model.openWorkspace(kind) } label: {
            VStack(alignment: .leading, spacing: 8) {
                Image(systemName: kind.symbol).font(.system(size: 28, weight: .medium)).foregroundStyle(Color.accentColor)
                    .frame(height: 34)
                Text(kind.title).font(.title2.bold())
                Text(WorkspaceStore.shared.sessions[kind]?.original.lastPathComponent ?? kind.summary)
                    .font(.callout).foregroundStyle(.secondary).lineLimit(2, reservesSpace: true)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(16)
            .background(.quinary, in: .rect(cornerRadius: 16))
            .overlay {
                if targeted { RoundedRectangle(cornerRadius: 16).strokeBorder(Color.accentColor, lineWidth: 3) }
            }
            .contentShape(.rect)
        }
        .buttonStyle(.plain)
        .dropFiles(isTargeted: { targeted = $0 }) { urls in
            guard let url = urls.first(where: kind.accepts) ?? urls.first else { return }
            WorkspaceStore.shared.open(url, in: kind)
            model.openWorkspace(kind)
        }
        .accessibilityLabel("\(kind.title) workspace")
    }
}

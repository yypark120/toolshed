import SwiftUI
import AppKit
import UniformTypeIdentifiers

/// One screen for a tool that doesn't take a batch of files: the content fills the window, and its
/// main action and options sit in an inspector beside it, or in bars above and below when the window
/// is narrow. A tool with neither gets the content alone.
struct ToolLayout<Stage: View, Controls: View, Actions: View>: View {
    /// Files dropped on the content or the inspector.
    var onDrop: (([URL]) -> Void)? = nil
    @ViewBuilder var stage: Stage
    @ViewBuilder var controls: Controls
    @ViewBuilder var actions: Actions

    @State private var width = CGFloat.infinity
    @State private var isTargeted = false

    private var wide: Bool { width >= 640 }
    private var hasControls: Bool { Controls.self != EmptyView.self }
    private var hasActions: Bool { Actions.self != EmptyView.self }
    private var hasColumn: Bool { hasControls || hasActions }

    var body: some View {
        dropping(stage.frame(maxWidth: .infinity, maxHeight: .infinity))
            .overlay {
                if isTargeted {
                    RoundedRectangle(cornerRadius: 12)
                        .strokeBorder(Color.accentColor, lineWidth: 3)
                        .padding(8)
                        .allowsHitTesting(false)
                }
            }
            .safeAreaInset(edge: .top, spacing: 0) {
                if !wide && hasActions { actionStack(AnyLayout(HStackLayout(spacing: 8))).padding([.horizontal, .top], 16) }
            }
            .safeAreaInset(edge: .bottom, spacing: 0) {
                if !wide && hasControls {
                    VStack(spacing: 0) {
                        Divider()
                        dropping(controlScroll).frame(height: 200)
                    }
                }
            }
            .inspector(isPresented: .constant(wide && hasColumn)) {
                dropping(column)
                    .inspectorColumnWidth(min: 260, ideal: 300, max: 380)
                    // Holds the main action, so dragging the divider can't close it.
                    .interactiveDismissDisabled()
            }
            .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { width = $0 }
    }

    private var column: some View {
        VStack(spacing: 0) {
            if hasActions { actionStack(AnyLayout(VStackLayout(spacing: 8))).padding(12) }
            if hasControls { controlScroll }
        }
        .frame(maxHeight: .infinity, alignment: .top)
    }

    private func actionStack(_ layout: AnyLayout) -> some View {
        layout { actions }
            .controlSize(.large)
            .buttonSizing(.flexible)
    }

    private var controlScroll: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 12) { controls }
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(12)
        }
        .scrollBounceBehavior(.basedOnSize)
        .environment(\.inInspector, true)
    }

    @ViewBuilder private func dropping(_ content: some View) -> some View {
        if let onDrop {
            content.contentShape(.rect).dropFiles(isTargeted: { isTargeted = $0 }, onDrop)
        } else {
            content
        }
    }
}

extension ToolLayout where Controls == EmptyView, Actions == EmptyView {
    init(onDrop: (([URL]) -> Void)? = nil, @ViewBuilder stage: () -> Stage) {
        self.init(onDrop: onDrop, stage: stage, controls: { EmptyView() }, actions: { EmptyView() })
    }
}

extension ToolLayout where Actions == EmptyView {
    init(onDrop: (([URL]) -> Void)? = nil, @ViewBuilder stage: () -> Stage, @ViewBuilder controls: () -> Controls) {
        self.init(onDrop: onDrop, stage: stage, controls: controls, actions: { EmptyView() })
    }
}

extension FocusedValues {
    /// Opens the file chooser of the tool on screen.
    @Entry var chooseFiles: (() -> Void)? = nil
}

extension EnvironmentValues {
    /// Set inside a tool's inspector, where rows have too little width for two columns.
    @Entry var inInspector = false
}

/// Grouped boxes in a centred column, like a pane of System Settings. It scrolls only if the window
/// is too short for them.
struct PaneStage<Content: View>: View {
    var width: CGFloat = 680
    @ViewBuilder var content: Content

    var body: some View {
        ScrollView {
            VStack(spacing: 16) { content }
                .frame(maxWidth: width)
                .padding(16)
                .frame(maxWidth: .infinity)
        }
        .scrollBounceBehavior(.basedOnSize)
    }
}

/// What the content area shows before there is anything in it.
struct EmptyStage<Actions: View>: View {
    let title: String
    let symbol: String
    var message: String? = nil
    @ViewBuilder var actions: Actions

    var body: some View {
        ContentUnavailableView {
            Label(title, systemImage: symbol)
        } description: {
            if let message { Text(message) }
        } actions: {
            actions.controlSize(.large)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(.quinary, in: .rect(cornerRadius: 12))
        .padding(16)
    }
}

extension EmptyStage where Actions == EmptyView {
    init(title: String, symbol: String, message: String? = nil) {
        self.init(title: title, symbol: symbol, message: message) { EmptyView() }
    }
}

/// The file or folder a tool is working on, with a button to change it.
struct ChosenItem: View {
    let url: URL?
    var prompt = "No file chosen"
    var choose: () -> Void

    var body: some View {
        HStack(spacing: 8) {
            if let url {
                Image(nsImage: NSWorkspace.shared.icon(forFile: url.path)).resizable().frame(width: 24, height: 24)
                    .accessibilityHidden(true)
            }
            Text(url.map { FileManager.default.displayName(atPath: $0.path) } ?? prompt)
                .foregroundStyle(url == nil ? .secondary : .primary)
                .lineLimit(2).truncationMode(.middle)
                .help(url?.path(percentEncoded: false) ?? "")
            Spacer(minLength: 4)
            Button("Choose…", action: choose).fixedSize()
        }
        .focusedSceneValue(\.chooseFiles, choose)
    }

    /// An open panel that returns what was picked.
    static func panel(_ types: [UTType] = [], folders: Bool = false, multiple: Bool = false, at directory: URL? = nil) -> [URL] {
        let panel = NSOpenPanel()
        if !types.isEmpty { panel.allowedContentTypes = types }
        panel.canChooseDirectories = folders
        panel.canChooseFiles = !folders || multiple
        panel.allowsMultipleSelection = multiple
        if let directory { panel.directoryURL = directory }
        return panel.runModal() == .OK ? panel.urls : []
    }
}

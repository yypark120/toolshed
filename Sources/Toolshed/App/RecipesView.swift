import SwiftUI
import UniformTypeIdentifiers

/// The saved recipes: run one on chosen or dropped files, edit it, or have it watch a folder.
struct RecipesView: View {
    @State private var store = RecipeStore.shared
    @State private var editing: Recipe?
    @State private var deleting: Recipe?

    var body: some View {
        Group {
            if store.recipes.isEmpty {
                EmptyStage(title: "No Recipes Yet", symbol: Self.symbol,
                           message: "A recipe runs several tools in a row, such as resize, compress, then zip.") {
                    Button("New Recipe") { editing = Recipe() }.buttonStyle(.glassProminent)
                }
            } else {
                PaneStage {
                    ForEach(store.recipes) { recipe in
                        RecipeCard(recipe: recipe, edit: { editing = recipe }, delete: { deleting = recipe })
                    }
                }
            }
        }
        .navigationTitle("Recipes")
        .toolbar {
            ToolbarItem { Button("New Recipe", systemImage: "plus") { editing = Recipe() } }
        }
        .sheet(item: $editing) { RecipeEditor(recipe: $0) }
        .confirmationDialog("Delete “\(deleting?.name ?? "")”?", isPresented: Binding(
            get: { deleting != nil }, set: { if !$0 { deleting = nil } }), presenting: deleting) { recipe in
            Button("Delete Recipe", role: .destructive) { store.delete(recipe) }
        } message: { _ in Text("Files it has already made are kept.") }
    }

    static let symbol = "point.topleft.down.to.point.bottomright.curvepath"
}

private struct RecipeCard: View {
    let recipe: Recipe
    let edit: () -> Void
    let delete: () -> Void
    @State private var store = RecipeStore.shared
    @State private var targeted = false

    private var running: Bool { store.running[recipe.id] != nil }

    var body: some View {
        GroupBox {
            VStack(alignment: .leading, spacing: 8) {
                HStack {
                    Text(recipe.name).font(.headline)
                    Spacer()
                    if running {
                        ProgressView().controlSize(.small)
                        Button("Cancel") { store.cancel(recipe) }
                    } else {
                        Button("Edit", action: edit)
                        Button("Run…") { choose() }.buttonStyle(.glassProminent).disabled(recipe.problem != nil)
                    }
                }
                Text(recipe.summary).foregroundStyle(.secondary)
                if let note = recipe.note { Text(note).font(.callout).fixedSize(horizontal: false, vertical: true) }
                if let folder = recipe.watchFolder {
                    Label("Watching \((folder as NSString).abbreviatingWithTildeInPath). Results go in its \(RecipeStore.processedFolder) folder.",
                          systemImage: "eye")
                        .font(.callout).foregroundStyle(.secondary)
                }
                if let report = store.reports[recipe.id] { result(report) }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(4)
        }
        .overlay {
            if targeted { RoundedRectangle(cornerRadius: 12).strokeBorder(Color.app, lineWidth: 3) }
        }
        .contentShape(.rect)
        .dropFiles(isTargeted: { targeted = $0 }) { store.run(recipe, on: $0) }
        .contextMenu {
            Button("Edit", action: edit)
            Button("Delete…", role: .destructive, action: delete)
        }
    }

    @ViewBuilder private func result(_ report: Recipe.Outcome) -> some View {
        if !report.saved.isEmpty {
            HStack {
                Label(report.saved.count == 1 ? "Saved \(report.saved[0].lastPathComponent)" : "Saved \(report.saved.count) files",
                      systemImage: "checkmark.circle.fill")
                    .lineLimit(1).truncationMode(.middle)
                Button("Show in Finder") { NSWorkspace.shared.activateFileViewerSelecting(report.saved) }
            }
        }
        if report.cancelled { Label("Cancelled", systemImage: "xmark.circle") }
        ForEach(report.failures, id: \.self) { line in
            Label(line, systemImage: "exclamationmark.triangle").foregroundStyle(.red)
        }
    }

    private func choose() {
        let types: [UTType] = switch recipe.input {
        case .image: [.image]
        case .pdf: [.pdf]
        case .video: [.movie]
        case .audio: [.audio]
        case .archive, .any: []
        }
        let files = ChosenItem.panel(types, multiple: true)
        store.run(recipe, on: files)
    }
}

private struct RecipeEditor: View {
    @State var recipe: Recipe
    @Environment(\.dismiss) private var dismiss

    private var name: String { recipe.name.trimmingCharacters(in: .whitespacesAndNewlines) }

    var body: some View {
        Form {
            Section {
                TextField("Name", text: $recipe.name, prompt: Text("Shrink and zip photos"))
            }
            Section("Steps") {
                ForEach($recipe.steps) { $step in row($step) }
                Menu("Add Step", systemImage: "plus") {
                    ForEach(recipe.nextKinds, id: \.self) { kind in
                        Button(kind.title) { recipe.steps.append(Recipe.Step(kind)) }
                    }
                }
                .fixedSize()
                if !recipe.steps.isEmpty, let problem = recipe.problem {
                    Label(problem, systemImage: "exclamationmark.triangle").foregroundStyle(.red)
                }
            }
            Section {
                Toggle("Watch a folder", isOn: Binding(
                    get: { recipe.watchFolder != nil },
                    set: { on in recipe.watchFolder = on ? ChosenItem.panel(folders: true).first?.path : nil }))
                if let folder = recipe.watchFolder {
                    ChosenItem(url: URL(fileURLWithPath: folder)) {
                        if let picked = ChosenItem.panel(folders: true).first { recipe.watchFolder = picked.path }
                    }
                }
            } footer: {
                Text("While Toolshed is open, files added to the folder run through the steps. Results go in a \(RecipeStore.processedFolder) folder inside it, and originals stay as they are.")
            }
        }
        .formStyle(.grouped)
        .frame(width: 520, height: 520)
        .safeAreaInset(edge: .bottom) {
            HStack {
                Spacer()
                Button("Cancel", role: .cancel) { dismiss() }.keyboardShortcut(.cancelAction)
                Button("Save") {
                    recipe.name = name
                    RecipeStore.shared.save(recipe)
                    dismiss()
                }
                .keyboardShortcut(.defaultAction)
                .disabled(name.isEmpty || recipe.problem != nil)
            }
            .padding(12)
        }
    }

    private func row(_ step: Binding<Recipe.Step>) -> some View {
        let kind = step.wrappedValue.kind
        let index = recipe.steps.firstIndex { $0.id == step.wrappedValue.id } ?? 0
        return HStack {
            Text("\(index + 1). \(kind.title)")
            Spacer()
            if let number = kind.number {
                TextField(number.label, value: step.number, format: .number.grouping(.never))
                    .labelsHidden().frame(width: 70).help(number.label)
                Text(number.label).font(.callout).foregroundStyle(.secondary)
            } else if !kind.choices.isEmpty {
                Picker(kind.title, selection: step.choice) {
                    ForEach(kind.choices, id: \.self) { Text($0).tag($0) }
                }
                .labelsHidden().fixedSize()
            }
            Button("Move Up", systemImage: "chevron.up") { recipe.steps.swapAt(index, index - 1) }
                .labelStyle(.iconOnly).buttonStyle(.borderless).disabled(index == 0)
            Button("Remove", systemImage: "xmark") { recipe.steps.removeAll { $0.id == step.wrappedValue.id } }
                .labelStyle(.iconOnly).buttonStyle(.borderless)
        }
    }
}

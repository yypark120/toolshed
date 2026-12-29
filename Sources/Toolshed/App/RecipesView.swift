import SwiftUI
import UniformTypeIdentifiers

/// The saved recipes, as cards like the workspaces. Each opens a page of its own.
struct RecipesView: View {
    @State private var store = RecipeStore.shared
    @State private var creating: Recipe?

    var body: some View {
        Group {
            if store.recipes.isEmpty {
                EmptyStage(title: "No Recipes Yet", symbol: Self.symbol,
                           message: "A recipe runs several tools in a row, such as resize, compress, then zip.") {
                    Button("New Recipe") { creating = Recipe() }.buttonStyle(.glassProminent)
                }
            } else {
                ScrollView {
                    RecipeGrid(recipes: store.recipes).padding(24)
                }
            }
        }
        .navigationTitle("Recipes")
        .toolbar {
            ToolbarItem { Button("New Recipe", systemImage: "plus") { creating = Recipe() } }
        }
        .sheet(item: $creating) { RecipeEditor(recipe: $0) }
    }

    static let symbol = "point.topleft.down.to.point.bottomright.curvepath"
}

/// The recipes on the home screen, under the workspaces.
struct RecipeShelf: View {
    @State private var store = RecipeStore.shared
    @Environment(AppModel.self) private var model

    var body: some View {
        if !store.recipes.isEmpty {
            VStack(alignment: .leading, spacing: 14) {
                HStack(alignment: .firstTextBaseline) {
                    Text("Recipes").font(.title2.bold())
                    Spacer()
                    Button("Show All") { model.sidebarClicked(.recipes) }.buttonStyle(.plain).foregroundStyle(Color.app)
                }
                RecipeGrid(recipes: Array(store.recipes.prefix(3)))
            }
        }
    }
}

private struct RecipeGrid: View {
    let recipes: [Recipe]

    var body: some View {
        LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: 16, alignment: .top), count: 3), spacing: 16) {
            ForEach(recipes) { RecipeCard(recipe: $0) }
        }
    }
}

private struct RecipeCard: View {
    let recipe: Recipe
    @Environment(AppModel.self) private var model
    @State private var store = RecipeStore.shared
    @State private var editing: Recipe?
    @State private var deleting = false
    @State private var targeted = false
    @State private var hovering = false

    var body: some View {
        Button { model.open(AppModel.item(for: recipe)) } label: {
            VStack(alignment: .leading, spacing: 8) {
                HStack(alignment: .top) {
                    Image(systemName: RecipesView.symbol).font(.system(size: 28, weight: .medium)).foregroundStyle(Color.app)
                        .frame(height: 34)
                    Spacer()
                    if store.running[recipe.id] != nil {
                        ProgressView().controlSize(.small)
                    } else if recipe.watchFolder != nil {
                        Image(systemName: "eye").foregroundStyle(.secondary).help("Watching a folder")
                    }
                }
                Text(recipe.name).font(.title2.bold()).lineLimit(1)
                Text(recipe.summary).font(.callout).foregroundStyle(.secondary).lineLimit(2, reservesSpace: true)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(16)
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
            model.open(AppModel.item(for: recipe))
            store.run(recipe, on: urls)
        }
        .contextMenu {
            PinButton(tool: AppModel.item(for: recipe))
            Button("Edit") { editing = recipe }
            Button("Delete…", role: .destructive) { deleting = true }
        }
        .sheet(item: $editing) { RecipeEditor(recipe: $0) }
        .deletes(recipe, asking: $deleting)
    }
}

/// One recipe, laid out like a workspace: its steps in a strip, then where the files go.
struct RecipePage: View {
    let recipe: Recipe
    @Environment(AppModel.self) private var model
    @State private var store = RecipeStore.shared
    @State private var editing: Recipe?
    @State private var deleting = false

    private var running: Bool { store.running[recipe.id] != nil }

    var body: some View {
        VStack(spacing: 0) {
            stepStrip
            if let folder = recipe.watchFolder {
                Label("Watching \((folder as NSString).abbreviatingWithTildeInPath). Results go in its \(RecipeStore.processedFolder) folder.",
                      systemImage: "eye")
                    .font(.callout).foregroundStyle(.secondary).padding(.bottom, 8)
            }
            if let report = store.reports[recipe.id] { result(report) }
            Divider()
            Group {
                if running {
                    VStack(spacing: 12) {
                        ProgressView()
                        Text("Running \(recipe.name)…").foregroundStyle(.secondary)
                        Button("Cancel") { store.cancel(recipe) }
                    }
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                } else {
                    EmptyStage(title: "Drop \(noun) Here", symbol: RecipesView.symbol,
                               message: recipe.problem ?? recipe.note
                                   ?? "Your originals stay as they are.") {
                        Button("Choose Files…", action: choose).buttonStyle(.glassProminent).disabled(recipe.problem != nil)
                    }
                    .contentShape(.rect)
                    .dropFiles(isTargeted: { _ in }) { store.run(recipe, on: $0) }
                    .focusedSceneValue(\.chooseFiles, choose)
                }
            }
        }
        .navigationTitle(recipe.name)
        .navigationSubtitle("Recipe")
        .toolbar {
            ToolbarItemGroup(placement: .primaryAction) {
                let item = AppModel.item(for: recipe)
                let pinned = model.isPinned(item)
                Button(pinned ? "Unpin from Quick Start" : "Pin to Quick Start",
                       systemImage: pinned ? "pin.fill" : "pin") { model.togglePin(item) }
                    .help(pinned ? "Remove from Quick Start" : "Add to Quick Start on the home page")
                Button("Edit Recipe", systemImage: "slider.horizontal.3") { editing = recipe }.help("Edit the steps")
                Button("Delete Recipe", systemImage: "trash") { deleting = true }.help("Delete this recipe")
            }
        }
        .sheet(item: $editing) { RecipeEditor(recipe: $0) }
        .deletes(recipe, asking: $deleting)
    }

    /// Icon over name, like a workspace's tools, with arrows because these run in order.
    private var stepStrip: some View {
        ScrollView(.horizontal) {
            HStack(spacing: 6) {
                ForEach(Array(recipe.steps.enumerated()), id: \.element.id) { index, step in
                    if index > 0 { Image(systemName: "chevron.right").font(.caption).foregroundStyle(.tertiary) }
                    VStack(spacing: 4) {
                        Image(systemName: model.catalog.tool(id: step.kind.toolID)?.symbol ?? RecipesView.symbol)
                            .font(.system(size: 17)).frame(height: 22)
                        Text(step.kind.title).font(.caption).lineLimit(1).fixedSize()
                    }
                    .padding(.horizontal, 8).padding(.vertical, 6)
                    .foregroundStyle(.secondary)
                    .accessibilityElement(children: .combine)
                }
            }
            .padding(.horizontal, 10)
        }
        .scrollBounceBehavior(.basedOnSize, axes: .horizontal)
        .defaultScrollAnchor(.center, for: .alignment)
        .fixedSize(horizontal: false, vertical: true)
        .padding(.vertical, 6)
        .frame(maxWidth: .infinity)
    }

    @ViewBuilder private func result(_ report: Recipe.Outcome) -> some View {
        VStack(spacing: 4) {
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
        .padding(.bottom, 8)
    }

    private var noun: String {
        switch recipe.input {
        case .image: "Images"
        case .pdf: "PDFs"
        case .video: "Videos"
        case .audio: "Audio Files"
        case .archive: "Archives"
        case .any: "Files"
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
        store.run(recipe, on: ChosenItem.panel(types, multiple: true))
    }
}

private extension View {
    /// Asks before deleting a recipe, then takes its pin and its open page with it.
    func deletes(_ recipe: Recipe, asking: Binding<Bool>) -> some View {
        modifier(DeleteRecipe(recipe: recipe, asking: asking))
    }
}

private struct DeleteRecipe: ViewModifier {
    let recipe: Recipe
    @Binding var asking: Bool
    @Environment(AppModel.self) private var model

    func body(content: Content) -> some View {
        content.confirmationDialog("Delete “\(recipe.name)”?", isPresented: $asking) {
            Button("Delete Recipe", role: .destructive) {
                let item = AppModel.item(for: recipe)
                if model.isPinned(item) { model.togglePin(item) }
                if model.path.last == item.id { model.path = [] }
                RecipeStore.shared.delete(recipe)
            }
        } message: { Text("Files it has already made are kept.") }
    }
}

private extension Recipe.Kind {
    /// The catalog tool that does the same job, for its icon.
    var toolID: String {
        switch self {
        case .convertImage: "convert-images"
        case .resizeImage: "resize-images"
        case .compressImage: "compress-images"
        case .removeMetadata: "remove-metadata"
        case .removeBackground: "remove-background"
        case .imagesToPDF: "images-to-pdf"
        case .mergePDFs: "merge-pdfs"
        case .makeSearchable: "ocr-pdf"
        case .numberPages: "page-numbers"
        case .compressPDF: "compress-pdf"
        case .splitPDF: "split-pdf"
        case .compressVideo: "compress-video"
        case .extractAudio: "extract-audio"
        case .zip, .unzip: "zip-unzip"
        }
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

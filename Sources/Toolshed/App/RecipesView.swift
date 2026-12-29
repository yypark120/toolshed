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

/// The recipes on the home screen, beside or under the workspaces.
struct RecipeShelf: View {
    /// One card per row, for when the shelf is a column beside the workspaces.
    var column = false
    @State private var store = RecipeStore.shared
    @Environment(AppModel.self) private var model

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            HStack(alignment: .firstTextBaseline) {
                Text("Recipes").font(.title2.bold())
                Spacer()
                Button("Show All") { model.sidebarClicked(.recipes) }.buttonStyle(.plain).foregroundStyle(Color.app)
            }
            // Two recipes and the way to make another.
            RecipeGrid(recipes: Array(store.recipes.prefix(2)), columns: column ? 1 : 3)
        }
    }
}

private struct RecipeGrid: View {
    let recipes: [Recipe]
    var columns = 3

    var body: some View {
        LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: 12, alignment: .top), count: columns), spacing: 12) {
            ForEach(recipes) { RecipeCard(recipe: $0) }
            NewRecipeCard()
        }
    }
}

/// The height of a card on the home screen.
let homeCardHeight: CGFloat = 84

private struct NewRecipeCard: View {
    @State private var creating: Recipe?
    @State private var hovering = false

    var body: some View {
        Button { creating = Recipe() } label: {
            HStack(spacing: 10) {
                Image(systemName: "plus").font(.system(size: 20, weight: .medium)).foregroundStyle(Color.app)
                Text("New Recipe").font(.headline)
            }
            .frame(maxWidth: .infinity, minHeight: homeCardHeight, maxHeight: homeCardHeight)
            .background(hovering ? Color.primary.opacity(0.06) : .clear, in: .rect(cornerRadius: 16))
            .overlay {
                RoundedRectangle(cornerRadius: 16).strokeBorder(.quaternary, style: StrokeStyle(lineWidth: 1.5, dash: [6, 5]))
            }
            .contentShape(.rect)
        }
        .buttonStyle(.plain)
        .onHover { hovering = $0 }
        .animation(.smooth(duration: 0.15), value: hovering)
        .sheet(item: $creating) { RecipeEditor(recipe: $0) }
    }
}

/// The tools of a recipe as their icons, in the order they run.
private struct StepIcons: View {
    let steps: [Recipe.Step]
    /// Set to the tool under the pointer, for the card to name. Faster and surer than a tooltip.
    @Binding var pointed: Recipe.Step?
    @Environment(AppModel.self) private var model
    private static let shown = 7

    var body: some View {
        HStack(spacing: 5) {
            ForEach(Array(steps.prefix(Self.shown).enumerated()), id: \.element.id) { index, step in
                if index > 0 { Image(systemName: "chevron.right").font(.system(size: 8, weight: .bold)).foregroundStyle(.tertiary) }
                Image(systemName: model.catalog.tool(id: step.kind.toolID)?.symbol ?? RecipesView.symbol)
                    .font(.system(size: 14)).foregroundStyle(Color.app).frame(width: 20, height: 18)
                    .contentShape(.rect)
                    .onHover { over in
                        if over { pointed = step } else if pointed?.id == step.id { pointed = nil }
                    }
            }
            if steps.count > Self.shown {
                Text("+\(steps.count - Self.shown)").font(.caption).foregroundStyle(.secondary)
            }
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(steps.map(\.kind.title).joined(separator: ", then "))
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
    @State private var pointed: Recipe.Step?

    var body: some View {
        // Not a Button, so the step icons can tell when the pointer is on them.
        VStack(alignment: .leading, spacing: 4) {
            HStack {
                Text(recipe.name).font(.headline).lineLimit(1)
                Spacer(minLength: 4)
                if store.running[recipe.id] != nil {
                    ProgressView().controlSize(.small)
                } else if recipe.watchFolder != nil {
                    Image(systemName: "eye").foregroundStyle(.secondary).help("Watching a folder")
                }
            }
            StepIcons(steps: recipe.steps, pointed: $pointed)
            // The line stays when empty, so naming a tool doesn't move the icons.
            Text(pointed?.kind.title ?? recipe.note ?? " ").font(.callout).lineLimit(1)
                .foregroundStyle(pointed == nil ? AnyShapeStyle(.secondary) : AnyShapeStyle(.primary))
        }
        .padding(.horizontal, 14)
        .frame(maxWidth: .infinity, minHeight: homeCardHeight, maxHeight: homeCardHeight, alignment: .leading)
        .background(.quinary, in: .rect(cornerRadius: 16))
        .background(hovering ? Color.primary.opacity(0.06) : .clear, in: .rect(cornerRadius: 16))
        .overlay {
            if targeted { RoundedRectangle(cornerRadius: 16).strokeBorder(Color.app, lineWidth: 3) }
        }
        .contentShape(.rect)
        .onTapGesture(perform: open)
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(.isButton)
        .accessibilityAction(.default, open)
        .onHover { hovering = $0 }
        .animation(.smooth(duration: 0.15), value: hovering)
        .dropFiles(isTargeted: { targeted = $0 }) { urls in
            open()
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

    private func open() { model.open(AppModel.item(for: recipe)) }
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

    /// What the first step takes.
    private var takes: [Recipe.FileKind] { recipe.steps.first?.kind.inputs ?? [.any] }

    private var noun: String {
        guard takes.count == 1 else { return "Files" }
        return switch takes[0] {
        case .image: "Images"
        case .pdf: "PDFs"
        case .video: "Videos"
        case .audio: "Audio Files"
        case .document: "Documents"
        case .text: "Text Files"
        case .archive: "Archives"
        case .other, .any: "Files"
        }
    }

    private func choose() {
        // Documents and archives have too many types to list, so those leave the panel open to any file.
        let types = takes.compactMap { kind -> UTType? in
            switch kind {
            case .image: .image
            case .pdf: .pdf
            case .video: .movie
            case .audio: .audio
            case .text: .plainText
            case .document, .archive, .other, .any: nil
            }
        }
        store.run(recipe, on: ChosenItem.panel(types.count == takes.count ? types : [], multiple: true))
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

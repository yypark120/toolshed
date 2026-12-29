import SwiftUI

/// Builds a recipe the way Shortcuts does: every step on the right to search and browse, the
/// recipe on the left, built by clicking or dragging them across and dragged into order.
struct RecipeEditor: View {
    @State var recipe: Recipe
    @Environment(\.dismiss) private var dismiss
    @Environment(AppModel.self) private var model
    @State private var query = ""
    @State private var targeted = false

    private var name: String { recipe.name.trimmingCharacters(in: .whitespacesAndNewlines) }

    var body: some View {
        VStack(spacing: 0) {
            HStack(spacing: 0) {
                steps.frame(width: 400)
                Divider()
                library.frame(maxWidth: .infinity)
            }
            Divider()
            HStack {
                if !recipe.steps.isEmpty, let problem = recipe.problem {
                    Label(problem, systemImage: "exclamationmark.triangle").foregroundStyle(.red)
                }
                Spacer()
                Button("Cancel", role: .cancel) { dismiss() }.keyboardShortcut(.cancelAction)
                Button("Save") {
                    recipe.name = name
                    recipe.note = recipe.note?.trimmingCharacters(in: .whitespacesAndNewlines)
                    if recipe.note?.isEmpty == true { recipe.note = nil }
                    RecipeStore.shared.save(recipe)
                    dismiss()
                }
                .keyboardShortcut(.defaultAction)
                .disabled(name.isEmpty || recipe.problem != nil)
            }
            .padding(12)
        }
        .frame(width: 860, height: 620)
        .presentationBackground(Color(nsColor: Self.background))
    }

    /// The standard light and dark backgrounds as fixed colors, so the sheet doesn't take on the wallpaper's.
    private static let background = NSColor(name: nil) {
        NSColor(white: $0.bestMatch(from: [.aqua, .darkAqua]) == .darkAqua ? 0.145 : 0.965, alpha: 1)
    }

    // MARK: The recipe

    private var steps: some View {
        VStack(alignment: .leading, spacing: 10) {
            TextField("Name", text: $recipe.name, prompt: Text("Recipe name"))
                .font(.title2.bold())
            TextField("Description", text: Binding(get: { recipe.note ?? "" }, set: { recipe.note = $0.isEmpty ? nil : $0 }),
                      prompt: Text("Description (optional)"), axis: .vertical)
                .lineLimit(2, reservesSpace: true)
            List {
                ForEach($recipe.steps) { $step in row($step) }
                    .onMove { recipe.steps.move(fromOffsets: $0, toOffset: $1) }
                    .dropDestination(for: String.self) { dropped, index in insert(dropped, at: index) }
            }
            .scrollContentBackground(.hidden)
            .background(.quinary, in: .rect(cornerRadius: 12))
            .overlay {
                if recipe.steps.isEmpty {
                    Text("Click a tool to add it,\nor drag it here.")
                        .multilineTextAlignment(.center).foregroundStyle(.secondary)
                        .frame(maxWidth: .infinity, maxHeight: .infinity)
                        .contentShape(.rect)
                        .dropDestination(for: String.self) { dropped, _ in insert(dropped, at: 0); return true }
                            isTargeted: { targeted = $0 }
                }
            }
            .overlay {
                if targeted { RoundedRectangle(cornerRadius: 12).strokeBorder(Color.app, lineWidth: 3) }
            }
            Toggle("Watch a folder", isOn: Binding(
                get: { recipe.watchFolder != nil },
                set: { on in recipe.watchFolder = on ? ChosenItem.panel(folders: true).first?.path : nil }))
                .help("While Toolshed is open, files added to the folder run through the steps. Results go in a \(RecipeStore.processedFolder) folder inside it.")
            if let folder = recipe.watchFolder {
                ChosenItem(url: URL(fileURLWithPath: folder)) {
                    if let picked = ChosenItem.panel(folders: true).first { recipe.watchFolder = picked.path }
                }
            }
        }
        .textFieldStyle(.roundedBorder)
        .padding(16)
    }

    private func row(_ step: Binding<Recipe.Step>) -> some View {
        let kind = step.wrappedValue.kind
        let index = recipe.steps.firstIndex { $0.id == step.wrappedValue.id } ?? 0
        let remove = { recipe.steps.removeAll { $0.id == step.wrappedValue.id } }
        let move = { (by: Int) in
            guard recipe.steps.indices.contains(index + by) else { return }
            recipe.steps.swapAt(index, index + by)
        }
        return VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 10) {
                Image(systemName: symbol(kind)).foregroundStyle(Color.app).frame(width: 22)
                Text(kind.title)
                Spacer()
                Image(systemName: "line.3.horizontal").foregroundStyle(.tertiary).accessibilityHidden(true)
                Button("Remove", systemImage: "xmark.circle.fill", action: remove)
                    .labelStyle(.iconOnly).buttonStyle(.borderless).foregroundStyle(.secondary)
            }
            Group {
                if !kind.choices.isEmpty {
                    Picker(kind.title, selection: step.choice) {
                        ForEach(kind.choices, id: \.self) { Text(Self.name(of: $0, for: kind)).tag($0) }
                    }
                    .labelsHidden().fixedSize()
                }
                if let number = kind.number { field(number, step.number) }
                if let number = kind.number2 {
                    field(number, Binding(get: { step.wrappedValue.number2 ?? number.initial }, set: { step.wrappedValue.number2 = $0 }))
                }
                ForEach(Array(kind.fields.enumerated()), id: \.offset) { i, field in
                    let text = i == 0 ? step.text : step.text2
                    HStack {
                        Text(field.label).font(.callout).foregroundStyle(.secondary)
                        TextField(field.label, text: Binding(get: { text.wrappedValue ?? "" }, set: { text.wrappedValue = $0 }))
                            .labelsHidden().frame(maxWidth: 180)
                    }
                }
            }
            .padding(.leading, 32)
        }
        .padding(.vertical, 6)
        .contextMenu {
            Button("Move Up") { move(-1) }.disabled(index == 0)
            Button("Move Down") { move(1) }.disabled(index == recipe.steps.count - 1)
            Button("Remove", action: remove)
        }
        .accessibilityAction(named: "Move Up") { move(-1) }
        .accessibilityAction(named: "Move Down") { move(1) }
    }

    private func field(_ number: Recipe.Number, _ value: Binding<Double>) -> some View {
        HStack {
            Text(number.label).font(.callout).foregroundStyle(.secondary)
            TextField(number.label, value: value, format: .number.grouping(.never))
                .labelsHidden().frame(width: 80)
        }
    }

    private static func name(of choice: String, for kind: Recipe.Kind) -> String {
        if kind == .evenLoudness, let target = EvenLoudnessTool.Target(rawValue: choice) { return target.title }
        return choice
    }

    private func insert(_ dropped: [String], at index: Int) {
        let new = dropped.compactMap(Recipe.Kind.init(rawValue:)).map { Recipe.Step($0) }
        recipe.steps.insert(contentsOf: new, at: min(index, recipe.steps.count))
    }

    // MARK: The tools

    private var found: [Recipe.Kind] {
        let words = query.lowercased().split(separator: " ")
        return Recipe.Kind.allCases.filter { kind in
            let tool = model.catalog.tool(id: kind.toolID)
            let text = ([kind.title, tool?.summary ?? ""] + (tool?.keywords ?? [])).joined(separator: " ").lowercased()
            return words.allSatisfy { text.contains($0) }
        }
    }

    private var library: some View {
        VStack(spacing: 12) {
            TextField("Search tools", text: $query).textFieldStyle(.roundedBorder)
            ScrollView {
                VStack(alignment: .leading, spacing: 8) {
                    if query.isEmpty, !recipe.suggestedKinds.isEmpty {
                        heading("Suggested")
                        grid(recipe.suggestedKinds)
                        heading("All Tools").padding(.top, 8)
                    }
                    if found.isEmpty {
                        Text("No recipe step matches “\(query)”.").foregroundStyle(.secondary)
                    }
                    grid(found)
                }
            }
        }
        .padding(16)
    }

    private func heading(_ title: String) -> some View {
        Text(title).font(.subheadline.weight(.semibold)).foregroundStyle(.secondary)
    }

    private func grid(_ kinds: [Recipe.Kind]) -> some View {
        LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: 8), count: 3), spacing: 8) {
            ForEach(kinds, id: \.self) { kind in
                StepCard(title: kind.title, symbol: symbol(kind), fits: recipe.nextKinds.contains(kind)) {
                    recipe.steps.append(Recipe.Step(kind))
                }
                .draggable(kind.rawValue)
                .help(model.catalog.tool(id: kind.toolID)?.summary ?? kind.title)
            }
        }
    }

    private func symbol(_ kind: Recipe.Kind) -> String {
        model.catalog.tool(id: kind.toolID)?.symbol ?? RecipesView.symbol
    }
}

/// A tool to add. Dimmed when it can't follow the last step; it can still be dragged earlier.
private struct StepCard: View {
    let title: String
    let symbol: String
    let fits: Bool
    let add: () -> Void
    @State private var hovering = false

    var body: some View {
        VStack(spacing: 6) {
            Image(systemName: symbol).font(.system(size: 20)).foregroundStyle(Color.app).frame(height: 24)
            Text(title).font(.caption).multilineTextAlignment(.center).lineLimit(2, reservesSpace: true)
        }
        .frame(maxWidth: .infinity)
        .padding(.vertical, 10).padding(.horizontal, 4)
        .background(.quinary, in: .rect(cornerRadius: 12))
        .background(hovering && fits ? Color.primary.opacity(0.06) : .clear, in: .rect(cornerRadius: 12))
        .opacity(fits ? 1 : 0.4)
        .contentShape(.rect)
        .onHover { hovering = $0 }
        .onTapGesture { if fits { add() } }
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(.isButton)
        .accessibilityAction { if fits { add() } }
    }
}

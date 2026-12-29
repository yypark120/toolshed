import AppKit
import UniformTypeIdentifiers

/// A recipe is a chain of file tools run in order: each step works on what the one before it made.
/// Intermediate files live in a temporary folder, so only the final results reach the person's folders,
/// and originals are never touched.
struct Recipe: Codable, Identifiable, Equatable {
    var id = UUID()
    var name = ""
    var steps: [Step] = []
    /// Files that appear in this folder are run through the recipe while Toolshed is open.
    var watchFolder: String?
    /// Your description, shown on the card and the recipe's page.
    var note: String?

    static let exampleName = "Example: Share Photos (Zip)"
    static let exampleNote = "Prepare images for sharing."

    /// Ships with the app, to show what a recipe is. It can be edited or deleted like any other.
    static var example: Recipe {
        var resize = Step(.resizeImage), convert = Step(.convertImage)
        resize.number = 2000
        convert.choice = "JPEG"
        return Recipe(name: exampleName, steps: [resize, convert, Step(.removeMetadata), Step(.zip)],
                      note: exampleNote)
    }

    // MARK: Checking

    /// What the files are after each step, starting from `made`. Fails at the first step that can't take them.
    private func flow(from made: Set<FileKind>) -> (made: Set<FileKind>, refused: Step?) {
        var made = made
        for step in steps {
            guard let next = step.output(after: made) else { return (made, step) }
            made = next
        }
        return (made, nil)
    }

    /// Why the steps can't run in this order, or nil if they can.
    var problem: String? {
        guard let first = steps.first else { return "Add a step." }
        guard let step = flow(from: Set(first.kind.inputs)).refused else { return nil }
        return "\(step.kind.title) needs \(Self.described(step.kind.inputs))."
    }

    /// Whether the first step, and every one after it, can take this file.
    func accepts(_ url: URL) -> Bool {
        guard let first = steps.first else { return false }
        let kinds = Set(first.kind.inputs.filter { $0.accepts(url) })
        return !kinds.isEmpty && flow(from: kinds).refused == nil
    }

    static func described(_ kinds: [FileKind]) -> String {
        kinds.map(\.described).joined(separator: " or ")
    }
    var inputDescribed: String { Self.described(steps.first?.kind.inputs ?? [.any]) }

    /// What can follow the last step.
    var nextKinds: [Kind] {
        guard let first = steps.first else { return Kind.allCases }
        let made = flow(from: Set(first.kind.inputs)).made
        return Kind.allCases.filter { $0.output(after: made) != nil }
    }

    /// A few likely next steps, given what the recipe makes so far.
    var suggestedKinds: [Kind] {
        let made = steps.first.map { flow(from: Set($0.kind.inputs)).made } ?? []
        let likely: [Kind] = if steps.isEmpty { [.resizeImage, .compressVideo, .mergePDFs] }
            else if made.contains(.any) { [.resizeImage, .mergePDFs, .zip] }
            else if made.contains(.image) { [.resizeImage, .compressImage, .convertImage, .removeMetadata, .zip] }
            else if made.contains(.pdf) { [.makeSearchable, .numberPages, .compressPDF, .zip] }
            else if made.contains(.video) { [.compressVideo, .extractAudio, .zip] }
            else if made.contains(.audio) { [.evenLoudness, .convertAudio, .zip] }
            else if made.contains(.text) { [.markdownToPDF, .zip] }
            else { [.zip] }
        let used = Set(steps.map(\.kind)), fits = Set(nextKinds)
        return Array(likely.filter { !used.contains($0) && fits.contains($0) }.prefix(3))
    }

    var summary: String { steps.map(\.kind.title).joined(separator: " → ") }

    // MARK: Running

    struct Outcome {
        var saved: [URL] = []
        /// One line per file that didn't make it, naming the step that stopped it.
        var failures: [String] = []
        var cancelled = false
    }

    /// Runs the files through every step. Results go in `folder`, or beside each original.
    /// With a step that combines, the files go through together; otherwise one at a time, so one bad
    /// file doesn't stop the rest.
    func run(_ inputs: [URL], into folder: URL? = nil) async -> Outcome {
        var outcome = Outcome()
        if let problem { outcome.failures = [problem]; return outcome }
        let fit = inputs.filter(accepts)
        outcome.failures = inputs.filter { !accepts($0) }.map { "\($0.lastPathComponent): not \(inputDescribed)" }
        let batches = steps.contains { $0.kind.combines } ? [fit] : fit.map { [$0] }
        for batch in batches where !batch.isEmpty {
            do {
                outcome.saved += try await runBatch(batch, into: folder ?? batch[0].deletingLastPathComponent())
            } catch where error is CancellationError || Task.isCancelled {
                outcome.cancelled = true
                break
            } catch {
                let who = batch.count == 1 ? batch[0].lastPathComponent : "\(batch.count) files"
                outcome.failures.append("\(who): \(error.localizedDescription)")
            }
        }
        return outcome
    }

    private func runBatch(_ inputs: [URL], into folder: URL) async throws -> [URL] {
        let files = FileManager.default
        let scratch = files.temporaryDirectory.appendingPathComponent("toolshed-recipes/\(UUID().uuidString)", isDirectory: true)
        defer { try? files.removeItem(at: scratch) }

        /// Copies or moves files into a new folder of their own, without letting two share a name.
        func gather(_ urls: [URL], _ name: String, copying: Bool) throws -> [URL] {
            let dir = scratch.appendingPathComponent(name, isDirectory: true)
            try files.createDirectory(at: dir, withIntermediateDirectories: true)
            return try urls.map { url in
                let to = OutputPath.unique(dir.appendingPathComponent(url.lastPathComponent))
                if copying { try files.copyItem(at: url, to: to) } else { try files.moveItem(at: url, to: to) }
                return to
            }
        }

        var current = try gather(inputs, "in", copying: true)
        for (i, step) in steps.enumerated() {
            try Task.checkCancellation()
            // A step that made folders (split, unzip) passes on the files inside them.
            current = current.flatMap(Self.contents)
            guard !current.isEmpty else { throw ToolError("\(step.kind.title) got no files.") }
            do {
                if step.kind.combines {
                    current = [try await step.combine(try gather(current, "\(i)", copying: false))]
                } else {
                    var made: [URL] = []
                    for url in current {
                        try Task.checkCancellation()
                        made.append(try await step.process(url))
                    }
                    current = made
                }
            } catch where !(error is CancellationError) {
                throw ToolError("\(step.kind.title): \(error.localizedDescription)")
            }
        }
        try files.createDirectory(at: folder, withIntermediateDirectories: true)
        return try current.map { url in
            let to = OutputPath.unique(folder.appendingPathComponent(url.lastPathComponent))
            try files.moveItem(at: url, to: to)
            return to
        }
    }

    private static func contents(_ url: URL) -> [URL] {
        var isFolder: ObjCBool = false
        guard FileManager.default.fileExists(atPath: url.path, isDirectory: &isFolder), isFolder.boolValue else { return [url] }
        let inside = FileManager.default.enumerator(at: url, includingPropertiesForKeys: [.isRegularFileKey],
                                                    options: [.skipsHiddenFiles])
        return (inside?.allObjects as? [URL] ?? [])
            .filter { (try? $0.resourceValues(forKeys: [.isRegularFileKey]).isRegularFile) == true }
            .sorted { $0.path.localizedStandardCompare($1.path) == .orderedAscending }
    }
}

// MARK: - Keeping and running them

/// The saved recipes, what is running, and the watched folders.
@MainActor @Observable
final class RecipeStore {
    static let shared = RecipeStore()

    private(set) var recipes: [Recipe] = []
    /// Recipes running now.
    private(set) var running: [UUID: Task<Void, Never>] = [:]
    /// How each recipe's last run went.
    private(set) var reports: [UUID: Recipe.Outcome] = [:]

    private init() {
        if let data = UserDefaults.standard.data(forKey: "recipes"),
           let saved = try? JSONDecoder().decode([Recipe].self, from: data) { recipes = saved }
        // Earlier builds of the example had other wording and a format that doesn't exist.
        for i in recipes.indices {
            let note = recipes[i].note
            if recipes[i].name == "Example: share photos",
               note == "An example: each step feeds the next." || note?.hasPrefix("Drop photos on this card") == true {
                recipes[i].name = Recipe.exampleName
                recipes[i].note = Recipe.exampleNote
            }
            for j in recipes[i].steps.indices where recipes[i].steps[j].choice == "JPG" { recipes[i].steps[j].choice = "JPEG" }
        }
        // Added once, so deleting it is final.
        if !UserDefaults.standard.bool(forKey: "recipeExampleAdded") {
            UserDefaults.standard.set(true, forKey: "recipeExampleAdded")
            recipes.append(.example)
            UserDefaults.standard.set(try? JSONEncoder().encode(recipes), forKey: "recipes")
        }
    }

    func save(_ recipe: Recipe) {
        if let i = recipes.firstIndex(where: { $0.id == recipe.id }) { recipes[i] = recipe } else { recipes.append(recipe) }
        persist()
        scanWatchedFolders() // so a newly watched folder's existing files are noted now, not seconds later
    }

    func delete(_ recipe: Recipe) {
        cancel(recipe)
        recipes.removeAll { $0.id == recipe.id }
        reports[recipe.id] = nil
        persist()
    }

    private func persist() {
        UserDefaults.standard.set(try? JSONEncoder().encode(recipes), forKey: "recipes")
        watches = watches.filter { key, _ in recipes.contains { Watch.Key($0) == key } }
    }

    func cancel(_ recipe: Recipe) { running[recipe.id]?.cancel() }

    /// Runs a recipe unless it is already running. ⌘Z takes back what a run by hand saved.
    func run(_ recipe: Recipe, on files: [URL], into folder: URL? = nil, watched: Bool = false) {
        guard running[recipe.id] == nil, !files.isEmpty else { return }
        reports[recipe.id] = nil
        let started = Date()
        running[recipe.id] = Task {
            JobActivity.begin()
            let outcome = await recipe.run(files, into: folder)
            // A watched folder's runs happen on their own, so ⌘Z is left for what the person did.
            if !watched { SaveUndo.shared.record(outcome.saved, since: started) }
            reports[recipe.id] = outcome
            running[recipe.id] = nil
            JobActivity.end(tool: recipe.name, saved: outcome.saved, failed: outcome.failures.count,
                            cancelled: outcome.cancelled, started: started)
        }
    }

    // MARK: Watched folders

    private struct Watch {
        struct Key: Hashable {
            let recipe: UUID, folder: String
            init?(_ recipe: Recipe) {
                guard let folder = recipe.watchFolder else { return nil }
                self.recipe = recipe.id
                self.folder = folder
            }
        }
        /// Files already dealt with (or there before watching began).
        var seen: Set<String>
        /// New files, with their size and date at the last look: one is ready once those stop changing.
        var pending: [String: String] = [:]
    }
    @ObservationIgnored private var watches: [Watch.Key: Watch] = [:]
    @ObservationIgnored private var timer: Timer?
    /// Where a watched folder's results go. Inside it, and not looked at, so a recipe can't feed itself.
    static let processedFolder = "Processed"

    func startWatching() {
        scanWatchedFolders()
        timer = Timer.scheduledTimer(withTimeInterval: 3, repeats: true) { _ in
            Task { @MainActor in RecipeStore.shared.scanWatchedFolders() }
        }
    }

    /// One look at every watched folder.
    func scanWatchedFolders() {
        for recipe in recipes {
            guard let key = Watch.Key(recipe), recipe.problem == nil, running[recipe.id] == nil,
                  let found = Self.files(in: key.folder) else { continue }
            guard var watch = watches[key] else { watches[key] = Watch(seen: Set(found.keys)); continue }
            watch.seen.formIntersection(found.keys) // a file that left and comes back counts as new
            let fresh = found.filter { !watch.seen.contains($0.key) && recipe.accepts(URL(fileURLWithPath: $0.key)) }
            var ready = fresh.filter { watch.pending[$0.key] == $0.value }.map(\.key)
            // A recipe that combines waits until everything arriving has arrived.
            if recipe.steps.contains(where: { $0.kind.combines }), ready.count < fresh.count { ready = [] }
            watch.pending = fresh
            watch.seen.formUnion(ready)
            watches[key] = watch
            run(recipe, on: ready.sorted().map { URL(fileURLWithPath: $0) },
                into: URL(fileURLWithPath: key.folder).appendingPathComponent(Self.processedFolder, isDirectory: true), watched: true)
        }
    }

    /// The files directly in a folder, each with its size and date. Unfinished downloads are left out.
    private static func files(in folder: String) -> [String: String]? {
        let keys: Set<URLResourceKey> = [.isRegularFileKey, .fileSizeKey, .contentModificationDateKey]
        guard let urls = try? FileManager.default.contentsOfDirectory(
            at: URL(fileURLWithPath: folder), includingPropertiesForKeys: Array(keys), options: [.skipsHiddenFiles]) else { return nil }
        var found: [String: String] = [:]
        for url in urls where !["download", "crdownload", "part", "partial", "tmp"].contains(url.pathExtension.lowercased()) {
            guard let v = try? url.resourceValues(forKeys: keys), v.isRegularFile == true, let size = v.fileSize, size > 0 else { continue }
            found[url.path] = "\(size) \(v.contentModificationDate?.timeIntervalSince1970 ?? 0)"
        }
        return found
    }
}

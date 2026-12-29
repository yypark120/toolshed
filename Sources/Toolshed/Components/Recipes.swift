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

    static let exampleNote = "An example: each step feeds the next."

    /// Ships with the app, to show what a recipe is. It can be edited or deleted like any other.
    static var example: Recipe {
        var resize = Step(.resizeImage), convert = Step(.convertImage)
        resize.number = 2000
        convert.choice = "JPEG"
        return Recipe(name: "Example: share photos", steps: [resize, convert, Step(.removeMetadata), Step(.zip)],
                      note: exampleNote)
    }

    struct Step: Codable, Identifiable, Equatable {
        var id = UUID()
        var kind: Kind
        /// The step's one setting, where it has one: a number or a choice (see `Kind`).
        var number: Double
        var choice: String

        init(_ kind: Kind) {
            self.kind = kind
            number = kind.number?.initial ?? 0
            choice = kind.choices.first ?? ""
        }
    }

    /// What a step takes and makes.
    enum FileKind: String {
        case image, pdf, video, audio, archive, any

        func accepts(_ url: URL) -> Bool {
            let type = UTType(filenameExtension: url.pathExtension)
            return switch self {
            case .image: type?.conforms(to: .image) == true
            case .pdf: type?.conforms(to: .pdf) == true
            case .video: type?.conforms(to: .movie) == true
            case .audio: type?.conforms(to: .audio) == true
            case .archive: ZipUnzipTool.isArchive(url)
            case .any: true
            }
        }

        /// “an image”, “a PDF”: for saying why a file was refused.
        var described: String {
            switch self {
            case .image: "an image"
            case .pdf: "a PDF"
            case .video: "a video"
            case .audio: "an audio file"
            case .archive: "an archive"
            case .any: "a file"
            }
        }
    }

    enum Kind: String, Codable, CaseIterable {
        case convertImage, resizeImage, compressImage, removeMetadata, removeBackground, imagesToPDF
        case mergePDFs, makeSearchable, numberPages, compressPDF, splitPDF
        case compressVideo, extractAudio
        case zip, unzip

        var title: String {
            switch self {
            case .convertImage: "Convert Images"
            case .resizeImage: "Resize Images"
            case .compressImage: "Compress Images"
            case .removeMetadata: "Remove Metadata"
            case .removeBackground: "Remove Background"
            case .imagesToPDF: "Images to PDF"
            case .mergePDFs: "Merge PDFs"
            case .makeSearchable: "Make PDF Searchable"
            case .numberPages: "Add Page Numbers"
            case .compressPDF: "Compress PDF"
            case .splitPDF: "Split PDF"
            case .compressVideo: "Compress Video"
            case .extractAudio: "Extract Audio"
            case .zip: "Zip"
            case .unzip: "Unzip"
            }
        }

        var input: FileKind {
            switch self {
            case .convertImage, .resizeImage, .compressImage, .removeMetadata, .removeBackground, .imagesToPDF: .image
            case .mergePDFs, .makeSearchable, .numberPages, .compressPDF, .splitPDF: .pdf
            case .compressVideo, .extractAudio: .video
            case .zip: .any
            case .unzip: .archive
            }
        }

        var output: FileKind {
            switch self {
            case .convertImage, .resizeImage, .compressImage, .removeMetadata, .removeBackground: .image
            case .imagesToPDF, .mergePDFs, .makeSearchable, .numberPages, .compressPDF, .splitPDF: .pdf
            case .compressVideo: .video
            case .extractAudio: .audio
            case .zip: .archive
            case .unzip: .any
            }
        }

        /// Whether it turns all the files into one.
        var combines: Bool { self == .mergePDFs || self == .imagesToPDF || self == .zip }

        var number: (label: String, initial: Double, range: ClosedRange<Double>)? {
            switch self {
            case .resizeImage: ("Longest side, pixels", 2000, 1...30_000)
            case .compressImage: ("Quality, %", 70, 20...95)
            case .splitPDF: ("Pages per file", 1, 1...500)
            case .compressVideo: ("Target size, MB", 25, 1...100_000)
            default: nil
            }
        }

        var choices: [String] {
            switch self {
            case .convertImage: ImageFormat.allCases.map(\.rawValue)
            case .compressPDF: ["Balanced", "Smallest", "Light"]
            default: []
            }
        }
    }

    // MARK: Checking

    /// Why the steps can't run in this order, or nil if they can.
    var problem: String? {
        guard var made = steps.first?.kind.input else { return "Add a step." }
        for step in steps {
            let wants = step.kind.input
            if wants != .any, made != .any, wants != made { return "\(step.kind.title) needs \(wants.described)." }
            made = step.kind.output
        }
        return nil
    }

    /// What can follow the last step.
    var nextKinds: [Kind] {
        guard let made = steps.last?.kind.output else { return Kind.allCases }
        return Kind.allCases.filter { made == .any || $0.input == .any || $0.input == made }
    }

    /// A few likely next steps, given what the recipe makes so far.
    var suggestedKinds: [Kind] {
        let likely: [Kind] = switch steps.last?.kind.output {
        case nil: [.resizeImage, .compressVideo, .mergePDFs]
        case .image: [.resizeImage, .compressImage, .convertImage, .removeMetadata, .zip]
        case .pdf: [.makeSearchable, .numberPages, .compressPDF, .zip]
        case .video: [.compressVideo, .extractAudio, .zip]
        case .audio, .archive: [.zip]
        case .any: [.resizeImage, .mergePDFs, .zip]
        }
        let used = Set(steps.map(\.kind)), fits = Set(nextKinds)
        return Array(likely.filter { !used.contains($0) && fits.contains($0) }.prefix(3))
    }

    var summary: String { steps.map(\.kind.title).joined(separator: " → ") }
    var input: FileKind { steps.first?.kind.input ?? .any }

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
        let fit = inputs.filter { input.accepts($0) }
        outcome.failures = inputs.filter { !input.accepts($0) }.map { "\($0.lastPathComponent): not \(input.described)" }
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

extension Recipe.Step {
    /// The setting, kept inside what the tool allows.
    private var value: Double {
        guard let range = kind.number?.range else { return number }
        return min(range.upperBound, max(range.lowerBound, number))
    }

    fileprivate func process(_ url: URL) async throws -> URL {
        let value = value, choice = choice
        switch kind {
        case .convertImage:
            let format = ImageFormat(rawValue: choice) ?? .jpeg
            return try await offMain { try ConvertImagesTool.convert(url, to: format, quality: 0.85, keepMetadata: true) }
        case .resizeImage:
            return try await offMain { try ResizeImagesTool.resize(url, mode: .longest, pixels: Int(value), percent: 100) }
        case .compressImage:
            return try await offMain { try CompressImagesTool.compress(url, quality: value / 100, format: .jpeg, maxSide: nil) }
        case .removeMetadata: return try await offMain { try RemoveMetadataTool.clean(url) }
        case .removeBackground: return try await offMain { try RemoveBackgroundTool.cutOut(url) }
        case .makeSearchable: return try await offMain { try OCRPDFTool.makeSearchable(url) }
        case .numberPages: return try await offMain { try PageNumbersTool.apply(url, spec: .init()) }
        case .compressPDF:
            let level: CompressPDFTool.Level = choice == "Smallest" ? .strong : choice == "Light" ? .light : .balanced
            return try await CompressPDFTool.compress(url, level: level)
        case .splitPDF: return try await offMain { try SplitPDFTool.split(url, every: Int(value)) }
        case .compressVideo:
            return try await CompressVideoTool.compress(url, mode: .size, targetMB: value, quality: .medium, hevc: false)
        case .extractAudio: return try await ExtractAudioTool.extract(url)
        case .unzip: return try await ZipUnzipTool.extract(url)
        case .imagesToPDF, .mergePDFs, .zip: return try await combine([url])
        }
    }

    fileprivate func combine(_ urls: [URL]) async throws -> URL {
        switch kind {
        case .imagesToPDF: try await offMain { try ImagesToPDFTool.make(urls) }
        case .mergePDFs: try await offMain { try MergePDFsTool.merge(urls) }
        case .zip: try await ZipUnzipTool.zip(urls)
        default: try await process(urls[0])
        }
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
        // Earlier builds of the example wrote a long description and a format that doesn't exist.
        for i in recipes.indices {
            if recipes[i].note?.hasPrefix("Drop photos on this card") == true { recipes[i].note = Recipe.exampleNote }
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
            let fresh = found.filter { !watch.seen.contains($0.key) && recipe.input.accepts(URL(fileURLWithPath: $0.key)) }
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

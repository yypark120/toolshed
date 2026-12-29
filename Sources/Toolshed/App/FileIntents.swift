import AppIntents
import UniformTypeIdentifiers

// Shortcuts actions that take files and give files back, so they chain. They call the same functions as
// the tool pages, the MCP server and the CLI, and only ever write new files. The generated "Open …"
// intents (ToolIntents.generated.swift) are the ones that just show a tool.

/// Where an action works on its files.
private struct Workspace {
    /// Set when results may stay next to the originals; otherwise everything happens in `scratch`.
    let saveBeside: Bool
    let scratch = FileManager.default.temporaryDirectory
        .appendingPathComponent("toolshed-intents/\(UUID().uuidString)", isDirectory: true)

    /// A file on disk for `file`: the original itself when it's one of the person's own files and results
    /// should sit beside it, else a copy in `scratch`.
    func local(_ file: IntentFile) throws -> URL {
        if saveBeside, let url = file.fileURL, Self.isUsersOwn(url) { return url }
        try FileManager.default.createDirectory(at: scratch, withIntermediateDirectories: true)
        var name = (file.filename as NSString).lastPathComponent
        if (name as NSString).pathExtension.isEmpty, let ext = file.type?.preferredFilenameExtension { name += "." + ext }
        let copy = OutputPath.unique(scratch.appendingPathComponent(name))
        if let url = file.fileURL, FileManager.default.fileExists(atPath: url.path) {
            try FileManager.default.copyItem(at: url, to: copy)
        } else {
            try file.data.write(to: copy)
        }
        return copy
    }

    /// Not a temporary or app-private copy that Shortcuts made: writing beside those would hide the result.
    private static func isUsersOwn(_ url: URL) -> Bool {
        let path = url.resolvingSymlinksInPath().path
        let library = FileManager.default.homeDirectoryForCurrentUser.path + "/Library/"
        // iCloud Drive, Dropbox, Google Drive and OneDrive live in the Library but hold the person's files.
        let cloud = ["Mobile Documents/", "CloudStorage/"].contains { path.hasPrefix(library + $0) }
        let hidden = ["/private/var/", "/var/", "/private/tmp/toolshed-intents/"] + (cloud ? [] : [library])
        return FileManager.default.isReadableFile(atPath: path)
            && FileManager.default.isWritableFile(atPath: url.deletingLastPathComponent().path)
            && !hidden.contains { path.hasPrefix($0) }
    }

    /// The made files as action results; a folder (split, unzip) gives back the files inside it.
    func results(_ outputs: [URL]) -> [IntentFile] {
        // ⌘Z takes back what was saved beside the originals, as after a run in the app.
        let kept = outputs.filter { !$0.path.hasPrefix(scratch.path) }
        if !kept.isEmpty { Task { @MainActor in SaveUndo.shared.record(kept) } }
        return outputs.flatMap { out -> [URL] in
            var isFolder: ObjCBool = false
            FileManager.default.fileExists(atPath: out.path, isDirectory: &isFolder)
            guard isFolder.boolValue else { return [out] }
            let inside = FileManager.default.enumerator(at: out, includingPropertiesForKeys: [.isRegularFileKey],
                                                        options: [.skipsHiddenFiles])
            return (inside?.allObjects as? [URL] ?? [])
                .filter { (try? $0.resourceValues(forKeys: [.isRegularFileKey]).isRegularFile) == true }
                .sorted { $0.path.localizedStandardCompare($1.path) == .orderedAscending }
        }
        .map { IntentFile(fileURL: $0, filename: $0.lastPathComponent, type: UTType(filenameExtension: $0.pathExtension)) }
    }

    /// Runs `work` on each file.
    func each(_ files: [IntentFile], only type: UTType? = nil,
              _ work: (URL) async throws -> URL) async throws -> [IntentFile] {
        var outputs: [URL] = []
        for file in files {
            let url = try local(file)
            if let type, UTType(filenameExtension: url.pathExtension)?.conforms(to: type) != true {
                throw ToolError("\(url.lastPathComponent) isn't an image.")
            }
            outputs.append(try await work(url))
        }
        return results(outputs)
    }
}

/// Errors from the tools, worded as they are elsewhere (Shortcuts otherwise shows a generic failure).
extension ToolError: CustomLocalizedStringResourceConvertible {
    var localizedStringResource: LocalizedStringResource { "\(errorDescription ?? "Something went wrong.")" }
}

enum ImageFormatChoice: String, AppEnum {
    case jpeg, png, heic, tiff
    static let typeDisplayRepresentation: TypeDisplayRepresentation = "Image Format"
    static let caseDisplayRepresentations: [ImageFormatChoice: DisplayRepresentation] =
        [.jpeg: "JPEG", .png: "PNG", .heic: "HEIC", .tiff: "TIFF"]
    var format: ImageFormat { switch self { case .jpeg: .jpeg; case .png: .png; case .heic: .heic; case .tiff: .tiff } }
}

enum PDFSizeChoice: String, AppEnum {
    case smallest, balanced, light
    static let typeDisplayRepresentation: TypeDisplayRepresentation = "PDF Compression"
    static let caseDisplayRepresentations: [PDFSizeChoice: DisplayRepresentation] =
        [.smallest: "Smallest", .balanced: "Balanced", .light: "Light"]
    var level: CompressPDFTool.Level { switch self { case .smallest: .strong; case .balanced: .balanced; case .light: .light } }
}

struct CompressImageFilesIntent: AppIntent {
    static let title: LocalizedStringResource = "Compress Images"
    static let description = IntentDescription("Makes smaller JPEG copies of images and returns them.", categoryName: "Images")
    @Parameter(title: "Images", supportedContentTypes: [.image], inputConnectionBehavior: .connectToPreviousIntentResult)
    var files: [IntentFile]
    @Parameter(title: "Quality (%)", default: 70, inclusiveRange: (20, 95)) var quality: Int
    @Parameter(title: "Longest Side Limit (pixels)") var maxSide: Int?
    @Parameter(title: "Save Next to Originals", description: "Off: results are only passed to the next action.", default: true) var saveBeside: Bool
    static var parameterSummary: some ParameterSummary {
        Summary("Compress \(\.$files)") { \.$quality; \.$maxSide; \.$saveBeside }
    }
    func perform() async throws -> some IntentResult & ReturnsValue<[IntentFile]> {
        let quality = Double(quality) / 100, side = maxSide.map { min(30_000, max(1, $0)) }
        return .result(value: try await Workspace(saveBeside: saveBeside).each(files, only: .image) { url in
            try await offMain { try CompressImagesTool.compress(url, quality: quality, format: .jpeg, maxSide: side) }
        })
    }
}

struct ConvertImageFilesIntent: AppIntent {
    static let title: LocalizedStringResource = "Convert Images"
    static let description = IntentDescription("Converts images to another format and returns them.", categoryName: "Images")
    @Parameter(title: "Images", supportedContentTypes: [.image], inputConnectionBehavior: .connectToPreviousIntentResult)
    var files: [IntentFile]
    @Parameter(title: "Format", default: .jpeg) var format: ImageFormatChoice
    @Parameter(title: "Save Next to Originals", description: "Off: results are only passed to the next action.", default: true) var saveBeside: Bool
    static var parameterSummary: some ParameterSummary {
        Summary("Convert \(\.$files) to \(\.$format)") { \.$saveBeside }
    }
    func perform() async throws -> some IntentResult & ReturnsValue<[IntentFile]> {
        let format = format.format
        return .result(value: try await Workspace(saveBeside: saveBeside).each(files, only: .image) { url in
            try await offMain { try ConvertImagesTool.convert(url, to: format, quality: 0.85, keepMetadata: true) }
        })
    }
}

struct ResizeImageFilesIntent: AppIntent {
    static let title: LocalizedStringResource = "Resize Images"
    static let description = IntentDescription("Resizes images so the longest side is the given length.", categoryName: "Images")
    @Parameter(title: "Images", supportedContentTypes: [.image], inputConnectionBehavior: .connectToPreviousIntentResult)
    var files: [IntentFile]
    @Parameter(title: "Longest Side (pixels)", default: 1920, inclusiveRange: (1, 30000)) var longestSide: Int
    @Parameter(title: "Save Next to Originals", description: "Off: results are only passed to the next action.", default: true) var saveBeside: Bool
    static var parameterSummary: some ParameterSummary {
        Summary("Resize \(\.$files) to \(\.$longestSide) pixels") { \.$saveBeside }
    }
    func perform() async throws -> some IntentResult & ReturnsValue<[IntentFile]> {
        let side = longestSide
        return .result(value: try await Workspace(saveBeside: saveBeside).each(files, only: .image) { url in
            try await offMain { try ResizeImagesTool.resize(url, mode: .longest, pixels: side, percent: 100) }
        })
    }
}

struct RemoveImageMetadataIntent: AppIntent {
    static let title: LocalizedStringResource = "Remove Metadata"
    static let description = IntentDescription("Returns copies of images without location, camera or date metadata.", categoryName: "Images")
    @Parameter(title: "Images", supportedContentTypes: [.image], inputConnectionBehavior: .connectToPreviousIntentResult)
    var files: [IntentFile]
    @Parameter(title: "Save Next to Originals", description: "Off: results are only passed to the next action.", default: true) var saveBeside: Bool
    static var parameterSummary: some ParameterSummary {
        Summary("Remove metadata from \(\.$files)") { \.$saveBeside }
    }
    func perform() async throws -> some IntentResult & ReturnsValue<[IntentFile]> {
        .result(value: try await Workspace(saveBeside: saveBeside).each(files, only: .image) { url in
            try await offMain { try RemoveMetadataTool.clean(url) }
        })
    }
}

struct RemoveImageBackgroundIntent: AppIntent {
    static let title: LocalizedStringResource = "Remove Background"
    static let description = IntentDescription("Cuts the subject out of photos, as transparent PNGs.", categoryName: "Images")
    @Parameter(title: "Images", supportedContentTypes: [.image], inputConnectionBehavior: .connectToPreviousIntentResult)
    var files: [IntentFile]
    @Parameter(title: "Save Next to Originals", description: "Off: results are only passed to the next action.", default: true) var saveBeside: Bool
    static var parameterSummary: some ParameterSummary {
        Summary("Remove the background from \(\.$files)") { \.$saveBeside }
    }
    func perform() async throws -> some IntentResult & ReturnsValue<[IntentFile]> {
        .result(value: try await Workspace(saveBeside: saveBeside).each(files, only: .image) { url in
            try await offMain { try RemoveBackgroundTool.cutOut(url) }
        })
    }
}

struct MergePDFFilesIntent: AppIntent {
    static let title: LocalizedStringResource = "Merge PDFs"
    static let description = IntentDescription("Merges PDFs into one, in the order given.", categoryName: "Docs")
    @Parameter(title: "PDFs", supportedContentTypes: [.pdf], inputConnectionBehavior: .connectToPreviousIntentResult)
    var files: [IntentFile]
    @Parameter(title: "Save Next to Originals", description: "Off: results are only passed to the next action.", default: true) var saveBeside: Bool
    static var parameterSummary: some ParameterSummary { Summary("Merge \(\.$files)") { \.$saveBeside } }
    func perform() async throws -> some IntentResult & ReturnsValue<IntentFile> {
        let work = Workspace(saveBeside: saveBeside)
        let urls = try files.map { try work.local($0) }
        guard !urls.isEmpty else { throw ToolError("No PDFs to merge.") }
        let merged = try await offMain { try MergePDFsTool.merge(urls) }
        return .result(value: work.results([merged])[0])
    }
}

struct SplitPDFFilesIntent: AppIntent {
    static let title: LocalizedStringResource = "Split PDF"
    static let description = IntentDescription("Splits PDFs into files of a set number of pages.", categoryName: "Docs")
    @Parameter(title: "PDFs", supportedContentTypes: [.pdf], inputConnectionBehavior: .connectToPreviousIntentResult)
    var files: [IntentFile]
    @Parameter(title: "Pages per File", default: 1, inclusiveRange: (1, 500)) var every: Int
    @Parameter(title: "Save Next to Originals", description: "Off: results are only passed to the next action.", default: true) var saveBeside: Bool
    static var parameterSummary: some ParameterSummary {
        Summary("Split \(\.$files) every \(\.$every) pages") { \.$saveBeside }
    }
    func perform() async throws -> some IntentResult & ReturnsValue<[IntentFile]> {
        let every = every
        return .result(value: try await Workspace(saveBeside: saveBeside).each(files) { url in
            try await offMain { try SplitPDFTool.split(url, every: every) }
        })
    }
}

struct ExtractPDFPagesIntent: AppIntent {
    static let title: LocalizedStringResource = "Extract Pages"
    static let description = IntentDescription("Returns a copy of a PDF with only the chosen pages.", categoryName: "Docs")
    @Parameter(title: "PDFs", supportedContentTypes: [.pdf], inputConnectionBehavior: .connectToPreviousIntentResult)
    var files: [IntentFile]
    @Parameter(title: "Pages", description: "For example 1-3, 5") var pages: String
    @Parameter(title: "Save Next to Originals", description: "Off: results are only passed to the next action.", default: true) var saveBeside: Bool
    static var parameterSummary: some ParameterSummary {
        Summary("Extract pages \(\.$pages) from \(\.$files)") { \.$saveBeside }
    }
    func perform() async throws -> some IntentResult & ReturnsValue<[IntentFile]> {
        let pages = pages
        return .result(value: try await Workspace(saveBeside: saveBeside).each(files) { url in
            try await offMain { try PageRangeTool.pages(url, ranges: pages, mode: .extract) }
        })
    }
}

struct CompressPDFFilesIntent: AppIntent {
    static let title: LocalizedStringResource = "Compress PDF"
    static let description = IntentDescription("Makes smaller copies of PDFs. Needs Ghostscript.", categoryName: "Docs")
    @Parameter(title: "PDFs", supportedContentTypes: [.pdf], inputConnectionBehavior: .connectToPreviousIntentResult)
    var files: [IntentFile]
    @Parameter(title: "Compression", default: .balanced) var level: PDFSizeChoice
    @Parameter(title: "Save Next to Originals", description: "Off: results are only passed to the next action.", default: true) var saveBeside: Bool
    static var parameterSummary: some ParameterSummary { Summary("Compress \(\.$files)") { \.$level; \.$saveBeside } }
    func perform() async throws -> some IntentResult & ReturnsValue<[IntentFile]> {
        let level = level.level
        return .result(value: try await Workspace(saveBeside: saveBeside).each(files) { url in
            try await CompressPDFTool.compress(url, level: level)
        })
    }
}

struct MakePDFSearchableIntent: AppIntent {
    static let title: LocalizedStringResource = "Make PDF Searchable"
    static let description = IntentDescription("Adds a text layer to scanned PDFs (OCR).", categoryName: "Docs")
    @Parameter(title: "PDFs", supportedContentTypes: [.pdf], inputConnectionBehavior: .connectToPreviousIntentResult)
    var files: [IntentFile]
    @Parameter(title: "Save Next to Originals", description: "Off: results are only passed to the next action.", default: true) var saveBeside: Bool
    static var parameterSummary: some ParameterSummary { Summary("Make \(\.$files) searchable") { \.$saveBeside } }
    func perform() async throws -> some IntentResult & ReturnsValue<[IntentFile]> {
        .result(value: try await Workspace(saveBeside: saveBeside).each(files) { url in
            try await offMain { try OCRPDFTool.makeSearchable(url) }
        })
    }
}

struct CompressVideoFilesIntent: AppIntent {
    static let title: LocalizedStringResource = "Compress Video"
    static let description = IntentDescription("Compresses videos to about a target size, as MP4. Needs FFmpeg.", categoryName: "Video")
    @Parameter(title: "Videos", supportedContentTypes: [.movie], inputConnectionBehavior: .connectToPreviousIntentResult)
    var files: [IntentFile]
    @Parameter(title: "Target Size (MB)", default: 25, inclusiveRange: (1, 100000)) var targetMB: Int
    @Parameter(title: "Save Next to Originals", description: "Off: results are only passed to the next action.", default: true) var saveBeside: Bool
    static var parameterSummary: some ParameterSummary {
        Summary("Compress \(\.$files) to \(\.$targetMB) MB") { \.$saveBeside }
    }
    func perform() async throws -> some IntentResult & ReturnsValue<[IntentFile]> {
        let target = Double(targetMB)
        return .result(value: try await Workspace(saveBeside: saveBeside).each(files) { url in
            try await CompressVideoTool.compress(url, mode: .size, targetMB: target, quality: .medium, hevc: false)
        })
    }
}

struct ExtractAudioFilesIntent: AppIntent {
    static let title: LocalizedStringResource = "Extract Audio"
    static let description = IntentDescription("Returns a video's soundtrack as M4A.", categoryName: "Audio")
    @Parameter(title: "Videos", supportedContentTypes: [.movie], inputConnectionBehavior: .connectToPreviousIntentResult)
    var files: [IntentFile]
    @Parameter(title: "Save Next to Originals", description: "Off: results are only passed to the next action.", default: true) var saveBeside: Bool
    static var parameterSummary: some ParameterSummary { Summary("Extract audio from \(\.$files)") { \.$saveBeside } }
    func perform() async throws -> some IntentResult & ReturnsValue<[IntentFile]> {
        .result(value: try await Workspace(saveBeside: saveBeside).each(files) { url in
            try await ExtractAudioTool.extract(url)
        })
    }
}

struct ZipFilesIntent: AppIntent {
    static let title: LocalizedStringResource = "Zip Files"
    static let description = IntentDescription("Zips files into one archive.", categoryName: "Files")
    @Parameter(title: "Files", supportedContentTypes: [.item], inputConnectionBehavior: .connectToPreviousIntentResult)
    var files: [IntentFile]
    @Parameter(title: "Save Next to Originals", description: "Off: results are only passed to the next action.", default: true) var saveBeside: Bool
    static var parameterSummary: some ParameterSummary { Summary("Zip \(\.$files)") { \.$saveBeside } }
    func perform() async throws -> some IntentResult & ReturnsValue<IntentFile> {
        let work = Workspace(saveBeside: saveBeside)
        let urls = try files.map { try work.local($0) }
        guard !urls.isEmpty else { throw ToolError("No files to zip.") }
        let archive = try await ZipUnzipTool.zip(urls)
        return .result(value: work.results([archive])[0])
    }
}

struct UnzipFilesIntent: AppIntent {
    static let title: LocalizedStringResource = "Unzip Archives"
    static let description = IntentDescription("Extracts zip, rar, 7z, tar.gz and other archives.", categoryName: "Files")
    @Parameter(title: "Archives", supportedContentTypes: [.archive], inputConnectionBehavior: .connectToPreviousIntentResult)
    var files: [IntentFile]
    @Parameter(title: "Save Next to Originals", description: "Off: results are only passed to the next action.", default: true) var saveBeside: Bool
    static var parameterSummary: some ParameterSummary { Summary("Unzip \(\.$files)") { \.$saveBeside } }
    func perform() async throws -> some IntentResult & ReturnsValue<[IntentFile]> {
        .result(value: try await Workspace(saveBeside: saveBeside).each(files) { url in
            try await ZipUnzipTool.extract(url)
        })
    }
}

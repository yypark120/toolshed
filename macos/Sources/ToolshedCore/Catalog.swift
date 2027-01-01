import Foundation
import UniformTypeIdentifiers

public enum ToolCategory: String, CaseIterable, Codable, Identifiable, Hashable, Sendable {
    case video, audio, images, docs, text, files, mac, developer

    public var id: String { rawValue }

    public var title: String {
        switch self {
        case .video: "Video"
        case .audio: "Audio"
        case .images: "Images"
        case .docs: "Docs"
        case .text: "Text & Speech"
        case .files: "Files"
        case .mac: "Mac"
        case .developer: "Developer"
        }
    }

    public var symbol: String {
        switch self {
        case .video: "film"
        case .audio: "waveform"
        case .images: "photo"
        case .docs: "doc.text"
        case .text: "text.bubble"
        case .files: "folder"
        case .mac: "macbook"
        case .developer: "chevron.left.forwardslash.chevron.right"
        }
    }
}

/// One tool's metadata. The same record drives the sidebar, the grid, and the search engine.
public struct Tool: Identifiable, Hashable, Sendable {
    public let id: String
    public let name: String
    public let symbol: String
    public let summary: String
    public let category: ToolCategory
    /// Uniform Type Identifiers this tool accepts as input ("public.movie", "com.adobe.pdf"…).
    public let accepts: [String]
    public let keywords: [String]
    public let objects: [String]
    public let excludes: [String]
    public let phrases: [String]
}

extension Tool {
    /// Something that isn't in the catalog but is listed and pinned like a tool (a recipe).
    public init(id: String, name: String, symbol: String, summary: String, category: ToolCategory) {
        self.init(id: id, name: name, symbol: symbol, summary: summary, category: category,
                  accepts: [], keywords: [], objects: [], excludes: [], phrases: [])
    }
}

public struct Synonyms: Codable, Sendable {
    public var multiword: [String: String]
    public var words: [String: String]
}

public struct Catalog: Sendable {
    public let tools: [Tool]
    public let synonyms: Synonyms

    public init(tools: [Tool], synonyms: Synonyms) {
        self.tools = tools
        self.synonyms = synonyms
    }

    public func tools(in category: ToolCategory) -> [Tool] {
        tools.filter { $0.category == category }
    }

    public func tool(id: String) -> Tool? { tools.first { $0.id == id } }

    /// Tools that take every one of these file types by a specific type. "Any file" tools (Zip,
    /// Hash) are left out, so a "Send To" menu stays about the file itself.
    public func tools(accepting types: [UTType]) -> [Tool] {
        guard !types.isEmpty else { return [] }
        let generic: Set<String> = ["public.item", "public.data", "public.content"]
        // A batch passes one type per file; check each distinct type once.
        let types = Set(types)
        return tools.filter { tool in
            let accepts = tool.accepts.filter { !generic.contains($0) }.compactMap { UTType($0) }
            return !accepts.isEmpty && types.allSatisfy { t in accepts.contains { t.conforms(to: $0) } }
        }
    }

    // MARK: Loading

    private struct CategoryFile: Decodable {
        struct Entry: Decodable {
            let id, name, symbol, summary: String
            let accepts, keywords, objects, excludes, phrases: [String]
        }
        let category: ToolCategory
        let tools: [Entry]
    }

    /// Loads every `<category>.json` plus `synonyms.json` from a directory.
    public static func load(from directory: URL) throws -> Catalog {
        let decoder = JSONDecoder()
        var tools: [Tool] = []
        for category in ToolCategory.allCases {
            let url = directory.appendingPathComponent("\(category.rawValue).json")
            let file = try decoder.decode(CategoryFile.self, from: Data(contentsOf: url))
            tools += file.tools.map {
                Tool(id: $0.id, name: $0.name, symbol: $0.symbol, summary: $0.summary,
                     category: file.category, accepts: $0.accepts, keywords: $0.keywords,
                     objects: $0.objects, excludes: $0.excludes, phrases: $0.phrases)
            }
        }
        let synURL = directory.appendingPathComponent("synonyms.json")
        let synonyms = try decoder.decode(Synonyms.self, from: Data(contentsOf: synURL))
        return Catalog(tools: tools, synonyms: synonyms)
    }

    /// Inside the .app: Contents/Resources/Catalog. During `swift run`: the repo's Catalog folder.
    public static func defaultDirectory() -> URL {
        if let res = Bundle.main.resourceURL?.appendingPathComponent("Catalog"),
           FileManager.default.fileExists(atPath: res.path) {
            return res
        }
        return URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent()   // ToolshedCore
            .deletingLastPathComponent()   // Sources
            .deletingLastPathComponent()   // macos
            .deletingLastPathComponent()   // repo root
            .appendingPathComponent("Catalog")
    }
}

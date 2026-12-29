import AppKit
import UniformTypeIdentifiers
import ToolshedCore

/// `Toolshed --mcp`: a Model Context Protocol server over stdin/stdout, so an AI agent can run Toolshed's
/// tools on this Mac. The file tools only write new files next to the originals: nothing is overwritten
/// or deleted. Only JSON-RPC messages may go to stdout.
@MainActor
enum MCPServer {
    /// One thing Toolshed can do without its window. The MCP server and the CLI (CLI.swift) both run these.
    struct Action {
        let name: String
        let description: String
        var properties: [String: Any] = [:]
        var required: [String] = []
        let run: @MainActor (Arguments) async throws -> [Line]
    }

    /// One line of an action's report. `failed` marks a file it couldn't do.
    /// Turned off in Setup. The server still connects, and says why it won't run anything.
    static let offKey = "mcpOff"

    struct Line {
        let text: String
        var failed = false
    }

    static func run() -> Never {
        let (lines, feed) = AsyncStream.makeStream(of: String.self)
        // `readLine` blocks, so it gets its own thread.
        Thread.detachNewThread {
            while let line = readLine() { feed.yield(line) }
            feed.finish()
        }
        Task { @MainActor in
            // Tools run one at a time, in order. Everything else is answered at once, so a ping or a
            // cancel doesn't wait behind a long job.
            var jobs: [String: Task<Void, Never>] = [:]
            var last: Task<Void, Never>?
            for await line in lines {
                let message = (try? JSONSerialization.jsonObject(with: Data(line.utf8))) as? [String: Any]
                let params = message?["params"] as? [String: Any]
                switch message?["method"] as? String {
                case "notifications/cancelled":
                    if let id = params?["requestId"] { jobs["\(id)"]?.cancel() }
                case "tools/call":
                    let previous = last
                    let job = Task { @MainActor in
                        await previous?.value
                        if !Task.isCancelled { await handle(line) }
                    }
                    last = job
                    if let id = message?["id"] { jobs["\(id)"] = job }
                default:
                    await handle(line)
                }
            }
            await last?.value
            exit(0)
        }
        RunLoop.main.run()
        exit(0)
    }

    // MARK: Protocol

    private static func handle(_ line: String) async {
        guard let message = try? JSONSerialization.jsonObject(with: Data(line.utf8)) as? [String: Any],
              let method = message["method"] as? String,
              let id = message["id"] else { return } // notifications need no reply
        let params = message["params"] as? [String: Any] ?? [:]
        switch method {
        case "initialize":
            reply(id, ["protocolVersion": params["protocolVersion"] as? String ?? "2025-06-18",
                       "capabilities": ["tools": [String: Any]()],
                       "serverInfo": ["name": "toolshed",
                                      "version": Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String ?? "0"]])
        case "ping":
            reply(id, [:])
        case "tools/list":
            reply(id, ["tools": actions.map { action in
                ["name": action.name, "description": action.description,
                 "inputSchema": ["type": "object", "properties": action.properties, "required": action.required]] as [String: Any]
            }])
        case "tools/call":
            guard let action = actions.first(where: { $0.name == params["name"] as? String }) else {
                return send(["jsonrpc": "2.0", "id": id, "error": ["code": -32602, "message": "Unknown tool"]])
            }
            if UserDefaults.standard.bool(forKey: offKey) {
                return reply(id, ["content": [["type": "text", "text": "AI agent access is turned off. Turn it on in Toolshed under Setup."]],
                                  "isError": true])
            }
            do {
                let lines = try await action.run(Arguments(raw: params["arguments"] as? [String: Any] ?? [:]))
                var result: [String: Any] = ["content": [["type": "text", "text": lines.map(\.text).joined(separator: "\n")]]]
                if lines.contains(where: \.failed) { result["isError"] = true } // any file, like the CLI's exit status
                if !Task.isCancelled { reply(id, result) } // a cancelled request gets no answer
            } catch {
                if !Task.isCancelled { reply(id, ["content": [["type": "text", "text": error.localizedDescription]], "isError": true]) }
            }
        default:
            send(["jsonrpc": "2.0", "id": id, "error": ["code": -32601, "message": "Method not found"]])
        }
    }

    private static func reply(_ id: Any, _ result: [String: Any]) {
        send(["jsonrpc": "2.0", "id": id, "result": result])
    }

    private static func send(_ message: [String: Any]) {
        guard var data = try? JSONSerialization.data(withJSONObject: message) else { return }
        data.append(0x0A)
        try? FileHandle.standardOutput.write(contentsOf: data)
    }

    // MARK: Arguments

    struct Arguments {
        let raw: [String: Any]

        func string(_ key: String) -> String? { raw[key] as? String }
        func number(_ key: String) -> Double? { (raw[key] as? NSNumber)?.doubleValue }

        func required(_ key: String) throws -> String {
            guard let value = string(key), !value.isEmpty else { throw ToolError("Missing “\(key)”.") }
            return value
        }

        /// The files in `paths`, all of which must exist.
        func files() throws -> [URL] {
            guard let paths = raw["paths"] as? [String], !paths.isEmpty else { throw ToolError("Missing “paths”.") }
            return try paths.map { path in
                let full = (path as NSString).expandingTildeInPath
                guard full.hasPrefix("/"), FileManager.default.fileExists(atPath: full) else {
                    throw ToolError("No file at “\(path)”." + (full.hasPrefix("/") ? "" : " Use an absolute path."))
                }
                return URL(fileURLWithPath: full)
            }
        }
    }

    /// Runs one operation per file and reports each. `type` limits the files to what the app's own
    /// drop area takes (ImageIO would turn a PDF into a 1×1 picture).
    private static func each(_ args: Arguments, only type: UTType? = nil,
                             _ work: (URL) async throws -> URL) async throws -> [Line] {
        var lines: [Line] = []
        for url in try args.files() {
            try Task.checkCancellation()
            do {
                if let type, UTType(filenameExtension: url.pathExtension)?.conforms(to: type) != true {
                    throw ToolError("Not an image file.")
                }
                lines.append(saved(try await work(url)))
            } catch { lines.append(Line(text: "\(url.path): \(error.localizedDescription)", failed: true)) }
        }
        return lines
    }

    private static func saved(_ out: URL) -> Line {
        Line(text: out.hasDirectoryPath ? "Saved \(out.path)" : "Saved \(out.path) (\(FileSize.string(out)))")
    }

    // MARK: Tools

    private static let paths: [String: Any] = ["type": "array", "items": ["type": "string"], "description": "Absolute file paths"]
    private static func text(_ description: String, _ choices: [String]? = nil) -> [String: Any] {
        var schema: [String: Any] = ["type": "string", "description": description]
        if let choices { schema["enum"] = choices }
        return schema
    }
    private static func number(_ description: String) -> [String: Any] { ["type": "number", "description": description] }

    static let actions: [Action] = [
        Action(name: "search_tools", description: "Find Toolshed tools for a task described in plain words. Use open_tool for ones that have no direct action here.",
               properties: ["query": text("e.g. “blur faces in a photo”")], required: ["query"]) { args in
            let catalog = try Catalog.load(from: Catalog.defaultDirectory())
            let found = IntentSearch(catalog: catalog).search(try args.required("query"))
            return found.isEmpty ? [Line(text: "No matching tool.")]
                : found.map { Line(text: "\($0.tool.id): \($0.tool.name). \($0.tool.summary)") }
        },
        Action(name: "open_tool", description: "Open a tool in the Toolshed app for the person to use.",
               properties: ["id": text("Tool id from search_tools")], required: ["id"]) { args in
            let id = try args.required("id")
            let catalog = try Catalog.load(from: Catalog.defaultDirectory())
            guard let tool = catalog.tool(id: id), let link = URL(string: "toolshed://tool/\(tool.id)"),
                  NSWorkspace.shared.open(link) else { throw ToolError("Couldn't open “\(id)”.") }
            return [Line(text: "Opened \(tool.name).")]
        },
        Action(name: "convert_image", description: "Convert images to JPEG, PNG, HEIC or TIFF.",
               properties: ["paths": paths, "format": text("Output format", ["jpeg", "png", "heic", "tiff"])],
               required: ["paths", "format"]) { args in
            let name = try args.required("format")
            guard let format = ImageFormat.allCases.first(where: { $0.rawValue.lowercased() == name.lowercased() }) else {
                throw ToolError("Format must be jpeg, png, heic or tiff.")
            }
            return try await each(args, only: .image) { url in
                try await offMain { try ConvertImagesTool.convert(url, to: format, quality: 0.85, keepMetadata: true) }
            }
        },
        Action(name: "compress_image", description: "Make smaller JPEG copies of images.",
               properties: ["paths": paths, "quality": number("0.2 to 0.95, default 0.7"),
                            "max_side": number("Optional limit on the longest side, in pixels")],
               required: ["paths"]) { args in
            let quality = min(0.95, max(0.2, args.number("quality") ?? 0.7))
            let maxSide = args.number("max_side").map { Int(min(30_000, max(1, $0))) }
            return try await each(args, only: .image) { url in
                try await offMain { try CompressImagesTool.compress(url, quality: quality, format: .jpeg, maxSide: maxSide) }
            }
        },
        Action(name: "resize_image", description: "Resize images so the longest side is the given length, keeping the aspect ratio.",
               properties: ["paths": paths, "longest_side": number("Pixels, 1 to 30000")],
               required: ["paths", "longest_side"]) { args in
            guard let side = args.number("longest_side"), (1...30_000).contains(side) else {
                throw ToolError("longest_side must be between 1 and 30000.")
            }
            return try await each(args, only: .image) { url in
                try await offMain { try ResizeImagesTool.resize(url, mode: .longest, pixels: Int(side), percent: 100) }
            }
        },
        Action(name: "remove_image_metadata", description: "Save copies of images without location, camera or date metadata.",
               properties: ["paths": paths], required: ["paths"]) { args in
            try await each(args, only: .image) { url in try await offMain { try RemoveMetadataTool.clean(url) } }
        },
        Action(name: "remove_background", description: "Cut the subject out of photos, saved as transparent PNG.",
               properties: ["paths": paths], required: ["paths"]) { args in
            try await each(args, only: .image) { url in try await offMain { try RemoveBackgroundTool.cutOut(url) } }
        },
        Action(name: "merge_pdfs", description: "Merge PDFs into one, in the order given.",
               properties: ["paths": paths], required: ["paths"]) { args in
            let urls = try args.files()
            return [saved(try await offMain { try MergePDFsTool.merge(urls) })]
        },
        Action(name: "split_pdf", description: "Split each PDF into files of a set number of pages, in a new folder.",
               properties: ["paths": paths, "every": number("Pages per file, default 1")], required: ["paths"]) { args in
            let every = Int(min(500, max(1, args.number("every") ?? 1)))
            return try await each(args) { url in try await offMain { try SplitPDFTool.split(url, every: every) } }
        },
        Action(name: "extract_pdf_pages", description: "Save a copy of a PDF with only the chosen pages.",
               properties: ["paths": paths, "pages": text("e.g. “1-3, 5”")], required: ["paths", "pages"]) { args in
            let ranges = try args.required("pages")
            return try await each(args) { url in try await offMain { try PageRangeTool.pages(url, ranges: ranges, mode: .extract) } }
        },
        Action(name: "compress_pdf", description: "Make smaller copies of PDFs. Needs Ghostscript.",
               properties: ["paths": paths, "level": text("Default balanced", ["smallest", "balanced", "light"])],
               required: ["paths"]) { args in
            let level: CompressPDFTool.Level = switch args.string("level") {
            case "smallest": .strong
            case "light": .light
            default: .balanced
            }
            return try await each(args) { url in try await CompressPDFTool.compress(url, level: level) }
        },
        Action(name: "make_pdf_searchable", description: "Add a text layer to scanned PDFs (OCR).",
               properties: ["paths": paths], required: ["paths"]) { args in
            try await each(args) { url in try await offMain { try OCRPDFTool.makeSearchable(url) } }
        },
        Action(name: "compress_video", description: "Compress videos to about a target size, as MP4. Needs FFmpeg.",
               properties: ["paths": paths, "target_mb": number("Target size in MB, default 25")], required: ["paths"]) { args in
            let target = args.number("target_mb") ?? 25
            return try await each(args) { url in
                try await CompressVideoTool.compress(url, mode: .size, targetMB: target, quality: .medium, hevc: false)
            }
        },
        Action(name: "extract_audio", description: "Save a video's soundtrack as M4A.",
               properties: ["paths": paths], required: ["paths"]) { args in
            try await each(args) { url in try await ExtractAudioTool.extract(url) }
        },
        Action(name: "zip", description: "Zip files or folders. Several items must be in the same folder.",
               properties: ["paths": paths], required: ["paths"]) { args in
            [saved(try await ZipUnzipTool.zip(try args.files()))]
        },
        Action(name: "unzip", description: "Extract archives (zip, rar, 7z, tar.gz, iso and more) into new folders.",
               properties: ["paths": paths], required: ["paths"]) { args in
            try await each(args) { url in try await ZipUnzipTool.extract(url) }
        },
    ]
}

import Foundation

/// `toolshed <command> [--option value] files…`: the MCP server's actions from a terminal.
/// Command and option names are theirs with hyphens. Results go to stdout and errors to stderr.
@MainActor
enum CLI {
    static func run(_ arguments: [String]) -> Never {
        if arguments.first == "--mcp" { MCPServer.run() }
        Task { @MainActor in exit(await status(arguments)) }
        RunLoop.main.run()
        exit(1)
    }

    /// Runs the command and returns the exit status: 1 if anything failed, 2 if it was typed wrong.
    private static func status(_ arguments: [String]) async -> Int32 {
        guard let command = arguments.first, !["--help", "-h", "help"].contains(command) else {
            print(overview)
            return 0
        }
        guard let action = MCPServer.actions.first(where: { hyphenated($0.name) == command }) else {
            complain("Unknown command “\(command)”. Run “toolshed --help” for the list.")
            return 2
        }
        let rest = arguments.dropFirst()
        if rest.prefix(while: { $0 != "--" }).contains(where: { $0 == "--help" || $0 == "-h" }) {
            print(help(action))
            return 0
        }
        let parsed: [String: Any]
        do {
            parsed = try parse(Array(rest), for: action)
        } catch {
            complain("\(error.localizedDescription)\nRun “toolshed \(command) --help” for usage.")
            return 2
        }
        do {
            let lines = try await action.run(MCPServer.Arguments(raw: parsed))
            for line in lines {
                if line.failed { complain(line.text) } else { print(line.text) }
            }
            return lines.contains(where: \.failed) ? 1 : 0
        } catch {
            complain(error.localizedDescription)
            return 1
        }
    }

    /// The command line as the arguments an MCP client would send.
    private static func parse(_ words: [String], for action: MCPServer.Action) throws -> [String: Any] {
        var values: [String: Any] = [:], files: [String] = []
        var rest = words[...], optionsDone = false
        while let word = rest.popFirst() {
            if optionsDone || !word.hasPrefix("-") || word == "-" {
                files.append(word)
            } else if word == "--" {
                optionsDone = true
            } else {
                let parts = word.split(separator: "=", maxSplits: 1, omittingEmptySubsequences: false).map(String.init)
                let option = parts[0]
                guard let key = options(action).first(where: { "--" + hyphenated($0) == option }),
                      let schema = action.properties[key] as? [String: Any] else {
                    throw ToolError("Unknown option “\(option)”.")
                }
                guard values[key] == nil else { throw ToolError("“\(option)” is given twice.") }
                guard let value = parts.count > 1 ? parts[1] : rest.popFirst() else {
                    throw ToolError("“\(option)” needs a value.")
                }
                if schema["type"] as? String == "number" {
                    guard let number = Double(value), number.isFinite else {
                        throw ToolError("“\(option)” needs a number, not “\(value)”.")
                    }
                    values[key] = number
                } else if let choices = schema["enum"] as? [String] {
                    guard let choice = choices.first(where: { $0 == value.lowercased() }) else {
                        throw ToolError("“\(option)” must be one of: \(choices.joined(separator: ", ")).")
                    }
                    values[key] = choice
                } else {
                    values[key] = value
                }
            }
        }
        if action.properties["paths"] == nil {
            if let extra = files.first { throw ToolError("Unexpected “\(extra)”.") }
        } else if files.isEmpty {
            throw ToolError("Give at least one file.")
        } else {
            // Relative paths are against the current directory.
            values["paths"] = files.map { URL(fileURLWithPath: ($0 as NSString).expandingTildeInPath).standardizedFileURL.path }
        }
        for key in action.required where key != "paths" && values[key] == nil {
            throw ToolError("Missing “--\(hyphenated(key))”.")
        }
        return values
    }

    private static func options(_ action: MCPServer.Action) -> [String] {
        action.properties.keys.filter { $0 != "paths" }.sorted()
    }

    private static func hyphenated(_ name: String) -> String { name.replacingOccurrences(of: "_", with: "-") }

    /// An action's description, with other commands named the way they're typed here.
    private static func description(_ action: MCPServer.Action) -> String {
        MCPServer.actions.reduce(action.description) { $0.replacingOccurrences(of: $1.name, with: hyphenated($1.name)) }
    }

    private static var overview: String {
        let width = MCPServer.actions.map(\.name.count).max() ?? 0
        let commands = MCPServer.actions.map {
            "  " + hyphenated($0.name).padding(toLength: width + 2, withPad: " ", startingAt: 0) + description($0)
        }
        return """
        Usage: toolshed <command> [--option value] files…

        Commands:
        \(commands.joined(separator: "\n"))

        “toolshed <command> --help” lists a command's options. “toolshed --mcp” runs the MCP server.
        """
    }

    private static func help(_ action: MCPServer.Action) -> String {
        var usage = "Usage: toolshed \(hyphenated(action.name))"
        var lines: [String] = []
        for key in options(action) {
            let schema = action.properties[key] as? [String: Any] ?? [:]
            let choices = schema["enum"] as? [String]
            let value = choices?.joined(separator: "|") ?? (schema["type"] as? String == "number" ? "number" : "text")
            let option = "--\(hyphenated(key)) <\(value)>"
            let required = action.required.contains(key)
            usage += required ? " \(option)" : " [\(option)]"
            lines.append("  \(option)  \(schema["description"] as? String ?? "")\(required ? " (required)" : "")")
        }
        if action.properties["paths"] != nil { usage += " files…" }
        return ([usage, "", description(action)] + (lines.isEmpty ? [] : ["", "Options:"] + lines)).joined(separator: "\n")
    }

    private static func complain(_ text: String) {
        FileHandle.standardError.write(Data((text + "\n").utf8))
    }
}

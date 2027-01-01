import SwiftUI

/// The `toolshed` terminal command: a small script on the PATH that runs the app's binary with `--cli`.
enum CommandLineTool {
    /// The same line build.sh writes, so either one can replace or remove the other's script.
    static let mark = "# Installed by Toolshed's build.sh"
    /// Set when the person turns the command off here, so a later build.sh doesn't bring it back.
    static let offKey = "commandLineOff"
    private static let paths = ["/opt/homebrew/bin/toolshed", "/usr/local/bin/toolshed"]

    private static func isOurs(_ path: String) -> Bool {
        (try? FileManager.default.destinationOfSymbolicLink(atPath: path)) == nil
            && (try? String(contentsOfFile: path, encoding: .utf8))?.components(separatedBy: "\n").contains(mark) == true
    }

    static var installed: String? { paths.first(where: isOurs) }

    static var script: String {
        let binary = Bundle.main.executablePath ?? "/Applications/Toolshed.app/Contents/MacOS/Toolshed"
        return "#!/bin/sh\n\(mark)\nexec \(Shell.quote(binary)) --cli \"$@\"\n"
    }

    /// For when neither folder can be written without an administrator.
    static var sudoCommand: String {
        "sudo mkdir -p /usr/local/bin && printf '%s' \(Shell.quote(script)) | sudo tee \(paths[1]) >/dev/null && sudo chmod 755 \(paths[1])"
    }

    enum Problem: Error { case taken(String), needsAdmin }

    static func install() throws {
        let files = FileManager.default
        for path in paths {
            // Someone else's `toolshed` is never replaced.
            if (files.fileExists(atPath: path) || (try? files.destinationOfSymbolicLink(atPath: path)) != nil), !isOurs(path) {
                throw Problem.taken(path)
            }
            guard files.isWritableFile(atPath: (path as NSString).deletingLastPathComponent) else { continue }
            try script.write(toFile: path, atomically: true, encoding: .utf8)
            try files.setAttributes([.posixPermissions: 0o755], ofItemAtPath: path)
            return
        }
        throw Problem.needsAdmin
    }

    static func remove() throws {
        for path in paths where isOurs(path) { try FileManager.default.removeItem(atPath: path) }
    }
}

/// Setup's switches for running Toolshed's tools from outside its window.
struct AutomationSettings: View {
    @AppStorage(MCPServer.offKey) private var mcpOff = false
    @AppStorage(CommandLineTool.offKey) private var commandOff = false
    @State private var installed = CommandLineTool.installed
    @State private var message: String?
    @State private var needsAdmin = false

    private var binary: String { Bundle.main.executablePath ?? "/Applications/Toolshed.app/Contents/MacOS/Toolshed" }

    var body: some View {
        Section {
            Toggle(isOn: Binding(get: { installed != nil }, set: setCommand)) {
                Text("`toolshed` command in Terminal")
                Text(installed.map { "Installed at \($0). Try “toolshed --help”." } ?? "Run the file tools from a shell or a script.")
            }
            if needsAdmin {
                LabeledContent {
                    CopyButton(text: CommandLineTool.sudoCommand, label: "Copy Command")
                } label: {
                    Text("This needs an administrator. Paste the command into Terminal.").foregroundStyle(.orange)
                }
            }
            if let message { Text(message).foregroundStyle(.red) }

            Toggle(isOn: Binding(get: { !mcpOff }, set: { mcpOff = !$0 })) {
                Text("AI agents (MCP)")
                Text("Lets agents you connect run the file tools and open tools here. Results go next to the originals. Agents that run in the cloud send file names and results to their provider.")
            }
            if !mcpOff {
                connect("Claude Code", "claude mcp add --scope user toolshed -- \(Shell.quote(binary)) --mcp")
                connect("Codex", "codex mcp add toolshed -- \(Shell.quote(binary)) --mcp")
                connect("other apps", otherConfig)
            }
        } header: {
            Text("Command Line and AI Agents")
        }
        .onReceive(NotificationCenter.default.publisher(for: NSApplication.didBecomeActiveNotification)) { _ in
            installed = CommandLineTool.installed
        }
    }

    private var otherConfig: String {
        let config = ["mcpServers": ["toolshed": ["command": binary, "args": ["--mcp"]] as [String: Any]]]
        let data = try? JSONSerialization.data(withJSONObject: config, options: [.prettyPrinted, .sortedKeys, .withoutEscapingSlashes])
        return data.map { String(decoding: $0, as: UTF8.self) } ?? ""
    }

    private func connect(_ name: String, _ text: String) -> some View {
        LabeledContent("Connect \(name)") {
            CopyButton(text: text, label: name == "other apps" ? "Copy Config" : "Copy Command")
        }
    }

    private func setCommand(_ on: Bool) {
        message = nil; needsAdmin = false
        do {
            if on { try CommandLineTool.install() } else { try CommandLineTool.remove() }
            commandOff = !on
        } catch CommandLineTool.Problem.needsAdmin {
            needsAdmin = true
        } catch CommandLineTool.Problem.taken(let path) {
            message = "\(path) exists and isn't Toolshed's, so it was left alone."
        } catch {
            message = error.localizedDescription
        }
        installed = CommandLineTool.installed
    }
}

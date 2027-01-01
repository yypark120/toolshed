import SwiftUI
import ServiceManagement
import AppKit

// MARK: - Login items and background agents

struct LaunchItem: Identifiable, Hashable, Sendable {
    enum Scope: String, Sendable, CaseIterable {
        case userAgent = "Your account", agent = "All users", daemon = "System (needs admin)"
        var folder: URL {
            switch self {
            case .userAgent: FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent("Library/LaunchAgents")
            case .agent: URL(fileURLWithPath: "/Library/LaunchAgents")
            case .daemon: URL(fileURLWithPath: "/Library/LaunchDaemons")
            }
        }
    }
    var id: String { plist.path }
    let label: String
    let plist: URL
    let scope: Scope
    let runAtLoad: Bool
    let keepAlive: Bool
    /// Disabled in the plist itself (`Disabled` key) or by launchctl's override list.
    var disabled: Bool
    var pid: Int?
    /// The app it belongs to, when one can be found.
    var app: URL?

    var name: String {
        if let app { return FileManager.default.displayName(atPath: app.path) }
        return label
    }

    var domain: String { scope == .daemon ? "system" : "gui/\(getuid())" }

    /// Reads one launchd plist. Nil for files that aren't launchd jobs.
    static func read(_ url: URL, scope: Scope) -> LaunchItem? {
        guard let data = try? Data(contentsOf: url),
              let dict = try? PropertyListSerialization.propertyList(from: data, format: nil) as? [String: Any],
              let label = dict["Label"] as? String else { return nil }
        let program = (dict["Program"] as? String) ?? ((dict["ProgramArguments"] as? [String])?.first) ?? ""
        let keepAlive = (dict["KeepAlive"] as? Bool) ?? (dict["KeepAlive"] is [String: Any])
        return LaunchItem(label: label, plist: url, scope: scope,
                          runAtLoad: dict["RunAtLoad"] as? Bool ?? false, keepAlive: keepAlive,
                          disabled: dict["Disabled"] as? Bool ?? false, pid: nil, app: owningApp(program: program, label: label))
    }

    /// "/Applications/Foo.app/Contents/MacOS/helper" → Foo.app; otherwise an installed app whose bundle id
    /// starts the label ("com.dropbox.dropboxmacupdate.agent" → com.dropbox…).
    static func owningApp(program: String, label: String) -> URL? {
        if let r = program.range(of: ".app/", options: .caseInsensitive) {
            return URL(fileURLWithPath: String(program[..<r.lowerBound]) + ".app")
        }
        var parts = label.split(separator: ".").map(String.init)
        while parts.count >= 2 {
            if let app = NSWorkspace.shared.urlForApplication(withBundleIdentifier: parts.joined(separator: ".")) { return app }
            parts.removeLast()
        }
        return nil
    }

    /// `launchctl print-disabled` lines: "label" => disabled | enabled | true | false.
    static func parseDisabled(_ text: String) -> [String: Bool] {
        var out: [String: Bool] = [:]
        for line in text.split(separator: "\n") {
            let parts = line.components(separatedBy: "=>")
            guard parts.count == 2 else { continue }
            let label = parts[0].trimmingCharacters(in: .whitespaces).trimmingCharacters(in: CharacterSet(charactersIn: "\""))
            let value = parts[1].trimmingCharacters(in: .whitespaces)
            out[label] = value == "disabled" || value == "true"
        }
        return out
    }

    /// `launchctl list` rows: PID, last exit status, label. Returns running PIDs by label.
    static func parseList(_ text: String) -> [String: Int] {
        var out: [String: Int] = [:]
        for line in text.split(separator: "\n").dropFirst() {
            let cols = line.split(separator: "\t")
            guard cols.count == 3 else { continue }
            if let pid = Int(cols[0]) { out[String(cols[2])] = pid }
        }
        return out
    }

    static func scan() async -> [LaunchItem] {
        func run(_ args: [String]) async -> String {
            String(decoding: (try? await Shell.run("/bin/launchctl", args)) ?? Data(), as: UTF8.self)
        }
        let guiDisabled = parseDisabled(await run(["print-disabled", "gui/\(getuid())"]))
        let systemDisabled = parseDisabled(await run(["print-disabled", "system"]))
        let running = parseList(await run(["list"]))
        return await offMainNoThrow {
            var items: [LaunchItem] = []
            for scope in Scope.allCases {
                let files = (try? FileManager.default.contentsOfDirectory(at: scope.folder, includingPropertiesForKeys: nil)) ?? []
                for file in files where file.pathExtension == "plist" {
                    guard var item = read(file, scope: scope), !item.label.hasPrefix("com.apple.") else { continue }
                    let overrides = scope == .daemon ? systemDisabled : guiDisabled
                    if let d = overrides[item.label] { item.disabled = d }
                    if scope != .daemon { item.pid = running[item.label] }
                    items.append(item)
                }
            }
            return items.sorted { $0.name.localizedCaseInsensitiveCompare($1.name) == .orderedAscending }
        }
    }

    /// Stops the job and keeps it from starting again (or the reverse). Daemons ask for an admin password.
    func setEnabled(_ on: Bool) async throws {
        let target = "\(domain)/\(label)"
        if scope == .daemon {
            let q = Shell.quote
            let command = on ? "launchctl enable \(q(target)); launchctl bootstrap system \(q(plist.path)) 2>/dev/null; true"
                             : "launchctl bootout \(q(target)) 2>/dev/null; launchctl disable \(q(target))"
            try await Shell.runAsAdmin(command)
            return
        }
        if on {
            try await Shell.run("/bin/launchctl", ["enable", target])
            _ = try? await Shell.capture("/bin/launchctl", ["bootstrap", domain, plist.path], allowFailure: true)
        } else {
            _ = try? await Shell.capture("/bin/launchctl", ["bootout", target], allowFailure: true)
            try await Shell.run("/bin/launchctl", ["disable", target])
        }
    }
}

struct LoginItemsTool: View {
    @State private var items: [LaunchItem] = []
    @State private var loading = true
    @State private var busy: String?
    @State private var message: String?
    @State private var loginApps: [String]?
    @AppStorage("LoginItemsTool.showOff") private var showOff = true

    var body: some View {
        ToolLayout { PaneStage {
            GlassPanel {
                HStack {
                    VStack(alignment: .leading, spacing: 4) {
                        Text("Background agents").font(.headline)
                        Text("Helpers that apps install to run in the background: updaters, sync, license checks. Turning one off stops it now and at every login; it doesn't delete anything.")
                            .font(.callout).foregroundStyle(.secondary)
                    }
                    Spacer()
                    Button("Refresh") { Task { await load() } }.buttonStyle(.bordered)
                }
                Toggle("Show items that are off", isOn: $showOff)
                if let message { Text(message).foregroundStyle(.secondary) }
            }

            if loading {
                ProgressView().frame(maxWidth: .infinity)
            } else {
                ForEach(LaunchItem.Scope.allCases, id: \.self) { scope in
                    let list = items.filter { $0.scope == scope && (showOff || !$0.disabled) }
                    if !list.isEmpty {
                        GlassPanel(title: scope.rawValue) {
                            ForEach(list) { row($0) }
                        }
                    }
                }
                if items.isEmpty { Text("No third-party background agents found.").foregroundStyle(.secondary) }
            }

            GlassPanel(title: "Apps that open at login") {
                if let loginApps {
                    if loginApps.isEmpty { Text("None.").foregroundStyle(.secondary) }
                    ForEach(loginApps, id: \.self) { name in
                        HStack {
                            Text(name)
                            Spacer()
                            Button("Remove") { Task { await removeLoginApp(name) } }.buttonStyle(.bordered)
                        }
                    }
                } else {
                    Text("macOS asks once for permission to read this list.").foregroundStyle(.secondary)
                }
                HStack {
                    Button(loginApps == nil ? "Show Login Apps" : "Refresh") { Task { await loadLoginApps() } }.buttonStyle(.bordered)
                    Button("Open Login Items Settings") {
                        SMAppService.openSystemSettingsLoginItems()
                    }.buttonStyle(.bordered)
                }
            }
        } }
        .task { await load() }
    }

    private func row(_ item: LaunchItem) -> some View {
        HStack(spacing: 10) {
            if let app = item.app {
                Image(nsImage: NSWorkspace.shared.icon(forFile: app.path)).resizable().frame(width: 28, height: 28)
                    .accessibilityHidden(true)
            } else {
                Image(systemName: "gearshape.2").font(.title3).foregroundStyle(.secondary).frame(width: 28, height: 28)
            }
            VStack(alignment: .leading, spacing: 2) {
                Text(item.name).lineLimit(1)
                Text(item.label + (item.keepAlive ? " · restarts if quit" : item.runAtLoad ? " · runs at login" : " · runs on demand"))
                    .font(.caption).foregroundStyle(.secondary).lineLimit(1).truncationMode(.middle)
            }
            Spacer()
            Text(item.disabled ? "Off" : item.pid != nil ? "Running" : "On")
                .font(.caption.weight(.semibold))
                .foregroundStyle(item.disabled ? Color.secondary : item.pid != nil ? Color.green : Color.primary)
            Button { NSWorkspace.shared.activateFileViewerSelecting([item.plist]) } label: { Image(systemName: "folder") }
                .buttonStyle(.borderless).help("Show in Finder").accessibilityLabel("Show \(item.name) in Finder")
            Toggle(item.name, isOn: Binding(get: { !item.disabled }, set: { on in Task { await set(item, on) } }))
                .toggleStyle(.switch).labelsHidden().disabled(busy != nil)
        }
        .opacity(busy == item.id ? 0.5 : 1)
    }

    private func load() async {
        loading = items.isEmpty
        items = await LaunchItem.scan()
        loading = false
    }

    private func set(_ item: LaunchItem, _ on: Bool) async {
        busy = item.id; defer { busy = nil }
        do {
            try await item.setEnabled(on)
            message = "\(item.name) is \(on ? "on" : "off")."
        } catch { message = "Couldn't change \(item.name): \(error.localizedDescription)" }
        await load()
    }

    private func loadLoginApps() async {
        do {
            let names = "tell application \"System Events\" to get the name of every login item"
            loginApps = try await Self.lines(of: names)
        } catch {
            message = "Allow Toolshed to control System Events in System Settings → Privacy & Security → Automation."
        }
    }

    /// Runs an AppleScript that gives a list, one item per line. (osascript's own output joins them
    /// with ", ", which names can contain.)
    static func lines(of script: String) async throws -> [String] {
        let out = try await Shell.run("/usr/bin/osascript", ["-e", "set theList to {}", "-e", script, "-e", "set theList to result",
                                                             "-e", "set AppleScript's text item delimiters to linefeed",
                                                             "-e", "theList as text"])
        return String(decoding: out, as: UTF8.self).split(separator: "\n").map(String.init)
    }

    private func removeLoginApp(_ name: String) async {
        let escaped = name.replacingOccurrences(of: "\\", with: "\\\\").replacingOccurrences(of: "\"", with: "\\\"")
        _ = try? await Shell.run("/usr/bin/osascript", ["-e", "tell application \"System Events\" to delete login item \"\(escaped)\""])
        await loadLoginApps()
    }
}

import SwiftUI
import AppKit

enum Shell {
    struct Output { let stdout: Data; let stderr: String }

    /// Runs a command-line tool directly (no shell, so no quoting problems) and returns stdout.
    @discardableResult
    static func run(_ path: String, _ args: [String], in directory: URL? = nil) async throws -> Data {
        try await capture(path, args, in: directory).stdout
    }

    /// Like `run`, but also returns stderr (FFmpeg reports analysis results there).
    static func capture(_ path: String, _ args: [String], in directory: URL? = nil,
                        allowFailure: Bool = false) async throws -> Output {
        try await offMain {
            let process = Process()
            process.executableURL = URL(fileURLWithPath: path)
            process.arguments = args
            if let directory { process.currentDirectoryURL = directory }
            var env = ProcessInfo.processInfo.environment
            env["PATH"] = "/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin"
            process.environment = env
            process.standardInput = FileHandle.nullDevice
            let out = Pipe(), err = Pipe()
            process.standardOutput = out
            process.standardError = err
            try process.run()

            // Drain stderr concurrently so a chatty tool can't fill the pipe and stall.
            var errData = Data()
            let group = DispatchGroup()
            group.enter()
            DispatchQueue.global().async {
                errData = err.fileHandleForReading.readDataToEndOfFile()
                group.leave()
            }
            let outData = out.fileHandleForReading.readDataToEndOfFile()
            group.wait()
            process.waitUntilExit()

            let errText = String(decoding: errData, as: UTF8.self)
            if process.terminationStatus != 0 && !allowFailure {
                let lines = errText.split(separator: "\n").suffix(4).joined(separator: "\n")
                throw ToolError(lines.isEmpty ? "\(URL(fileURLWithPath: path).lastPathComponent) failed." : lines)
            }
            return Output(stdout: outData, stderr: errText)
        }
    }

    /// Runs a command with administrator rights. macOS shows its own password prompt;
    /// the password never passes through Toolshed.
    static func runAsAdmin(_ command: String) async throws {
        let escaped = command.replacingOccurrences(of: "\\", with: "\\\\").replacingOccurrences(of: "\"", with: "\\\"")
        try await run("/usr/bin/osascript", ["-e", "do shell script \"\(escaped)\" with administrator privileges"])
    }

    /// Quotes a path for use inside a /bin/sh command string.
    static func quote(_ s: String) -> String { "'" + s.replacingOccurrences(of: "'", with: "'\\''") + "'" }
}

/// Homebrew-installed command-line tools that some tools depend on.
enum Brew {
    static func path(_ name: String) -> String? {
        ["/opt/homebrew/bin/\(name)", "/usr/local/bin/\(name)"].first { FileManager.default.isExecutableFile(atPath: $0) }
    }
}

/// Shows install instructions instead of the tool when a Homebrew dependency is missing.
struct Requires<Content: View>: View {
    let tool: String
    var package: String? = nil
    var path: String? = nil
    @ViewBuilder var content: Content

    var body: some View {
        if let path, FileManager.default.fileExists(atPath: path) {
            content
        } else if path == nil, Brew.path(tool) != nil {
            content
        } else {
            let command = "brew install \(package ?? tool)"
            GlassPanel {
                Label("Needs \(tool)", systemImage: "shippingbox").font(.headline)
                Text("This tool uses the free, open-source **\(tool)**. Install it with Homebrew, then reopen this tool:")
                    .foregroundStyle(.secondary)
                HStack {
                    Text(command).font(.system(.body, design: .monospaced)).textSelection(.enabled)
                    Spacer()
                    CopyButton(text: command)
                }
                .padding(10)
                .background(.background.opacity(0.5), in: .rect(cornerRadius: 10))
            }
        }
    }
}

enum FFmpeg {
    /// Prefers Homebrew's `ffmpeg-full` (has libass for subtitles), then the regular build.
    static var path: String? { full("ffmpeg") ?? Brew.path("ffmpeg") }
    static var probe: String? { full("ffprobe") ?? Brew.path("ffprobe") }
    private static func full(_ tool: String) -> String? {
        ["/opt/homebrew/opt/ffmpeg-full/bin/\(tool)", "/usr/local/opt/ffmpeg-full/bin/\(tool)"]
            .first { FileManager.default.isExecutableFile(atPath: $0) }
    }

    static func run(_ args: [String], in directory: URL? = nil) async throws {
        guard let path else { throw ToolError("FFmpeg isn't installed: brew install ffmpeg") }
        try await Shell.run(path, ["-hide_banner", "-loglevel", "error", "-nostdin", "-y"] + args, in: directory)
    }

    /// Duration in seconds (via ffprobe, which reads every container FFmpeg can).
    static func duration(_ url: URL) async -> Double {
        guard let probe = FFmpeg.probe,
              let out = try? await Shell.run(probe, ["-v", "error", "-show_entries", "format=duration",
                                                     "-of", "default=nw=1:nk=1", url.path]) else { return 0 }
        return Double(String(decoding: out, as: UTF8.self).trimmingCharacters(in: .whitespacesAndNewlines)) ?? 0
    }

    static func hasAudio(_ url: URL) async -> Bool {
        guard let probe = FFmpeg.probe,
              let out = try? await Shell.run(probe, ["-v", "error", "-select_streams", "a", "-show_entries",
                                                     "stream=index", "-of", "csv=p=0", url.path]) else { return true }
        return !String(decoding: out, as: UTF8.self).trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }
}

/// "1:23", "83", "1:02:03.5" → seconds.
enum Timecode {
    static func parse(_ s: String) -> Double? {
        let t = s.trimmingCharacters(in: .whitespaces)
        guard !t.isEmpty else { return nil }
        var total = 0.0
        for part in t.split(separator: ":") {
            guard let v = Double(part) else { return nil }
            total = total * 60 + v
        }
        return total
    }

    static func format(_ s: Double) -> String {
        guard s.isFinite, s >= 0 else { return "0:00" }
        let whole = Int(s), frac = s - Double(whole)
        let base = whole >= 3600 ? String(format: "%d:%02d:%02d", whole / 3600, whole / 60 % 60, whole % 60)
                                 : String(format: "%d:%02d", whole / 60, whole % 60)
        return frac >= 0.05 ? base + String(format: ".%d", Int(frac * 10)) : base
    }
}

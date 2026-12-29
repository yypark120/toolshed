import SwiftUI
import AppKit

enum Shell {
    struct Output { let stdout: Data; let stderr: String }

    /// Runs a command-line tool directly (no shell, so no quoting problems) and returns stdout.
    @discardableResult
    static func run(_ path: String, _ args: [String], in directory: URL? = nil, killAfter: TimeInterval? = nil) async throws -> Data {
        try await capture(path, args, in: directory, killAfter: killAfter).stdout
    }

    /// Like `run`, but also returns stderr (FFmpeg reports analysis results there).
    /// `onLine` receives stdout line by line as it arrives. Cancelling the calling task stops the process.
    /// `killAfter` force-quits one that's still running that long after being told to stop.
    static func capture(_ path: String, _ args: [String], in directory: URL? = nil, allowFailure: Bool = false,
                        killAfter: TimeInterval? = nil, onLine: (@Sendable (String) -> Void)? = nil) async throws -> Output {
        let handle = ProcessHandle()
        let process = handle.process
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

        return try await withTaskCancellationHandler {
            try await offMain {
                try handle.start()

                // Drain stderr concurrently so a chatty tool can't fill the pipe and stall.
                var errData = Data()
                let group = DispatchGroup()
                group.enter()
                DispatchQueue.global().async {
                    errData = err.fileHandleForReading.readDataToEndOfFile()
                    group.leave()
                }
                var outData = Data()
                if let onLine {
                    var buffer = Data()
                    while true {
                        let chunk = out.fileHandleForReading.availableData
                        if chunk.isEmpty { break }
                        outData.append(chunk)
                        buffer.append(chunk)
                        while let nl = buffer.firstIndex(of: 0x0A) {
                            onLine(String(decoding: buffer[buffer.startIndex..<nl], as: UTF8.self))
                            buffer = Data(buffer[buffer.index(after: nl)...])
                        }
                    }
                } else {
                    outData = out.fileHandleForReading.readDataToEndOfFile()
                }
                group.wait()
                process.waitUntilExit()

                if handle.wasCancelled { throw CancellationError() }
                let errText = String(decoding: errData, as: UTF8.self)
                if process.terminationStatus != 0 && !allowFailure {
                    let lines = errText.split(separator: "\n").suffix(4).joined(separator: "\n")
                    throw ToolError(lines.isEmpty ? "\(URL(fileURLWithPath: path).lastPathComponent) failed." : lines)
                }
                return Output(stdout: outData, stderr: errText)
            }
        } onCancel: {
            handle.cancel(killAfter: killAfter)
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

/// Owns a Process so a cancel from another thread can stop it safely, even before it starts.
final class ProcessHandle: @unchecked Sendable {
    let process = Process()
    private let lock = NSLock()
    private var cancelled = false

    func start() throws {
        lock.lock(); defer { lock.unlock() }
        if cancelled { throw CancellationError() }
        try process.run()
    }

    func cancel(killAfter: TimeInterval? = nil) {
        lock.lock(); defer { lock.unlock() }
        cancelled = true
        guard process.isRunning else { return }
        process.terminate()
        if let killAfter {
            DispatchQueue.global().asyncAfter(deadline: .now() + killAfter) { [process] in
                if process.isRunning { kill(process.processIdentifier, SIGKILL) }
            }
        }
    }

    var wasCancelled: Bool { lock.lock(); defer { lock.unlock() }; return cancelled }
}

/// Progress of the current job (0…1), set by FileBatchView and reported by long-running work like FFmpeg.
enum JobProgress {
    @TaskLocal static var report: (@Sendable (Double) -> Void)?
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
    @Environment(\.onePage) private var onePage

    var body: some View {
        // FFmpeg may only be installed as the keg-only ffmpeg-full, which `FFmpeg.path` also looks for.
        if path.map(FileManager.default.fileExists(atPath:)) ?? ((tool == "ffmpeg" ? FFmpeg.path : Brew.path(tool)) != nil) {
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
            .frame(maxWidth: onePage ? 560 : nil)
            .padding(onePage ? 24 : 0)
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
        let base = ["-hide_banner", "-loglevel", "error", "-nostdin", "-y"]
        // A numbered output pattern ("frame %04d.png") reads every "%" in the path, so ones in folder names are doubled.
        var args = args
        if let out = args.last.map(URL.init(fileURLWithPath:)), args.last?.hasPrefix("/") == true,
           out.lastPathComponent.range(of: #"%0\d+d"#, options: .regularExpression) != nil {
            args[args.count - 1] = out.deletingLastPathComponent().path.replacingOccurrences(of: "%", with: "%%")
                + "/" + out.lastPathComponent
        }
        let report = JobProgress.report
        let total = report == nil ? 0 : await expectedOutputSeconds(args)
        do {
            if let report, total > 0 {
                // FFmpeg writes "out_time_us=…" lines to stdout every half second.
                _ = try await Shell.capture(path, base + ["-progress", "pipe:1", "-nostats"] + args, in: directory) { line in
                    if line.hasPrefix("out_time_us="), let us = Double(line.dropFirst(12)) {
                        report(min(1, max(0, us / 1_000_000 / total)))
                    }
                }
            } else {
                try await Shell.run(path, base + args, in: directory)
            }
        } catch {
            // Don't leave a half-written file behind. (A frame pattern like %04d names no real file.)
            if let out = args.last, out.hasPrefix("/") { try? FileManager.default.removeItem(atPath: out) }
            throw error
        }
    }

    /// How long the output will be, so progress can be shown as a fraction.
    private static func expectedOutputSeconds(_ args: [String]) async -> Double {
        func value(after flag: String) -> Double? {
            args.firstIndex(of: flag).flatMap { args.index(after: $0) < args.count ? Double(args[args.index(after: $0)]) : nil }
        }
        var seconds: Double
        if let t = value(after: "-t") { seconds = t }
        else if let to = value(after: "-to") { seconds = to - (value(after: "-ss") ?? 0) }
        else if let i = args.firstIndex(of: "-i"), i + 1 < args.count {
            seconds = await duration(URL(fileURLWithPath: args[i + 1])) - (value(after: "-ss") ?? 0)
            // A join plays its inputs one after another.
            if args.contains(where: { $0.contains("concat=n=") }) {
                for j in args.indices.dropFirst(i + 1) where args[j] == "-i" && j + 1 < args.count {
                    seconds += await duration(URL(fileURLWithPath: args[j + 1]))
                }
            }
        } else { return 0 }
        // Speed changes shrink or stretch the output.
        if let f = args.first(where: { $0.hasPrefix("setpts=PTS/") }), let speed = Double(f.dropFirst(11)), speed > 0 {
            seconds /= speed
        }
        return max(seconds, 0)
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
            guard let v = Double(part), v.isFinite, v >= 0 else { return nil }
            total = total * 60 + v
        }
        // Anything past ~100 days isn't a real media time; treat it as invalid.
        return total <= 10_000_000 ? total : nil
    }

    static func format(_ s: Double) -> String {
        guard s.isFinite, s >= 0, s < 1e9 else { return "0:00" }
        let whole = Int(s), frac = s - Double(whole)
        let base = whole >= 3600 ? String(format: "%d:%02d:%02d", whole / 3600, whole / 60 % 60, whole % 60)
                                 : String(format: "%d:%02d", whole / 60, whole % 60)
        return frac >= 0.05 ? base + String(format: ".%d", Int(frac * 10)) : base
    }
}

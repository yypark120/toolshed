import SwiftUI
import AVFoundation
import ApplicationServices
import Speech

/// One place to see what's installed and allowed, and fix what isn't.
struct SetupView: View {
    @Environment(AppModel.self) private var model
    @State private var loginItem = LoginItem.shared
    @AppStorage("showMenuBarIcon") private var showMenuBarIcon = true
    @State private var spotlightMessage: String?
    @State private var installing: String?
    @State private var installError: String?
    @State private var refresh = 0

    struct Package: Identifiable {
        let id: String; let name: String; let formula: String; let isInstalled: () -> Bool; let usedBy: String
    }
    static let packages: [Package] = [
        Package(id: "ffmpeg", name: "FFmpeg", formula: "ffmpeg", isInstalled: { FFmpeg.path != nil },
                usedBy: "Video and audio tools"),
        Package(id: "yt-dlp", name: "yt-dlp", formula: "yt-dlp", isInstalled: { Brew.path("yt-dlp") != nil },
                usedBy: "Download Video"),
        Package(id: "gs", name: "Ghostscript", formula: "ghostscript", isInstalled: { Brew.path("gs") != nil },
                usedBy: "Compress PDF"),
        Package(id: "libreoffice", name: "LibreOffice", formula: "--cask libreoffice",
                isInstalled: { FileManager.default.fileExists(atPath: LibreOffice.path) },
                usedBy: "Word, PowerPoint and Excel to PDF; Convert Documents"),
        Package(id: "m1ddc", name: "m1ddc", formula: "m1ddc", isInstalled: { Brew.path("m1ddc") != nil },
                usedBy: "Display Control"),
    ]

    struct Permission: Identifiable {
        let id: String; let name: String; let usedBy: String; let pane: String; let isGranted: () -> Bool
    }
    static let permissions: [Permission] = [
        Permission(id: "screen", name: "Screen Recording", usedBy: "Record Screen, Capture Text", pane: "Privacy_ScreenCapture",
                   isGranted: { CGPreflightScreenCaptureAccess() }),
        Permission(id: "mic", name: "Microphone", usedBy: "Record Audio, Record Screen with mic", pane: "Privacy_Microphone",
                   isGranted: { AVCaptureDevice.authorizationStatus(for: .audio) == .authorized }),
        Permission(id: "speech", name: "Speech Recognition", usedBy: "Transcribe", pane: "Privacy_SpeechRecognition",
                   isGranted: { SFSpeechRecognizer.authorizationStatus() == .authorized }),
        Permission(id: "ax", name: "Accessibility", usedBy: "Clean Keyboard, Mouse Fixes", pane: "Privacy_Accessibility",
                   isGranted: { AXIsProcessTrusted() }),
    ]

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 20) {
                Text("Setup").font(.largeTitle.weight(.semibold))

                GlassPanel(title: "General") {
                    Toggle("Launch Toolshed at login", isOn: Binding(get: { loginItem.isEnabled }, set: { loginItem.set($0) }))
                    if loginItem.needsApproval {
                        HStack {
                            Text("macOS needs you to allow it in Login Items.").font(.caption).foregroundStyle(.orange)
                            Button("Open Login Items") { SMAppServiceHelper.openLoginItems() }.buttonStyle(.glass)
                        }
                    }
                    if let e = loginItem.error { Text(e).font(.caption).foregroundStyle(.red) }
                    Toggle("Show Toolshed in the menu bar", isOn: $showMenuBarIcon)
                    Text("Clipboard History and Mouse Fixes only work while Toolshed is running, so launching at login keeps them on.")
                        .font(.caption).foregroundStyle(.secondary)
                }

                GlassPanel(title: "Spotlight") {
                    Text("Every tool is searchable in Spotlight (⌘Space). Try typing “compress video” or “heic to jpg”.")
                        .foregroundStyle(.secondary)
                    HStack {
                        Button("Rebuild Spotlight Index") {
                            Task {
                                do { try await SpotlightIndex.reindex(model.catalog); spotlightMessage = "Indexed \(model.catalog.tools.count) tools." }
                                catch { spotlightMessage = error.localizedDescription }
                            }
                        }.buttonStyle(.glass)
                        if let spotlightMessage { Text(spotlightMessage).foregroundStyle(.secondary) }
                    }
                }

                GlassPanel(title: "Free packages (Homebrew)") {
                    ForEach(Self.packages) { p in
                        let ok = p.isInstalled()
                        HStack {
                            Image(systemName: ok ? "checkmark.circle.fill" : "circle.dashed").foregroundStyle(ok ? .green : .orange)
                            VStack(alignment: .leading) {
                                Text(p.name).font(.headline)
                                Text(p.usedBy).font(.caption).foregroundStyle(.secondary)
                            }
                            Spacer()
                            if !ok {
                                if installing == p.id { ProgressView().controlSize(.small) }
                                else {
                                    CopyButton(text: "brew install \(p.formula)", label: "Copy Command")
                                    Button("Install") { Task { await install(p) } }.buttonStyle(.glassProminent)
                                        .disabled(Brew.path("brew") == nil || installing != nil)
                                }
                            }
                        }
                    }
                    if let installError { Text(installError).font(.caption).foregroundStyle(.red) }
                    if Brew.path("brew") == nil {
                        Text("Homebrew isn't installed. See brew.sh.").font(.caption).foregroundStyle(.secondary)
                    }
                }
                .id(refresh)

                GlassPanel(title: "Permissions") {
                    ForEach(Self.permissions) { p in
                        let ok = p.isGranted()
                        HStack {
                            Image(systemName: ok ? "checkmark.circle.fill" : "circle.dashed").foregroundStyle(ok ? .green : .secondary)
                            VStack(alignment: .leading) {
                                Text(p.name).font(.headline)
                                Text(p.usedBy).font(.caption).foregroundStyle(.secondary)
                            }
                            Spacer()
                            if !ok {
                                Button("Open Settings") {
                                    if p.id == "ax" { Accessibility.prompt() }
                                    NSWorkspace.shared.open(URL(string: "x-apple.systempreferences:com.apple.preference.security?\(p.pane)")!)
                                }.buttonStyle(.glass)
                            }
                        }
                    }
                    Text("Each one is only asked for when you first use a tool that needs it. After changing a permission, restart Toolshed.")
                        .font(.caption).foregroundStyle(.secondary)
                }
                .id(refresh)

                GlassPanel(title: "Search") {
                    HStack {
                        Text("Searches that missed are logged on this Mac so the phrase list can be improved.").foregroundStyle(.secondary)
                        Spacer()
                        Button("Show Search Log") { SearchLog.revealInFinder() }.buttonStyle(.glass)
                    }
                }
            }
            .padding(28)
            .frame(maxWidth: 820, alignment: .leading)
            .frame(maxWidth: .infinity)
        }
        .navigationTitle("Setup")
        .onAppear { loginItem.refresh(); refresh += 1 }
        .onReceive(NotificationCenter.default.publisher(for: NSApplication.didBecomeActiveNotification)) { _ in
            loginItem.refresh(); refresh += 1
        }
    }

    private func install(_ p: Package) async {
        guard let brew = Brew.path("brew") else { return }
        installing = p.id; installError = nil
        defer { installing = nil; refresh += 1 }
        do { try await Shell.run(brew, ["install"] + p.formula.split(separator: " ").map(String.init)) }
        catch { installError = "Couldn't install \(p.name): \(error.localizedDescription)" }
    }
}

enum SMAppServiceHelper {
    static func openLoginItems() {
        NSWorkspace.shared.open(URL(string: "x-apple.systempreferences:com.apple.LoginItems-Settings.extension")!)
    }
}

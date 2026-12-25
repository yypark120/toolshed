import SwiftUI
import AVFoundation
import ApplicationServices
import Speech
import ServiceManagement

/// One place to see what's installed and allowed, and fix what isn't.
struct SetupView: View {
    @Environment(AppModel.self) private var model
    @State private var loginItem = LoginItem.shared
    @AppStorage("showMenuBarIcon") private var showMenuBarIcon = true
    @AppStorage(JobActivity.notifyKey) private var notifyWhenDone = true
    @AppStorage(SaveLocation.askKey) private var askWhereToSave = true
    @AppStorage(SaveLocation.folderKey) private var saveFolder = ""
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
        Permission(id: "speech", name: "Speech Recognition", usedBy: "Transcribe, Add Subtitles", pane: "Privacy_SpeechRecognition",
                   isGranted: { SFSpeechRecognizer.authorizationStatus() == .authorized }),
        Permission(id: "ax", name: Accessibility.paneName, usedBy: "Clean Keyboard, Mouse Fixes", pane: "Privacy_Accessibility",
                   isGranted: { AXIsProcessTrusted() }),
    ]

    var body: some View {
        Form {
            Section("General") {
                Toggle("Launch Toolshed at login", isOn: Binding(get: { loginItem.isEnabled }, set: { loginItem.set($0) }))
                if loginItem.needsApproval {
                    LabeledContent {
                        Button("Open Login Items") { SMAppService.openSystemSettingsLoginItems() }
                    } label: {
                        Text("macOS needs you to allow it in Login Items.").foregroundStyle(.orange)
                    }
                }
                if let e = loginItem.error { Text(e).foregroundStyle(.red) }
                Toggle(isOn: $showMenuBarIcon) {
                    Text("Show Toolshed in the menu bar")
                    Text("Clipboard History and Mouse Fixes only work while Toolshed is running, so launching at login keeps them on.")
                }
            }

            Section {
                Toggle(isOn: $askWhereToSave) {
                    Text("Ask where to save each time")
                    Text("Shows the save sheet when you run a tool. Turn it off to always use the location below.")
                }
                LabeledContent {
                    HStack {
                        if !saveFolder.isEmpty { Button("Next to Originals") { saveFolder = "" } }
                        Button("Choose…", action: chooseSaveFolder)
                    }
                } label: {
                    Text("Default location")
                    Text(saveFolder.isEmpty ? "Next to the original files"
                         : SaveLocation.defaultFolder != nil ? FileManager.default.displayName(atPath: saveFolder)
                         : "“\(FileManager.default.displayName(atPath: saveFolder))” can't be found, so results go next to the original files")
                }
                Toggle(isOn: $notifyWhenDone) {
                    Text("Notify me when a long job finishes")
                    Text("Only when Toolshed is in the background. The Dock icon shows progress while a job runs.")
                }
            } header: {
                Text("Results")
            }

            Section("Spotlight") {
                LabeledContent {
                    Button("Rebuild Index") {
                        Task {
                            do { try await SpotlightIndex.reindex(model.catalog); spotlightMessage = "Indexed \(model.catalog.tools.count) tools." }
                            catch { spotlightMessage = error.localizedDescription }
                        }
                    }
                } label: {
                    Text("Every tool is searchable in Spotlight")
                    Text(spotlightMessage ?? "Try typing “compress video” or “heic to jpg”.")
                }
            }

            Section {
                ForEach(Self.packages) { p in
                    let ok = p.isInstalled()
                    LabeledContent {
                        if ok {
                            Text("Installed").foregroundStyle(.secondary)
                        } else if installing == p.id {
                            ProgressView().controlSize(.small)
                        } else {
                            HStack {
                                CopyButton(text: "brew install \(p.formula)", label: "Copy Command").buttonStyle(.automatic)
                                Button("Install") { Task { await install(p) } }
                                    .disabled(Brew.path("brew") == nil || installing != nil)
                            }
                        }
                    } label: {
                        StatusLabel(ok: ok, title: p.name, detail: p.usedBy, missingColor: .orange)
                    }
                }
                if let installError { Text(installError).foregroundStyle(.red) }
            } header: {
                Text("Free Packages")
            } footer: {
                Text(Brew.path("brew") == nil ? "Homebrew isn't installed. See brew.sh." : "Installed with Homebrew. Only the tools that need a package use it.")
            }
            .id("packages-\(refresh)")

            Section {
                ForEach(Self.permissions) { p in
                    let ok = p.isGranted()
                    LabeledContent {
                        if ok {
                            Text("Allowed").foregroundStyle(.secondary)
                        } else {
                            Button("Open Settings") {
                                if p.id == "ax" { Accessibility.prompt() }
                                NSWorkspace.shared.open(URL(string: "x-apple.systempreferences:com.apple.preference.security?\(p.pane)")!)
                            }
                        }
                    } label: {
                        StatusLabel(ok: ok, title: p.name, detail: p.usedBy, missingColor: .secondary)
                    }
                }
            } header: {
                Text("Permissions")
            } footer: {
                Text("Each one is only asked for when you first use a tool that needs it. After changing a permission, restart Toolshed.")
            }
            .id("permissions-\(refresh)")

            Section("Search") {
                LabeledContent {
                    Button("Show Search Log") { SearchLog.revealInFinder() }
                } label: {
                    Text("Missed searches")
                    Text("Searches that found nothing, or where you chose a result below the first, are logged on this Mac, so the phrase list can be improved.")
                }
            }

            Section {
                HStack(spacing: 14) {
                    Image(nsImage: NSApp.applicationIconImage).resizable().frame(width: 48, height: 48)
                    VStack(alignment: .leading, spacing: 2) {
                        Text("Toolshed").font(.headline)
                        Text("Version \(Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? "–") · \(model.catalog.tools.count) tools")
                            .foregroundStyle(.secondary)
                        Text("Developed by John (Yohan) Park · 2026").foregroundStyle(.secondary)
                    }
                    Spacer()
                    Link("Source on GitHub", destination: URL(string: "https://github.com/yypark120/toolshed")!)
                }
                .padding(.vertical, 4)
            } header: {
                Text("About")
            }
        }
        .formStyle(.grouped)
        .scrollContentBackground(.hidden)
        .frame(maxWidth: 760)
        .frame(maxWidth: .infinity)
        .navigationTitle("Setup")
        .onAppear { loginItem.refresh(); refresh += 1 }
        .onReceive(NotificationCenter.default.publisher(for: NSApplication.didBecomeActiveNotification)) { _ in
            loginItem.refresh(); refresh += 1
        }
    }

    /// A status dot, a name and what it's for: one row of the packages and permissions lists.
    private struct StatusLabel: View {
        let ok: Bool; let title: String; let detail: String; let missingColor: Color
        var body: some View {
            Label {
                Text(title)
                Text(detail)
            } icon: {
                Image(systemName: ok ? "checkmark.circle.fill" : "circle.dashed")
                    .foregroundStyle(ok ? .green : missingColor)
            }
        }
    }

    private func chooseSaveFolder() {
        let panel = NSOpenPanel()
        panel.canChooseDirectories = true
        panel.canChooseFiles = false
        panel.canCreateDirectories = true
        panel.prompt = "Use This Folder"
        if panel.runModal() == .OK, let url = panel.url { saveFolder = url.path }
    }

    private func install(_ p: Package) async {
        guard let brew = Brew.path("brew") else { return }
        installing = p.id; installError = nil
        defer { installing = nil; refresh += 1 }
        do { try await Shell.run(brew, ["install"] + p.formula.split(separator: " ").map(String.init)) }
        catch { installError = "Couldn't install \(p.name): \(error.localizedDescription)" }
    }
}

import SwiftUI

/// Shown once, on first launch (and from Help → Welcome to Toolshed): what the app does,
/// the three habits that make it fast, and FFmpeg if the video and audio tools need it.
struct WelcomeView: View {
    static let seenKey = "hasSeenWelcome"

    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    @State private var installing = false
    @State private var installError: String?
    @State private var refresh = 0

    var body: some View {
        VStack(spacing: 22) {
            VStack(spacing: 8) {
                Image(nsImage: NSApp.applicationIconImage).resizable().frame(width: 84, height: 84)
                Text("Welcome to Toolshed").font(.system(size: 26, weight: .bold))
                Text("\(model.catalog.tools.count) everyday tools for files, media and your Mac, all on this computer.")
                    .foregroundStyle(.secondary).multilineTextAlignment(.center)
            }

            VStack(alignment: .leading, spacing: 16) {
                tip("magnifyingglass", "Say what you need",
                    "Type “shrink this video” or “heic to jpg” in the search bar. Press ⌘K to search from anywhere in the app.")
                tip("arrow.down.document", "Drop files to get suggestions",
                    "Drop files on the search bar and Toolshed shows the tools that fit them. In Finder, right-click files and choose Services.")
                tip(RecipesView.symbol, "Chain tools into recipes",
                    "Press New Recipe on the home screen to run several tools in a row, such as resize, convert, then zip.")
                tip("pin", "Pin your favorites",
                    "Right-click any tool and choose Add to Quick Start. Pinned tools also appear in the menu bar icon.")
                ffmpegRow
            }
            .frame(maxWidth: 440)

            Button { dismiss() } label: { Text("Continue").frame(minWidth: 160) }
                .buttonStyle(.glassProminent).controlSize(.large)
                .keyboardShortcut(.defaultAction)
        }
        .padding(36)
        .frame(width: 540)
        .onDisappear { UserDefaults.standard.set(true, forKey: Self.seenKey) }
    }

    private func tip(_ symbol: String, _ title: String, _ detail: String) -> some View {
        HStack(alignment: .top, spacing: 14) {
            Image(systemName: symbol)
                .font(.system(size: 20)).foregroundStyle(Color.app)
                .frame(width: 28)
            VStack(alignment: .leading, spacing: 3) {
                Text(title).font(.headline)
                Text(detail).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            }
        }
    }

    /// Most video and audio tools need FFmpeg. Offer it here instead of on the first failed tool.
    @ViewBuilder private var ffmpegRow: some View {
        let _ = refresh
        if FFmpeg.path == nil {
            HStack(alignment: .top, spacing: 14) {
                Image(systemName: "shippingbox").font(.system(size: 20)).foregroundStyle(.orange).frame(width: 28)
                VStack(alignment: .leading, spacing: 6) {
                    Text("Video and audio tools need FFmpeg").font(.headline)
                    if Brew.path("brew") == nil {
                        Text("It's free. Install Homebrew from brew.sh first, then install FFmpeg from Setup.")
                            .foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                    } else {
                        Text("It's free and installs with Homebrew in a minute or two.")
                            .foregroundStyle(.secondary)
                        HStack {
                            Button("Install FFmpeg") { Task { await install() } }
                                .buttonStyle(.bordered).disabled(installing)
                            if installing { ProgressView().controlSize(.small); Text("Installing…").foregroundStyle(.secondary) }
                        }
                        if let installError { Text(installError).foregroundStyle(.red).font(.callout) }
                    }
                }
            }
        }
    }

    private func install() async {
        guard let brew = Brew.path("brew") else { return }
        installing = true; installError = nil
        defer { installing = false; refresh += 1 }
        do { try await Shell.run(brew, ["install", "ffmpeg"]) }
        catch { installError = "Couldn't install FFmpeg: \(error.localizedDescription)" }
    }
}

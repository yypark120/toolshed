import SwiftUI
import ToolshedCore
import UniformTypeIdentifiers

struct HomeView: View {
    @Environment(AppModel.self) private var model
    @State private var isDropTargeted = false
    @Namespace private var glassSpace

    private var isSearching: Bool { !model.query.isEmpty || !model.droppedFiles.isEmpty }

    /// The tools the home page leads with, one hero card each.
    static let featuredIDs = ["compress-video", "remove-background", "blur-faces", "merge-pdfs", "download-video", "transcribe"]

    var body: some View {
        let featured = Self.featuredIDs.compactMap(model.catalog.tool(id:))
        ScrollView {
            VStack(alignment: .leading, spacing: 64) {
                // Hero: a big title with the pitch beside it, like the top of apple.com/apps.
                VStack(alignment: .leading, spacing: 30) {
                    ViewThatFits(in: .horizontal) {
                        HStack(alignment: .top, spacing: 48) {
                            heroTitle
                            Spacer(minLength: 0)
                            heroPitch.frame(width: 360, alignment: .leading).padding(.top, 14)
                        }
                        VStack(alignment: .leading, spacing: 14) { heroTitle; heroPitch }
                    }

                    // One glass container, so the results pour out of the search bar and melt
                    // back into it as you type and clear, instead of popping in as a separate panel.
                    GlassEffectContainer(spacing: 18) {
                        VStack(spacing: 12) {
                            IntentSearchBar()
                                .glassEffectID("search", in: glassSpace)
                            if isSearching {
                                SearchResultsPanel()
                                    .glassEffectID("results", in: glassSpace)
                            }
                        }
                    }
                    .frame(maxWidth: 760)
                    .animation(.smooth(duration: 0.35), value: isSearching)
                }
                .padding(.horizontal, 40)
                .padding(.top, 30)

                if !isSearching {
                    VStack(alignment: .leading, spacing: 4) {
                        DuoHeadline(lead: "The essentials.", rest: "Start with the tools people reach for most.", size: 34)
                            .padding(.horizontal, 40)
                        Gallery(items: featured) { tool in
                            Button { model.open(tool) } label: { FeatureCard(tool: tool) }
                                .buttonStyle(.plain)
                        }
                    }

                    ForEach(ToolCategory.allCases) { category in
                        ToolSection(category: category, tools: model.catalog.tools(in: category))
                    }

                    PrivacyBanner()
                        .padding(.horizontal, 40)
                }
            }
            .padding(.bottom, 56)
            .frame(maxWidth: 1320, alignment: .leading)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .navigationTitle("Toolshed")
        // The page has its own big title, so the window doesn't repeat it (like the App Store).
        .toolbar(removing: .title)
        .dropDestination(for: URL.self) { urls, _ in
            model.droppedFiles = urls
            model.highlighted = 0
            return true
        } isTargeted: { targeted in withAnimation(.smooth(duration: 0.2)) { isDropTargeted = targeted } }
        .overlay {
            if isDropTargeted {
                ZStack {
                    RoundedRectangle(cornerRadius: 28)
                        .strokeBorder(Color.accentColor, style: StrokeStyle(lineWidth: 2.5, dash: [10, 6]))
                    Label("Drop to see tools for these files", systemImage: "arrow.down.doc")
                        .font(.title3.weight(.medium))
                        .padding(.horizontal, 22).padding(.vertical, 14)
                        .glassEffect(.regular.tint(.accentColor.opacity(0.25)), in: .capsule)
                }
                .padding(12)
                .allowsHitTesting(false)
                .transition(.opacity)
            }
        }
    }
}

extension HomeView {
    private var heroTitle: some View {
        Text("Toolshed").displayFont(80).fixedSize()
    }

    private var heroPitch: some View {
        Text("Convert, compress, and clean up anything on your Mac. \(model.catalog.tools.count) tools that run entirely on this Mac.")
            .font(.system(size: 21, weight: .semibold))
            .tracking(AppleType.tracking(for: 21))
            .fixedSize(horizontal: false, vertical: true)
    }
}

/// A hero card for the essentials gallery: dark, lit from above in the category's color,
/// with the icon, name and description centered, like the feature heroes on apple.com/apps.
struct FeatureCard: View {
    let tool: Tool
    @State private var hovering = false
    @State private var hovers = 0

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: 32, style: .continuous)
        VStack(spacing: 14) {
            ToolIcon(tool: tool, size: 84, bounce: hovers)
                .padding(.bottom, 4)
            Text(tool.name).displayFont(44)
                .lineLimit(1).minimumScaleFactor(0.7)
            Text(tool.summary)
                .font(.system(size: 16, weight: .medium))
                .foregroundStyle(.white.opacity(0.9))
                .multilineTextAlignment(.center)
                .lineLimit(2)
                .frame(maxWidth: 420)
            HStack(spacing: 18) {
                Text("Open")
                    .font(.system(size: 14, weight: .semibold))
                    .foregroundStyle(.black)
                    .padding(.horizontal, 16).padding(.vertical, 7)
                    .background(.white, in: .capsule)
                Text(tool.category.title)
                    .font(.system(size: 14))
                    .foregroundStyle(.white.opacity(0.85))
            }
            .padding(.top, 6)
        }
        .foregroundStyle(.white)
        .padding(32)
        .frame(width: 620, height: 380)
        .background {
            shape.fill(Color(white: 0.07))
            shape.fill(RadialGradient(colors: [tool.category.tint.opacity(0.85), tool.category.tint.opacity(0.18), .clear],
                                      center: .top, startRadius: 10, endRadius: 420))
            shape.fill(LinearGradient(colors: [.clear, .black.opacity(0.35)], startPoint: .center, endPoint: .bottom))
        }
        .clipShape(shape)
        .overlay { shape.strokeBorder(.white.opacity(0.1), lineWidth: 0.5) }
        .scaleEffect(hovering ? 1.015 : 1)
        .animation(.spring(response: 0.35, dampingFraction: 0.8), value: hovering)
        .contentShape(shape)
        .onHover { h in hovering = h; if h { hovers += 1 } }
    }
}

/// The closing statement, in the style of Apple's "Privacy. That's iPhone." banners.
struct PrivacyBanner: View {
    var body: some View {
        VStack(spacing: 16) {
            Image(systemName: "lock.shield.fill")
                .font(.system(size: 44, weight: .medium))
                .foregroundStyle(LinearGradient(colors: [.blue, .indigo], startPoint: .top, endPoint: .bottom))
            Text("Private by design.").displayFont(48)
            Text("Every tool runs on this Mac. No accounts, no uploads, no cloud.\nWhat you drop in stays with you.")
                .font(.system(size: 19))
                .foregroundStyle(AppleType.gray)
                .multilineTextAlignment(.center)
        }
        .frame(maxWidth: .infinity)
        .padding(.vertical, 56)
        .padding(.horizontal, 24)
        .glassEffect(.regular, in: .rect(cornerRadius: 32, style: .continuous))
    }
}

struct IntentSearchBar: View {
    @Environment(AppModel.self) private var model
    @FocusState private var focused: Bool

    var body: some View {
        @Bindable var model = model
        HStack(spacing: 12) {
            Image(systemName: "sparkle.magnifyingglass")
                .font(.title2)
                .foregroundStyle(.secondary)

            TextField("I need to…", text: $model.query)
                .textFieldStyle(.plain)
                .font(.system(size: 22))
                .focused($focused)
                .onSubmit { model.openFromSearch(at: model.highlighted) }
                .onKeyPress(.downArrow) { move(1); return .handled }
                .onKeyPress(.upArrow) { move(-1); return .handled }
                .onKeyPress(.escape) {
                    model.query = ""; model.droppedFiles = []
                    return .handled
                }
                .onChange(of: model.query) { model.highlighted = 0 }

            ForEach(model.droppedFiles.prefix(2), id: \.self) { url in
                FileChip(url: url) { model.droppedFiles.removeAll { $0 == url } }
            }
            if model.droppedFiles.count > 2 {
                Text("+\(model.droppedFiles.count - 2)").foregroundStyle(.secondary)
            }
        }
        .padding(.horizontal, 22)
        .padding(.vertical, 18)
        .glassEffect(.regular.interactive(), in: .capsule)
        .onAppear { focused = true }
        .onChange(of: model.searchFocusRequest) { focused = true }
    }

    private func move(_ delta: Int) {
        let count = model.results.count
        guard count > 0 else { return }
        model.highlighted = (model.highlighted + delta + count) % count
    }
}

struct FileChip: View {
    let url: URL
    let remove: () -> Void

    var body: some View {
        HStack(spacing: 6) {
            Image(nsImage: NSWorkspace.shared.icon(forFile: url.path))
                .resizable().frame(width: 18, height: 18)
            Text(url.lastPathComponent).lineLimit(1).truncationMode(.middle)
                .frame(maxWidth: 140)
            Button(action: remove) { Image(systemName: "xmark.circle.fill") }
                .buttonStyle(.plain)
                .foregroundStyle(.secondary)
        }
        .font(.callout)
        .padding(.horizontal, 10).padding(.vertical, 5)
        .glassEffect(.regular, in: .capsule)
    }
}

struct SearchResultsPanel: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        let results = model.results
        VStack(alignment: .leading, spacing: 4) {
            if results.isEmpty {
                VStack(spacing: 8) {
                    Image(systemName: "questionmark.circle").font(.largeTitle).foregroundStyle(.secondary)
                    Text("No tool matches that yet.").font(.headline)
                    Text("Press Return to log it, so the phrase list can learn it.")
                        .font(.callout).foregroundStyle(.secondary)
                }
                .frame(maxWidth: .infinity)
                .padding(28)
            } else {
                if model.query.isEmpty {
                    Text("Tools that can open \(model.droppedFiles.count == 1 ? "this file" : "these files")")
                        .font(.caption).foregroundStyle(.secondary)
                        .padding(.horizontal, 12).padding(.top, 6)
                }
                ForEach(Array(results.enumerated()), id: \.element.id) { index, result in
                    ResultRow(tool: result.tool, isHighlighted: index == model.highlighted)
                        .contentShape(.rect)
                        .onTapGesture { model.openFromSearch(at: index) }
                        .onHover { if $0 { model.highlighted = index } }
                }
            }
        }
        .padding(8)
        .glassEffect(.regular, in: .rect(cornerRadius: 24))
    }
}

struct ResultRow: View {
    let tool: Tool
    let isHighlighted: Bool

    var body: some View {
        HStack(spacing: 14) {
            ToolIcon(tool: tool, size: 36)
            VStack(alignment: .leading, spacing: 2) {
                HStack(spacing: 6) {
                    Text(tool.name).font(.headline)
                    if !ToolRegistry.isBuilt(tool.id) {
                        Text("Not built yet").font(.caption2).foregroundStyle(.secondary)
                            .padding(.horizontal, 6).padding(.vertical, 1)
                            .background(.quaternary, in: .capsule)
                    }
                }
                Text(tool.summary).font(.callout).foregroundStyle(.secondary).lineLimit(1)
            }
            Spacer()
            Text(tool.category.title).font(.caption).foregroundStyle(.tertiary)
            if isHighlighted { Image(systemName: "return").foregroundStyle(.secondary) }
        }
        .padding(.horizontal, 12).padding(.vertical, 9)
        .background {
            if isHighlighted {
                RoundedRectangle(cornerRadius: 16).fill(Color.accentColor.opacity(0.18))
            }
        }
    }
}

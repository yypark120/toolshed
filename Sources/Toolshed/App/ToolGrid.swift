import SwiftUI
import ToolshedCore

struct CategoryView: View {
    let category: ToolCategory
    @Environment(AppModel.self) private var model

    var body: some View {
        ScrollView {
            ToolSection(category: category, tools: model.catalog.tools(in: category), showsHeader: false)
                .padding(32)
        }
        .navigationTitle(category.title)
        .navigationSubtitle("\(model.catalog.tools(in: category).count) tools")
    }
}

struct ToolSection: View {
    let category: ToolCategory
    let tools: [Tool]
    var showsHeader = true
    @Environment(AppModel.self) private var model

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            if showsHeader {
                Label(category.title, systemImage: category.symbol)
                    .font(.title3.weight(.semibold))
                    .padding(.leading, 4)
            }
            GlassEffectContainer(spacing: 14) {
                LazyVGrid(columns: [GridItem(.adaptive(minimum: 220), spacing: 14)], spacing: 14) {
                    ForEach(tools) { tool in
                        Button { model.open(tool) } label: { ToolCard(tool: tool) }
                            .buttonStyle(.plain)
                    }
                }
            }
        }
    }
}

struct ToolCard: View {
    let tool: Tool
    @State private var hovers = 0

    var body: some View {
        let built = ToolRegistry.isBuilt(tool.id)
        HStack(alignment: .top, spacing: 12) {
            ToolIcon(tool: tool, size: 34, bounce: hovers)
            VStack(alignment: .leading, spacing: 3) {
                Text(tool.name).font(.headline).lineLimit(1)
                Text(tool.summary).font(.caption).foregroundStyle(.secondary)
                    .lineLimit(2, reservesSpace: true)
            }
            Spacer(minLength: 0)
        }
        .padding(14)
        .opacity(built ? 1 : 0.55)
        .contentShape(.rect)
        .glassEffect(.regular.interactive(), in: .rect(cornerRadius: 18))
        // The symbol gives a small bounce on hover, like Dock and toolbar icons.
        .onHover { if $0 { hovers += 1 } }
    }
}

struct ToolIcon: View {
    let tool: Tool
    var size: CGFloat = 34
    var bounce = 0

    var body: some View {
        Image(systemName: tool.symbol)
            .font(.system(size: size * 0.46, weight: .medium))
            .symbolEffect(.bounce, value: bounce)
            .foregroundStyle(.white)
            .frame(width: size, height: size)
            .background(tool.category.tint.gradient, in: .rect(cornerRadius: size * 0.28, style: .continuous))
            // A thin light rim, like app icons and widgets on macOS 26.
            .overlay {
                RoundedRectangle(cornerRadius: size * 0.28, style: .continuous)
                    .strokeBorder(.white.opacity(0.22), lineWidth: 0.5)
            }
    }
}

extension ToolCategory {
    var tint: Color {
        switch self {
        case .video: .pink
        case .audio: .orange
        case .images: .purple
        case .docs: .red
        case .text: .teal
        case .files: .blue
        case .mac: .gray
        case .developer: .indigo
        }
    }
}

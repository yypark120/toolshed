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

    var body: some View {
        let built = ToolRegistry.isBuilt(tool.id)
        HStack(alignment: .top, spacing: 12) {
            ToolIcon(tool: tool, size: 34)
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
    }
}

struct ToolIcon: View {
    let tool: Tool
    var size: CGFloat = 34

    var body: some View {
        Image(systemName: tool.symbol)
            .font(.system(size: size * 0.46, weight: .medium))
            .foregroundStyle(.white)
            .frame(width: size, height: size)
            .background(tool.category.tint.gradient, in: .rect(cornerRadius: size * 0.28))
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

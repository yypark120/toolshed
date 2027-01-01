import SwiftUI
import ToolshedCore

/// A category page: a large bold title, like the App Store and Music, then every tool as a card.
struct CategoryView: View {
    let category: ToolCategory
    @Environment(AppModel.self) private var model

    var body: some View {
        let tools = model.catalog.tools(in: category)
        ScrollView {
            VStack(alignment: .leading, spacing: 24) {
                VStack(alignment: .leading, spacing: 2) {
                    Text(category.title).font(.system(size: 34, weight: .bold))
                    Text("\(tools.count) tools").font(.title3).foregroundStyle(AppleType.gray)
                }
                .padding(.top, 20)

                LazyVGrid(columns: [GridItem(.adaptive(minimum: 210, maximum: 260), spacing: 16)],
                          alignment: .leading, spacing: 16) {
                    ForEach(tools) { tool in
                        Button { model.open(tool) } label: {
                            ToolArtCard(tool: tool)
                        }
                        .buttonStyle(.plain)
                        .contextMenu { PinButton(tool: tool) }
                    }
                }
            }
            .padding(.horizontal, 32)
            .padding(.bottom, 40)
            .frame(maxWidth: 1240, alignment: .leading)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .navigationTitle(category.title)
        .toolbar(removing: .title)
    }
}

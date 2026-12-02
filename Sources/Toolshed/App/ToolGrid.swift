import SwiftUI
import ToolshedCore

/// A category page: a big two-tone headline, then every tool as a gallery card.
struct CategoryView: View {
    let category: ToolCategory
    @Environment(AppModel.self) private var model

    var body: some View {
        let tools = model.catalog.tools(in: category)
        ScrollView {
            VStack(alignment: .leading, spacing: 34) {
                VStack(alignment: .leading, spacing: 18) {
                    Image(systemName: category.symbol)
                        .font(.system(size: 30, weight: .semibold))
                        .foregroundStyle(category.gradient)
                    DuoHeadline(lead: "\(category.title).", rest: category.tagline, size: 56)
                    Text("\(tools.count) tools")
                        .font(.system(size: 17))
                        .foregroundStyle(AppleType.gray)
                }
                .padding(.top, 28)

                LazyVGrid(columns: [GridItem(.adaptive(minimum: 240, maximum: 300), spacing: 20)],
                          alignment: .leading, spacing: 20) {
                    ForEach(tools) { tool in
                        Button { model.open(tool) } label: {
                            ToolArtCard(tool: tool, width: 240, height: 300)
                        }
                        .buttonStyle(.plain)
                    }
                }
            }
            .padding(.horizontal, 40)
            .padding(.bottom, 48)
            .frame(maxWidth: 1320, alignment: .leading)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .navigationTitle(category.title)
        .navigationSubtitle("\(tools.count) tools")
    }
}

/// One category on the home screen: its two-tone headline and a side-scrolling gallery.
struct ToolSection: View {
    let category: ToolCategory
    let tools: [Tool]
    @Environment(AppModel.self) private var model

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack(alignment: .firstTextBaseline) {
                DuoHeadline(lead: "\(category.title).", rest: category.tagline, size: 34)
                Spacer(minLength: 16)
                ArrowLink(title: "See all \(tools.count)", symbol: "chevron.right") {
                    model.sidebarClicked(.category(category))
                }
            }
            .padding(.horizontal, 40)

            Gallery(items: tools) { tool in
                Button { model.open(tool) } label: { ToolArtCard(tool: tool) }
                    .buttonStyle(.plain)
            }
        }
    }
}

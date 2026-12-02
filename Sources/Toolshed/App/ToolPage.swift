import SwiftUI
import ToolshedCore

struct ToolPage: View {
    let tool: Tool
    @Environment(AppModel.self) private var model
    /// Files handed to this page, tagged with the exact tool and visit they were sent for.
    /// SwiftUI can reuse a page's state when you jump from one tool straight to another, so
    /// the tag stops a tool from ever showing (or running on) the previous tool's files.
    @State private var loaded: (key: String, files: [URL])?

    private var visitKey: String { "\(tool.id)|\(model.pageToken)" }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 22) {
                // Product-page header: the icon, a category eyebrow in its color, a big name.
                VStack(spacing: 12) {
                    ToolIcon(tool: tool, size: 96)
                        .padding(.bottom, 6)
                    Text(tool.category.title)
                        .font(.system(size: 17, weight: .semibold))
                        .foregroundStyle(tool.category.gradient)
                    Text(tool.name).displayFont(56)
                        .multilineTextAlignment(.center)
                    Text(tool.summary)
                        .font(.system(size: 21))
                        .tracking(AppleType.tracking(for: 21))
                        .foregroundStyle(AppleType.gray)
                        .multilineTextAlignment(.center)
                        .frame(maxWidth: 620)
                }
                .frame(maxWidth: .infinity)
                .padding(.top, 20)
                .padding(.bottom, 18)

                if let loaded, loaded.key == visitKey {
                    if let view = ToolRegistry.view(for: tool.id, files: loaded.files) {
                        // A fresh identity per visit, so the tool's own state starts clean too.
                        view.id(visitKey)
                    } else {
                        NotBuiltView(tool: tool)
                    }
                }
            }
            .padding(32)
            .frame(maxWidth: 960, alignment: .leading)
            .frame(maxWidth: .infinity)
        }
        // A soft glow of the category's color behind the header, like a product-page hero.
        .background(alignment: .top) {
            RadialGradient(colors: [tool.category.tint.opacity(0.32), .clear],
                           center: .top, startRadius: 0, endRadius: 520)
                .frame(height: 520)
                .ignoresSafeArea()
                .allowsHitTesting(false)
        }
        .navigationTitle(tool.name)
        .task(id: visitKey) { loaded = (visitKey, model.takePendingFiles(for: tool.id)) }
    }
}

struct NotBuiltView: View {
    let tool: Tool

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            Label("Not built yet", systemImage: "hammer")
                .font(.headline)
            Text("This tool is in the catalog and search already finds it. Its implementation comes in a later batch.")
                .foregroundStyle(.secondary)
            if let dep = ToolRegistry.dependency(for: tool.id) {
                Text("It will need a free Homebrew package: `brew install \(dep)`")
                    .font(.callout)
            }
        }
        .padding(20)
        .frame(maxWidth: .infinity, alignment: .leading)
        .glassEffect(.regular, in: .rect(cornerRadius: 20))
    }
}

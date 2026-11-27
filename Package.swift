// swift-tools-version: 6.2
import PackageDescription

let package = Package(
    name: "Toolshed",
    platforms: [.macOS(.v26)],
    targets: [
        // Catalog loading + the offline "I need to…" search engine. No UI, no AI.
        .target(name: "ToolshedCore", path: "Sources/ToolshedCore"),
        // The SwiftUI app.
        .executableTarget(
            name: "Toolshed",
            dependencies: ["ToolshedCore"],
            path: "Sources/Toolshed",
            // AVKit isn't auto-linked when only SwiftUI's video bits reference it; without this,
            // any AVKit view crashes at runtime with "superclass metadata" errors.
            linkerSettings: [.linkedFramework("AVKit"), .linkedFramework("QuickLookThumbnailing")]
        ),
        // `swift run searchcheck` — regression tests for search quality.
        .executableTarget(
            name: "searchcheck",
            dependencies: ["ToolshedCore"],
            path: "Sources/searchcheck"
        ),
    ],
    swiftLanguageModes: [.v5]
)

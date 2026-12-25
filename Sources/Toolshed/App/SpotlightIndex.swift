import AppKit
import CryptoKit
import CoreSpotlight
import UniformTypeIdentifiers
import ToolshedCore

/// Puts every tool into macOS Spotlight. Typing "compress video" (or any phrase from the
/// catalog) in Spotlight shows the tool; choosing it opens Toolshed straight to that tool.
enum SpotlightIndex {
    static let domain = "local.toolshed.tools"
    private static let prefix = "tool:"

    /// Reindexes only when the catalog changed since last time (cheap check at launch).
    static func updateIfNeeded(_ catalog: Catalog) async {
        // Everything `item(for:)` uses.
        let text = catalog.tools.map {
            [$0.id, $0.name, $0.summary, $0.category.title, $0.symbol, $0.phrases.joined(separator: ";"),
             $0.keywords.joined(separator: ";"), $0.objects.joined(separator: ";")].joined(separator: "|")
        }.joined(separator: "\n") + "\nformat-v2"
        let signature = SHA256.hash(data: Data(text.utf8)).map { String(format: "%02x", $0) }.joined()
        let key = "spotlightSignature"
        if UserDefaults.standard.string(forKey: key) == signature { return }
        if (try? await reindex(catalog)) != nil { UserDefaults.standard.set(signature, forKey: key) }
    }

    static func reindex(_ catalog: Catalog) async throws {
        let index = CSSearchableIndex.default()
        try await index.deleteSearchableItems(withDomainIdentifiers: [domain])
        let items = catalog.tools.map { item(for: $0) }
        try await index.indexSearchableItems(items)
    }

    static func item(for tool: Tool, lastUsed: Date? = nil) -> CSSearchableItem {
        let attrs = CSSearchableItemAttributeSet(contentType: .application)
        attrs.title = tool.name
        attrs.displayName = tool.name
        attrs.contentDescription = "\(tool.summary)  ·  Toolshed › \(tool.category.title)"
        // Keywords carry the phrase database, so plain-English searches match too.
        var words = Set([tool.name, tool.category.title] + tool.keywords + tool.objects)
        words.formUnion(tool.phrases)
        attrs.keywords = Array(words)
        attrs.alternateNames = [tool.name, "Toolshed \(tool.name)"]
        attrs.thumbnailData = icon(for: tool)
        // Ranking signals: top hint, and recency for tools you actually use.
        attrs.rankingHint = 1.0
        if let lastUsed {
            attrs.lastUsedDate = lastUsed
            attrs.contentModificationDate = lastUsed
        }
        let item = CSSearchableItem(uniqueIdentifier: prefix + tool.id, domainIdentifier: domain, attributeSet: attrs)
        item.expirationDate = .distantFuture
        item.isUpdate = lastUsed != nil
        return item
    }

    /// Re-indexes one tool with a fresh "last used" date so Spotlight ranks it higher.
    static func markUsed(_ tool: Tool) {
        CSSearchableIndex.default().indexSearchableItems([item(for: tool, lastUsed: .now)])
    }

    static func toolID(from activity: NSUserActivity) -> String? {
        guard activity.activityType == CSSearchableItemActionType,
              let id = activity.userInfo?[CSSearchableItemActivityIdentifier] as? String, id.hasPrefix(prefix) else { return nil }
        return String(id.dropFirst(prefix.count))
    }

    /// The tool's symbol on its category color, same look as inside the app.
    private static func icon(for tool: Tool) -> Data? {
        let size = 128.0
        let image = NSImage(size: NSSize(width: size, height: size), flipped: false) { rect in
            let colors: [ToolCategory: NSColor] = [.video: .systemPink, .audio: .systemOrange, .images: .systemPurple,
                                                   .docs: .systemRed, .text: .systemTeal, .files: .systemBlue,
                                                   .mac: .systemGray, .developer: .systemIndigo]
            (colors[tool.category] ?? .systemGray).setFill()
            NSBezierPath(roundedRect: rect, xRadius: size * 0.24, yRadius: size * 0.24).fill()
            let config = NSImage.SymbolConfiguration(pointSize: size * 0.5, weight: .medium)
                .applying(NSImage.SymbolConfiguration(paletteColors: [.white]))
            if let symbol = NSImage(systemSymbolName: tool.symbol, accessibilityDescription: nil)?.withSymbolConfiguration(config) {
                let s = symbol.size
                symbol.draw(in: NSRect(x: (size - s.width) / 2, y: (size - s.height) / 2, width: s.width, height: s.height))
            }
            return true
        }
        guard let tiff = image.tiffRepresentation else { return nil }
        return NSBitmapImageRep(data: tiff)?.representation(using: .png, properties: [:])
    }
}

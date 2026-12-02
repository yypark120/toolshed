import SwiftUI
import AppKit

// Shared look for Toolshed, modeled on Apple's own Mac apps (System Settings, App Store,
// Spotlight). The catalog-aware pieces (icons, cards, shelves) are in App/DesignCards.swift;
// this file stays free of the catalog so the tool checks can compile it.

// MARK: - Type

enum AppleType {
    /// The gray for subtitles and descriptions. Apple's web gray
    /// (#86868B) is tuned for solid white or black pages; over Liquid Glass it's too faint, so
    /// this uses Apple's darker light-mode gray (#6E6E73) and a brighter gray in dark mode (#AEAEB2).
    static let gray = Color(nsColor: NSColor(name: "toolshedGray") { appearance in
        let dark = appearance.bestMatch(from: [.darkAqua, .aqua, .vibrantDark, .vibrantLight]).map { [.darkAqua, .vibrantDark].contains($0) } ?? false
        return dark ? NSColor(red: 0xAE / 255, green: 0xAE / 255, blue: 0xB2 / 255, alpha: 1)
                    : NSColor(red: 0x6E / 255, green: 0x6E / 255, blue: 0x73 / 255, alpha: 1)
    })

}

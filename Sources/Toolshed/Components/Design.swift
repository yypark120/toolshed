import SwiftUI
import AppKit

// Toolshed's design language, taken from Apple's own product pages (apple.com/apps, /macos):
// SF Pro Display headlines at large sizes with tight tracking, two-tone "Bold. Gray." section
// headers, app-icon "chiclets", tall gradient cards in side-scrolling galleries, and
// capsule buttons. Everything here is built from system fonts, colors and Liquid Glass.
// Type and small pieces live here (the tool checks compile them); the catalog-aware
// pieces (icons, cards, galleries) are in App/DesignCards.swift.

// MARK: - Type

enum AppleType {
    /// The gray for the second half of two-tone headlines and for subtitles. Apple's web gray
    /// (#86868B) is tuned for solid white or black pages; over Liquid Glass it's too faint, so
    /// this uses Apple's darker light-mode gray (#6E6E73) and a brighter gray in dark mode (#AEAEB2).
    static let gray = Color(nsColor: NSColor(name: "toolshedGray") { appearance in
        let dark = appearance.bestMatch(from: [.darkAqua, .aqua, .vibrantDark, .vibrantLight]).map { [.darkAqua, .vibrantDark].contains($0) } ?? false
        return dark ? NSColor(red: 0xAE / 255, green: 0xAE / 255, blue: 0xB2 / 255, alpha: 1)
                    : NSColor(red: 0x6E / 255, green: 0x6E / 255, blue: 0x73 / 255, alpha: 1)
    })

    /// Apple tightens tracking as type gets larger (80pt runs at about -1.5%).
    static func tracking(for size: CGFloat) -> CGFloat {
        size >= 64 ? -size * 0.015 : size >= 40 ? -size * 0.008 : size >= 24 ? -size * 0.004 : 0
    }
}

extension View {
    /// A display headline: SF Pro Display semibold with Apple's tight large-size tracking.
    func displayFont(_ size: CGFloat, weight: Font.Weight = .semibold) -> some View {
        font(.system(size: size, weight: weight)).tracking(AppleType.tracking(for: size))
    }
}

/// "**Video.** Cut, shrink, and convert in seconds." The bold lead in the primary color,
/// the rest in Apple's gray, as one run of text so it wraps naturally.
struct DuoHeadline: View {
    let lead: String
    let rest: String
    var size: CGFloat = 40

    var body: some View {
        (Text(lead + " ").foregroundStyle(.primary) + Text(rest).foregroundStyle(AppleType.gray))
            .displayFont(size)
            .fixedSize(horizontal: false, vertical: true)
    }
}

// MARK: - Small pieces

/// Apple's link-with-arrow CTA ("Learn more ↗").
struct ArrowLink: View {
    let title: String
    var symbol = "arrow.up.right"
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            HStack(spacing: 4) {
                Text(title)
                Image(systemName: symbol).font(.system(size: 11, weight: .semibold))
            }
            .font(.system(size: 15, weight: .regular))
        }
        .buttonStyle(.plain)
        .foregroundStyle(Color.accentColor)
    }
}

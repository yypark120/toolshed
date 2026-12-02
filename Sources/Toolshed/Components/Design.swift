import SwiftUI
import ToolshedCore

// Toolshed's design language, taken from Apple's own product pages (apple.com/apps, /macos):
// SF Pro Display headlines at large sizes with tight tracking, two-tone "Bold. Gray." section
// headers, app-icon "chiclets", tall gradient cards in side-scrolling galleries, and
// capsule buttons. Everything here is built from system fonts, colors and Liquid Glass.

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

// MARK: - Category art direction

extension ToolCategory {
    /// The short line that follows the category name in its headline.
    var tagline: String {
        switch self {
        case .video: "Cut, shrink, and convert in seconds."
        case .audio: "Clean up, trim, and convert any sound."
        case .images: "Every photo fix, one drop away."
        case .docs: "PDFs and documents, handled."
        case .text: "Read it. Write it. Say it."
        case .files: "Everything in its place."
        case .mac: "Tune up the Mac itself."
        case .developer: "The utilities you reach for daily."
        }
    }

    /// Two hues per category, for icons and card backgrounds.
    var gradientColors: [Color] {
        func c(_ r: Double, _ g: Double, _ b: Double) -> Color { Color(red: r, green: g, blue: b) }
        switch self {
        case .video: return [c(1.00, 0.36, 0.48), c(0.93, 0.16, 0.38)]
        case .audio: return [c(1.00, 0.60, 0.12), c(0.96, 0.36, 0.06)]
        case .images: return [c(0.78, 0.42, 0.98), c(0.48, 0.28, 0.92)]
        case .docs: return [c(1.00, 0.42, 0.36), c(0.88, 0.18, 0.22)]
        case .text: return [c(0.30, 0.86, 0.62), c(0.05, 0.62, 0.52)]
        case .files: return [c(0.35, 0.72, 1.00), c(0.04, 0.45, 0.98)]
        case .mac: return [c(0.62, 0.64, 0.70), c(0.34, 0.36, 0.42)]
        case .developer: return [c(0.48, 0.46, 0.98), c(0.24, 0.20, 0.66)]
        }
    }

    var gradient: LinearGradient {
        LinearGradient(colors: gradientColors, startPoint: .top, endPoint: .bottom)
    }

    var tint: Color { gradientColors[1] }
}

// MARK: - App-icon chiclet

/// A tool's icon drawn like a macOS app icon: a continuous-corner squircle with a top-lit
/// gradient, a soft inner highlight, a hairline rim and a small drop shadow.
struct ToolIcon: View {
    let tool: Tool
    var size: CGFloat = 34
    var bounce = 0

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: size * 0.2237, style: .continuous)
        Image(systemName: tool.symbol)
            .font(.system(size: size * 0.48, weight: .semibold))
            .symbolRenderingMode(.hierarchical)
            .foregroundStyle(.white)
            .symbolEffect(.bounce, value: bounce)
            .shadow(color: .black.opacity(0.18), radius: size * 0.02, y: size * 0.015)
            .frame(width: size, height: size)
            .background {
                shape.fill(tool.category.gradient)
                // Light from above, like the glass sheen on macOS 26 icons.
                shape.fill(LinearGradient(colors: [.white.opacity(0.28), .clear],
                                          startPoint: .top, endPoint: .center))
            }
            .overlay { shape.strokeBorder(.white.opacity(0.25), lineWidth: max(0.5, size / 120)) }
            .shadow(color: .black.opacity(0.22), radius: size * 0.06, y: size * 0.03)
    }
}

// MARK: - Gallery card

/// A tall gradient card, like the app cards on apple.com/apps: icon and name at the top,
/// a short description, an Open button, and the tool's symbol as artwork on a pane of glass.
struct ToolArtCard: View {
    let tool: Tool
    var width: CGFloat = 260
    var height: CGFloat = 320
    @State private var hovering = false
    @State private var hovers = 0

    var body: some View {
        let built = ToolRegistry.isBuilt(tool.id)
        let shape = RoundedRectangle(cornerRadius: 28, style: .continuous)
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 10) {
                ToolIcon(tool: tool, size: 34, bounce: hovers)
                Text(tool.name)
                    .displayFont(21)
                    .lineLimit(2)
                    .minimumScaleFactor(0.8)
            }
            Text(tool.summary)
                .font(.system(size: 13.5, weight: .medium))
                .foregroundStyle(.white.opacity(0.96))
                .lineLimit(3)
                .fixedSize(horizontal: false, vertical: true)
            Text(built ? "Open" : "Coming soon")
                .font(.system(size: 12, weight: .semibold))
                .padding(.horizontal, 12).padding(.vertical, 5)
                .background(.black.opacity(0.82), in: .capsule)
                .padding(.top, 2)
            Spacer(minLength: 8)
            // Artwork: the tool's symbol, large, behind real clear glass.
            Image(systemName: tool.symbol)
                .font(.system(size: height * 0.2, weight: .medium))
                .symbolRenderingMode(.hierarchical)
                .foregroundStyle(.white)
                .symbolEffect(.bounce, value: hovers)
                .frame(maxWidth: .infinity)
                .frame(height: height * 0.36)
                .glassEffect(.clear, in: .rect(cornerRadius: 20, style: .continuous))
        }
        .foregroundStyle(.white)
        // A faint shadow keeps white text crisp on the lighter, top end of each gradient.
        .shadow(color: .black.opacity(0.22), radius: 1.5, y: 0.5)
        .padding(20)
        .frame(width: width, height: height, alignment: .topLeading)
        .background {
            shape.fill(tool.category.gradient)
            shape.fill(RadialGradient(colors: [.white.opacity(0.12), .clear],
                                      center: .topLeading, startRadius: 0, endRadius: width))
        }
        .clipShape(shape)
        .overlay { shape.strokeBorder(.white.opacity(0.14), lineWidth: 0.5) }
        .opacity(built ? 1 : 0.6)
        .scaleEffect(hovering ? 1.025 : 1)
        .shadow(color: tool.category.tint.opacity(hovering ? 0.35 : 0.0), radius: 18, y: 10)
        .animation(.spring(response: 0.35, dampingFraction: 0.8), value: hovering)
        .contentShape(shape)
        .onHover { h in hovering = h; if h { hovers += 1 } }
    }
}

// MARK: - Gallery

/// A side-scrolling row of cards with Apple's round paddle buttons, so it works with a mouse
/// as well as a trackpad.
struct Gallery<Item: Identifiable, Card: View>: View where Item.ID == String {
    let items: [Item]
    var spacing: CGFloat = 18
    var inset: CGFloat = 40
    @ViewBuilder var card: (Item) -> Card
    @State private var position: String?

    var body: some View {
        VStack(alignment: .trailing, spacing: 14) {
            ScrollView(.horizontal) {
                LazyHStack(spacing: spacing) {
                    ForEach(items) { card($0).id($0.id) }
                }
                .scrollTargetLayout()
                .padding(.vertical, 14) // room for the hover lift and shadow
            }
            .scrollIndicators(.hidden)
            .scrollTargetBehavior(.viewAligned)
            .scrollPosition(id: $position, anchor: .leading)
            .contentMargins(.horizontal, inset, for: .scrollContent)
            .scrollClipDisabled()

            if items.count > 1 {
                HStack(spacing: 12) {
                    paddle("chevron.left", by: -2).disabled(index == 0)
                    paddle("chevron.right", by: 2).disabled(index >= items.count - 1)
                }
                .padding(.trailing, inset)
            }
        }
    }

    private var index: Int { items.firstIndex { $0.id == position } ?? 0 }

    private func paddle(_ symbol: String, by step: Int) -> some View {
        Button {
            let target = min(max(index + step, 0), items.count - 1)
            withAnimation(.smooth(duration: 0.45)) { position = items[target].id }
        } label: {
            Image(systemName: symbol)
                .font(.system(size: 15, weight: .semibold))
                .frame(width: 36, height: 36)
        }
        .buttonStyle(.glass)
        .buttonBorderShape(.circle)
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

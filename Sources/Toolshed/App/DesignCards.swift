import SwiftUI
import ToolshedCore

// MARK: - Category art direction

extension ToolCategory {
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
    /// Hovered or selected: the sheen brightens.
    var active = false
    /// Draw the symbol in, stroke by stroke, when the icon first appears (tool page headers).
    var drawsIn = false

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: size * 0.2237, style: .continuous)
        glyph
            .foregroundStyle(.white)
            .frame(width: size, height: size)
            .background {
                // The shadow belongs to the plain shape: shadowing the whole composed icon would
                // make SwiftUI re-render it offscreen every frame, which is what made scrolling lag.
                shape.fill(tool.category.gradient)
                    .shadow(color: .black.opacity(0.22), radius: size * 0.06, y: size * 0.03)
                // Light from above, like the glass sheen on macOS 26 icons.
                shape.fill(LinearGradient(colors: [.white.opacity(active ? 0.4 : 0.28), .clear],
                                          startPoint: .top, endPoint: .center))
            }
            .overlay { shape.strokeBorder(.white.opacity(0.25), lineWidth: max(0.5, size / 120)) }
            .animation(.easeOut(duration: 0.22), value: active)
    }

    @ViewBuilder private var glyph: some View {
        if drawsIn {
            DrawnSymbol(name: tool.symbol, drawsOnAppear: true, lineWidth: max(1, size / 50), duration: 1.0)
                .frame(width: size * 0.56, height: size * 0.56)
        } else {
            Image(systemName: tool.symbol)
                .font(.system(size: size * 0.48, weight: .semibold))
                .symbolRenderingMode(.hierarchical)
        }
    }
}

// MARK: - Gallery card

/// A compact tool card, like an App Store lockup on a colored tile: icon, name, a two-line
/// description and an Open button on a fixed grid, so every card lines up. The tool's
/// symbol sits large and faint in the corner as decoration.
struct ToolArtCard: View {
    let tool: Tool
    var width: CGFloat = 220
    var height: CGFloat = 168
    @State private var hovering = false
    /// Each hover draws the corner symbol again, stroke by stroke (a signature signs itself,
    /// a gauge sweeps in), then it fills and settles exactly where it started.
    @State private var draws = 0

    /// The corner symbol's size, as a fraction of the card height.
    static let symbolScale: CGFloat = 0.56
    /// Its size in points on a standard card, for tracing ahead of time.
    static let symbolSide: CGFloat = 168 * symbolScale

    var body: some View {
        let built = ToolRegistry.isBuilt(tool.id)
        let shape = RoundedRectangle(cornerRadius: 22, style: .continuous)
        VStack(alignment: .leading, spacing: 0) {
            ToolIcon(tool: tool, size: 36, active: hovering)
            Text(tool.name)
                .font(.system(size: 15, weight: .semibold))
                .lineLimit(1)
                .minimumScaleFactor(0.85)
                .padding(.top, 10)
            Text(tool.summary)
                .font(.system(size: 12, weight: .medium))
                .foregroundStyle(.white.opacity(0.92))
                .lineLimit(2, reservesSpace: true)
                .padding(.top, 3)
            Spacer(minLength: 8)
            Text(built ? "Open" : "Coming soon")
                .font(.system(size: 12, weight: .semibold))
                .padding(.horizontal, 12).padding(.vertical, 4)
                .background(.black.opacity(0.78), in: .capsule)
        }
        .foregroundStyle(.white)
        .padding(16)
        .frame(width: width, height: height, alignment: .topLeading)
        .background {
            ZStack(alignment: .bottomTrailing) {
                shape.fill(tool.category.gradient)
                shape.fill(RadialGradient(colors: [.white.opacity(0.12), .clear],
                                          center: .topLeading, startRadius: 0, endRadius: width))
                DrawnSymbol(name: tool.symbol, trigger: draws, lineWidth: 1.6, duration: 1.1)
                    .frame(width: height * Self.symbolScale, height: height * Self.symbolScale)
                    .foregroundStyle(.white.opacity(hovering ? 0.36 : 0.16))
                    .rotationEffect(.degrees(-8))
                    .offset(x: height * 0.12, y: height * 0.1)
                    .animation(.easeInOut(duration: 0.4), value: hovering)
            }
            .clipShape(shape)
            // Hover glow on the bare shape (cheap), not on the whole card.
            .background {
                // Only the hovered card carries a glow; resting cards have no shadow to render.
                if hovering {
                    shape.fill(tool.category.tint)
                        .shadow(color: tool.category.tint.opacity(0.35), radius: 12, y: 6)
                        .transition(.opacity)
                }
            }
        }
        .overlay { shape.strokeBorder(.white.opacity(0.14), lineWidth: 0.5) }
        .opacity(built ? 1 : 0.6)
        .offset(y: hovering ? -2 : 0)
        .animation(.smooth(duration: 0.25), value: hovering)
        .contentShape(shape)
        .onHover { h in
            hovering = h
            if h { draws += 1 }
        }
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
                GlassEffectContainer {
                    HStack(spacing: 12) {
                        paddle("chevron.left", by: -2).disabled(index == 0)
                        paddle("chevron.right", by: 2).disabled(index >= items.count - 1)
                    }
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


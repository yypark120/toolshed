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
    @State private var erased: Bool

    init(tool: Tool, size: CGFloat = 34, active: Bool = false, drawsIn: Bool = false) {
        self.tool = tool; self.size = size; self.active = active; self.drawsIn = drawsIn
        // Start hidden when drawing in, so it never flashes and then erases.
        _erased = State(initialValue: drawsIn)
    }

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: size * 0.2237, style: .continuous)
        Image(systemName: tool.symbol)
            .font(.system(size: size * 0.48, weight: .semibold))
            .symbolRenderingMode(.hierarchical)
            .foregroundStyle(.white)
            .shadow(color: .black.opacity(0.18), radius: size * 0.02, y: size * 0.015)
            .symbolEffect(.drawOff.byLayer, options: erased ? .speed(8) : .speed(0.9), isActive: erased)
            .frame(width: size, height: size)
            .background {
                shape.fill(tool.category.gradient)
                // Light from above, like the glass sheen on macOS 26 icons.
                shape.fill(LinearGradient(colors: [.white.opacity(active ? 0.4 : 0.28), .clear],
                                          startPoint: .top, endPoint: .center))
            }
            .overlay { shape.strokeBorder(.white.opacity(0.25), lineWidth: max(0.5, size / 120)) }
            .shadow(color: .black.opacity(0.22), radius: size * 0.06, y: size * 0.03)
            .animation(.easeOut(duration: 0.22), value: active)
            .task {
                guard drawsIn else { return }
                try? await Task.sleep(for: .milliseconds(150))
                erased = false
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
    /// The corner symbol is wiped and redrawn on hover, stroke by stroke (a signature signs
    /// itself, a gauge sweeps in). It moves with energy but eases; nothing springs.
    @State private var erased = false
    @State private var hidden = false
    @State private var redraw: Task<Void, Never>?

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
        .shadow(color: .black.opacity(0.2), radius: 1.5, y: 0.5)
        .padding(16)
        .frame(width: width, height: height, alignment: .topLeading)
        .background(alignment: .bottomTrailing) {
            Image(systemName: tool.symbol)
                .font(.system(size: height * 0.5, weight: .medium))
                .symbolRenderingMode(.hierarchical)
                .foregroundStyle(.white.opacity(hovering ? 0.34 : 0.15))
                // Erase fast while faded out, then draw in visibly: you only ever see it drawn.
                .symbolEffect(.drawOff.byLayer, options: erased ? .speed(8) : .speed(1), isActive: erased)
                .opacity(hidden ? 0 : 1)
                .rotationEffect(.degrees(hovering ? -2 : -8))
                .offset(x: height * 0.1, y: height * 0.12)
                .scaleEffect(hovering ? 1.1 : 1, anchor: .bottomTrailing)
                .animation(.easeInOut(duration: 0.45), value: hovering)
        }
        .background {
            shape.fill(tool.category.gradient)
            shape.fill(RadialGradient(colors: [.white.opacity(0.12), .clear],
                                      center: .topLeading, startRadius: 0, endRadius: width))
        }
        .clipShape(shape)
        .overlay { shape.strokeBorder(.white.opacity(0.14), lineWidth: 0.5) }
        .opacity(built ? 1 : 0.6)
        .offset(y: hovering ? -2 : 0)
        .shadow(color: tool.category.tint.opacity(hovering ? 0.3 : 0), radius: 12, y: 6)
        .animation(.smooth(duration: 0.25), value: hovering)
        .contentShape(shape)
        .onHover { h in
            hovering = h
            guard h else { return }
            // Don't restart a drawing that's still going; it always runs to the end.
            guard redraw == nil else { return }
            redraw = Task {
                withAnimation(.easeOut(duration: 0.12)) { hidden = true }
                try? await Task.sleep(for: .milliseconds(120))
                erased = true
                try? await Task.sleep(for: .milliseconds(160))
                withAnimation(.easeIn(duration: 0.2)) { hidden = false }
                erased = false
                try? await Task.sleep(for: .milliseconds(900))
                redraw = nil
            }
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


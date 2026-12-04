import SwiftUI
import AppKit

/// Makes the window itself a pane of real Liquid Glass.
///
/// SwiftUI's `.glassEffect` only refracts what's drawn inside the same window, and a material
/// background (`.ultraThinMaterial`) is a flat blur with no lensing. AppKit's `NSGlassEffectView`
/// is the system glass that Control Center and the Dock use: placed behind the content of a
/// non-opaque window it bends, blurs and tints the desktop behind the window, and it adapts its
/// tint to what's underneath. Everything else in the window (sidebar, cards, search bar) then
/// sits on top of real glass.
///
/// It always uses the standard (`.regular`) style with no tint of our own, so the system owns
/// how see-through it is: System Settings → Appearance → Liquid Glass (Clear ↔ Tinted) and
/// Accessibility → Reduce Transparency change this window exactly as they change Finder.
/// The `.clear` style is deliberately not offered: it's a fixed, see-through style meant for
/// small controls over photos and video, it ignores that slider, and text over it isn't legible.
struct WindowGlassBackground: NSViewRepresentable {
    func makeNSView(context: Context) -> GlassHost { GlassHost() }
    func updateNSView(_ view: GlassHost, context: Context) {}

    final class GlassHost: NSView {
        let glass = NSGlassEffectView()

        override init(frame: NSRect) {
            super.init(frame: frame)
            glass.style = .regular
            glass.tintColor = nil
            glass.frame = bounds
            glass.autoresizingMask = [.width, .height]
            addSubview(glass)
        }
        required init?(coder: NSCoder) { fatalError() }

        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            guard let window else { return }
            // The glass has to see past the window, so the window can't paint its own background.
            window.isOpaque = false
            window.backgroundColor = .clear
            matchCorners(window)
        }

        override func layout() {
            super.layout()
            if let window { matchCorners(window) }
        }

        /// Match the window's own corner curve, so no unglassed pixels show at the corners.
        private func matchCorners(_ window: NSWindow) {
            var radius: CGFloat = 0
            if #available(macOS 27, *), let radii = window.contentView?.effectiveCornerRadii {
                radius = max(radii.topLeft, radii.bottomLeft)
            }
            glass.cornerRadius = radius > 0 ? radius : 16
        }

        // Clicks go to the SwiftUI content, never to the background.
        override func hitTest(_ point: NSPoint) -> NSView? { nil }
    }
}

/// The window's glass plus a dimming layer, Apple's recipe for glass that sits behind text.
/// The glass still follows the system Liquid Glass setting; the dimming layer sets a contrast
/// floor so text never sits on a too-busy, too-bright background (the "fuzzy" look).
struct WindowBackdrop: View {
    @Environment(\.colorScheme) private var scheme
    @Environment(\.accessibilityReduceTransparency) private var reduceTransparency

    var body: some View {
        ZStack {
            WindowGlassBackground()
            // Reduce Transparency already makes the glass solid, so no extra layer then.
            if !reduceTransparency {
                Color(nsColor: .windowBackgroundColor)
                    .opacity(scheme == .dark ? 0.55 : 0.5)
            }
        }
        .ignoresSafeArea()
        .allowsHitTesting(false)
    }
}

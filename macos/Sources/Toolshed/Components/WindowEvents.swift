import SwiftUI
import AppKit

/// Two-finger swipes go back and forward, as in Safari, when "Swipe between pages" is on in
/// Trackpad settings. A chevron at the edge follows your fingers.
struct SwipeNavigation: ViewModifier {
    let canBack: () -> Bool
    let canForward: () -> Bool
    let back: () -> Void
    let forward: () -> Void

    /// How far the swipe has got: above zero is back, below is forward, ±1 is all the way.
    @State private var progress: CGFloat = 0
    @State private var monitor: Any?
    @State private var window: NSWindow?

    func body(content: Content) -> some View {
        content
            .overlay(alignment: .leading) { chevron("chevron.left", progress).offset(x: -44 + 56 * max(0, progress)) }
            .overlay(alignment: .trailing) { chevron("chevron.right", -progress).offset(x: 44 - 56 * max(0, -progress)) }
            .background(WindowReader { window = $0 })
            .onAppear {
                guard monitor == nil else { return }
                monitor = NSEvent.addLocalMonitorForEvents(matching: .scrollWheel) { event in
                    start(event) ? nil : event
                }
            }
            .onDisappear {
                if let monitor { NSEvent.removeMonitor(monitor) }
                monitor = nil
            }
    }

    private func chevron(_ symbol: String, _ amount: CGFloat) -> some View {
        Image(systemName: symbol)
            .font(.title2.weight(.semibold))
            .frame(width: 44, height: 44)
            .glassEffect(.regular, in: .circle)
            .opacity(min(1, Double(max(0, amount)) * 2))
            .allowsHitTesting(false)
            .accessibilityHidden(true)
    }

    /// Takes over a sideways scroll that has somewhere to go.
    private func start(_ event: NSEvent) -> Bool {
        let x = event.scrollingDeltaX
        guard NSEvent.isSwipeTrackingFromScrollEventsEnabled, event.phase == .began || event.phase == .changed,
              abs(x) > abs(event.scrollingDeltaY) * 1.5, progress == 0,
              let window, event.window === window, window.attachedSheet == nil,
              x > 0 ? canBack() : canForward(),
              !scrollsSideways(under: event, towardStart: x > 0) else { return false }
        let goingBack = x > 0
        event.trackSwipeEvent(options: .lockDirection, dampenAmountThresholdMin: goingBack ? 0 : -1,
                              max: goingBack ? 1 : 0) { amount, phase, complete, _ in
            MainActor.assumeIsolated {
                progress = amount
                // .ended means the swipe went far enough; a short one comes back as .cancelled.
                if phase == .ended { goingBack ? back() : forward() }
                if phase == .ended || complete { withAnimation(.easeOut(duration: 0.2)) { progress = 0 } }
            }
        }
        return true
    }

    /// Wide content under the pointer keeps the swipe until it reaches its edge.
    private func scrollsSideways(under event: NSEvent, towardStart: Bool) -> Bool {
        var view = event.window?.contentView?.hitTest(event.locationInWindow)
        while let here = view {
            if let scroll = here as? NSScrollView, let document = scroll.documentView {
                let visible = scroll.contentView.documentVisibleRect
                if towardStart ? visible.minX > 1 : visible.maxX < document.frame.width - 1 { return true }
            }
            view = here.superview
        }
        return false
    }
}

/// Clicking anywhere but another text box lets go of the one being typed in, as in System Settings.
struct ClickAway: ViewModifier {
    @State private var monitor: Any?
    @State private var window: NSWindow?

    func body(content: Content) -> some View {
        content
            .background(WindowReader { window = $0 })
            .onAppear {
                guard monitor == nil else { return }
                monitor = NSEvent.addLocalMonitorForEvents(matching: .leftMouseDown) { event in
                    release(event)
                    return event
                }
            }
            .onDisappear {
                if let monitor { NSEvent.removeMonitor(monitor) }
                monitor = nil
            }
    }

    private func release(_ event: NSEvent) {
        guard let window, event.window === window, window.firstResponder is NSText,
              let frame = window.contentView?.superview else { return }
        let hit = frame.hitTest(event.locationInWindow)
        // Scrolling a long box of text isn't leaving it.
        if hit is NSText || hit is NSTextField || hit is NSScroller { return }
        window.makeFirstResponder(nil)
    }
}

/// Turns the list's own selection highlight off, so a row can draw it in another color.
struct SelectionStyle: NSViewRepresentable {
    let drawsOwn: Bool

    func makeNSView(context: Context) -> Probe { Probe() }
    func updateNSView(_ view: Probe, context: Context) {
        view.drawsOwn = drawsOwn
        view.apply()
    }

    final class Probe: NSView {
        var drawsOwn = false
        private static var original: [ObjectIdentifier: NSTableView.SelectionHighlightStyle] = [:]

        override func viewDidMoveToWindow() { apply() }

        func apply() {
            var view = superview
            while let here = view, !(here is NSTableView) { view = here.superview }
            guard let table = view as? NSTableView else { return }
            let key = ObjectIdentifier(table)
            if drawsOwn, table.selectionHighlightStyle != .none {
                Self.original[key] = table.selectionHighlightStyle
                table.selectionHighlightStyle = .none
            } else if !drawsOwn, let style = Self.original.removeValue(forKey: key) {
                table.selectionHighlightStyle = style
            }
        }
    }
}

private struct WindowReader: NSViewRepresentable {
    let found: (NSWindow?) -> Void

    func makeNSView(context: Context) -> Probe { Probe(found: found) }
    func updateNSView(_ view: Probe, context: Context) {}

    final class Probe: NSView {
        let found: (NSWindow?) -> Void
        init(found: @escaping (NSWindow?) -> Void) {
            self.found = found
            super.init(frame: .zero)
        }
        required init?(coder: NSCoder) { fatalError() }
        override func viewDidMoveToWindow() {
            let window = window
            DispatchQueue.main.async { [found] in found(window) }
        }
    }
}

import SwiftUI
import AppKit
import AVKit
import PDFKit
import WebKit

/// Space opens the system's Quick Look on whatever result (or file) a tool page is showing. Views say
/// what they show with `quickLookable`; the one with the highest priority wins, then the newest.
@MainActor @Observable
final class QuickLookState {
    static let shared = QuickLookState()

    /// Bound to `.quickLookPreview`: non-nil while the panel is up.
    var shown: URL?
    private(set) var items: [URL] = []

    @ObservationIgnored private var targets: [(id: UUID, priority: Int, url: URL, items: [URL])] = []
    @ObservationIgnored private var monitor: Any?

    func set(_ id: UUID, priority: Int, url: URL?, items: [URL]) {
        remove(id)
        if let url { targets.append((id, priority, url, items.contains(url) ? items : [url])) }
    }

    func remove(_ id: UUID) { targets.removeAll { $0.id == id } }

    func open(_ url: URL, in items: [URL] = []) {
        self.items = items.contains(url) ? items : [url]
        shown = url
    }

    /// Returns false when there is nothing to show, so the key goes where it was going.
    private func openTarget() -> Bool {
        // `max` keeps the first of equals, so the list is reversed to prefer the newest.
        let existing = targets.reversed().filter { FileManager.default.fileExists(atPath: $0.url.path) }
        guard let target = existing.max(by: { $0.priority < $1.priority }) else { return false }
        open(target.url, in: target.items.filter { FileManager.default.fileExists(atPath: $0.path) })
        return true
    }

    func install() {
        guard monitor == nil else { return }
        monitor = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { event in
            let handled = MainActor.assumeIsolated {
                event.keyCode == 49 && !event.isARepeat
                    && event.modifierFlags.intersection([.command, .option, .control, .shift]).isEmpty
                    && Self.spaceIsFree(in: event.window) && QuickLookState.shared.openTarget()
            }
            return handled ? nil : event
        }
    }

    /// Space stays with text being typed, a focused button, a player, a PDF or a web page.
    private static func spaceIsFree(in window: NSWindow?) -> Bool {
        guard let window, window.identifier?.rawValue.hasPrefix("main") == true, window.attachedSheet == nil else { return false }
        if window.firstResponder is NSText { return false }
        var view = window.firstResponder as? NSView
        while let v = view {
            if v is NSButton || v is NSSlider || v is NSSegmentedControl || v is AVPlayerView || v is PDFView || v is WKWebView { return false }
            view = v.superview
        }
        return true
    }
}

private struct QuickLookTarget: ViewModifier {
    let url: URL?
    let items: [URL]
    let priority: Int
    @State private var id = UUID()

    func body(content: Content) -> some View {
        content
            .onAppear { update() }
            .onChange(of: url) { update() }
            .onChange(of: items) { update() }
            .onDisappear { QuickLookState.shared.remove(id) }
    }

    private func update() { QuickLookState.shared.set(id, priority: priority, url: url, items: items) }
}

extension View {
    func quickLookable(_ url: URL?, in items: [URL] = [], priority: Int) -> some View {
        modifier(QuickLookTarget(url: url, items: items, priority: priority))
    }

    /// Drags the file out like one in Finder, when `enabled`.
    @ViewBuilder func draggableFile(_ url: URL, enabled: Bool = true) -> some View {
        if enabled { draggable(url) } else { self }
    }
}

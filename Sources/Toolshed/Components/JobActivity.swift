import SwiftUI
import AppKit
import UserNotifications

extension EnvironmentValues {
    /// The tool a component is running in, for notifications ("Compress Video finished").
    @Entry var toolName: String = "Toolshed"
}

/// Keeps you posted on jobs while you're in another app: the Dock icon shows progress while
/// something runs, and a notification says when a long job is done.
@MainActor
enum JobActivity {
    /// Jobs shorter than this finish while you're still watching, so they don't notify.
    static let notifyAfter: TimeInterval = 8
    static let notifyKey = "notifyWhenDone"

    private static var running = 0
    private static var progress: Double?
    /// Jobs that finished while Toolshed was in the background, shown on the Dock until you come back.
    private static var unseen = 0
    private static var observer: NSObjectProtocol?

    static func begin() {
        running += 1
        progress = nil
        askOnce()
        watchActivation()
        updateDock()
    }

    /// Latest progress of the running job, 0…1. Only whole-percent changes touch the Dock.
    static func report(_ value: Double?) {
        let old = progress.map { Int($0 * 100) }, new = value.map { Int($0 * 100) }
        progress = value
        if old != new { updateDock() }
    }

    static func end(tool: String, saved: [URL], failed: Int, cancelled: Bool, started: Date) {
        running = max(0, running - 1)
        progress = nil
        defer { updateDock() }
        guard !cancelled, let app = NSApp, !app.isActive, Date().timeIntervalSince(started) >= notifyAfter else { return }
        unseen += 1
        NSApp.requestUserAttention(.informationalRequest)
        guard UserDefaults.standard.object(forKey: notifyKey) as? Bool ?? true else { return }

        let content = UNMutableNotificationContent()
        content.title = failed == 0 ? "\(tool) finished" : "\(tool) finished with problems"
        let n = saved.count
        content.body = switch (n, failed) {
        case (1, 0): "Saved \(saved[0].lastPathComponent)."
        case (_, 0): "Saved \(n) files."
        case (0, _): "None of the files could be processed."
        default: "Saved \(n) file\(n == 1 ? "" : "s"); \(failed) couldn't be processed."
        }
        content.sound = .default
        content.categoryIdentifier = NotificationHandler.category
        content.userInfo = ["paths": saved.map(\.path)]
        let request = UNNotificationRequest(identifier: UUID().uuidString, content: content, trigger: nil)
        UNUserNotificationCenter.current().add(request)
    }

    /// Asks for notification permission the first time a job starts, while you're looking,
    /// rather than when one finishes and you're not.
    private static func askOnce() {
        guard Bundle.main.bundleIdentifier != nil, !UserDefaults.standard.bool(forKey: "askedNotifications") else { return } // no bundle in the headless checks
        UserDefaults.standard.set(true, forKey: "askedNotifications")
        UNUserNotificationCenter.current().requestAuthorization(options: [.alert, .sound]) { _, _ in }
    }

    private static func watchActivation() {
        guard observer == nil else { return }
        observer = NotificationCenter.default.addObserver(forName: NSApplication.didBecomeActiveNotification,
                                                          object: nil, queue: .main) { _ in
            MainActor.assumeIsolated { unseen = 0; updateDock() }
        }
    }

    private static func updateDock() {
        guard let tile = NSApp?.dockTile else { return } // none in the headless checks
        if running > 0 {
            tile.badgeLabel = progress.map { "\(Int($0 * 100))%" } ?? "…"
        } else {
            tile.badgeLabel = unseen > 0 ? "\(unseen)" : nil
        }
    }
}

/// Handles clicks on "finished" notifications: the notification opens Toolshed, and its
/// Show in Finder button selects the saved files.
final class NotificationHandler: NSObject, UNUserNotificationCenterDelegate {
    static let shared = NotificationHandler()
    static let category = "jobFinished"
    static let reveal = "reveal"

    @MainActor static func install() {
        let center = UNUserNotificationCenter.current()
        center.delegate = shared
        let show = UNNotificationAction(identifier: reveal, title: "Show in Finder")
        center.setNotificationCategories([UNNotificationCategory(identifier: category, actions: [show], intentIdentifiers: [])])
    }

    func userNotificationCenter(_ center: UNUserNotificationCenter, didReceive response: UNNotificationResponse) async {
        let paths = response.notification.request.content.userInfo["paths"] as? [String] ?? []
        let action = response.actionIdentifier
        await MainActor.run {
            if action == Self.reveal, !paths.isEmpty {
                NSWorkspace.shared.activateFileViewerSelecting(paths.map { URL(fileURLWithPath: $0) })
            } else {
                NSApp.activate()
            }
        }
    }

    /// Toolshed in front: the results are already on screen, so stay quiet.
    func userNotificationCenter(_ center: UNUserNotificationCenter,
                                willPresent notification: UNNotification) async -> UNNotificationPresentationOptions { [] }
}

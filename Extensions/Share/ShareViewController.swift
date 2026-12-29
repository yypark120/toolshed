import AppKit
import ImageIO
import UniformTypeIdentifiers

/// "Toolshed" in the Share menu of Finder, Photos, Mail, Safari and others. It has no interface of its
/// own: it passes what was shared to the app and closes. Files open on the home screen with the tools
/// that fit them; a web link opens Web Page to PDF.
@objc(ShareViewController)
final class ShareViewController: NSViewController {
    override func loadView() { view = NSView(frame: .zero) }

    override func viewDidAppear() {
        super.viewDidAppear()
        Task { @MainActor in await forward() }
    }

    private func forward() async {
        let providers = (extensionContext?.inputItems as? [NSExtensionItem] ?? []).flatMap { $0.attachments ?? [] }
        var files: [URL] = [], link: URL?, problem: Error?
        for provider in providers {
            do {
                if provider.hasItemConformingToTypeIdentifier(UTType.fileURL.identifier) {
                    if let url = try await url(from: provider, type: .fileURL) { files.append(url) }
                } else if provider.hasItemConformingToTypeIdentifier(UTType.url.identifier) {
                    link = try await url(from: provider, type: .url)
                } else if let type = Self.fileType(of: provider) {
                    files.append(try await copy(from: provider, type: type))
                }
            } catch { problem = error }
        }
        do {
            if !files.isEmpty {
                // …/Toolshed.app/Contents/PlugIns/ToolshedShare.appex
                let app = Bundle.main.bundleURL.deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
                let configuration = NSWorkspace.OpenConfiguration()
                configuration.promptsUserIfNeeded = false
                // A sandboxed process may only open a file in an app that declares its type, and macOS
                // puts up an alert otherwise. Other files go by path, in a link.
                if files.allSatisfy({ Self.isDeclared($0, by: app) }) {
                    _ = try await NSWorkspace.shared.open(files, withApplicationAt: app, configuration: configuration)
                } else {
                    var request = URLComponents(string: "toolshed://files")!
                    request.queryItems = files.map { URLQueryItem(name: "path", value: $0.path) }
                    _ = try await NSWorkspace.shared.open(request.url!, configuration: configuration)
                }
            } else if let link, ["http", "https"].contains(link.scheme?.lowercased() ?? "") {
                var request = URLComponents(string: "toolshed://tool/webpage-to-pdf")!
                request.queryItems = [URLQueryItem(name: "link", value: link.absoluteString)]
                _ = try await NSWorkspace.shared.open(request.url!, configuration: NSWorkspace.OpenConfiguration())
            } else {
                throw problem ?? CocoaError(.featureUnsupported)
            }
            if let problem { throw problem }
            extensionContext?.completeRequest(returningItems: nil)
        } catch {
            NSLog("Toolshed share failed: %@", "\(error)")
            extensionContext?.cancelRequest(withError: error)
        }
    }

    private static func isDeclared(_ file: URL, by app: URL) -> Bool {
        let documents = Bundle(url: app)?.object(forInfoDictionaryKey: "CFBundleDocumentTypes") as? [[String: Any]] ?? []
        let declared = documents.flatMap { $0["LSItemContentTypes"] as? [String] ?? [] }.compactMap { UTType($0) }
        guard let type = try? file.resourceValues(forKeys: [.contentTypeKey]).contentType else { return false }
        return declared.contains { type.conforms(to: $0) }
    }

    /// The first offered type that names a kind of file, since apps also offer private data formats.
    private static func fileType(of provider: NSItemProvider) -> String? {
        let types = provider.registeredTypeIdentifiers
        return types.first { UTType($0)?.preferredFilenameExtension != nil } ?? types.first
    }

    private func url(from provider: NSItemProvider, type: UTType) async throws -> URL? {
        let item = try await provider.loadItem(forTypeIdentifier: type.identifier)
        if let url = item as? URL { return url }
        return (item as? Data).flatMap { URL(dataRepresentation: $0, relativeTo: nil) }
    }

    /// Photos and Mail hand over data, not a file of the user's, so it goes to Downloads for the tools
    /// to work on. Existing files are never replaced.
    private func copy(from provider: NSItemProvider, type: String) async throws -> URL {
        let downloads = FileManager.default.urls(for: .downloadsDirectory, in: .userDomainMask)[0]
            .resolvingSymlinksInPath() // the sandbox's Downloads is a link to the real one
        let suggested = provider.suggestedName
        return try await withCheckedThrowingContinuation { continuation in
            _ = provider.loadFileRepresentation(forTypeIdentifier: type) { source, error in
                continuation.resume(with: Result {
                    guard let source else { throw error ?? CocoaError(.fileReadUnknown) }
                    var ext = source.pathExtension
                    if ext.isEmpty { ext = UTType(type)?.preferredFilenameExtension ?? Self.imageExtension(of: source) ?? "" }
                    // AppKit hands over a bare image object as an archive of it, not as an image file.
                    var converted: Data?
                    if ext.isEmpty {
                        let archive = try Data(contentsOf: source)
                        let image = try NSKeyedUnarchiver.unarchivedObject(ofClass: NSImage.self, from: archive)
                        converted = image?.tiffRepresentation.flatMap { NSBitmapImageRep(data: $0)?.representation(using: .png, properties: [:]) }
                        guard converted != nil else { throw CocoaError(.featureUnsupported) }
                        ext = "png"
                    }
                    var base = (suggested ?? source.deletingPathExtension().lastPathComponent).replacingOccurrences(of: "/", with: "-")
                    if base.lowercased().hasSuffix(".\(ext.lowercased())") { base.removeLast(ext.count + 1) }
                    var target = downloads.appendingPathComponent("\(base).\(ext)"), n = 2
                    while FileManager.default.fileExists(atPath: target.path) {
                        target = downloads.appendingPathComponent("\(base) \(n).\(ext)"); n += 1
                    }
                    if let converted { try converted.write(to: target) } else { try FileManager.default.copyItem(at: source, to: target) }
                    return target
                })
            }
        }
    }

    nonisolated private static func imageExtension(of url: URL) -> String? {
        CGImageSourceCreateWithURL(url as CFURL, nil).flatMap(CGImageSourceGetType)
            .flatMap { UTType($0 as String)?.preferredFilenameExtension }
    }
}

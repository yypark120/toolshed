import SwiftUI
import CryptoKit
import UniformTypeIdentifiers

struct FolderPicker: View {
    let title: String
    @Binding var folder: URL?

    var body: some View {
        GlassPanel {
            HStack {
                Image(systemName: "folder").font(.title2).foregroundStyle(.secondary)
                Text(folder?.path(percentEncoded: false).replacingOccurrences(of: NSHomeDirectory(), with: "~") ?? title)
                    .font(.headline).lineLimit(1).truncationMode(.middle)
                Spacer()
                Button("Choose…") {
                    let panel = NSOpenPanel()
                    panel.canChooseDirectories = true; panel.canChooseFiles = false
                    if panel.runModal() == .OK { folder = panel.url }
                }.buttonStyle(.glass)
            }
        }
        .dropDestination(for: URL.self) { urls, _ in
            if let dir = urls.first(where: { $0.hasDirectoryPath }) { folder = dir }
            return true
        }
    }
}

// MARK: - Batch rename

struct BatchRenameTool: View {
    @State var files: [URL]
    @State private var find = ""
    @State private var replace = ""
    @State private var prefix = ""
    @State private var suffix = ""
    @AppStorage("BatchRenameTool.numbering") private var numbering = false
    @State private var baseName = ""
    @State private var start = 1
    @AppStorage("BatchRenameTool.digits") private var digits = 2
    @AppStorage("BatchRenameTool.caseStyle") private var caseStyle = "Keep"

    var body: some View {
        let plan = makePlan()
        VStack(spacing: 16) {
            FileBatchView(accepted: [.item], actionTitle: "Rename", files: $files, movesInputs: true) {
                Grid(alignment: .leading, horizontalSpacing: 12, verticalSpacing: 8) {
                    GridRow { Text("Find"); TextField("text to find", text: $find); Text("Replace with"); TextField("", text: $replace) }
                    GridRow { Text("Prefix"); TextField("", text: $prefix); Text("Suffix"); TextField("", text: $suffix) }
                }.textFieldStyle(.roundedBorder)
                Toggle("Replace names with numbered names", isOn: $numbering)
                if numbering {
                    HStack {
                        TextField("Base name, e.g. Trip", text: $baseName).textFieldStyle(.roundedBorder).frame(width: 200)
                        Stepper("Start at \(start)", value: $start, in: 0...100000)
                        Stepper("\(digits) digits", value: $digits, in: 1...6)
                    }
                }
                Picker("Case", selection: $caseStyle) { ForEach(["Keep", "lowercase", "UPPERCASE", "Title Case"], id: \.self) { Text($0) } }
                    .pickerStyle(.segmented)
            } process: { url in
                guard let target = plan.first(where: { $0.0 == url })?.1, target != url else { return url }
                try Self.rename(url, to: target)
                return target
            }
            if !plan.isEmpty {
                GlassPanel(title: "Preview") {
                    ForEach(plan.prefix(12), id: \.0) { old, new in
                        HStack {
                            Text(old.lastPathComponent).foregroundStyle(.secondary).lineLimit(1)
                            Image(systemName: "arrow.right").foregroundStyle(.tertiary)
                            Text(new.lastPathComponent).lineLimit(1)
                        }.font(.callout)
                    }
                    if plan.count > 12 { Text("…and \(plan.count - 12) more").foregroundStyle(.secondary) }
                }
            }
        }
    }

    /// Renames without overwriting. On a case-insensitive disk "photo.jpg" already "exists" when it is
    /// Photo.jpg itself, and that rename is fine.
    nonisolated static func rename(_ url: URL, to target: URL) throws {
        func number(_ u: URL) -> Int? { (try? FileManager.default.attributesOfItem(atPath: u.path))?[.systemFileNumber] as? Int }
        let caseOnly = url.lastPathComponent.lowercased() == target.lastPathComponent.lowercased() && number(url) == number(target)
        guard caseOnly || !FileManager.default.fileExists(atPath: target.path) else { throw ToolError("\(target.lastPathComponent) already exists.") }
        try FileManager.default.moveItem(at: url, to: target)
    }

    private func makePlan() -> [(URL, URL)] {
        files.enumerated().map { i, url in
            let ext = url.pathExtension
            var name = url.deletingPathExtension().lastPathComponent
            if numbering {
                let n = String(format: "%0\(digits)d", start + i)
                name = baseName.isEmpty ? n : "\(baseName) \(n)"
            }
            if !find.isEmpty { name = name.replacingOccurrences(of: find, with: replace) }
            switch caseStyle {
            case "lowercase": name = name.lowercased()
            case "UPPERCASE": name = name.uppercased()
            case "Title Case": name = name.capitalized
            default: break
            }
            name = prefix + name + suffix
            let newURL = url.deletingLastPathComponent().appendingPathComponent(name).appendingPathExtension(ext)
            return (url, newURL)
        }
    }
}

// MARK: - Find duplicates

struct FindDuplicatesTool: View {
    struct Group: Identifiable { let id = UUID(); let size: Int64; var files: [URL] }
    @State private var folder: URL?
    @State private var groups: [Group] = []
    @State private var scanning = false
    @State private var scanned = 0
    @State private var keep: [UUID: URL] = [:]
    @State private var message: String?

    var body: some View {
        VStack(spacing: 16) {
            FolderPicker(title: "Choose a folder to scan (subfolders included)", folder: $folder)
            HStack {
                if scanning { ProgressView().controlSize(.small); Text("Checked \(scanned) files…").foregroundStyle(.secondary) }
                if let message { Text(message).foregroundStyle(.secondary) }
                Spacer()
                Button("Find Duplicates") { Task { await scan() } }.buttonStyle(.glassProminent).controlSize(.large)
                    .disabled(folder == nil || scanning)
            }
            if !groups.isEmpty {
                let wasted = groups.reduce(Int64(0)) { $0 + $1.size * Int64($1.files.count - 1) }
                GlassPanel {
                    HStack {
                        Text("\(groups.count) sets of duplicates · \(ByteCountFormatter.string(fromByteCount: wasted, countStyle: .file)) reclaimable")
                            .font(.headline)
                        Spacer()
                        Button("Move Extras to Trash") { trashExtras() }.buttonStyle(.glassProminent)
                            .help("Keeps the selected copy in each set and moves the rest to the Trash (recoverable)")
                    }
                    Text("The selected file in each set is kept. Everything moves to the Trash, so you can put it back.")
                        .font(.caption).foregroundStyle(.secondary)
                    ScrollView {
                        LazyVStack(alignment: .leading, spacing: 12) {
                            ForEach(groups) { g in
                                VStack(alignment: .leading, spacing: 4) {
                                    Text("\(g.files.count) copies · \(ByteCountFormatter.string(fromByteCount: g.size, countStyle: .file)) each")
                                        .font(.caption).foregroundStyle(.secondary)
                                    ForEach(g.files, id: \.self) { f in
                                        HStack {
                                            Image(systemName: keep[g.id] == f ? "largecircle.fill.circle" : "circle")
                                                .foregroundStyle(keep[g.id] == f ? Color.accentColor : .secondary)
                                            Text(f.path.replacingOccurrences(of: folder?.path ?? "", with: "…"))
                                                .lineLimit(1).truncationMode(.middle)
                                            Spacer()
                                            Button { NSWorkspace.shared.activateFileViewerSelecting([f]) } label: { Image(systemName: "magnifyingglass") }
                                                .buttonStyle(.borderless)
                                        }
                                        .contentShape(.rect).onTapGesture { keep[g.id] = f }
                                    }
                                }
                                Divider()
                            }
                        }
                    }.frame(maxHeight: 460)
                }
            }
        }
    }

    private func scan() async {
        guard let folder else { return }
        scanning = true; groups = []; message = nil; scanned = 0
        defer { scanning = false }
        let found = await offMainNoThrow { Self.findDuplicates(in: folder) { n in Task { @MainActor in scanned = n } } }
        groups = found.sorted { $0.size * Int64($0.files.count) > $1.size * Int64($1.files.count) }
        keep = Dictionary(uniqueKeysWithValues: groups.map { ($0.id, $0.files.sorted { $0.path.count < $1.path.count }[0]) })
        if groups.isEmpty { message = "No duplicates found." }
    }

    /// Group by size first (cheap), then confirm with SHA-256 only where sizes collide.
    nonisolated static func findDuplicates(in folder: URL, progress: @escaping (Int) -> Void) -> [Group] {
        let keys: [URLResourceKey] = [.fileSizeKey, .isRegularFileKey, .isSymbolicLinkKey]
        guard let walker = FileManager.default.enumerator(at: folder, includingPropertiesForKeys: keys,
                                                          options: [.skipsHiddenFiles, .skipsPackageDescendants]) else { return [] }
        var bySize: [Int64: [URL]] = [:]
        var count = 0
        for case let url as URL in walker {
            guard let v = try? url.resourceValues(forKeys: Set(keys)), v.isRegularFile == true, v.isSymbolicLink != true,
                  let size = v.fileSize, size > 0 else { continue }
            bySize[Int64(size), default: []].append(url)
            count += 1
            if count % 500 == 0 { progress(count) }
        }
        var groups: [Group] = []
        for (size, urls) in bySize where urls.count > 1 {
            var byHash: [String: [URL]] = [:]
            for url in urls {
                guard let data = try? Data(contentsOf: url, options: .mappedIfSafe) else { continue }
                byHash[SHA256.hash(data: data).map { String(format: "%02x", $0) }.joined(), default: []].append(url)
            }
            for (_, same) in byHash where same.count > 1 { groups.append(Group(size: size, files: same)) }
        }
        progress(count)
        return groups
    }

    private func trashExtras() {
        var moved = 0
        for g in groups {
            for f in g.files where f != keep[g.id] {
                if (try? FileManager.default.trashItem(at: f, resultingItemURL: nil)) != nil { moved += 1 }
            }
        }
        groups = []
        message = "Moved \(moved) files to the Trash."
    }
}

func offMainNoThrow<T: Sendable>(_ work: @escaping @Sendable () -> T) async -> T {
    await Task.detached(priority: .userInitiated) { work() }.value
}

// MARK: - Zip & unzip

struct ZipUnzipTool: View {
    @State var files: [URL]
    static let archiveExts: Set<String> = ["zip", "rar", "7z", "tar", "gz", "tgz", "bz2", "xz", "tbz", "txz", "cpio", "iso", "lzma", "zst"]

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("Drop archives to extract them (zip, rar, 7z, tar.gz, iso…), or drop files and folders to zip them.")
                .foregroundStyle(.secondary)
            // Archives are extracted one by one, so each gets its own result; anything else is zipped together.
            FileBatchView(accepted: [.item], mode: files.allSatisfy(Self.isArchive) ? .each : .combine,
                          actionTitle: "Zip / Extract", files: $files,
                          process: { try await Self.extract($0) }, combine: { try await Self.zip($0) })
        }
    }

    static func isArchive(_ url: URL) -> Bool { archiveExts.contains(url.pathExtension.lowercased()) }

    /// macOS's bsdtar (libarchive) reads zip, rar, 7z, tar, gz, xz, iso and more.
    static func extract(_ archive: URL) async throws -> URL {
        var base = archive.deletingPathExtension()
        if base.pathExtension == "tar" { base = base.deletingPathExtension() }
        let dest = try OutputPath.folder(beside: base.appendingPathExtension("x"), suffix: "")
        do { try await Shell.run("/usr/bin/tar", ["-xf", archive.path, "-C", dest.path]) }
        catch {
            try? FileManager.default.removeItem(at: dest)
            throw ToolError("Couldn't extract (it may be encrypted or a newer RAR variant): \(error.localizedDescription)")
        }
        return dest
    }

    static func zip(_ urls: [URL]) async throws -> URL {
        let parent = urls[0].deletingLastPathComponent()
        let name = urls.count == 1 ? urls[0].deletingPathExtension().lastPathComponent : "Archive"
        let out = OutputPath.named(name, in: parent, ext: "zip")
        if urls.count == 1 {
            try await Shell.run("/usr/bin/ditto", ["-c", "-k", "--sequesterRsrc", "--keepParent", urls[0].path, out.path])
        } else {
            guard urls.allSatisfy({ $0.deletingLastPathComponent() == parent }) else {
                throw ToolError("To zip several items together, they need to be in the same folder.")
            }
            try await Shell.run("/usr/bin/zip", ["-r", "-y", "-q", out.path, "-x", "*.DS_Store", "--"] + urls.map(\.lastPathComponent), in: parent)
        }
        return out
    }
}

// MARK: - Organize Downloads

struct OrganizeDownloadsTool: View {
    enum Mode: String, CaseIterable { case type = "By kind", month = "By month", source = "By website" }
    @State private var folder: URL? = FileManager.default.urls(for: .downloadsDirectory, in: .userDomainMask).first
    @AppStorage("OrganizeDownloadsTool.mode") private var mode: Mode = .type
    @State private var plan: [(URL, String)] = []
    @State private var message: String?
    @State private var lastMoves: [(URL, URL)] = []

    var body: some View {
        let grouped = Dictionary(grouping: plan, by: \.1).sorted { $0.value.count > $1.value.count }
        VStack(spacing: 16) {
            FolderPicker(title: "Choose a folder", folder: $folder)
            GlassPanel {
                Picker("Sort into folders", selection: $mode) { ForEach(Mode.allCases, id: \.self) { Text($0.rawValue) } }
                    .pickerStyle(.segmented)
                Text("Only loose files at the top level are moved. Existing folders are left alone.")
                    .font(.caption).foregroundStyle(.secondary)
            }
            if !plan.isEmpty {
                GlassPanel(title: "\(plan.count) files → \(grouped.count) folders") {
                    ForEach(grouped.prefix(12), id: \.key) { name, items in
                        HStack { Image(systemName: "folder.fill").foregroundStyle(.blue); Text(name); Spacer(); Text("\(items.count)").foregroundStyle(.secondary) }
                    }
                }
            }
            HStack {
                if let message { Text(message).foregroundStyle(.secondary) }
                Spacer()
                if !lastMoves.isEmpty { Button("Undo") { undo() }.buttonStyle(.glass) }
                Button("Organize") { organize() }.buttonStyle(.glassProminent).controlSize(.large).disabled(plan.isEmpty)
            }
        }
        .task(id: "\(folder?.path ?? "")\(mode)") { plan = Self.makePlan(folder, mode: mode) }
    }

    static func makePlan(_ folder: URL?, mode: Mode) -> [(URL, String)] {
        guard let folder, let items = try? FileManager.default.contentsOfDirectory(
            at: folder, includingPropertiesForKeys: [.isRegularFileKey, .contentTypeKey, .creationDateKey, .isPackageKey],
            options: [.skipsHiddenFiles]) else { return [] }
        return items.compactMap { url in
            guard let v = try? url.resourceValues(forKeys: [.isRegularFileKey, .contentTypeKey, .creationDateKey, .isPackageKey]),
                  v.isRegularFile == true || v.isPackage == true else { return nil }
            switch mode {
            case .type: return (url, kind(v.contentType))
            case .month: return (url, (v.creationDate ?? .now).formatted(.dateTime.year().month(.twoDigits)).replacingOccurrences(of: "/", with: "-"))
            case .source: return (url, source(url) ?? "Unknown source")
            }
        }
    }

    static func kind(_ t: UTType?) -> String {
        guard let t else { return "Other" }
        // Source code and JSON are also "text", so this has to come before Documents.
        if t.conforms(to: .sourceCode) || t.conforms(to: .json) || t.conforms(to: .yaml) { return "Code" }
        if t.conforms(to: .image) { return "Images" }
        if t.conforms(to: .movie) { return "Videos" }
        if t.conforms(to: .audio) { return "Audio" }
        if t.conforms(to: .pdf) { return "PDFs" }
        if t.conforms(to: .archive) || t.identifier == "com.apple.disk-image-udif" { return "Archives & Installers" }
        if t.conforms(to: .spreadsheet) || t.conforms(to: .presentation) || t.conforms(to: .text) || t.conforms(to: .rtf)
            || ["org.openxmlformats.wordprocessingml.document", "com.microsoft.word.doc"].contains(t.identifier) { return "Documents" }
        if t.conforms(to: .application) || t.conforms(to: .applicationBundle) { return "Apps" }
        return "Other"
    }

    /// The site a file was downloaded from, via the "where from" metadata browsers attach.
    static func source(_ url: URL) -> String? {
        let name = "com.apple.metadata:kMDItemWhereFroms"
        let size = getxattr(url.path, name, nil, 0, 0, 0)
        guard size > 0 else { return nil }
        var data = Data(count: size)
        let read = data.withUnsafeMutableBytes { getxattr(url.path, name, $0.baseAddress, size, 0, 0) }
        guard read > 0, let list = try? PropertyListSerialization.propertyList(from: data, format: nil) as? [String] else { return nil }
        for s in list { if let host = URL(string: s)?.host() { return host.hasPrefix("www.") ? String(host.dropFirst(4)) : host } }
        return nil
    }

    private func organize() {
        guard let folder else { return }
        var moves: [(URL, URL)] = []
        for (url, group) in plan {
            let dir = folder.appendingPathComponent(group, isDirectory: true)
            try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
            let dest = OutputPath.unique(dir.appendingPathComponent(url.lastPathComponent))
            if (try? FileManager.default.moveItem(at: url, to: dest)) != nil { moves.append((url, dest)) }
        }
        lastMoves = moves
        message = "Moved \(moves.count) files."
        plan = Self.makePlan(folder, mode: mode)
    }

    private func undo() {
        for (original, moved) in lastMoves.reversed() { try? FileManager.default.moveItem(at: moved, to: original) }
        message = "Put \(lastMoves.count) files back."
        lastMoves = []
        plan = Self.makePlan(folder, mode: mode)
    }
}

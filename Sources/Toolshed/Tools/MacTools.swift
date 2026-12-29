import SwiftUI
import CoreImage.CIFilterBuiltins
import IOKit
import IOKit.pwr_mgt
import UniformTypeIdentifiers

// MARK: - QR code

struct QRCodeTool: View {
    @State private var text = "https://"
    @AppStorage("QRCodeTool.correction") private var correction = "M"

    var body: some View {
        let image = Self.make(text, correction: correction)
        return ToolLayout {
            Group {
                if let image {
                    Image(nsImage: image).interpolation(.none).resizable().scaledToFit()
                        .padding(12).background(.white, in: .rect(cornerRadius: 14))
                        .frame(maxWidth: 420, maxHeight: 420)
                        .accessibilityLabel("QR code")
                } else {
                    Text("Type a link or some text.").foregroundStyle(.secondary)
                }
            }
            .padding(24)
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .background(.quinary, in: .rect(cornerRadius: 12))
            .padding(16)
        } controls: {
            TextField("https://example.com", text: $text, axis: .vertical)
                .textFieldStyle(.roundedBorder).lineLimit(1...6)
                .accessibilityLabel("Link or text")
            Text("Error correction")
            Picker("Error correction", selection: $correction) {
                Text("Low").tag("L"); Text("Medium").tag("M"); Text("High").tag("Q"); Text("Max").tag("H")
            }.pickerStyle(.segmented).labelsHidden()
        } actions: {
            Button("Save PNG…", systemImage: "square.and.arrow.down") { save(image) }
                .buttonStyle(.glassProminent).keyboardShortcut(.return, modifiers: .command).disabled(image == nil)
            Button("Copy Image", systemImage: "doc.on.doc") {
                guard let image else { return }
                NSPasteboard.general.clearContents()
                NSPasteboard.general.writeObjects([image])
            }.disabled(image == nil)
        }
    }

    static func make(_ text: String, correction: String, scale: CGFloat = 20) -> NSImage? {
        guard !text.isEmpty else { return nil }
        let filter = CIFilter.qrCodeGenerator()
        filter.message = Data(text.utf8)
        filter.correctionLevel = correction
        guard let ci = filter.outputImage?.transformed(by: .init(scaleX: scale, y: scale)),
              let cg = CIContext().createCGImage(ci, from: ci.extent) else { return nil }
        return NSImage(cgImage: cg, size: ci.extent.size)
    }

    private func save(_ image: NSImage?) {
        guard let image, let tiff = image.tiffRepresentation,
              let png = NSBitmapImageRep(data: tiff)?.representation(using: .png, properties: [:]) else { return }
        let panel = NSSavePanel()
        panel.allowedContentTypes = [.png]
        panel.nameFieldStringValue = "QR Code.png"
        guard panel.runModal() == .OK, let url = panel.url else { return }
        let replacing = FileManager.default.fileExists(atPath: url.path)
        guard (try? png.write(to: url)) != nil else { return }
        if replacing { SaveUndo.shared.forget() } else { SaveUndo.shared.record([url]) }
    }
}

// MARK: - Keep awake

@MainActor @Observable
final class KeepAwake {
    static let shared = KeepAwake()
    private var assertion: IOPMAssertionID = 0
    private var timer: Timer?
    private(set) var until: Date?
    private(set) var isOn = false

    func start(for duration: TimeInterval?) {
        stop()
        let ok = IOPMAssertionCreateWithName(kIOPMAssertionTypePreventUserIdleDisplaySleep as CFString,
                                             IOPMAssertionLevel(kIOPMAssertionLevelOn),
                                             "Toolshed Keep Awake" as CFString, &assertion)
        guard ok == kIOReturnSuccess else { return }
        isOn = true
        ControlState.publish(keepAwake: true)
        if let duration {
            until = .now.addingTimeInterval(duration)
            timer = Timer.scheduledTimer(withTimeInterval: duration, repeats: false) { _ in
                Task { @MainActor in KeepAwake.shared.stop() }
            }
        }
    }

    func stop() {
        timer?.invalidate(); timer = nil
        if isOn { IOPMAssertionRelease(assertion) }
        isOn = false; until = nil
        ControlState.publish(keepAwake: false)
    }
}

struct KeepAwakeTool: View {
    @State private var awake = KeepAwake.shared
    private let options: [(String, TimeInterval?)] = [("15 min", 900), ("1 hour", 3600), ("2 hours", 7200),
                                                      ("8 hours", 28800), ("Until I stop it", nil)]

    var body: some View {
        ToolLayout {
            PaneStage {
                GlassPanel {
                    HStack(spacing: 18) {
                        Image(systemName: awake.isOn ? "cup.and.saucer.fill" : "moon.zzz")
                            .font(.system(size: 40))
                            .foregroundStyle(awake.isOn ? .orange : .secondary)
                            .contentTransition(.symbolEffect(.replace))
                            .accessibilityHidden(true)
                        VStack(alignment: .leading, spacing: 4) {
                            Text(awake.isOn ? "Your Mac is staying awake" : "Normal sleep settings").font(.title3.weight(.semibold))
                            if let until = awake.until {
                                Text("Until \(until.formatted(date: .omitted, time: .shortened))").foregroundStyle(.secondary)
                            } else if awake.isOn {
                                Text("Until you stop it or quit Toolshed").foregroundStyle(.secondary)
                            }
                        }
                        Spacer()
                        if awake.isOn { Button("Stop") { awake.stop() }.buttonStyle(.glassProminent).controlSize(.large) }
                    }
                    Divider()
                    ViewThatFits(in: .horizontal) {
                        HStack { durationButtons }
                        VStack(alignment: .leading) { durationButtons }
                    }
                    Text("Keeps the display and Mac from sleeping while Toolshed is open.")
                        .font(.caption).foregroundStyle(.secondary)
                }
            }
        }
    }

    private var durationButtons: some View {
        ForEach(options, id: \.0) { option in
            Button(option.0) { awake.start(for: option.1) }.buttonStyle(.bordered)
        }
    }
}

// MARK: - Network speed test (macOS built-in `networkQuality`)

struct SpeedTestTool: View {
    @State private var running = false
    @State private var result: [String: Any] = [:]
    @State private var error: String?

    var body: some View {
        ToolLayout {
            PaneStage {
                HStack(spacing: 12) {
                    Gauge(label: "Download", value: mbps("dl_throughput"))
                    Gauge(label: "Upload", value: mbps("ul_throughput"))
                    Gauge(label: "Responsiveness", value: (result["responsiveness"] as? Double).map { "\(Int($0)) RPM" })
                }
                HStack {
                    Text("Uses Apple's built-in networkQuality test (Apple's servers).")
                        .font(.caption).foregroundStyle(.secondary)
                    Spacer()
                    if running { ProgressView().controlSize(.small); Text("Testing… about 20 seconds").foregroundStyle(.secondary) }
                    Button(result.isEmpty ? "Start Test" : "Test Again") { Task { await run() } }
                        .buttonStyle(.glassProminent).controlSize(.large).disabled(running)
                }
                if let error { Text(error).foregroundStyle(.red) }
            }
        }
    }

    private func mbps(_ key: String) -> String? {
        (result[key] as? Double).map { String(format: "%.0f Mbps", $0 / 1_000_000) }
    }

    private func run() async {
        running = true; error = nil
        defer { running = false }
        do {
            let data = try await Shell.run("/usr/bin/networkQuality", ["-c"])
            result = (try JSONSerialization.jsonObject(with: data) as? [String: Any]) ?? [:]
            if result.isEmpty { error = "The test didn't return results." }
        } catch { self.error = error.localizedDescription }
    }

    struct Gauge: View {
        let label: String
        let value: String?
        var body: some View {
            VStack(spacing: 6) {
                Text(value ?? "–").font(.system(size: 30, weight: .semibold, design: .rounded)).monospacedDigit()
                Text(label).foregroundStyle(.secondary)
            }
            .frame(maxWidth: .infinity).padding(.vertical, 26)
            .background(.quinary, in: .rect(cornerRadius: 12))
        }
    }
}

// MARK: - Battery health (IOKit AppleSmartBattery)

struct BatteryHealthTool: View {
    @State private var props: [String: Any]?
    @State private var report: Report?
    @State private var loaded = false

    /// What macOS itself reports (the same numbers as System Settings → Battery).
    struct Report: Sendable { var maxCapacity: Int?; var condition: String?; var cycles: Int? }

    var body: some View {
        ToolLayout { PaneStage {
            if let p = props {
                let design = Self.int(p, "DesignCapacity") ?? 0
                let full = Self.int(p, "AppleRawMaxCapacity") ?? Self.int(p, "FullChargeCapacity") ?? Self.int(p, "NominalChargeCapacity") ?? 0
                // Prefer macOS's own figure; fall back to full-charge ÷ design capacity.
                let percent: Int? = report?.maxCapacity ?? (design > 0 && full > 0 ? Int((Double(full) / Double(design) * 100).rounded()) : nil)
                VStack(spacing: 16) {
                    GlassPanel {
                        HStack(spacing: 20) {
                            Text(percent.map { "\($0)%" } ?? "–")
                                .font(.system(size: 56, weight: .semibold, design: .rounded))
                                .foregroundStyle(Self.color(percent))
                            VStack(alignment: .leading, spacing: 4) {
                                Text("Maximum capacity").font(.title3.weight(.semibold))
                                if let condition = report?.condition {
                                    Text("Condition: \(condition == "Good" ? "Normal" : condition)").foregroundStyle(.secondary)
                                }
                                if design > 0, full > 0 {
                                    Text("A full charge holds about \(full) of the original \(design) mAh.").foregroundStyle(.secondary)
                                }
                                if !loaded { ProgressView().controlSize(.small) }
                            }
                        }
                    }
                    GlassPanel(title: "Details") {
                        ValueRow(label: "Cycle count", value: "\(report?.cycles ?? Self.int(p, "CycleCount") ?? 0)"
                                 + (Self.int(p, "DesignCycleCount9C").map { " of \($0) rated" } ?? ""))
                        ValueRow(label: "Charge", value: "\(Self.int(p, "CurrentCapacity") ?? 0)%")
                        ValueRow(label: "Charging", value: (p["IsCharging"] as? Bool ?? false) ? "Yes" : "No")
                        ValueRow(label: "Plugged in", value: (p["ExternalConnected"] as? Bool ?? false) ? "Yes" : "No")
                        if let t = Self.int(p, "Temperature") { ValueRow(label: "Temperature", value: String(format: "%.1f °C", Double(t) / 100)) }
                    }
                }
            } else {
                GlassPanel { Label("No battery found. This Mac is probably a desktop.", systemImage: "powerplug") }
            }
        } }
        .task {
            props = Self.read()
            guard props != nil else { loaded = true; return }
            report = await Self.systemReport()
            loaded = true
        }
    }

    static func color(_ percent: Int?) -> Color {
        guard let percent else { return .secondary }
        return percent >= 80 ? .green : percent >= 60 ? .orange : .red
    }

    /// Looks a key up at the top level, then inside nested dictionaries (newer macOS versions
    /// move capacities into "BatteryData" and similar sub-sections).
    static func int(_ dict: [String: Any], _ key: String) -> Int? {
        if let v = dict[key] as? Int { return v }
        for value in dict.values {
            if let sub = value as? [String: Any], let v = int(sub, key) { return v }
        }
        return nil
    }

    /// Battery health exactly as System Settings shows it (via system_profiler).
    static func systemReport() async -> Report? {
        guard let data = try? await Shell.run("/usr/sbin/system_profiler", ["SPPowerDataType", "-json"]),
              let json = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let items = json["SPPowerDataType"] as? [[String: Any]],
              let info = items.compactMap({ $0["sppower_battery_health_info"] as? [String: Any] }).first else { return nil }
        let max = (info["sppower_battery_health_maximum_capacity"] as? String)
            .flatMap { Int($0.trimmingCharacters(in: CharacterSet(charactersIn: "% "))) }
        return Report(maxCapacity: max, condition: info["sppower_battery_health"] as? String,
                      cycles: info["sppower_battery_cycle_count"] as? Int)
    }

    static func read() -> [String: Any]? {
        let service = IOServiceGetMatchingService(kIOMainPortDefault, IOServiceMatching("AppleSmartBattery"))
        guard service != 0 else { return nil }
        defer { IOObjectRelease(service) }
        var dict: Unmanaged<CFMutableDictionary>?
        guard IORegistryEntryCreateCFProperties(service, &dict, kCFAllocatorDefault, 0) == KERN_SUCCESS else { return nil }
        return dict?.takeRetainedValue() as? [String: Any]
    }
}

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
        return VStack(spacing: 16) {
            GlassPanel(title: "Link or text") {
                TextField("https://example.com", text: $text, axis: .vertical)
                    .textFieldStyle(.roundedBorder).lineLimit(1...4)
                Picker("Error correction", selection: $correction) {
                    Text("Low").tag("L"); Text("Medium").tag("M"); Text("High").tag("Q"); Text("Max").tag("H")
                }.pickerStyle(.segmented)
            }
            GlassPanel {
                HStack(alignment: .center, spacing: 24) {
                    if let image {
                        Image(nsImage: image).interpolation(.none).resizable()
                            .frame(width: 220, height: 220)
                            .padding(12).background(.white, in: .rect(cornerRadius: 14))
                    }
                    VStack(alignment: .leading, spacing: 10) {
                        Button("Copy Image", systemImage: "doc.on.doc") {
                            guard let image else { return }
                            NSPasteboard.general.clearContents()
                            NSPasteboard.general.writeObjects([image])
                        }.buttonStyle(.glass)
                        Button("Save PNG…", systemImage: "square.and.arrow.down") { save(image) }
                            .buttonStyle(.glassProminent)
                    }
                    .disabled(image == nil)
                }
                .frame(maxWidth: .infinity)
            }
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
        if panel.runModal() == .OK, let url = panel.url { try? png.write(to: url) }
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
    }
}

struct KeepAwakeTool: View {
    @State private var awake = KeepAwake.shared
    private let options: [(String, TimeInterval?)] = [("15 min", 900), ("1 hour", 3600), ("2 hours", 7200),
                                                      ("8 hours", 28800), ("Until I stop it", nil)]

    var body: some View {
        GlassPanel {
            HStack(spacing: 18) {
                Image(systemName: awake.isOn ? "cup.and.saucer.fill" : "moon.zzz")
                    .font(.system(size: 40))
                    .foregroundStyle(awake.isOn ? .orange : .secondary)
                    .contentTransition(.symbolEffect(.replace))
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
            HStack {
                ForEach(options, id: \.0) { option in
                    Button(option.0) { awake.start(for: option.1) }.buttonStyle(.glass)
                }
            }
            Text("Keeps the display and Mac from sleeping while Toolshed is open.")
                .font(.caption).foregroundStyle(.secondary)
        }
    }
}

// MARK: - Network speed test (macOS built-in `networkQuality`)

struct SpeedTestTool: View {
    @State private var running = false
    @State private var result: [String: Any] = [:]
    @State private var error: String?

    var body: some View {
        VStack(spacing: 16) {
            GlassEffectContainer(spacing: 12) {
                HStack(spacing: 12) {
                    Gauge(label: "Download", value: mbps("dl_throughput"))
                    Gauge(label: "Upload", value: mbps("ul_throughput"))
                    Gauge(label: "Responsiveness", value: (result["responsiveness"] as? Double).map { "\(Int($0)) RPM" })
                }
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
            .glassEffect(.regular, in: .rect(cornerRadius: 20))
        }
    }
}

// MARK: - Battery health (IOKit AppleSmartBattery)

struct BatteryHealthTool: View {
    @State private var props: [String: Any]?

    var body: some View {
        Group {
            if let p = props {
                let design = p["DesignCapacity"] as? Int ?? 0
                let full = (p["AppleRawMaxCapacity"] as? Int) ?? (p["NominalChargeCapacity"] as? Int) ?? 0
                let health = design > 0 ? Double(full) / Double(design) : 0
                VStack(spacing: 16) {
                    GlassPanel {
                        HStack(spacing: 20) {
                            Text("\(Int((health * 100).rounded()))%")
                                .font(.system(size: 56, weight: .semibold, design: .rounded))
                                .foregroundStyle(health > 0.8 ? .green : health > 0.6 ? .orange : .red)
                            VStack(alignment: .leading) {
                                Text("Battery health").font(.title3.weight(.semibold))
                                Text("Full charge now holds \(full) of the original \(design) mAh.").foregroundStyle(.secondary)
                            }
                        }
                    }
                    GlassPanel(title: "Details") {
                        ValueRow(label: "Cycle count", value: "\(p["CycleCount"] as? Int ?? 0)")
                        ValueRow(label: "Charge", value: "\(p["CurrentCapacity"] as? Int ?? 0)%")
                        ValueRow(label: "Charging", value: (p["IsCharging"] as? Bool ?? false) ? "Yes" : "No")
                        ValueRow(label: "Plugged in", value: (p["ExternalConnected"] as? Bool ?? false) ? "Yes" : "No")
                        if let t = p["Temperature"] as? Int { ValueRow(label: "Temperature", value: String(format: "%.1f °C", Double(t) / 100)) }
                        if let c = p["Serial"] as? String { ValueRow(label: "Serial", value: c) }
                    }
                }
            } else {
                GlassPanel { Label("No battery found. This Mac is probably a desktop.", systemImage: "powerplug") }
            }
        }
        .onAppear { props = Self.read() }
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

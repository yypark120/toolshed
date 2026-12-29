import SwiftUI
import AppKit

/// The app's accent color: the Mac's own, one of the colors System Settings offers, or any other.
/// Stored as "" (follow the Mac), a preset's name, or "#RRGGBB".
enum Accent {
    static let key = "accentColor"

    static let presets: [(name: String, color: NSColor)] = [
        ("Blue", .systemBlue), ("Purple", .systemPurple), ("Pink", .systemPink), ("Red", .systemRed),
        ("Orange", .systemOrange), ("Yellow", .systemYellow), ("Green", .systemGreen), ("Graphite", .systemGray),
    ]

    /// The color to tint with, or nil to leave the Mac's accent in charge.
    static func color(_ stored: String) -> Color? {
        if let preset = presets.first(where: { $0.name == stored }) { return Color(nsColor: preset.color) }
        guard stored.count == 7, stored.first == "#", let rgb = Int(stored.dropFirst(), radix: 16) else { return nil }
        return Color(.sRGB, red: Double(rgb >> 16 & 255) / 255, green: Double(rgb >> 8 & 255) / 255, blue: Double(rgb & 255) / 255)
    }

    static func hex(_ color: Color) -> String {
        guard let c = NSColor(color).usingColorSpace(.sRGB) else { return "" }
        let byte = { (v: CGFloat) in Int((max(0, min(1, v)) * 255).rounded()) }
        return String(format: "#%02X%02X%02X", byte(c.redComponent), byte(c.greenComponent), byte(c.blueComponent))
    }
}

/// The choice as it stands, watched by every view that draws with it.
@MainActor @Observable
final class AccentStore {
    static let shared = AccentStore()
    var stored = UserDefaults.standard.string(forKey: Accent.key) ?? "" {
        didSet { UserDefaults.standard.set(stored, forKey: Accent.key) }
    }
}

extension Color {
    /// What to draw accented things with. `Color.accentColor` alone would stay the Mac's color.
    @MainActor static var app: Color { Accent.color(AccentStore.shared.stored) ?? .accentColor }
}

/// Tints the controls inside with the chosen accent.
struct Accented: ViewModifier {
    func body(content: Content) -> some View {
        content.tint(Accent.color(AccentStore.shared.stored))
    }
}

/// The row of swatches in Setup, laid out like Appearance in System Settings.
struct AccentPicker: View {
    @Bindable private var accent = AccentStore.shared
    private var stored: String { accent.stored }

    var body: some View {
        HStack(spacing: 8) {
            swatch("", label: "System accent color",
                   fill: AnyShapeStyle(AngularGradient(colors: [.red, .orange, .yellow, .green, .blue, .purple, .red], center: .center)))
            ForEach(Accent.presets, id: \.name) { preset in
                swatch(preset.name, label: preset.name, fill: AnyShapeStyle(Color(nsColor: preset.color)))
            }
            // Opens the system color wheel.
            ColorPicker("Custom color", selection: Binding(
                get: { Accent.color(stored) ?? Color(nsColor: .controlAccentColor) },
                set: { accent.stored = Accent.hex($0) }), supportsOpacity: false)
                .labelsHidden()
                .help("Custom color")
        }
    }

    private func swatch(_ value: String, label: String, fill: AnyShapeStyle) -> some View {
        Button { accent.stored = value } label: {
            Circle().fill(fill)
                .frame(width: 18, height: 18)
                .overlay { if stored == value { Circle().fill(.white).frame(width: 7, height: 7) } }
                .contentShape(.circle)
        }
        .buttonStyle(.plain)
        .help(label)
        .accessibilityLabel(label)
        .accessibilityAddTraits(stored == value ? .isSelected : [])
    }
}

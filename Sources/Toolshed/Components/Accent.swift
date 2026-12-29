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

    /// Black or white, whichever reads better on `color`.
    static func ink(on color: Color) -> Color {
        guard let c = NSColor(color).usingColorSpace(.sRGB) else { return .white }
        return 0.299 * c.redComponent + 0.587 * c.greenComponent + 0.114 * c.blueComponent > 0.7 ? .black : .white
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
    @State private var showingWheel = false

    var body: some View {
        HStack(spacing: 8) {
            swatch("", label: "System accent color",
                   fill: AnyShapeStyle(AngularGradient(colors: [.red, .orange, .yellow, .green, .blue, .purple, .red], center: .center)))
            ForEach(Accent.presets, id: \.name) { preset in
                swatch(preset.name, label: preset.name, fill: AnyShapeStyle(Color(nsColor: preset.color)))
            }
            custom
        }
    }

    /// The last swatch: the custom color, chosen on a wheel that opens beside it.
    private var custom: some View {
        let chosen = stored.hasPrefix("#")
        return Button { showingWheel.toggle() } label: {
            Circle()
                .fill(chosen ? AnyShapeStyle(Accent.color(stored) ?? .gray) : AnyShapeStyle(.quaternary))
                .frame(width: 18, height: 18)
                .overlay {
                    Image(systemName: "eyedropper").font(.system(size: 9, weight: .bold))
                        .foregroundStyle(chosen ? Accent.ink(on: Accent.color(stored) ?? .gray) : .primary)
                }
                .contentShape(.circle)
        }
        .buttonStyle(.plain)
        .help("Custom color")
        .accessibilityLabel("Custom color")
        .popover(isPresented: $showingWheel, arrowEdge: .bottom) {
            ColorWheel(start: Accent.color(stored) ?? Color(nsColor: .controlAccentColor)) { accent.stored = Accent.hex($0) }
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

/// Hue around the circle and saturation out from the middle, with brightness underneath.
struct ColorWheel: View {
    let change: (Color) -> Void
    @State private var hue: Double
    @State private var saturation: Double
    @State private var brightness: Double
    private let size: CGFloat = 180

    init(start: Color, change: @escaping (Color) -> Void) {
        let c = NSColor(start).usingColorSpace(.sRGB) ?? .systemBlue
        _hue = State(initialValue: c.hueComponent)
        _saturation = State(initialValue: c.saturationComponent)
        _brightness = State(initialValue: c.brightnessComponent)
        self.change = change
    }

    private var color: Color { Color(hue: hue, saturation: saturation, brightness: brightness) }

    var body: some View {
        VStack(spacing: 12) {
            Circle()
                .fill(AngularGradient(colors: (0...12).map { Color(hue: Double($0) / 12, saturation: 1, brightness: 1) }, center: .center))
                .overlay(Circle().fill(RadialGradient(colors: [.white, .white.opacity(0)], center: .center, startRadius: 0, endRadius: size / 2)))
                .overlay(Circle().fill(.black.opacity(1 - brightness)))
                .overlay {
                    Circle().fill(color)
                        .frame(width: 16, height: 16)
                        .overlay(Circle().strokeBorder(.white, lineWidth: 2))
                        .shadow(radius: 2)
                        .offset(x: cos(hue * 2 * .pi) * saturation * size / 2, y: sin(hue * 2 * .pi) * saturation * size / 2)
                }
                .frame(width: size, height: size)
                .contentShape(.circle)
                .gesture(DragGesture(minimumDistance: 0).onChanged { drag in
                    let x = drag.location.x - size / 2, y = drag.location.y - size / 2
                    hue = (atan2(y, x) / (2 * .pi) + 1).truncatingRemainder(dividingBy: 1)
                    saturation = min(1, hypot(x, y) / (size / 2))
                    change(color)
                })
                .accessibilityElement()
                .accessibilityLabel("Hue")
                .accessibilityValue("\(Int(hue * 360)) degrees")
                .accessibilityAdjustableAction {
                    hue = (hue + ($0 == .increment ? 0.05 : 0.95)).truncatingRemainder(dividingBy: 1)
                    change(color)
                }
            Slider(value: Binding(get: { brightness }, set: { brightness = $0; change(color) }), in: 0.3...1) {
                Text("Brightness")
            } minimumValueLabel: {
                Image(systemName: "sun.min")
            } maximumValueLabel: {
                Image(systemName: "sun.max")
            }
            .labelsHidden()
            Text(Accent.hex(color)).font(.callout.monospaced()).foregroundStyle(.secondary).textSelection(.enabled)
        }
        .padding(16)
        .frame(width: size + 32)
    }
}

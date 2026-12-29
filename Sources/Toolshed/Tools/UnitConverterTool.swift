import SwiftUI

/// The units the converter knows. Each is a multiple of its category's first unit, except temperature.
enum Units {
    struct Unit: Identifiable, Equatable {
        let id: String, name: String
        var factor: Double = 1
        /// Added after scaling, for the temperature scales that don't start at zero together.
        var offset: Double = 0
    }

    enum Category: String, CaseIterable, Identifiable {
        case length = "Length", weight = "Weight", temperature = "Temperature", volume = "Volume",
             area = "Area", speed = "Speed", time = "Time", data = "Data"
        var id: String { rawValue }

        var units: [Unit] {
            switch self {
            case .length: [
                Unit(id: "m", name: "Meters"), Unit(id: "km", name: "Kilometers", factor: 1000),
                Unit(id: "cm", name: "Centimeters", factor: 0.01), Unit(id: "mm", name: "Millimeters", factor: 0.001),
                Unit(id: "in", name: "Inches", factor: 0.0254), Unit(id: "ft", name: "Feet", factor: 0.3048),
                Unit(id: "yd", name: "Yards", factor: 0.9144), Unit(id: "mi", name: "Miles", factor: 1609.344)]
            case .weight: [
                Unit(id: "kg", name: "Kilograms"), Unit(id: "g", name: "Grams", factor: 0.001),
                Unit(id: "lb", name: "Pounds", factor: 0.45359237), Unit(id: "oz", name: "Ounces", factor: 0.028349523125),
                Unit(id: "st", name: "Stone", factor: 6.35029318), Unit(id: "t", name: "Metric tons", factor: 1000)]
            case .temperature: [
                Unit(id: "°C", name: "Celsius"), Unit(id: "°F", name: "Fahrenheit", factor: 5.0 / 9, offset: -160.0 / 9),
                Unit(id: "K", name: "Kelvin", offset: -273.15)]
            case .volume: [
                Unit(id: "L", name: "Liters"), Unit(id: "mL", name: "Milliliters", factor: 0.001),
                Unit(id: "tsp", name: "Teaspoons (US)", factor: 0.00492892159375),
                Unit(id: "tbsp", name: "Tablespoons (US)", factor: 0.01478676478125),
                Unit(id: "fl oz", name: "Fluid ounces (US)", factor: 0.0295735295625),
                Unit(id: "cup", name: "Cups (US)", factor: 0.2365882365), Unit(id: "pt", name: "Pints (US)", factor: 0.473176473),
                Unit(id: "gal", name: "Gallons (US)", factor: 3.785411784)]
            case .area: [
                Unit(id: "m²", name: "Square meters"), Unit(id: "km²", name: "Square kilometers", factor: 1_000_000),
                Unit(id: "ft²", name: "Square feet", factor: 0.09290304), Unit(id: "ac", name: "Acres", factor: 4046.8564224),
                Unit(id: "ha", name: "Hectares", factor: 10_000), Unit(id: "mi²", name: "Square miles", factor: 2_589_988.110336)]
            case .speed: [
                Unit(id: "km/h", name: "Kilometers per hour"), Unit(id: "mph", name: "Miles per hour", factor: 1.609344),
                Unit(id: "m/s", name: "Meters per second", factor: 3.6), Unit(id: "kn", name: "Knots", factor: 1.852)]
            case .time: [
                Unit(id: "s", name: "Seconds"), Unit(id: "min", name: "Minutes", factor: 60),
                Unit(id: "h", name: "Hours", factor: 3600), Unit(id: "d", name: "Days", factor: 86400),
                Unit(id: "wk", name: "Weeks", factor: 604_800), Unit(id: "yr", name: "Years (365 days)", factor: 31_536_000)]
            case .data: [
                Unit(id: "MB", name: "Megabytes"), Unit(id: "KB", name: "Kilobytes", factor: 0.001),
                Unit(id: "GB", name: "Gigabytes", factor: 1000), Unit(id: "TB", name: "Terabytes", factor: 1_000_000),
                Unit(id: "MiB", name: "Mebibytes", factor: 1.048576), Unit(id: "GiB", name: "Gibibytes", factor: 1073.741824),
                Unit(id: "Mbit", name: "Megabits", factor: 0.125)]
            }
        }

        /// What it opens on: the pair people most often look up.
        var usual: (from: String, to: String) {
            switch self {
            case .length: ("ft", "m")
            case .weight: ("lb", "kg")
            case .temperature: ("°F", "°C")
            case .volume: ("cup", "mL")
            case .area: ("ft²", "m²")
            case .speed: ("mph", "km/h")
            case .time: ("h", "min")
            case .data: ("GB", "MB")
            }
        }
    }

    static func convert(_ value: Double, from: Unit, to: Unit) -> Double {
        (value * from.factor + from.offset - to.offset) / to.factor
    }

    /// Enough digits to be useful, without the noise at the end of a floating-point number.
    static func text(_ value: Double) -> String {
        guard value != 0 else { return "0" }
        return abs(value) >= 1e12 || abs(value) < 1e-6
            ? value.formatted(.number.notation(.scientific).precision(.significantDigits(1...6)))
            : value.formatted(.number.precision(.significantDigits(1...8)))
    }
}

struct UnitConverterTool: View {
    @AppStorage("UnitConverterTool.category") private var category: Units.Category = .length
    @AppStorage("UnitConverterTool.from") private var fromID = "ft"
    @AppStorage("UnitConverterTool.to") private var toID = "m"
    @AppStorage("UnitConverterTool.value") private var input = "1"

    var body: some View {
        let units = category.units
        let from = units.first { $0.id == fromID } ?? units[0]
        let to = units.first { $0.id == toID } ?? units[1]
        // The number as typed here, or with a plain point.
        let value = (try? Double(input, format: .number)) ?? Double(input)

        ToolLayout {
            PaneStage {
                if let value {
                    GlassPanel(title: "\(Units.text(value)) \(from.id) is") {
                        ForEach(units.filter { $0 != from }) { unit in
                            ValueRow(label: unit.name, value: "\(Units.text(Units.convert(value, from: from, to: unit))) \(unit.id)")
                        }
                    }
                } else {
                    Text("Type a number to convert it.").foregroundStyle(.secondary).padding(.top, 40)
                }
            }
        } controls: {
            Picker("Measure", selection: $category) { ForEach(Units.Category.allCases) { Text($0.rawValue).tag($0) } }
                .onChange(of: category) { (fromID, toID) = category.usual }
            TextField("Value", text: $input).textFieldStyle(.roundedBorder).font(.system(.title3, design: .monospaced))
            Picker("From", selection: $fromID) { ForEach(units) { Text($0.name).tag($0.id) } }
            Picker("To", selection: $toID) { ForEach(units) { Text($0.name).tag($0.id) } }
            Button("Swap", systemImage: "arrow.up.arrow.down") {
                if let value { input = Units.text(Units.convert(value, from: from, to: to)) }
                (fromID, toID) = (to.id, from.id)
            }
            if let value {
                Text("\(Units.text(Units.convert(value, from: from, to: to))) \(to.id)")
                    .font(.system(size: 28, weight: .semibold)).monospacedDigit().textSelection(.enabled)
                    .contentTransition(.numericText())
                    .animation(.smooth(duration: 0.2), value: input + fromID + toID)
                CopyButton(text: Units.text(Units.convert(value, from: from, to: to)))
            }
        }
    }
}

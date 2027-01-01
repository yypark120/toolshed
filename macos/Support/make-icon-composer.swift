// Builds Support/AppIcon.icon (Apple's Icon Composer format), which macOS renders with
// Liquid Glass in light, dark and tinted styles. Run: swift Support/make-icon-composer.swift
import AppKit

let support = URL(fileURLWithPath: CommandLine.arguments.first!).deletingLastPathComponent()
let bundle = support.appendingPathComponent("AppIcon.icon")
let assets = bundle.appendingPathComponent("Assets")
try? FileManager.default.removeItem(at: bundle)
try FileManager.default.createDirectory(at: assets, withIntermediateDirectories: true)

// Glyph layer: white symbol on a transparent 1024 canvas. Icon Composer recolors it per appearance.
let size = 1024
let rep = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: size, pixelsHigh: size, bitsPerSample: 8, samplesPerPixel: 4,
                           hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
NSGraphicsContext.saveGraphicsState()
NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: rep)
let config = NSImage.SymbolConfiguration(pointSize: 520, weight: .semibold)
    .applying(NSImage.SymbolConfiguration(paletteColors: [.white]))
let symbol = NSImage(systemSymbolName: "wrench.and.screwdriver.fill", accessibilityDescription: nil)!.withSymbolConfiguration(config)!
let g = symbol.size, scale = min(680 / g.width, 680 / g.height)
symbol.draw(in: NSRect(x: 512 - g.width * scale / 2, y: 512 - g.height * scale / 2, width: g.width * scale, height: g.height * scale))
NSGraphicsContext.restoreGraphicsState()
try rep.representation(using: .png, properties: [:])!.write(to: assets.appendingPathComponent("glyph.png"))

let json = """
{
  "fill-specializations" : [
    { "value" : { "solid" : "extended-srgb:0.95000,0.95000,0.96000,1.00000" } },
    { "appearance" : "dark", "value" : { "solid" : "extended-srgb:0.07000,0.07000,0.07500,1.00000" } }
  ],
  "groups" : [
    {
      "layers" : [
        {
          "image-name" : "glyph.png",
          "name" : "glyph",
          "glass" : true,
          "fill-specializations" : [
            { "value" : { "solid" : "extended-srgb:0.16000,0.16000,0.17000,1.00000" } },
            { "appearance" : "dark", "value" : { "solid" : "extended-srgb:0.96000,0.96000,0.96000,1.00000" } }
          ]
        }
      ],
      "shadow" : { "kind" : "neutral", "opacity" : 0.5 },
      "translucency" : { "enabled" : true, "value" : 0.4 }
    }
  ],
  "supported-platforms" : { "squares" : [ "macOS" ] }
}
"""
try json.write(to: bundle.appendingPathComponent("icon.json"), atomically: true, encoding: .utf8)
print("Wrote Support/AppIcon.icon")

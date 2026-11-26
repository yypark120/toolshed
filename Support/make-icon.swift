// Renders the app icon. Run: swift Support/make-icon.swift  (writes Support/AppIcon.icns and Support/AppIcon.png)
// Layout follows Apple's macOS icon grid: 1024 canvas, 824 rounded-square body, 100 px margin.
import AppKit

let root = URL(fileURLWithPath: CommandLine.arguments.first!).deletingLastPathComponent()

func render(size: Int) -> NSBitmapImageRep {
    let rep = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: size, pixelsHigh: size, bitsPerSample: 8,
                               samplesPerPixel: 4, hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB,
                               bytesPerRow: 0, bitsPerPixel: 0)!
    NSGraphicsContext.saveGraphicsState()
    NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: rep)
    let s = CGFloat(size) / 1024
    let ctx = NSGraphicsContext.current!.cgContext
    ctx.scaleBy(x: s, y: s)

    let body = NSRect(x: 100, y: 100, width: 824, height: 824)
    let shape = NSBezierPath(roundedRect: body, xRadius: 185, yRadius: 185)

    // Soft drop shadow beneath the body.
    NSGraphicsContext.saveGraphicsState()
    let shadow = NSShadow()
    shadow.shadowColor = NSColor.black.withAlphaComponent(0.35)
    shadow.shadowBlurRadius = 28
    shadow.shadowOffset = NSSize(width: 0, height: -12)
    shadow.set()
    NSColor.black.setFill()
    shape.fill()
    NSGraphicsContext.restoreGraphicsState()

    // Body: near-black, very slightly lighter at the top, like Ardia's dark-mode tile.
    NSGradient(colors: [NSColor(white: 0.13, alpha: 1), NSColor(white: 0.075, alpha: 1)])!
        .draw(in: shape, angle: -90)

    // Glass: a faint sheen along the top edge only.
    NSGraphicsContext.saveGraphicsState()
    shape.addClip()
    NSGradient(colors: [NSColor.white.withAlphaComponent(0.06), NSColor.white.withAlphaComponent(0)])!
        .draw(in: NSRect(x: 100, y: 780, width: 824, height: 144), angle: -90)
    NSGraphicsContext.restoreGraphicsState()

    // Rim: a 5 px band just inside the edge, lit from the top and faint at the bottom.
    let rimOutline = NSBezierPath(roundedRect: body.insetBy(dx: 2.5, dy: 2.5), xRadius: 182, yRadius: 182).cgPath
        .copy(strokingWithWidth: 5, lineCap: .round, lineJoin: .round, miterLimit: 10)
    ctx.saveGState()
    ctx.addPath(rimOutline)
    ctx.clip()
    NSGradient(colors: [NSColor.white.withAlphaComponent(0.30), NSColor.white.withAlphaComponent(0.05),
                        NSColor.white.withAlphaComponent(0.10)], atLocations: [0, 0.6, 1], colorSpace: .deviceRGB)!
        .draw(in: body, angle: -90)
    ctx.restoreGState()

    // Glyph: large, shaded white → light grey so it reads as a solid object.
    let config = NSImage.SymbolConfiguration(pointSize: 520, weight: .semibold)
        .applying(NSImage.SymbolConfiguration(paletteColors: [.white]))
    if let symbol = NSImage(systemSymbolName: "wrench.and.screwdriver.fill", accessibilityDescription: nil)?
        .withSymbolConfiguration(config) {
        let g = symbol.size
        let scale = min(590 / g.width, 590 / g.height)
        let r = NSRect(x: 512 - g.width * scale / 2, y: 512 - g.height * scale / 2, width: g.width * scale, height: g.height * scale)

        // Grayscale mask of the symbol (white = glyph), at full 1024 resolution.
        let maskCtx = CGContext(data: nil, width: 1024, height: 1024, bitsPerComponent: 8, bytesPerRow: 0,
                                space: CGColorSpaceCreateDeviceGray(), bitmapInfo: CGImageAlphaInfo.none.rawValue)!
        maskCtx.setFillColor(gray: 0, alpha: 1)
        maskCtx.fill(CGRect(x: 0, y: 0, width: 1024, height: 1024))
        // (Symbols don't draw into grayscale contexts directly; draw their white bitmap instead.)
        maskCtx.interpolationQuality = .high
        maskCtx.draw(symbol.cgImage(forProposedRect: nil, context: nil, hints: nil)!, in: r)
        let mask = maskCtx.makeImage()!
        let full = CGRect(x: 0, y: 0, width: 1024, height: 1024)

        // Shadow: a blurred dark copy of the glyph.
        ctx.saveGState()
        ctx.setShadow(offset: CGSize(width: 0, height: -10), blur: 22, color: CGColor(gray: 0, alpha: 0.65))
        ctx.beginTransparencyLayer(auxiliaryInfo: nil)
        ctx.clip(to: full, mask: mask)
        ctx.setFillColor(CGColor(gray: 0.7, alpha: 1))
        ctx.fill(full)
        ctx.endTransparencyLayer()
        ctx.restoreGState()

        // Fill: vertical white → grey gradient, clipped to the glyph.
        ctx.saveGState()
        ctx.clip(to: full, mask: mask)
        NSGradient(colors: [NSColor(white: 1, alpha: 1), NSColor(white: 0.87, alpha: 1), NSColor(white: 0.66, alpha: 1)],
                   atLocations: [0, 0.5, 1], colorSpace: .deviceRGB)!
            .draw(in: r.insetBy(dx: -20, dy: -20), angle: -90)
        ctx.restoreGState()
    }

    NSGraphicsContext.restoreGraphicsState()
    return rep
}

let iconset = FileManager.default.temporaryDirectory.appendingPathComponent("AppIcon.iconset")
try? FileManager.default.removeItem(at: iconset)
try FileManager.default.createDirectory(at: iconset, withIntermediateDirectories: true)
for base in [16, 32, 128, 256, 512] {
    for scale in [1, 2] {
        let name = scale == 1 ? "icon_\(base)x\(base).png" : "icon_\(base)x\(base)@2x.png"
        try render(size: base * scale).representation(using: .png, properties: [:])!
            .write(to: iconset.appendingPathComponent(name))
    }
}
try render(size: 1024).representation(using: .png, properties: [:])!.write(to: root.appendingPathComponent("AppIcon.png"))

let p = Process()
p.executableURL = URL(fileURLWithPath: "/usr/bin/iconutil")
p.arguments = ["-c", "icns", iconset.path, "-o", root.appendingPathComponent("AppIcon.icns").path]
try p.run(); p.waitUntilExit()
print(p.terminationStatus == 0 ? "Wrote Support/AppIcon.icns" : "iconutil failed")

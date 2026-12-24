import CoreGraphics
import Foundation
import ImageIO

/// Removes metadata from a JPEG without re-encoding it: the compressed picture is copied byte for byte.
/// Deliberately strict. Anything it doesn't fully understand returns nil/false and the caller re-encodes.
enum JPEGMetadata {
    /// Writes a clean copy of `url` to `out`. Returns false, writing nothing, unless the result checks out.
    static func writeClean(_ url: URL, to out: URL) throws -> Bool {
        guard let data = try? Data(contentsOf: url, options: .mappedIfSafe),
              let source = CGImageSourceCreateWithData(data as CFData, nil),
              let props = CGImageSourceCopyPropertiesAtIndex(source, 0, nil) as? [CFString: Any] else { return false }
        let orientation = props[kCGImagePropertyOrientation] as? Int ?? 1
        guard let clean = strip(data, orientation: orientation),
              isClean(clean, orientation: orientation),
              samePixels(data, clean) else { return false }
        try clean.write(to: out, options: .atomic)
        return true
    }

    /// The JPEG with only what's needed to show it: picture data, a plain JFIF header, ICC profile, Adobe color
    /// transform and the orientation. Everything after the end-of-image marker is dropped, which
    /// takes motion-photo video and other appended data with it.
    static func strip(_ data: Data, orientation: Int) -> Data? {
        guard (1...8).contains(orientation) else { return nil }
        return data.withUnsafeBytes { raw -> Data? in
            let b = raw.bindMemory(to: UInt8.self)
            guard b.count > 4, b[0] == 0xFF, b[1] == 0xD8 else { return nil }
            var out = Data([0xFF, 0xD8])
            out.reserveCapacity(b.count)
            var orientationAt = 2
            var i = 2, components = 0, scans = 0, hasAdobe = false
            var icc: [Int: Data] = [:], iccCount = 0

            while true {
                // A marker is 0xFF, optionally more 0xFF fill bytes (not copied), then its code.
                guard i < b.count, b[i] == 0xFF else { return nil }
                while i < b.count, b[i] == 0xFF { i += 1 }
                guard i < b.count else { return nil }
                let marker = b[i]
                i += 1
                if marker == 0xD9 { break }
                guard i + 2 <= b.count else { return nil }
                let length = Int(b[i]) << 8 | Int(b[i + 1])
                guard length >= 2, i + length <= b.count else { return nil }
                let body = UnsafeBufferPointer(rebasing: b[(i + 2)..<(i + length)])
                i += length
                func starts(_ tag: String) -> Bool { body.count >= tag.utf8.count && body.starts(with: tag.utf8) }
                func keep() {
                    out.append(contentsOf: [0xFF, marker, UInt8(length >> 8), UInt8(length & 0xFF)])
                    out.append(body)
                }

                switch marker {
                case 0xE0:
                    if starts("JFIF\0") {
                        // Only straight after SOI, with square pixels and no embedded thumbnail. ImageIO tags
                        // the header of a multi-picture file with a trailing "AMPF".
                        guard out.count == 2, body.count == 14 || (body.count == 18 && body.suffix(4).elementsEqual("AMPF".utf8)),
                              body[8] == body[10], body[9] == body[11], body[12] == 0, body[13] == 0 else { return nil }
                        // Written fresh with the 72 dpi a re-encode would write, not the camera's or scanner's.
                        out.append(contentsOf: [0xFF, 0xE0, 0, 16] + Array("JFIF\0".utf8) + [1, 1, 0, 0, 72, 0, 72, 0, 0])
                        orientationAt = out.count
                    } else if !starts("JFXX\0") { return nil }                    // JFXX is a thumbnail
                case 0xE1:  // EXIF (with its thumbnail, GPS, maker notes), XMP and extended XMP
                    guard starts("Exif\0") || starts("http://ns.adobe.com/xap/1.0/\0")
                            || starts("http://ns.adobe.com/xmp/extension/\0") else { return nil }
                case 0xE2:
                    if starts("ICC_PROFILE\0") {
                        guard body.count > 14 else { return nil }
                        let index = Int(body[12]), count = Int(body[13])
                        guard index >= 1, index <= count, iccCount == 0 || iccCount == count, icc[index] == nil else { return nil }
                        iccCount = count
                        icc[index] = Data(body.dropFirst(14))
                        keep()
                    } else if !starts("urn:iso:std:iso:ts:21496:-1\0") {
                        // Includes MPF (HDR gain map, depth and other multi-picture files): ImageIO decodes
                        // those differently from a single image, so the pixel check couldn't pass.
                        return nil
                    }
                case 0xEA:  // ImageIO's decoding index for very large images; its offsets would be stale
                    guard starts("AROT\0") else { return nil }
                case 0xED:  // IPTC
                    guard starts("Photoshop 3.0\0") else { return nil }
                case 0xFE:  // comment
                    break
                case 0xEE:
                    guard starts("Adobe"), body.count == 12, !hasAdobe else { return nil }
                    hasAdobe = true
                    keep()
                case 0xDB:  // quantization tables
                    var p = 0
                    while p < body.count {
                        guard body[p] >> 4 <= 1, body[p] & 0x0F <= 3 else { return nil }
                        p += 1 + 64 * (Int(body[p] >> 4) + 1)
                    }
                    guard p == body.count else { return nil }
                    keep()
                case 0xC4:  // Huffman tables
                    var p = 0
                    while p < body.count {
                        guard p + 17 <= body.count else { return nil }
                        p += 17 + body[(p + 1)..<(p + 17)].reduce(0) { $0 + Int($1) }
                    }
                    guard p == body.count else { return nil }
                    keep()
                case 0xDD:  // restart interval
                    guard body.count == 2 else { return nil }
                    keep()
                case 0xC0, 0xC1, 0xC2:  // baseline, extended and progressive Huffman; 8-bit gray or 3-channel
                    guard components == 0, body.count >= 6, body[0] == 8 else { return nil }
                    components = Int(body[5])
                    guard components == 1 || components == 3, body.count == 6 + 3 * components else { return nil }
                    keep()
                case 0xDA:  // a scan: header, then compressed data up to the next real marker
                    guard components > 0, !body.isEmpty, body.count == 4 + 2 * Int(body[0]) else { return nil }
                    keep()
                    scans += 1
                    let start = i
                    while true {
                        guard i < b.count, let hit = memchr(b.baseAddress! + i, 0xFF, b.count - i) else { return nil }  // truncated
                        i = b.baseAddress!.distance(to: hit.assumingMemoryBound(to: UInt8.self))
                        guard i + 1 < b.count else { return nil }
                        // FF00 is a literal 0xFF and FFD0–FFD7 are restart markers: both are picture data.
                        if b[i + 1] == 0 || (0xD0...0xD7).contains(b[i + 1]) { i += 2 } else { break }
                    }
                    out.append(UnsafeBufferPointer(rebasing: b[start..<i]))
                default:    // arithmetic, lossless, hierarchical, unknown APPn…
                    return nil
                }
            }

            guard scans > 0 else { return nil }
            if iccCount > 0 {
                // The profile must be complete, and no longer than it says it is.
                guard icc.count == iccCount else { return nil }
                let profile = (1...iccCount).reduce(into: Data()) { $0 += icc[$1]! }
                guard profile.count >= 128, profile.prefix(4).reduce(0, { $0 << 8 | Int($1) }) == profile.count,
                      profile.dropFirst(36).prefix(4).elementsEqual("acsp".utf8) else { return nil }
            }
            out.append(contentsOf: [0xFF, 0xD9])
            if orientation != 1 {
                // A new EXIF block holding the orientation tag and nothing else.
                let exif: [UInt8] = [0xFF, 0xE1, 0, 34] + Array("Exif\0\0".utf8)
                    + [0x4D, 0x4D, 0, 42, 0, 0, 0, 8,                                   // big-endian TIFF header
                       0, 1, 0x01, 0x12, 0, 3, 0, 0, 0, 1, 0, UInt8(orientation), 0, 0, // one entry
                       0, 0, 0, 0]                                                      // no further directory
                out.insert(contentsOf: exif, at: orientationAt)
            }
            return out
        }
    }

    /// A second opinion from ImageIO: one image, no extra data, no properties beyond the ones that describe the picture.
    static func isClean(_ data: Data, orientation: Int) -> Bool {
        guard let source = CGImageSourceCreateWithData(data as CFData, nil), CGImageSourceGetCount(source) == 1,
              let props = CGImageSourceCopyPropertiesAtIndex(source, 0, nil) as? [CFString: Any] else { return false }
        let allowed: Set<CFString> = [
            kCGImagePropertyPixelWidth, kCGImagePropertyPixelHeight, kCGImagePropertyDepth, kCGImagePropertyColorModel,
            kCGImagePropertyProfileName, kCGImagePropertyDPIWidth, kCGImagePropertyDPIHeight, kCGImagePropertyOrientation,
            kCGImagePropertyJFIFDictionary, kCGImagePropertyTIFFDictionary, kCGImagePropertyExifDictionary,
        ]
        guard props.keys.allSatisfy(allowed.contains),
              props[kCGImagePropertyOrientation] as? Int ?? 1 == orientation else { return false }
        let tiff = props[kCGImagePropertyTIFFDictionary] as? [CFString: Any] ?? [:]
        let exif = props[kCGImagePropertyExifDictionary] as? [CFString: Any] ?? [:]
        let exifAllowed: Set<CFString> = [kCGImagePropertyExifColorSpace, kCGImagePropertyExifPixelXDimension,
                                          kCGImagePropertyExifPixelYDimension]
        guard tiff.keys.allSatisfy({ $0 == kCGImagePropertyTIFFOrientation }), exif.keys.allSatisfy(exifAllowed.contains)
        else { return false }
        var extras = [kCGImageAuxiliaryDataTypeDepth, kCGImageAuxiliaryDataTypeDisparity, kCGImageAuxiliaryDataTypeHDRGainMap,
                      kCGImageAuxiliaryDataTypePortraitEffectsMatte, kCGImageAuxiliaryDataTypeSemanticSegmentationSkinMatte,
                      kCGImageAuxiliaryDataTypeSemanticSegmentationHairMatte, kCGImageAuxiliaryDataTypeSemanticSegmentationTeethMatte,
                      kCGImageAuxiliaryDataTypeSemanticSegmentationGlassesMatte, kCGImageAuxiliaryDataTypeSemanticSegmentationSkyMatte]
        extras.append(kCGImageAuxiliaryDataTypeISOGainMap)
        return extras.allSatisfy { CGImageSourceCopyAuxiliaryDataInfoAtIndex(source, 0, $0) == nil }
    }

    /// Both decode to the same bytes in the same color space.
    static func samePixels(_ a: Data, _ b: Data) -> Bool {
        // One after the other: decoding both at once can put them on different decoders, which round differently.
        func decode(_ data: Data) -> CGImage? {
            guard let source = CGImageSourceCreateWithData(data as CFData, nil) else { return nil }
            return CGImageSourceCreateImageAtIndex(source, 0, [kCGImageSourceShouldCacheImmediately: true] as CFDictionary)
        }
        guard let x = decode(a), let y = decode(b),
              x.width == y.width, x.height == y.height, x.bitsPerComponent == y.bitsPerComponent,
              x.bitsPerPixel == y.bitsPerPixel, x.bytesPerRow == y.bytesPerRow, x.bitmapInfo == y.bitmapInfo,
              let spaceX = x.colorSpace, let spaceY = y.colorSpace, CFEqual(spaceX, spaceY),
              let pixelsX = x.dataProvider?.data, let pixelsY = y.dataProvider?.data else { return false }
        return CFEqual(pixelsX, pixelsY)
    }
}

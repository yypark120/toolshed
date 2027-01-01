import AVFoundation
import Accelerate

/// Decoded audio and the measurements the player and the audio tools share. All on this Mac.
enum AudioSamples {
    /// The whole file as one channel at `rate` samples a second.
    static func mono(_ url: URL, rate: Double = 22_050, limit seconds: Double = 1_200) async throws -> [Float] {
        do { return try await offMain { try native(url, rate: rate, limit: seconds) } }
        catch {
            // Formats Core Audio can't open (Ogg, Opus, audio inside a video) go through FFmpeg.
            guard let ffmpeg = FFmpeg.path else { throw ToolError("Couldn't read this audio. FFmpeg opens more formats: brew install ffmpeg") }
            let data = try await Shell.run(ffmpeg, ["-hide_banner", "-loglevel", "error", "-nostdin", "-i", url.path, "-vn",
                                                    "-t", String(seconds), "-ac", "1", "-ar", String(Int(rate)), "-f", "f32le", "-"])
            let samples = data.withUnsafeBytes { Array($0.bindMemory(to: Float.self)) }
            guard !samples.isEmpty else { throw ToolError("There is no audio in this file.") }
            return samples
        }
    }

    private static func native(_ url: URL, rate: Double, limit: Double) throws -> [Float] {
        let file = try AVAudioFile(forReading: url)
        let source = file.processingFormat
        guard let target = AVAudioFormat(commonFormat: .pcmFormatFloat32, sampleRate: rate, channels: 1, interleaved: false),
              let converter = AVAudioConverter(from: source, to: target),
              let input = AVAudioPCMBuffer(pcmFormat: source, frameCapacity: 65_536),
              let output = AVAudioPCMBuffer(pcmFormat: target, frameCapacity: 65_536) else { throw ToolError("Couldn't read this audio.") }
        converter.downmix = true
        var samples: [Float] = []
        samples.reserveCapacity(Int(min(Double(file.length) / source.sampleRate, limit) * rate) + 1)
        var ended = false
        var readError: Error?
        while samples.count < Int(limit * rate) {
            var error: NSError?
            output.frameLength = 0
            let status = converter.convert(to: output, error: &error) { _, outStatus in
                if ended || file.framePosition >= file.length { ended = true; outStatus.pointee = .endOfStream; return nil }
                do { try file.read(into: input) } catch { readError = error; ended = true; outStatus.pointee = .endOfStream; return nil }
                outStatus.pointee = .haveData
                return input
            }
            if let error { throw error }
            if let readError { throw readError }
            if let data = output.floatChannelData, output.frameLength > 0 {
                samples.append(contentsOf: UnsafeBufferPointer(start: data[0], count: Int(output.frameLength)))
            }
            if status == .endOfStream || output.frameLength == 0 { break }
        }
        guard !samples.isEmpty else { throw ToolError("There is no audio in this file.") }
        return samples
    }

    /// The loudest sample in each of `count` equal slices.
    static func peaks(_ samples: [Float], count: Int) -> [Float] {
        guard !samples.isEmpty, count > 0 else { return [] }
        return samples.withUnsafeBufferPointer { all in
            (0..<count).map { i in
                let start = i * all.count / count, end = max(start + 1, (i + 1) * all.count / count)
                var peak: Float = 0
                vDSP_maxmgv(all.baseAddress! + start, 1, &peak, vDSP_Length(min(end, all.count) - start))
                return peak
            }
        }
    }

    /// Magnitude spectra of `size`-sample windows, `hop` samples apart.
    static func spectra(_ samples: [Float], size: Int, hop: Int, each: (Int, [Float]) -> Void) {
        guard samples.count >= size, let fft = vDSP.FFT(log2n: vDSP_Length(log2(Float(size))), radix: .radix2, ofType: DSPSplitComplex.self) else { return }
        let window = vDSP.window(ofType: Float.self, usingSequence: .hanningDenormalized, count: size, isHalfWindow: false)
        var real = [Float](repeating: 0, count: size / 2), imaginary = real, magnitudes = real
        var frame = 0, start = 0
        while start + size <= samples.count {
            let windowed = vDSP.multiply(window, samples[start..<start + size])
            real.withUnsafeMutableBufferPointer { r in
                imaginary.withUnsafeMutableBufferPointer { i in
                    var split = DSPSplitComplex(realp: r.baseAddress!, imagp: i.baseAddress!)
                    windowed.withUnsafeBytes { bytes in
                        vDSP_ctoz(bytes.bindMemory(to: DSPComplex.self).baseAddress!, 2, &split, 1, vDSP_Length(size / 2))
                    }
                    fft.forward(input: split, output: &split)
                    vDSP_zvabs(&split, 1, &magnitudes, 1, vDSP_Length(size / 2))
                }
            }
            each(frame, magnitudes)
            frame += 1
            start += hop
        }
    }
}

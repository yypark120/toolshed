import SwiftUI
import AVFoundation
import Combine

/// What the player draws: the shape of the whole file, and the spectrum at every thirtieth of a second.
struct AudioProfile: Sendable {
    static let bandCount = 32
    static let framesPerSecond = 30.0
    var peaks: [Float]
    /// `bandCount` levels (0…1) for each frame.
    var levels: [Float]
    var duration: Double

    /// The levels at any moment, blended between the two analysed frames around it,
    /// so the bars move at the screen's rate rather than the analysis's.
    func bands(at time: Double) -> [Float] {
        let frames = levels.count / Self.bandCount
        guard frames > 0 else { return [] }
        let position = max(0, min(Double(frames - 1), time * Self.framesPerSecond))
        let first = Int(position), next = min(frames - 1, first + 1)
        let blend = Float(position - Double(first))
        return (0..<Self.bandCount).map { band in
            let a = levels[first * Self.bandCount + band], b = levels[next * Self.bandCount + band]
            return a + (b - a) * blend
        }
    }

    /// Calms raw levels: each band leans on its neighbours, rises quickly and falls slowly.
    static func smoothed(_ raw: [Float]) -> [Float] {
        var out = raw
        for start in stride(from: 0, to: raw.count - bandCount + 1, by: bandCount) {
            for band in 0..<bandCount {
                let left = raw[start + max(0, band - 1)], right = raw[start + min(bandCount - 1, band + 1)]
                let level = 0.25 * left + 0.5 * raw[start + band] + 0.25 * right
                let before = start == 0 ? level : out[start - bandCount + band]
                out[start + band] = before + (level - before) * (level > before ? 0.6 : 0.2)
            }
        }
        return out
    }

    static func make(_ url: URL) async throws -> AudioProfile {
        let rate = 22_050.0
        let samples = try await AudioSamples.mono(url, rate: rate)
        return try await offMain {
            let size = 1024
            // Bands spaced evenly by pitch, from 50 Hz to 10 kHz.
            let edges = (0...bandCount).map { i -> Int in
                let hz = 50 * pow(200, Double(i) / Double(bandCount))
                return min(size / 2 - 1, Int(hz / rate * Double(size)))
            }
            var levels: [Float] = []
            AudioSamples.spectra(samples, size: size, hop: Int(rate / framesPerSecond)) { _, magnitudes in
                for band in 0..<bandCount {
                    let range = edges[band]...max(edges[band], edges[band + 1])
                    let power = magnitudes[range].max() ?? 0
                    // Music has far less energy up high, so each octave is lifted a little to be seen.
                    let tilt = 4 * log2(max(1, Float(Double(edges[band] + 1) * rate / Double(size)) / 100))
                    let decibels = 20 * log10(power / Float(size / 4) + 1e-6) + tilt
                    levels.append(max(0, min(1, (decibels + 60) / 60)))
                }
            }
            return AudioProfile(peaks: AudioSamples.peaks(samples, count: 600), levels: smoothed(levels),
                                duration: Double(samples.count) / rate)
        }
    }

    @MainActor private static var cache: [String: AudioProfile] = [:]

    @MainActor static func cached(_ url: URL) -> AudioProfile? { cache[key(url)] }

    @MainActor static func load(_ url: URL) async -> AudioProfile? {
        let key = key(url)
        if let hit = cache[key] { return hit }
        guard let made = try? await make(url) else { return nil }
        if cache.count >= 12 { cache.removeAll() }
        cache[key] = made
        return made
    }

    private static func key(_ url: URL) -> String {
        let modified = (try? url.resourceValues(forKeys: [.contentModificationDateKey]).contentModificationDate) ?? nil
        return "\(url.path)|\(modified?.timeIntervalSince1970 ?? 0)"
    }
}

/// Play, a waveform to scrub through, and spectrum bars that move with what is playing.
struct AudioPlayerView: View {
    let player: AVPlayer
    let url: URL?
    /// Lines drawn over the waveform, as fractions of its length (loop cuts).
    var marks: [Double] = []
    /// A shorter version for small panes: waveform and controls only.
    var compact = false

    @State private var profile: AudioProfile?
    @State private var playing = false
    @State private var time = 0.0
    @State private var revealed = 0.0
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        TimelineView(.animation(paused: !playing)) { _ in
            let now = playing ? finite(player.currentTime().seconds) : time
            VStack(spacing: 10) {
                if !compact && !reduceMotion { spectrum(at: now).frame(minHeight: 0, maxHeight: 110) }
                waveform(at: now).frame(height: compact ? 40 : 64)
                HStack(spacing: 10) {
                    Button(playing ? "Pause" : "Play", systemImage: playing ? "pause.fill" : "play.fill", action: toggle)
                        .labelStyle(.iconOnly)
                        .contentTransition(.symbolEffect(.replace))
                        .buttonStyle(.glass)
                        .buttonBorderShape(.circle)
                    Text(Timecode.format(now.rounded(.down))).monospacedDigit()
                    Spacer()
                    Text(Timecode.format((profile?.duration ?? 0).rounded())).monospacedDigit().foregroundStyle(.secondary)
                }
                .font(.callout)
            }
        }
        .onReceive(player.publisher(for: \.timeControlStatus)) { status in
            playing = status != .paused
            if !playing { time = finite(player.currentTime().seconds) }
        }
        .task(id: url) {
            time = 0
            profile = url.flatMap(AudioProfile.cached)
            revealed = profile == nil ? 0 : 1
            guard profile == nil, let url else { return }
            let made = await AudioProfile.load(url)
            guard !Task.isCancelled else { return }
            profile = made
            withAnimation(reduceMotion ? nil : .smooth(duration: 0.6)) { revealed = 1 }
        }
    }

    private func finite(_ seconds: Double) -> Double { seconds.isFinite ? max(0, seconds) : 0 }

    private func spectrum(at now: Double) -> some View {
        let bands = profile?.bands(at: now) ?? []
        return Canvas { context, size in
            let count = AudioProfile.bandCount
            let step = size.width / CGFloat(count)
            for i in 0..<count {
                let level = CGFloat(i < bands.count ? bands[i] : 0)
                let height = max(3, level * size.height)
                let bar = CGRect(x: CGFloat(i) * step + step * 0.2, y: size.height - height, width: step * 0.6, height: height)
                context.fill(Path(roundedRect: bar, cornerRadius: bar.width / 2),
                             with: .color(.accentColor.opacity(0.55 + 0.45 * Double(level))))
            }
        }
        .accessibilityHidden(true)
    }

    private func waveform(at now: Double) -> some View {
        let peaks = profile?.peaks ?? []
        let duration = profile?.duration ?? 0
        let played = duration > 0 ? now / duration : 0
        return GeometryReader { geo in
            Canvas { context, size in
                let step: CGFloat = 4
                let bars = max(1, Int(size.width / step))
                let top = max(peaks.max() ?? 1, 0.05)
                var shape = Path()
                for i in 0..<bars {
                    let peak = peaks.isEmpty ? 0 : peaks[min(peaks.count - 1, i * peaks.count / bars)]
                    let height = max(2, CGFloat(peak / top) * size.height * revealed)
                    let bar = CGRect(x: CGFloat(i) * step, y: (size.height - height) / 2, width: 2.5, height: height)
                    shape.addRoundedRect(in: bar, cornerSize: CGSize(width: 1.25, height: 1.25))
                }
                context.fill(shape, with: .color(.secondary.opacity(0.55)))
                // Clipping, not colouring bar by bar, lets the played part sweep without stepping.
                var heard = context
                heard.clip(to: Path(CGRect(x: 0, y: 0, width: size.width * played, height: size.height)))
                heard.fill(shape, with: .color(.accentColor))
                for mark in marks {
                    context.fill(Path(CGRect(x: size.width * mark, y: 0, width: 1.5, height: size.height)), with: .color(.primary.opacity(0.7)))
                }
                if duration > 0 {
                    context.fill(Path(CGRect(x: size.width * played - 1, y: 0, width: 2, height: size.height)), with: .color(.primary))
                }
            }
            .contentShape(.rect)
            .gesture(DragGesture(minimumDistance: 0).onChanged { drag in
                seek(to: duration * max(0, min(1, drag.location.x / geo.size.width)))
            })
        }
        .accessibilityElement()
        .accessibilityLabel("Position")
        .accessibilityValue(Timecode.format(now.rounded()))
        .accessibilityAdjustableAction { seek(to: now + ($0 == .increment ? 5 : -5)) }
    }

    private func seek(to seconds: Double) {
        time = max(0, seconds)
        player.seek(to: CMTime(seconds: time, preferredTimescale: 600), toleranceBefore: .zero, toleranceAfter: .zero)
    }

    private func toggle() {
        if playing { return player.pause() }
        if let duration = profile?.duration, finite(player.currentTime().seconds) >= duration - 0.1 { seek(to: 0) }
        player.play()
    }
}

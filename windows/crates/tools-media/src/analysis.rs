//! Tempo, beat position, musical key and the track check, estimated by signal processing. No
//! models. A line-for-line port of `AudioAnalysis.swift`, so both systems give the same answers.

use crate::samples::{self, spectra};
use crate::util::{args, p};
use serde::Serialize;
use std::path::Path;
use toolshed_kit::{bail, err, ffmpeg, Ctx, Result};

/// The rate the tempo and key are measured at.
pub const RATE: u32 = 22_050;

#[derive(Debug, Clone, Serialize)]
pub struct Track {
    pub bpm: f64,
    /// Seconds to the first beat.
    #[serde(rename = "firstBeat")]
    pub first_beat: f64,
    /// Such as "A minor".
    pub key: String,
    /// The DJ wheel code for the key, such as "8A".
    pub camelot: String,
    pub duration: f64,
}

pub fn track(ctx: &Ctx, file: &Path) -> Result<Track> {
    let samples = samples::mono(ctx, file, RATE, 1_200.0)?;
    ctx.progress(0.4);
    track_of(ctx, &samples, RATE as f64)
}

pub fn track_of(ctx: &Ctx, samples: &[f32], rate: f64) -> Result<Track> {
    if samples.len() <= (rate * 3.0) as usize {
        bail!("This is too short to find a tempo. It needs a few seconds.");
    }
    // Tempo and key don't depend on each other.
    let (found, named) = std::thread::scope(|scope| {
        let named = scope.spawn(|| key(ctx, samples, rate));
        (tempo(ctx, samples, rate), named.join().unwrap_or_else(|_| Err(err!("Couldn't tell the key."))))
    });
    let (bpm, first_beat) = found?;
    ctx.progress(0.9);
    let (key, camelot) = named?;
    Ok(Track { bpm, first_beat, key, camelot, duration: samples.len() as f64 / rate })
}

/// "128" or "127.5".
pub fn tempo_text(bpm: f64) -> String {
    if bpm == bpm.round() {
        format!("{}", bpm as i64)
    } else {
        format!("{bpm:.1}")
    }
}

fn dot_at(x: &[f32], lag: usize) -> f32 {
    // Eight sums side by side, which the compiler turns into SIMD.
    let (a, b) = (&x[..x.len() - lag], &x[lag..]);
    let mut sums = [0f32; 8];
    let (mut ac, mut bc) = (a.chunks_exact(8), b.chunks_exact(8));
    for (a, b) in (&mut ac).zip(&mut bc) {
        for i in 0..8 {
            sums[i] += a[i] * b[i];
        }
    }
    let rest: f32 = ac.remainder().iter().zip(bc.remainder()).map(|(a, b)| a * b).sum();
    (sums.iter().sum::<f32>() + rest) / a.len() as f32
}

/// The tempo is the beat spacing at which the track's onsets best line up with themselves.
pub fn tempo(ctx: &Ctx, samples: &[f32], rate: f64) -> Result<(f64, f64)> {
    let (hop, size) = (256usize, 1024usize);
    let fps = rate / hop as f64;
    let mut onsets: Vec<f32> = Vec::new();
    let mut lows: Vec<f32> = Vec::new();
    let mut last = vec![0f32; size / 2];
    spectra(ctx, samples, size, hop, |magnitudes| {
        let (mut rise, mut low) = (0f32, 0f32);
        for (i, m) in magnitudes.iter().enumerate() {
            let level = (1.0 + m).ln();
            let step = (level - last[i]).max(0.0);
            rise += step;
            if i < 8 {
                low += step; // under about 170 Hz, where the kick is
            }
            last[i] = level;
        }
        onsets.push(rise);
        lows.push(low);
    })?;
    if onsets.len() <= 8 {
        bail!("This is too short to find a tempo.");
    }
    onsets[0] = 0.0;
    // Keep only what stands out from its surroundings.
    let radius = (fps * 0.2) as usize;
    let mut sums = vec![0f32; onsets.len() + 1];
    for (i, v) in onsets.iter().enumerate() {
        sums[i + 1] = sums[i] + v;
    }
    let sharp: Vec<f32> = (0..onsets.len())
        .map(|i| {
            let (a, b) = (i.saturating_sub(radius), (i + radius + 1).min(onsets.len()));
            (onsets[i] - (sums[b] - sums[a]) / (b - a) as f32).max(0.0)
        })
        .collect();
    if sharp.iter().fold(0f32, |m, v| m.max(*v)) <= 0.5 {
        bail!("There is no beat to measure here.");
    }

    let longest = (sharp.len() - 1).min((fps * 60.0 / 60.0 * 4.0) as usize + 2);
    let mut matched = vec![0f32; longest + 1];
    for (lag, value) in matched.iter_mut().enumerate().skip(1) {
        *value = dot_at(&sharp, lag);
    }
    let at = |lag: f64| -> f32 {
        let i = lag as usize;
        if i + 1 > longest {
            return 0.0;
        }
        let f = (lag - i as f64) as f32;
        matched[i] * (1.0 - f) + matched[i + 1] * f
    };
    let (mut best, mut best_score) = (120.0f64, f32::NEG_INFINITY);
    for step in 0..=1400 {
        let bpm = 60.0 + step as f64 * 0.1;
        let lag = fps * 60.0 / bpm;
        // Leans toward the middle of the range, where half and double tempo are told apart.
        let lean = (-0.5 * ((bpm / 120.0).log2() / 0.9).powi(2)).exp() as f32;
        let score = (at(lag) + 0.5 * at(lag * 2.0) + 0.25 * at(lag * 4.0)) * lean;
        if score > best_score {
            best_score = score;
            best = bpm;
        }
    }
    // DJs count slow readings double (87 is 174) when the faster pulse is nearly as strong.
    if best < 90.0 && at(fps * 30.0 / best) > 0.5 * at(fps * 60.0 / best) {
        best *= 2.0;
    }
    // A beat is only about forty steps long, so the exact tempo comes from how far apart beats many
    // beats from each other are.
    for beats in [8.0f64, 16.0, 32.0] {
        ctx.check()?;
        let guess = fps * 60.0 / best * beats;
        let (low, high) = ((guess * 0.99) as usize, (guess * 1.01).ceil() as usize);
        if !(low > 1 && high < sharp.len() / 2) {
            break;
        }
        let scores: Vec<f32> = (low - 1..=high + 1).map(|lag| dot_at(&sharp, lag)).collect();
        if scores.len() < 3 {
            break;
        }
        let mut top = 1;
        for i in 1..scores.len() - 1 {
            if scores[i] > scores[top] {
                top = i;
            }
        }
        let (before, peak, after) = (scores[top - 1], scores[top], scores[top + 1]);
        let bend = before - 2.0 * peak + after;
        let lag = (low - 1 + top) as f64 + if bend < 0.0 { (0.5 * (before - after) / bend) as f64 } else { 0.0 };
        best = fps * 60.0 * beats / lag;
    }
    best = if (best - best.round()).abs() < 0.15 { best.round() } else { (best * 10.0).round() / 10.0 };

    let period = fps * 60.0 / best;
    // The beat falls where the kick does; off-beat hats would otherwise pull it half a beat over.
    lows[0] = 0.0;
    let n = lows.len();
    let kicks: Vec<f32> = if lows.iter().fold(0f32, |m, v| m.max(*v)) > 1.0 {
        (0..n).map(|i| (lows[i] - (lows[i.saturating_sub(1)] + lows[(i + 1).min(n - 1)]) / 4.0).max(0.0)).collect()
    } else {
        sharp
    };
    let (mut phase, mut phase_score) = (0usize, f32::NEG_INFINITY);
    for start in 0..(period as usize).max(1) {
        let (mut sum, mut t) = (0f32, start as f64);
        while (t as usize) < kicks.len() {
            sum += kicks[t as usize];
            t += period;
        }
        if sum > phase_score {
            phase_score = sum;
            phase = start;
        }
    }
    // An onset shows up when it enters the window, which is centred half a window later.
    let mut first = (phase as f64 * hop as f64 + size as f64 / 2.0) / rate;
    let beat = 60.0 / best;
    if first > beat - 0.06 {
        first -= beat;
    }
    Ok((best, first.max(0.0)))
}

/// How strongly each of the twelve notes sounds, matched against the usual shape of major and
/// minor keys.
pub fn key(ctx: &Ctx, samples: &[f32], rate: f64) -> Result<(String, String)> {
    let size = 8192;
    let mut chroma = [0f32; 12];
    spectra(ctx, samples, size, size / 2, |magnitudes| {
        for (bin, m) in magnitudes.iter().enumerate().skip(1) {
            let hz = bin as f64 * rate / size as f64;
            if !(55.0..=2_000.0).contains(&hz) {
                continue;
            }
            let note = (12.0 * (hz / 440.0).log2()).round() as i64 + 69;
            chroma[note.rem_euclid(12) as usize] += m;
        }
    })?;
    const MAJOR: [f32; 12] = [6.35, 2.23, 3.48, 2.33, 4.38, 4.09, 2.52, 5.19, 2.39, 3.66, 2.29, 2.88];
    const MINOR: [f32; 12] = [6.33, 2.68, 3.52, 5.38, 2.60, 3.53, 2.54, 4.75, 3.98, 2.69, 3.34, 3.17];
    fn correlation(a: &[f32; 12], b: &[f32; 12]) -> f32 {
        let (ma, mb) = (a.iter().sum::<f32>() / 12.0, b.iter().sum::<f32>() / 12.0);
        let (mut xy, mut xx, mut yy) = (0f32, 0f32, 0f32);
        for i in 0..12 {
            let (x, y) = (a[i] - ma, b[i] - mb);
            xy += x * y;
            xx += x * x;
            yy += y * y;
        }
        let d = (xx * yy).sqrt();
        if d > 0.0 {
            xy / d
        } else {
            0.0
        }
    }
    let (mut score, mut root, mut minor) = (f32::NEG_INFINITY, 0usize, false);
    for r in 0..12 {
        let mut turned = [0f32; 12];
        for (i, t) in turned.iter_mut().enumerate() {
            *t = chroma[(i + r) % 12];
        }
        for (profile, is_minor) in [(&MAJOR, false), (&MINOR, true)] {
            let s = correlation(&turned, profile);
            if s > score {
                (score, root, minor) = (s, r, is_minor);
            }
        }
    }
    const NAMES: [&str; 12] = ["C", "D♭", "D", "E♭", "E", "F", "F♯", "G", "A♭", "A", "B♭", "B"];
    Ok((format!("{} {}", NAMES[root], if minor { "minor" } else { "major" }), camelot(root, minor)))
}

/// A minor key shares its number with the major key three semitones up.
pub fn camelot(root: usize, minor: bool) -> String {
    let major = if minor { (root + 3) % 12 } else { root };
    format!("{}{}", (major * 7 % 12 + 7) % 12 + 1, if minor { "A" } else { "B" })
}

// MARK: Track check

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, PartialOrd, Ord)]
#[serde(rename_all = "lowercase")]
pub enum Verdict {
    Good,
    Caution,
    Poor,
}

#[derive(Debug, Clone, Serialize)]
pub struct Check {
    pub verdict: Verdict,
    pub text: String,
}

fn check(verdict: Verdict, text: impl Into<String>) -> Check {
    Check { verdict, text: text.into() }
}

#[derive(Debug, Clone)]
pub struct Quality {
    /// Integrated loudness, LUFS.
    pub loudness: f64,
    /// True peak, dBTP.
    pub peak: f64,
    /// Places where three or more samples in a row sit at full scale.
    pub clipped: u64,
    /// The highest frequency with real content, in Hz.
    pub cutoff: f64,
    pub kilobits: i64,
    /// Level in dB across the spectrum, lowest frequency first, for the graph.
    pub spectrum: Vec<f32>,
}

impl Quality {
    pub fn bandwidth(&self) -> Check {
        let khz = (self.cutoff / 1000.0) as i64;
        if self.cutoff < 16_500.0 {
            check(Verdict::Poor, format!("Very little above {khz} kHz. This sounds like a 128 kbps source or lower."))
        } else if self.cutoff < 19_000.0 {
            check(Verdict::Caution, format!("Content stops around {khz} kHz, as a 192 kbps file or a filtered source would."))
        } else {
            check(Verdict::Good, format!("Content reaches {} kHz, the full range.", (self.cutoff / 1000.0).round() as i64))
        }
    }

    pub fn clipping(&self) -> Check {
        let n = self.clipped;
        if n > 100 {
            check(Verdict::Poor, format!("Clips in {n} places. Expect audible distortion on a loud system."))
        } else if n > 0 {
            check(Verdict::Caution, format!("Touches full scale in {n} place{}.", if n == 1 { "" } else { "s" }))
        } else if self.peak > -0.1 {
            check(Verdict::Caution, format!("No flat-topped samples, but the true peak is {:+.1} dBTP.", self.peak))
        } else {
            check(Verdict::Good, format!("No clipping. True peak {:.1} dBTP.", self.peak))
        }
    }

    pub fn level(&self) -> Check {
        let value = format!("{:.1} LUFS", self.loudness);
        if self.loudness < -16.0 {
            check(Verdict::Caution, format!("{value} is quiet next to club tracks, which are usually around −9 to −6."))
        } else if self.loudness > -5.0 {
            check(Verdict::Caution, format!("{value} is very loud and likely heavily limited."))
        } else {
            check(Verdict::Good, format!("{value} is a normal level."))
        }
    }

    pub fn overall(&self) -> Verdict {
        self.bandwidth().verdict.max(self.clipping().verdict).max(self.level().verdict)
    }
}

/// Reads the integrated loudness and true peak from FFmpeg's ebur128 summary.
fn loudness(ctx: &Ctx, file: &Path) -> Result<(f64, f64)> {
    let a = args!["-nostats", "-i", p(file), "-vn", "-af", "ebur128=peak=true:framelog=verbose", "-f", "null", "-"];
    let refs: Vec<&str> = a.iter().map(String::as_str).collect();
    let report = ffmpeg::analyze(ctx, &refs)?;
    let summary = report.rsplit("Summary:").next().unwrap_or("");
    let number = |label: &str| summary.split(label).nth(1).and_then(|s| s.split_whitespace().next()).and_then(|v| v.parse::<f64>().ok());
    match (number("I:"), number("Peak:")) {
        (Some(l), Some(p)) => Ok((l, p)),
        _ => Err(err!("Couldn't measure this file.")),
    }
}

/// The highest frequency with real content, and the spectrum for the graph.
pub fn bandwidth(ctx: &Ctx, samples: &[f32], rate: f64) -> Result<(f64, Vec<f32>)> {
    let size = 4096usize;
    let mut sum = vec![0f32; size / 2];
    let mut frames = 0u32;
    spectra(ctx, samples, size, size * 4, |magnitudes| {
        for (s, m) in sum.iter_mut().zip(magnitudes) {
            *s += m;
        }
        frames += 1;
    })?;
    if frames == 0 {
        return Ok((0.0, Vec::new()));
    }
    let levels: Vec<f32> = sum.iter().map(|s| 20.0 * (s / frames as f32 / (size / 4) as f32 + 1e-9).log10()).collect();
    let per_bin = rate / size as f64;
    let mut middle = levels[(1_000.0 / per_bin) as usize..=(5_000.0 / per_bin) as usize].to_vec();
    middle.sort_by(f32::total_cmp);
    // Real content, even quiet cymbals, stays within 50 dB of the middle; an encoder's filter doesn't.
    let floor = middle[middle.len() / 2] - 50.0;
    let top = levels.iter().rposition(|l| *l > floor).unwrap_or(0);
    let graph = levels.chunks(16).map(|c| c.iter().copied().fold(f32::NEG_INFINITY, f32::max)).collect();
    Ok((top as f64 * per_bin, graph))
}

/// Counts runs of full-scale samples per channel in interleaved blocks.
pub struct Clipping {
    runs: Vec<i32>,
    next: usize,
    pub total: u64,
}

impl Clipping {
    pub fn new(channels: usize) -> Self {
        Clipping { runs: vec![0; channels.max(1)], next: 0, total: 0 }
    }

    pub fn add(&mut self, block: &[f32]) {
        for &sample in block {
            let run = &mut self.runs[self.next];
            // A run is signed, so a jump from one extreme to the other starts a new one.
            if sample.abs() >= 0.999 {
                *run = if sample > 0.0 { (*run).max(0) + 1 } else { (*run).min(0) - 1 };
                if run.abs() == 3 {
                    self.total += 1;
                }
            } else {
                *run = 0;
            }
            self.next = (self.next + 1) % self.runs.len();
        }
    }
}

pub fn channels(ctx: &Ctx, file: &Path) -> usize {
    ffmpeg::probe_json(ctx, file, &["-select_streams", "a:0", "-show_entries", "stream=channels"])
        .ok()
        .and_then(|v| v["streams"][0]["channels"].as_u64())
        .unwrap_or(2) as usize
}

pub fn quality(ctx: &Ctx, file: &Path) -> Result<Quality> {
    // The three readings each decode the file, so they run side by side.
    let (loudness, clipped, spectrum) = std::thread::scope(|scope| {
        let loud = scope.spawn(|| loudness(ctx, file));
        let clip = scope.spawn(|| {
            let mut clipping = Clipping::new(channels(ctx, file));
            samples::stream(ctx, file, &[], |block| clipping.add(block)).map(|_| clipping.total)
        });
        let spectrum = samples::mono(ctx, file, 44_100, 600.0).and_then(|s| bandwidth(ctx, &s, 44_100.0));
        ctx.progress(0.5);
        (
            loud.join().unwrap_or_else(|_| Err(err!("Couldn't measure this file."))),
            clip.join().unwrap_or_else(|_| Err(err!("Couldn't measure this file."))),
            spectrum,
        )
    });
    let ((loudness, peak), clipped, (cutoff, spectrum)) = (loudness?, clipped?, spectrum?);
    let seconds = ffmpeg::duration(ctx, file);
    let bytes = crate::util::file_len(file) as f64;
    let kilobits = if seconds > 0.0 { (bytes * 8.0 / seconds / 1000.0) as i64 } else { 0 };
    Ok(Quality { loudness, peak, clipped, cutoff, kilobits, spectrum })
}

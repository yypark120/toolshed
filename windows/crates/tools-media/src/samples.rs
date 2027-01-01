//! Decoded audio and the measurements the player and the audio tools share. The Windows side of
//! `AudioSamples.swift`: FFmpeg decodes where the Mac asks Core Audio, and the FFT is scaled the
//! way vDSP scales it, so the thresholds in the analysis mean the same on both.

use crate::util::{args, p};
use realfft::RealFftPlanner;
use std::io::Read;
use std::path::Path;
use std::process::Stdio;
use toolshed_kit::{bail, ffmpeg, shell, Ctx, Result, ToolError};

/// Decodes `file` to raw 32-bit float samples and hands them over a block at a time, so a long
/// recording never has to fit in memory. `output` are FFmpeg's output options ("-ac", "1"…).
pub fn stream(ctx: &Ctx, file: &Path, output: &[String], mut each: impl FnMut(&[f32])) -> Result<()> {
    let ffmpeg = ffmpeg::path().ok_or_else(|| ToolError::msg("FFmpeg isn't installed."))?;
    let mut a = args!["-hide_banner", "-loglevel", "quiet", "-nostdin", "-i", p(file), "-vn", "-map", "0:a:0"];
    a.extend_from_slice(output);
    a.extend(args!["-c:a", "pcm_f32le", "-f", "f32le", "-"]);
    ctx.check()?;
    let mut child = shell::command(ffmpeg).args(&a).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn()?;
    let mut out = child.stdout.take().ok_or_else(|| ToolError::msg("Couldn't read this audio."))?;
    let mut bytes = vec![0u8; 1 << 16];
    let mut block = Vec::with_capacity(1 << 14);
    let (mut held, mut any) = (0, false);
    loop {
        if ctx.is_cancelled() {
            let _ = child.kill();
            let _ = child.wait();
            return Err(ToolError::cancelled());
        }
        let read = out.read(&mut bytes[held..])?;
        if read == 0 {
            break;
        }
        let ready = held + read;
        let whole = ready / 4 * 4;
        block.clear();
        block.extend(bytes[..whole].chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])));
        if !block.is_empty() {
            any = true;
            each(&block);
        }
        bytes.copy_within(whole..ready, 0);
        held = ready - whole;
    }
    let status = child.wait()?;
    if !any {
        bail!("{}", if status.success() { "There is no audio in this file." } else { "Couldn't read this audio." });
    }
    Ok(())
}

/// FFmpeg options for one channel at `rate` samples a second, mixed down at equal weight as
/// Core Audio does it.
pub fn mono_args(rate: u32) -> Vec<String> {
    args!["-ac", "1", "-rematrix_maxval", "1.0", "-ar", rate]
}

/// The whole file (up to `limit` seconds) as one channel at `rate` samples a second.
pub fn mono(ctx: &Ctx, file: &Path, rate: u32, limit: f64) -> Result<Vec<f32>> {
    let mut output = args!["-t", limit];
    output.extend(mono_args(rate));
    let mut samples = Vec::new();
    stream(ctx, file, &output, |block| samples.extend_from_slice(block))?;
    Ok(samples)
}

/// The loudest sample in each of `count` equal slices.
pub fn peaks(samples: &[f32], count: usize) -> Vec<f32> {
    if samples.is_empty() {
        return Vec::new();
    }
    (0..count)
        .map(|i| {
            let start = i * samples.len() / count;
            let end = (start + 1).max((i + 1) * samples.len() / count).min(samples.len());
            samples[start..end].iter().fold(0f32, |m, s| m.max(s.abs()))
        })
        .collect()
}

/// Magnitude spectra of `size`-sample Hann windows.
pub struct Spectrum {
    window: Vec<f32>,
    fft: std::sync::Arc<dyn realfft::RealToComplex<f32>>,
    input: Vec<f32>,
    output: Vec<realfft::num_complex::Complex<f32>>,
    scratch: Vec<realfft::num_complex::Complex<f32>>,
    pub magnitudes: Vec<f32>,
}

impl Spectrum {
    pub fn new(size: usize) -> Self {
        let fft = RealFftPlanner::<f32>::new().plan_fft_forward(size);
        let window = (0..size).map(|i| (0.5 * (1.0 - (2.0 * std::f64::consts::PI * i as f64 / size as f64).cos())) as f32).collect();
        Spectrum { window, input: fft.make_input_vec(), output: fft.make_output_vec(), scratch: fft.make_scratch_vec(), magnitudes: vec![0.0; size / 2], fft }
    }

    /// `size / 2` magnitudes of one window, twice the textbook DFT's, as vDSP returns them.
    pub fn of(&mut self, frame: &[f32]) -> &[f32] {
        for (to, (s, w)) in self.input.iter_mut().zip(frame.iter().zip(&self.window)) {
            *to = s * w;
        }
        // The buffers come from the plan, so the sizes always match.
        let _ = self.fft.process_with_scratch(&mut self.input, &mut self.output, &mut self.scratch);
        let half = self.magnitudes.len();
        for i in 1..half {
            self.magnitudes[i] = 2.0 * self.output[i].norm();
        }
        // vDSP packs the Nyquist bin beside the constant one.
        self.magnitudes[0] = 2.0 * self.output[0].re.hypot(self.output[half].re);
        &self.magnitudes
    }
}

/// Calls `each` with the spectrum of every window, `hop` samples apart.
pub fn spectra(ctx: &Ctx, samples: &[f32], size: usize, hop: usize, mut each: impl FnMut(&[f32])) -> Result<()> {
    let mut spectrum = Spectrum::new(size);
    let (mut start, mut frame) = (0, 0usize);
    while start + size <= samples.len() {
        if frame % 512 == 0 {
            ctx.check()?;
        }
        each(spectrum.of(&samples[start..start + size]));
        start += hop;
        frame += 1;
    }
    Ok(())
}

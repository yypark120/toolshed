//! Capturing sound with WASAPI (the microphone, or what the speakers are playing) and mixing it on
//! the same clock the screen frames use, so picture and sound stay together.

use crate::mf::SAMPLE_RATE;
use std::collections::VecDeque;
use toolshed_kit::{bail, Result, ToolError};
use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Foundation::E_ACCESSDENIED;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_ALL, STGM_READ};
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};

/// Now, in 100 ns units on the performance counter: the clock WASAPI and screen capture stamp with.
pub fn clock() -> i64 {
    let (mut count, mut per_second) = (0i64, 0i64);
    // SAFETY: both only write to the locals.
    unsafe {
        let _ = QueryPerformanceCounter(&mut count);
        let _ = QueryPerformanceFrequency(&mut per_second);
    }
    (count as i128 * 10_000_000 / per_second.max(1) as i128) as i64
}

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Microphone,
    /// What is playing through the default speakers.
    SystemSound,
}

pub struct Packet {
    /// When the first sample was captured, on [`clock`].
    pub time: i64,
    /// Interleaved, with the channel count the stream was opened with.
    pub samples: Vec<f32>,
    /// Samples were lost before this packet, or the time can't be followed on from the last one.
    pub gap: bool,
}

pub struct Stream {
    client: IAudioClient,
    capture: IAudioCaptureClient,
    channels: u16,
}

fn enumerator() -> windows::core::Result<IMMDeviceEnumerator> {
    // SAFETY: COM is initialized by the caller (mf::init).
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
}

/// The microphones, as `(id, name, is the default)`.
pub fn microphones() -> Vec<(String, String, bool)> {
    if crate::mf::init().is_err() {
        return Vec::new();
    }
    // SAFETY: plain COM enumeration; the id strings are freed after copying.
    unsafe {
        let Ok(all) = enumerator() else { return Vec::new() };
        let id_of = |d: &IMMDevice| -> Option<String> {
            let p = d.GetId().ok()?;
            let s = p.to_string().ok();
            CoTaskMemFree(Some(p.0 as *const _));
            s
        };
        let default = all.GetDefaultAudioEndpoint(eCapture, eConsole).ok().and_then(|d| id_of(&d));
        let Ok(list) = all.EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE) else { return Vec::new() };
        (0..list.GetCount().unwrap_or(0))
            .filter_map(|i| {
                let device = list.Item(i).ok()?;
                let id = id_of(&device)?;
                let name = device
                    .OpenPropertyStore(STGM_READ)
                    .and_then(|s| s.GetValue(&PKEY_Device_FriendlyName))
                    .map(|v| v.to_string())
                    .unwrap_or_else(|_| "Microphone".into());
                let is_default = default.as_deref() == Some(id.as_str());
                Some((id, name, is_default))
            })
            .collect()
    }
}

fn open_error(kind: Kind, e: windows::core::Error) -> ToolError {
    if e.code() == E_ACCESSDENIED {
        return ToolError::msg("Allow microphone access for desktop apps in Settings → Privacy & security → Microphone.");
    }
    ToolError::msg(match kind {
        Kind::Microphone => format!("Couldn't open the microphone. Check that one is connected. ({})", e.message()),
        Kind::SystemSound => format!("Couldn't record system audio. Check that speakers or headphones are set up. ({})", e.message()),
    })
}

impl Stream {
    /// Opens the default device (or the microphone with `device` as its id) at 48 kHz float with the
    /// wanted channel count; Windows converts from whatever the device runs at.
    pub fn open(kind: Kind, device: Option<&str>, channels: u16) -> Result<Stream> {
        crate::mf::init()?;
        // SAFETY: standard shared-mode capture setup; the format outlives Initialize.
        let opened = unsafe {
            (|| -> windows::core::Result<Stream> {
                let all = enumerator()?;
                let device = match (kind, device.filter(|d| !d.is_empty())) {
                    (Kind::Microphone, Some(id)) => all.GetDevice(PCWSTR(HSTRING::from(id).as_ptr()))?,
                    (Kind::Microphone, None) => all.GetDefaultAudioEndpoint(eCapture, eConsole)?,
                    (Kind::SystemSound, _) => all.GetDefaultAudioEndpoint(eRender, eConsole)?,
                };
                let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
                let block = channels * 4;
                let format = WAVEFORMATEX {
                    wFormatTag: 3, // IEEE float
                    nChannels: channels,
                    nSamplesPerSec: SAMPLE_RATE,
                    nAvgBytesPerSec: SAMPLE_RATE * block as u32,
                    nBlockAlign: block,
                    wBitsPerSample: 32,
                    cbSize: 0,
                };
                let mut flags = AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
                if kind == Kind::SystemSound {
                    flags |= AUDCLNT_STREAMFLAGS_LOOPBACK;
                }
                // A two second buffer, so a busy moment doesn't lose anything.
                client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 20_000_000, 0, &format, None)?;
                let capture: IAudioCaptureClient = client.GetService()?;
                client.Start()?;
                Ok(Stream { client, capture, channels })
            })()
        };
        opened.map_err(|e| open_error(kind, e))
    }

    /// Everything captured since the last call.
    pub fn read(&mut self, mut each: impl FnMut(Packet)) -> Result<()> {
        // SAFETY: each buffer is copied before it is released.
        unsafe {
            loop {
                let pending = self.capture.GetNextPacketSize().map_err(|_| ToolError::msg("The audio device was disconnected."))?;
                if pending == 0 {
                    return Ok(());
                }
                let mut data = std::ptr::null_mut();
                let (mut frames, mut flags, mut time) = (0u32, 0u32, 0u64);
                if self.capture.GetBuffer(&mut data, &mut frames, &mut flags, None, Some(&mut time)).is_err() {
                    bail!("The audio device was disconnected.");
                }
                let count = frames as usize * self.channels as usize;
                let samples = if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 || data.is_null() {
                    vec![0.0; count]
                } else {
                    // The buffer is byte-aligned as far as Rust knows.
                    (0..count).map(|i| std::ptr::read_unaligned((data as *const f32).add(i))).collect()
                };
                let bad_time = flags & AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR.0 as u32 != 0;
                let gap = bad_time || flags & AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY.0 as u32 != 0;
                let time = if bad_time || time == 0 { clock() - frames as i64 * 10_000_000 / SAMPLE_RATE as i64 } else { time as i64 };
                self.capture.ReleaseBuffer(frames)?;
                each(Packet { time, samples, gap });
            }
        }
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        // SAFETY: stopping a started client.
        unsafe {
            let _ = self.client.Stop();
        }
    }
}

/// Lays packets from one or more sources on a common timeline and adds them together.
pub struct Mixer {
    channels: usize,
    /// When the recording began, on [`clock`].
    start: i64,
    /// Samples not yet taken, beginning at frame `taken`.
    waiting: VecDeque<f32>,
    taken: u64,
    /// Where each source's next sample goes, if it carries straight on.
    next: Vec<Option<i64>>,
}

impl Mixer {
    pub fn new(channels: u16, start: i64, sources: usize) -> Mixer {
        Mixer { channels: channels as usize, start, waiting: VecDeque::new(), taken: 0, next: vec![None; sources] }
    }

    pub fn add(&mut self, source: usize, packet: &Packet) {
        let frames = packet.samples.len() / self.channels;
        let by_clock = ((packet.time - self.start) as i128 * SAMPLE_RATE as i128 / 10_000_000) as i64;
        // Timestamps jitter by a little; a source that hasn't lost anything is simply continued.
        let at = match self.next[source] {
            Some(next) if !packet.gap && (by_clock - next).abs() < SAMPLE_RATE as i64 / 50 => next,
            _ => by_clock,
        };
        self.next[source] = Some(at + frames as i64);
        for frame in 0..frames {
            let position = at + frame as i64 - self.taken as i64;
            if position < 0 {
                continue; // before the recording began, or already written
            }
            let first = position as usize * self.channels;
            if self.waiting.len() < first + self.channels {
                self.waiting.resize(first + self.channels, 0.0);
            }
            for c in 0..self.channels {
                self.waiting[first + c] += packet.samples[frame * self.channels + c];
            }
        }
    }

    /// The mixed sound up to `time`, with silence where nothing arrived, and the frame it starts at.
    pub fn take(&mut self, time: i64) -> (u64, Vec<i16>) {
        let until = ((time - self.start).max(0) as i128 * SAMPLE_RATE as i128 / 10_000_000) as u64;
        let from = self.taken;
        let frames = until.saturating_sub(from) as usize;
        let count = frames * self.channels;
        let mut out = Vec::with_capacity(count);
        let have = count.min(self.waiting.len());
        out.extend(self.waiting.drain(..have).map(to_i16));
        out.resize(count, 0);
        self.taken += frames as u64;
        (from, out)
    }
}

pub fn to_i16(sample: f32) -> i16 {
    (sample * 32767.0).round().clamp(-32768.0, 32767.0) as i16
}

/// The meter's value for some samples: RMS in dBFS mapped from -60…0 onto 0…1, as on the Mac.
pub fn level(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let mean = samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32;
    let db = 10.0 * mean.max(1e-12).log10();
    ((db + 60.0) / 60.0).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: i64 = 10_000;

    #[test]
    fn sources_are_placed_by_time_and_added() {
        let mut mix = Mixer::new(1, 1000 * MS, 2);
        let tone = |time: i64, value: f32| Packet { time, samples: vec![value; 480], gap: false };
        mix.add(0, &tone(1000 * MS, 0.25)); // 0–10 ms
        mix.add(0, &tone(1011 * MS, 0.25)); // jitter: carries straight on at 10 ms
        mix.add(1, &tone(1010 * MS, 0.5)); // 10–20 ms on top
        mix.add(1, &tone(990 * MS, 0.9)); // before the start: dropped
        let (from, out) = mix.take(1030 * MS);
        assert_eq!((from, out.len()), (0, 1440));
        assert_eq!(out[0], to_i16(0.25));
        assert_eq!(out[481], to_i16(0.75));
        assert_eq!(out[1439], 0);
        // Nothing arriving is silence, and the timeline keeps going.
        assert_eq!(mix.take(1040 * MS), (1440, vec![0; 480]));
    }

    #[test]
    fn meter_scale() {
        assert_eq!(level(&[0.0; 10]), 0.0);
        assert_eq!(level(&[1.0; 10]), 1.0);
        assert!((level(&[0.0316; 10]) - 0.5).abs() < 0.01);
        assert_eq!(to_i16(2.0), 32767);
    }
}

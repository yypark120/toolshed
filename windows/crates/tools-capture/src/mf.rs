//! Writing MP4 and M4A with Media Foundation, which is part of Windows: H.264 (on the graphics card
//! when it can) and AAC. The Windows counterpart of AVAssetWriter.

use std::path::Path;
use std::sync::OnceLock;
use toolshed_kit::{Result, ToolError};
use windows::core::{GUID, HSTRING};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};

pub const SAMPLE_RATE: u32 = 48_000;

/// COM and Media Foundation for the calling thread.
pub fn init() -> Result<()> {
    static STARTED: OnceLock<bool> = OnceLock::new();
    // SAFETY: "already initialized" (in either mode) is fine.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    // SAFETY: started once and left running for the life of the process.
    let started = *STARTED.get_or_init(|| unsafe { MFStartup(MF_VERSION, MFSTARTUP_FULL).is_ok() });
    if !started {
        return Err(ToolError::msg(
            "Windows Media Foundation isn't available. On Windows N editions, add the Media Feature Pack in Settings → Apps → Optional features.",
        ));
    }
    Ok(())
}

pub struct Video {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub bitrate: u32,
    /// The Direct3D device the frames live on, so they are encoded without leaving the GPU.
    pub device: Option<IMFDXGIDeviceManager>,
}

pub struct Audio {
    pub channels: u16,
    /// 16000 (128 kbps) or 24000 (192 kbps): the rates Windows' AAC encoder offers.
    pub bytes_per_second: u32,
}

pub struct Writer {
    writer: IMFSinkWriter,
    video: Option<u32>,
    audio: Option<(u32, u16)>,
}

// SAFETY: the sink writer is free-threaded; each recording uses it from one thread at a time.
unsafe impl Send for Writer {}

unsafe fn media_type(major: &GUID, subtype: &GUID) -> windows::core::Result<IMFMediaType> {
    let t = MFCreateMediaType()?;
    t.SetGUID(&MF_MT_MAJOR_TYPE, major)?;
    t.SetGUID(&MF_MT_SUBTYPE, subtype)?;
    Ok(t)
}

pub unsafe fn video_frame_type(subtype: &GUID, width: u32, height: u32, fps: u32) -> windows::core::Result<IMFMediaType> {
    let t = media_type(&MFMediaType_Video, subtype)?;
    t.SetUINT64(&MF_MT_FRAME_SIZE, (width as u64) << 32 | height as u64)?;
    t.SetUINT64(&MF_MT_FRAME_RATE, (fps as u64) << 32 | 1)?;
    t.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, 1 << 32 | 1)?;
    t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
    Ok(t)
}

unsafe fn pcm_type(subtype: &GUID, channels: u16, bytes_per_second: u32) -> windows::core::Result<IMFMediaType> {
    let t = media_type(&MFMediaType_Audio, subtype)?;
    t.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, channels as u32)?;
    t.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, SAMPLE_RATE)?;
    t.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
    t.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, bytes_per_second)?;
    Ok(t)
}

impl Writer {
    pub fn create(path: &Path, video: Option<&Video>, audio: Option<&Audio>) -> Result<Writer> {
        init()?;
        // SAFETY: plain Media Foundation calls with objects created here.
        let made = unsafe { Writer::build(path, video, audio) };
        made.map_err(|e| {
            let _ = std::fs::remove_file(path);
            ToolError::msg(format!("Windows couldn't create the recording: {}", e.message()))
        })
    }

    unsafe fn build(path: &Path, video: Option<&Video>, audio: Option<&Audio>) -> windows::core::Result<Writer> {
        let mut attributes = None;
        MFCreateAttributes(&mut attributes, 4)?;
        let attributes = attributes.ok_or_else(windows::core::Error::empty)?;
        attributes.SetGUID(&MF_TRANSCODE_CONTAINERTYPE, &MFTranscodeContainerType_MPEG4)?;
        attributes.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)?;
        // The source is live: blocking the capture thread would drop sound.
        attributes.SetUINT32(&MF_SINK_WRITER_DISABLE_THROTTLING, 1)?;
        if let Some(device) = video.and_then(|v| v.device.as_ref()) {
            attributes.SetUnknown(&MF_SINK_WRITER_D3D_MANAGER, device)?;
        }
        let writer = MFCreateSinkWriterFromURL(&HSTRING::from(path.as_os_str()), None, &attributes)?;

        let mut video_stream = None;
        if let Some(v) = video {
            let out = video_frame_type(&MFVideoFormat_H264, v.width, v.height, v.fps)?;
            out.SetUINT32(&MF_MT_AVG_BITRATE, v.bitrate)?;
            out.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_High.0 as u32)?;
            let stream = writer.AddStream(&out)?;
            let input = video_frame_type(&MFVideoFormat_ARGB32, v.width, v.height, v.fps)?;
            // A positive stride: rows run top to bottom, as Direct3D has them.
            input.SetUINT32(&MF_MT_DEFAULT_STRIDE, v.width * 4)?;
            writer.SetInputMediaType(stream, &input, None)?;
            video_stream = Some(stream);
        }
        let mut audio_stream = None;
        if let Some(a) = audio {
            let out = pcm_type(&MFAudioFormat_AAC, a.channels, a.bytes_per_second)?;
            let stream = writer.AddStream(&out)?;
            let input = pcm_type(&MFAudioFormat_PCM, a.channels, SAMPLE_RATE * 2 * a.channels as u32)?;
            input.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, 2 * a.channels as u32)?;
            writer.SetInputMediaType(stream, &input, None)?;
            audio_stream = Some((stream, a.channels));
        }
        writer.BeginWriting()?;
        Ok(Writer { writer, video: video_stream, audio: audio_stream })
    }

    /// Interleaved 16-bit samples starting at `frame` (counted at 48 kHz).
    pub fn audio(&mut self, frame: u64, samples: &[i16]) -> Result<()> {
        let Some((stream, channels)) = self.audio else { return Ok(()) };
        if samples.is_empty() {
            return Ok(());
        }
        let frames = (samples.len() / channels.max(1) as usize) as u64;
        let time = |f: u64| (f * 10_000_000 / SAMPLE_RATE as u64) as i64;
        // SAFETY: the buffer is locked for exactly the bytes copied into it.
        unsafe {
            let bytes = (samples.len() * 2) as u32;
            let buffer = MFCreateMemoryBuffer(bytes)?;
            let mut data = std::ptr::null_mut();
            buffer.Lock(&mut data, None, None)?;
            std::ptr::copy_nonoverlapping(samples.as_ptr() as *const u8, data, bytes as usize);
            buffer.Unlock()?;
            buffer.SetCurrentLength(bytes)?;
            let sample = MFCreateSample()?;
            sample.AddBuffer(&buffer)?;
            sample.SetSampleTime(time(frame))?;
            sample.SetSampleDuration(time(frame + frames) - time(frame))?;
            self.writer.WriteSample(stream, &sample)?;
        }
        Ok(())
    }

    /// A video frame; times are in 100 ns from the start of the recording.
    pub fn video(&mut self, sample: &IMFSample, time: i64, duration: i64) -> Result<()> {
        let Some(stream) = self.video else { return Ok(()) };
        // SAFETY: the sample is a valid frame of the declared type.
        unsafe {
            sample.SetSampleTime(time)?;
            sample.SetSampleDuration(duration.max(1))?;
            self.writer.WriteSample(stream, sample)?;
        }
        Ok(())
    }

    pub fn finish(self) -> Result<()> {
        // SAFETY: called once; the writer is dropped afterwards.
        unsafe { self.writer.Finalize() }.map_err(|e| ToolError::msg(format!("The recording couldn't be saved: {}", e.message())))
    }
}

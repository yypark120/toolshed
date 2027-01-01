//! Windows Imaging Component: decoding HEIC, AVIF and anything else the pure-Rust decoders don't
//! know, and writing HEIC on PCs that have an HEVC encoder.

use image::DynamicImage;
use std::path::Path;
use std::sync::OnceLock;
use windows::core::{w, Interface, GUID, HSTRING};
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::Foundation::{GENERIC_READ, GENERIC_WRITE, WINCODEC_ERR_COMPONENTNOTFOUND, WINCODEC_ERR_IMAGESIZEOUTOFRANGE};
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::StructuredStorage::{IPropertyBag2, PROPBAG2};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::System::WinRT::{RoInitialize, RO_INIT_MULTITHREADED};

pub type WinResult<T> = windows::core::Result<T>;

/// COM and WinRT on this thread. Worker threads come and go, so this is called before every use;
/// "already initialized" and "already a different kind of apartment" are both fine.
pub fn init_com() {
    thread_local! {
        static DONE: () = unsafe { let _ = RoInitialize(RO_INIT_MULTITHREADED); };
    }
    DONE.with(|_| {});
}

fn factory() -> WinResult<IWICImagingFactory> {
    init_com();
    unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }
}

pub struct Decoded {
    /// As stored: not yet turned upright.
    pub image: DynamicImage,
    pub icc: Option<Vec<u8>>,
    /// The orientation WIC reports for the frame (1 when it has none).
    pub orientation: u16,
}

pub fn decode(path: &Path) -> WinResult<Decoded> {
    let factory = factory()?;
    unsafe {
        let decoder = factory.CreateDecoderFromFilename(&HSTRING::from(path), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand)?;
        let frame = decoder.GetFrame(0)?;
        let source_format = frame.GetPixelFormat()?;

        // Gray stays gray, alpha stays alpha, everything else becomes RGB.
        let gray = [GUID_WICPixelFormat8bppGray, GUID_WICPixelFormat4bppGray, GUID_WICPixelFormat2bppGray, GUID_WICPixelFormatBlackWhite]
            .contains(&source_format);
        let alpha = factory
            .CreateComponentInfo(&source_format)
            .and_then(|info| info.cast::<IWICPixelFormatInfo2>())
            .and_then(|info| info.SupportsTransparency())
            .map(|b| b.as_bool())
            .unwrap_or(false);
        let (target, channels) = if gray {
            (GUID_WICPixelFormat8bppGray, 1usize)
        } else if alpha {
            (GUID_WICPixelFormat32bppRGBA, 4)
        } else {
            (GUID_WICPixelFormat24bppRGB, 3)
        };

        let converter = factory.CreateFormatConverter()?;
        converter.Initialize(&frame, &target, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
        let (mut w, mut h) = (0u32, 0u32);
        converter.GetSize(&mut w, &mut h)?;
        let stride = w as usize * channels;
        let len = stride.checked_mul(h as usize).filter(|n| *n > 0 && *n <= 1 << 31).ok_or_else(|| windows::core::Error::from(WINCODEC_ERR_IMAGESIZEOUTOFRANGE))?;
        let mut pixels = vec![0u8; len];
        converter.CopyPixels(std::ptr::null(), stride as u32, &mut pixels)?;

        let image = match channels {
            1 => image::GrayImage::from_raw(w, h, pixels).map(DynamicImage::ImageLuma8),
            4 => image::RgbaImage::from_raw(w, h, pixels).map(DynamicImage::ImageRgba8),
            _ => image::RgbImage::from_raw(w, h, pixels).map(DynamicImage::ImageRgb8),
        }
        .ok_or_else(|| windows::core::Error::from(WINCODEC_ERR_IMAGESIZEOUTOFRANGE))?;

        let orientation = frame
            .GetMetadataQueryReader()
            .and_then(|reader| {
                let mut value = PROPVARIANT::default();
                reader.GetMetadataByName(w!("System.Photo.Orientation"), &mut value)?;
                u16::try_from(&value)
            })
            .ok()
            .filter(|v| (1..=8).contains(v))
            .unwrap_or(1);

        Ok(Decoded { image, icc: color_profile(&factory, &frame), orientation })
    }
}

/// The embedded ICC profile, if the file has one.
unsafe fn color_profile(factory: &IWICImagingFactory, frame: &IWICBitmapFrameDecode) -> Option<Vec<u8>> {
    let mut count = 0u32;
    frame.GetColorContexts(&mut [], &mut count).ok()?;
    if count == 0 {
        return None;
    }
    let mut contexts: Vec<Option<IWICColorContext>> = (0..count).map(|_| factory.CreateColorContext().ok()).collect();
    frame.GetColorContexts(&mut contexts, &mut count).ok()?;
    for context in contexts.into_iter().flatten() {
        if context.GetType().ok()? != WICColorContextProfile {
            continue;
        }
        let mut size = 0u32;
        context.GetProfileBytes(&mut [], &mut size).ok()?;
        if size < 128 || size > 32 << 20 {
            continue;
        }
        let mut bytes = vec![0u8; size as usize];
        context.GetProfileBytes(&mut bytes, &mut size).ok()?;
        return Some(bytes);
    }
    None
}

/// Whether this PC can write HEIC (it needs an HEVC encoder, which Windows doesn't ship with).
/// Found out once, by encoding a tiny picture.
pub fn can_write_heic() -> bool {
    static ANSWER: OnceLock<bool> = OnceLock::new();
    *ANSWER.get_or_init(|| {
        let Ok(dir) = toolshed_kit::paths::temp_dir() else { return false };
        let out = dir.join("probe.heic");
        let pixels: Vec<u8> = (0..64 * 64 * 3).map(|i| (i % 251) as u8).collect();
        let worked = encode_heic(&pixels, 64, 64, 3, 0.8, None, &out).is_ok() && std::fs::metadata(&out).map(|m| m.len() > 100).unwrap_or(false);
        let _ = std::fs::remove_dir_all(&dir);
        worked
    })
}

/// Writes 8-bit gray (1 channel), RGB (3) or RGBA (4) pixels as a HEIC file at `out`.
pub fn encode_heic(pixels: &[u8], width: u32, height: u32, channels: u32, quality: f32, icc: Option<&[u8]>, out: &Path) -> WinResult<()> {
    let factory = factory()?;
    let source_format = match channels {
        1 => GUID_WICPixelFormat8bppGray,
        4 => GUID_WICPixelFormat32bppRGBA,
        _ => GUID_WICPixelFormat24bppRGB,
    };
    let result = unsafe {
        (|| -> WinResult<()> {
            let stream = factory.CreateStream()?;
            stream.InitializeFromFilename(&HSTRING::from(out), GENERIC_WRITE.0)?;
            let encoder = factory.CreateEncoder(&GUID_ContainerFormatHeif, std::ptr::null())?;
            encoder.Initialize(&stream, WICBitmapEncoderNoCache)?;
            let mut frame: Option<IWICBitmapFrameEncode> = None;
            let mut bag: Option<IPropertyBag2> = None;
            encoder.CreateNewFrame(&mut frame, &mut bag)?;
            let frame = frame.ok_or_else(|| windows::core::Error::from(WINCODEC_ERR_COMPONENTNOTFOUND))?;
            if let Some(bag) = &bag {
                let mut name: Vec<u16> = "ImageQuality\0".encode_utf16().collect();
                let option = PROPBAG2 { pstrName: windows::core::PWSTR(name.as_mut_ptr()), ..Default::default() };
                let value = VARIANT::from(quality.clamp(0.0, 1.0));
                bag.Write(1, &option, &value)?;
            }
            frame.Initialize(bag.as_ref())?;
            frame.SetSize(width, height)?;
            let mut format: GUID = GUID_WICPixelFormat32bppBGRA;
            frame.SetPixelFormat(&mut format)?;
            if let Some(icc) = icc {
                // A profile the encoder won't take isn't worth failing the save over.
                if let Ok(context) = factory.CreateColorContext() {
                    if context.InitializeFromMemory(icc).is_ok() {
                        let _ = frame.SetColorContexts(&[Some(context)]);
                    }
                }
            }
            let bitmap = factory.CreateBitmapFromMemory(width, height, &source_format, width * channels, pixels)?;
            let converted = WICConvertBitmapSource(&format, &bitmap)?;
            frame.WriteSource(&converted, std::ptr::null())?;
            frame.Commit()?;
            encoder.Commit()?;
            Ok(())
        })()
    };
    if result.is_err() {
        let _ = std::fs::remove_file(out);
    }
    result
}

/// Converts 8-bit RGBA pixels in place from one color space to another with Windows' own color
/// management. `None` is sRGB. A profile Windows can't use leaves the pixels as they are.
pub fn convert_colors(pixels: &mut [u8], width: u32, height: u32, from: Option<&[u8]>, to: Option<&[u8]>) -> bool {
    if from == to || width == 0 || height == 0 || pixels.len() != width as usize * height as usize * 4 {
        return false;
    }
    let result: WinResult<Vec<u8>> = (|| unsafe {
        let factory = factory()?;
        let context = |icc: Option<&[u8]>| -> WinResult<IWICColorContext> {
            let c = factory.CreateColorContext()?;
            match icc {
                Some(bytes) => c.InitializeFromMemory(bytes)?,
                None => c.InitializeFromExifColorSpace(1)?,
            }
            Ok(c)
        };
        let mut bgra = pixels.to_vec();
        bgra.chunks_exact_mut(4).for_each(|p| p.swap(0, 2));
        let bitmap = factory.CreateBitmapFromMemory(width, height, &GUID_WICPixelFormat32bppBGRA, width * 4, &bgra)?;
        let transform = factory.CreateColorTransformer()?;
        transform.Initialize(&bitmap, &context(from)?, &context(to)?, &GUID_WICPixelFormat32bppBGRA)?;
        let mut out = vec![0u8; pixels.len()];
        transform.CopyPixels(std::ptr::null(), width * 4, &mut out)?;
        out.chunks_exact_mut(4).for_each(|p| p.swap(0, 2));
        Ok(out)
    })();
    match result {
        Ok(out) => {
            pixels.copy_from_slice(&out);
            true
        }
        Err(_) => false,
    }
}

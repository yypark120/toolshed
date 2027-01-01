//! The little WinRT plumbing the renderer and the text recognizer share: starting the runtime on
//! the calling thread, and turning files and byte buffers into the streams WinRT wants.

use std::path::Path;
use toolshed_kit::{err, Result};
use windows::core::HSTRING;
use windows::Storage::Streams::{DataReader, DataWriter, IBuffer, IRandomAccessStream, InMemoryRandomAccessStream};
use windows::Win32::System::Com::{STGM_READ, STGM_SHARE_DENY_WRITE};
use windows::Win32::System::WinRT::{CreateRandomAccessStreamOverStream, RoInitialize, BSOS_DEFAULT, RO_INIT_MULTITHREADED};
use windows::Win32::UI::Shell::{SHCreateMemStream, SHCreateStreamOnFileEx};

/// Starts WinRT on this thread if it isn't already. Tool functions run on worker threads (and on
/// rayon's), so every entry point calls this; "already initialized" is not an error.
pub fn init() {
    thread_local! {
        static STARTED: () = unsafe {
            let _ = RoInitialize(RO_INIT_MULTITHREADED);
        };
    }
    STARTED.with(|_| {});
}

/// A read-only WinRT stream over a file, without loading it into memory and without the
/// `StorageFile` broker (which is slow and refuses some paths).
pub fn file_stream(path: &Path) -> Result<IRandomAccessStream> {
    init();
    let wide = HSTRING::from(path.as_os_str());
    unsafe {
        let stream = SHCreateStreamOnFileEx(&wide, (STGM_READ | STGM_SHARE_DENY_WRITE).0, 0, false, None)
            .map_err(|_| err!("Couldn't open {}.", toolshed_kit::paths::name(path)))?;
        Ok(CreateRandomAccessStreamOverStream(&stream, BSOS_DEFAULT)?)
    }
}

/// A WinRT stream over a copy of these bytes.
pub fn memory_stream(bytes: &[u8]) -> Result<IRandomAccessStream> {
    init();
    unsafe {
        let stream = SHCreateMemStream(Some(bytes)).ok_or_else(|| err!("Out of memory."))?;
        Ok(CreateRandomAccessStreamOverStream(&stream, BSOS_DEFAULT)?)
    }
}

/// Everything written to an in-memory stream.
pub fn stream_bytes(stream: &InMemoryRandomAccessStream) -> Result<Vec<u8>> {
    let size = stream.Size()? as u32;
    let reader = DataReader::CreateDataReader(&stream.GetInputStreamAt(0)?)?;
    reader.LoadAsync(size)?.get()?;
    let mut bytes = vec![0u8; size as usize];
    reader.ReadBytes(&mut bytes)?;
    Ok(bytes)
}

/// A WinRT buffer holding a copy of these bytes.
pub fn buffer(bytes: &[u8]) -> Result<IBuffer> {
    let writer = DataWriter::new()?;
    writer.WriteBytes(bytes)?;
    Ok(writer.DetachBuffer()?)
}

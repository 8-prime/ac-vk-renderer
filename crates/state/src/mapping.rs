//! The named file mapping.

use std::sync::atomic::AtomicU32;

use windows::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
use windows::Win32::System::Memory::{
    CreateFileMappingW, FILE_MAP, FILE_MAP_READ, FILE_MAP_WRITE, MEMORY_MAPPED_VIEW_ADDRESS,
    MapViewOfFile, OpenFileMappingW, PAGE_READWRITE, UnmapViewOfFile,
};
use windows::core::{Error, HSTRING, Result};

use crate::{NAME, State, WORDS, load, store};

const SIZE: usize = WORDS * 4;

struct Mapping {
    handle: HANDLE,
    view: MEMORY_MAPPED_VIEW_ADDRESS,
}

// The memory is only used through atomics, and the handle may be used from any thread.
unsafe impl Send for Mapping {}

impl Mapping {
    /// Takes over the handle.
    fn new(handle: HANDLE, access: FILE_MAP) -> Result<Self> {
        // Fails if the mapping is smaller than this.
        let view = unsafe { MapViewOfFile(handle, access, 0, 0, SIZE) };
        if view.Value.is_null() {
            let error = Error::from_thread();
            let _ = unsafe { CloseHandle(handle) };
            return Err(error);
        }
        Ok(Self { handle, view })
    }

    fn words(&self) -> &[AtomicU32] {
        // The view has this size, is aligned to a page and lives as long as `self`.
        unsafe { std::slice::from_raw_parts(self.view.Value.cast(), WORDS) }
    }
}

impl Drop for Mapping {
    fn drop(&mut self) {
        unsafe {
            let _ = UnmapViewOfFile(self.view);
            let _ = CloseHandle(self.handle);
        }
    }
}

/// The game's side. The memory exists as long as this or a reader does.
pub struct Writer(Mapping);

impl Writer {
    pub fn new() -> Result<Self> {
        let handle = unsafe {
            CreateFileMappingW(
                INVALID_HANDLE_VALUE,
                None,
                PAGE_READWRITE,
                0,
                SIZE as u32,
                &HSTRING::from(NAME),
            )?
        };
        Mapping::new(handle, FILE_MAP_READ | FILE_MAP_WRITE).map(Self)
    }

    /// Needs `&mut`, as there may be only one writer.
    pub fn write(&mut self, state: &State) {
        store(self.0.words(), state);
    }
}

/// The renderer's side.
pub struct Reader(Mapping);

impl Reader {
    /// Fails if nobody has created the memory yet.
    pub fn open() -> Result<Self> {
        let handle = unsafe { OpenFileMappingW(FILE_MAP_READ.0, false, &HSTRING::from(NAME))? };
        Mapping::new(handle, FILE_MAP_READ).map(Self)
    }

    pub fn read(&self) -> Option<State> {
        load(self.0.words())
    }
}

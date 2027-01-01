//! Windows: a file mapping without a file, under a name that every program of the same session can open.

use crate::Segment;
use std::{
    io,
    mem::size_of,
    ptr::{null, NonNull},
    sync::atomic::{AtomicU64, Ordering::Relaxed},
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE, INVALID_HANDLE_VALUE},
    System::{
        Memory::{
            CreateFileMappingW, MapViewOfFile, OpenFileMappingW, UnmapViewOfFile, FILE_MAP_ALL_ACCESS,
            MEMORY_MAPPED_VIEW_ADDRESS, PAGE_READWRITE,
        },
        Performance::{QueryPerformanceCounter, QueryPerformanceFrequency},
        SystemInformation::GetTickCount64,
    },
};

const SIZE: usize = size_of::<Segment>();

/// The memory, for as long as this lives. Windows takes it away when the last program has let go of it.
pub struct Mapping {
    handle: HANDLE,
    view: NonNull<Segment>,
}

// Everything in a `Segment` is atomic.
unsafe impl Send for Mapping {}
unsafe impl Sync for Mapping {}

impl Mapping {
    fn new(handle: HANDLE) -> io::Result<Self> {
        // Windows gives whole pages, which begin at a place that fits every alignment.
        let view = unsafe { MapViewOfFile(handle, FILE_MAP_ALL_ACCESS, 0, 0, SIZE) };
        match NonNull::new(view.Value.cast()) {
            Some(view) => Ok(Self { handle, view }),
            None => {
                let error = io::Error::last_os_error();
                unsafe { CloseHandle(handle) };
                Err(error)
            }
        }
    }

    pub fn segment(&self) -> &Segment {
        unsafe { self.view.as_ref() }
    }
}

impl Drop for Mapping {
    fn drop(&mut self) {
        let view = MEMORY_MAPPED_VIEW_ADDRESS {
            Value: self.view.as_ptr().cast(),
        };
        unsafe {
            UnmapViewOfFile(view);
            CloseHandle(self.handle);
        }
    }
}

fn path(name: &str) -> Vec<u16> {
    format!("Local\\{name}").encode_utf16().chain([0]).collect()
}

/// The memory, and whether it is new. If a filter still holds what an earlier helper made, that is taken over.
pub fn create(name: &str) -> io::Result<(Mapping, bool)> {
    let path = path(name);
    let handle = unsafe {
        CreateFileMappingW(
            INVALID_HANDLE_VALUE,
            null(),
            PAGE_READWRITE,
            0,
            SIZE as u32,
            path.as_ptr(),
        )
    };
    // Windows says so with a handle that is good all the same.
    let there = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
    if handle.is_null() {
        return Err(io::Error::last_os_error());
    }
    Mapping::new(handle).map(|map| (map, !there))
}

pub fn open(name: &str) -> Option<Mapping> {
    let handle = unsafe { OpenFileMappingW(FILE_MAP_ALL_ACCESS, 0, path(name).as_ptr()) };
    if handle.is_null() {
        return None;
    }
    Mapping::new(handle).ok()
}

/// Nothing to do: see [`Mapping`].
pub fn remove(_: &str) {}

/// Nanoseconds on the clock by which OBS stamps its sound (`os_gettime_ns`), so that the time of a key can be compared
/// with the time of a sample.
pub fn audio_clock_ns() -> u64 {
    static PER_SECOND: AtomicU64 = AtomicU64::new(0);
    let mut per_second = PER_SECOND.load(Relaxed);
    if per_second == 0 {
        let mut answer = 0i64;
        unsafe { QueryPerformanceFrequency(&mut answer) };
        per_second = (answer as u64).max(1);
        PER_SECOND.store(per_second, Relaxed);
    }
    let mut ticks = 0i64;
    unsafe { QueryPerformanceCounter(&mut ticks) };
    (ticks as u128 * 1_000_000_000 / u128::from(per_second)) as u64
}

/// Milliseconds on a clock that all programs of this computer share and that never goes back. Never asks the kernel.
pub fn current_time_ms() -> u64 {
    unsafe { GetTickCount64() }
}

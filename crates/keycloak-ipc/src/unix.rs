//! Linux and macOS: shared memory as POSIX has it, under a name that every program of the same user can open.

use crate::Segment;
use std::{
    ffi::{CStr, CString},
    io,
    mem::size_of,
    ptr::{null_mut, NonNull},
};

const SIZE: usize = size_of::<Segment>();

/// The memory, for as long as this lives.
pub struct Mapping(NonNull<Segment>);

// Everything in a `Segment` is atomic.
unsafe impl Send for Mapping {}
unsafe impl Sync for Mapping {}

impl Mapping {
    fn new(file: &File) -> io::Result<Self> {
        let (both, shared) = (libc::PROT_READ | libc::PROT_WRITE, libc::MAP_SHARED);
        let place = unsafe { libc::mmap(null_mut(), SIZE, both, shared, file.0, 0) };
        if place == libc::MAP_FAILED {
            return Err(io::Error::last_os_error());
        }
        // The system gives whole pages, which begin at a place that fits every alignment.
        NonNull::new(place.cast())
            .map(Self)
            .ok_or_else(|| io::Error::other("no memory"))
    }

    pub fn segment(&self) -> &Segment {
        unsafe { self.0.as_ref() }
    }
}

impl Drop for Mapping {
    fn drop(&mut self) {
        unsafe { libc::munmap(self.0.as_ptr().cast(), SIZE) };
    }
}

/// Closed when it is no longer needed: the memory stays.
struct File(libc::c_int);

impl Drop for File {
    fn drop(&mut self) {
        unsafe { libc::close(self.0) };
    }
}

/// Every user has a memory of their own: nobody else can be in its way, or read it.
fn path(name: &str) -> CString {
    let user = unsafe { libc::geteuid() };
    CString::new(format!("/{name}_{user}")).unwrap_or_else(|_| c"/obs_keycloak_shm_v1".into())
}

/// The memory that is there already, if it is large enough and belongs to this user.
fn existing(path: &CStr) -> Option<Mapping> {
    let file = File(unsafe { libc::shm_open(path.as_ptr(), libc::O_RDWR, 0 as libc::c_uint) });
    if file.0 < 0 {
        return None;
    }
    let mut about: libc::stat = unsafe { std::mem::zeroed() };
    let known = unsafe { libc::fstat(file.0, &mut about) } == 0;
    let ours = about.st_uid == unsafe { libc::geteuid() } && about.st_size as u64 >= SIZE as u64;
    if known && ours {
        Mapping::new(&file).ok()
    } else {
        None
    }
}

/// The memory, and whether it is new. What an earlier helper left behind is taken over: macOS does not let the
/// size of such memory be set twice, so it is only made anew if it is too small.
pub fn create(name: &str) -> io::Result<(Mapping, bool)> {
    let path = path(name);
    // Twice: it may go away between two looks at it.
    for _ in 0..2 {
        let new = libc::O_CREAT | libc::O_EXCL | libc::O_RDWR;
        let file = File(unsafe { libc::shm_open(path.as_ptr(), new, 0o600 as libc::c_uint) });
        if file.0 >= 0 {
            if unsafe { libc::ftruncate(file.0, SIZE as libc::off_t) } != 0 {
                let error = io::Error::last_os_error();
                unsafe { libc::shm_unlink(path.as_ptr()) };
                return Err(error);
            }
            return Mapping::new(&file).map(|map| (map, true));
        }
        let error = io::Error::last_os_error();
        if error.raw_os_error() != Some(libc::EEXIST) {
            return Err(error);
        }
        if let Some(map) = existing(&path) {
            return Ok((map, false));
        }
        unsafe { libc::shm_unlink(path.as_ptr()) };
    }
    Err(io::Error::other("the shared memory is there and cannot be used"))
}

pub fn open(name: &str) -> Option<Mapping> {
    existing(&path(name))
}

pub fn remove(name: &str) {
    unsafe { libc::shm_unlink(path(name).as_ptr()) };
}

/// Nanoseconds on the clock by which OBS stamps its sound (`os_gettime_ns`), so that the time of a key can be compared
/// with the time of a sample. Never asks the kernel.
pub fn audio_clock_ns() -> u64 {
    #[cfg(target_os = "macos")]
    unsafe {
        unsafe extern "C" {
            fn clock_gettime_nsec_np(clock: libc::clockid_t) -> u64;
        }
        clock_gettime_nsec_np(libc::CLOCK_UPTIME_RAW)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let mut time = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut time) };
        time.tv_sec as u64 * 1_000_000_000 + time.tv_nsec as u64
    }
}

/// Milliseconds on a clock that all programs of this computer share and that never goes back.
pub fn current_time_ms() -> u64 {
    audio_clock_ns() / 1_000_000
}

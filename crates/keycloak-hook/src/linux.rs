//! Linux: the X server tells every program that asks when a key of the keyboards moved, as a "raw" event of XInput 2.
//! Which key it was is in the rest of such an event, and that rest is never read here.
//!
//! Under Wayland no program may watch the keyboard while another one has it. There the filter goes by ear.

use keycloak_ipc::{audio_clock_ns, ShmPulseWriter};
use std::{
    ffi::{c_char, c_int, c_long, c_uchar, c_uint, c_ulong, c_void, CStr},
    os::fd::RawFd,
    ptr::null,
    time::Duration,
};

/// A library of the system that is looked for when the program runs, so that it also runs where there is none.
pub struct Library(*mut c_void);

impl Library {
    pub fn open(name: &CStr) -> Option<Self> {
        let library = unsafe { libc::dlopen(name.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
        (!library.is_null()).then_some(Self(library))
    }

    /// # Safety
    /// `T` is the type of a pointer to the function that the library calls `name`.
    pub unsafe fn get<T: Copy>(&self, name: &CStr) -> Option<T> {
        assert_eq!(size_of::<T>(), size_of::<*mut c_void>());
        let function = unsafe { libc::dlsym(self.0, name.as_ptr()) };
        // A pointer to a function is as long as any other pointer.
        (!function.is_null()).then(|| unsafe { std::mem::transmute_copy(&function) })
    }
}

type Display = c_void;

/// `XIEventMask`.
#[repr(C)]
struct Mask {
    device: c_int,
    len: c_int,
    bits: *mut c_uchar,
}

/// `XEvent`: room for any event.
#[repr(C)]
struct Event([c_long; 24]);

/// `XGenericEventCookie`, which is how an `XEvent` of an extension begins.
#[repr(C)]
struct Cookie {
    kind: c_int,
    serial: c_ulong,
    sent: c_int,
    display: *mut Display,
    extension: c_int,
    event: c_int,
    cookie: c_uint,
    data: *mut c_void,
}

const GENERIC_EVENT: c_int = 35;
const RAW_KEY_PRESS: c_int = 13;
const RAW_KEY_RELEASE: c_int = 14;
const ALL_MASTER_DEVICES: c_int = 1;
/// Events are read as they come, see [`Watcher::wake`]. Apart from that, this often is enough.
const TURN: Duration = Duration::from_millis(250);

/// X ends a program that it has told of a mistake, unless the program wants to hear of it.
unsafe extern "C" fn ignore(_: *mut Display, _: *mut c_void) -> c_int {
    0
}

struct Connection {
    display: *mut Display,
    extension: c_int,
    pending: unsafe extern "C" fn(*mut Display) -> c_int,
    next: unsafe extern "C" fn(*mut Display, *mut Event) -> c_int,
    fd: RawFd,
}

fn set(name: &str) -> bool {
    std::env::var_os(name).is_some_and(|value| !value.is_empty())
}

fn connect() -> Result<Connection, &'static str> {
    // Under Wayland, X only knows the keys that go to the programs made for X.
    if set("WAYLAND_DISPLAY") || std::env::var("XDG_SESSION_TYPE").as_deref() == Ok("wayland") {
        return Err("not under Wayland: the filter finds them by ear");
    }
    if !set("DISPLAY") {
        return Err("no X server here: the filter finds them by ear");
    }
    let missing = "libX11 and libXi are not there: the filter finds them by ear";
    let (x11, xi) = (
        Library::open(c"libX11.so.6").ok_or(missing)?,
        Library::open(c"libXi.so.6").ok_or(missing)?,
    );
    type Handler = unsafe extern "C" fn(*mut Display, *mut c_void) -> c_int;
    type Query =
        unsafe extern "C" fn(*mut Display, *const c_char, *mut c_int, *mut c_int, *mut c_int) -> c_int;
    let functions = || unsafe {
        let open: unsafe extern "C" fn(*const c_char) -> *mut Display = x11.get(c"XOpenDisplay")?;
        let close: unsafe extern "C" fn(*mut Display) -> c_int = x11.get(c"XCloseDisplay")?;
        let handle: unsafe extern "C" fn(Option<Handler>) -> *mut c_void = x11.get(c"XSetErrorHandler")?;
        let query: Query = x11.get(c"XQueryExtension")?;
        let root: unsafe extern "C" fn(*mut Display) -> c_ulong = x11.get(c"XDefaultRootWindow")?;
        let flush: unsafe extern "C" fn(*mut Display) -> c_int = x11.get(c"XFlush")?;
        let number: unsafe extern "C" fn(*mut Display) -> c_int = x11.get(c"XConnectionNumber")?;
        let version: unsafe extern "C" fn(*mut Display, *mut c_int, *mut c_int) -> c_int =
            xi.get(c"XIQueryVersion")?;
        let select: unsafe extern "C" fn(*mut Display, c_ulong, *mut Mask, c_int) -> c_int =
            xi.get(c"XISelectEvents")?;
        let (pending, next) = (x11.get(c"XPending")?, x11.get(c"XNextEvent")?);
        Some((
            open, close, handle, query, root, flush, number, version, select, pending, next,
        ))
    };
    let (open, close, handle, query, root, flush, number, version, select, pending, next) =
        functions().ok_or(missing)?;
    unsafe {
        let display = open(null());
        if display.is_null() {
            return Err("the X server does not answer: the filter finds them by ear");
        }
        handle(Some(ignore));
        let (mut extension, mut event, mut error) = (0, 0, 0);
        // From 2.1 on, keys are also told of while a game or a menu keeps the keyboard to itself.
        let (mut major, mut minor) = (2, 1);
        let name = c"XInputExtension".as_ptr();
        let mut bits = [0u8; 2];
        for event in [RAW_KEY_PRESS, RAW_KEY_RELEASE] {
            bits[event as usize / 8] |= 1 << (event % 8);
        }
        let mut mask = Mask {
            device: ALL_MASTER_DEVICES,
            len: bits.len() as c_int,
            bits: bits.as_mut_ptr(),
        };
        if query(display, name, &mut extension, &mut event, &mut error) == 0
            || version(display, &mut major, &mut minor) != 0
            || select(display, root(display), &mut mask, 1) != 0
        {
            close(display);
            return Err("this X server does not tell of keys: the filter finds them by ear");
        }
        flush(display);
        Ok(Connection {
            display,
            extension,
            pending,
            next,
            fd: number(display),
        })
    }
}

pub struct Watcher {
    out: ShmPulseWriter,
    x: Result<Connection, &'static str>,
}

impl Watcher {
    pub fn new(out: ShmPulseWriter) -> Self {
        let x = connect();
        out.set_keys_seen(x.is_ok());
        Self { out, x }
    }

    /// When this can be read from, a key moved: then is the time for the next [`Watcher::turn`].
    pub fn wake(&self) -> Option<RawFd> {
        self.x.as_ref().ok().map(|x| x.fd)
    }

    pub fn turn(&mut self) -> Duration {
        let Ok(x) = &self.x else { return TURN };
        let mut event = Event([0; 24]);
        // Nobody moves more keys than that at a time, and the helper has other things to do as well.
        for _ in 0..64 {
            if unsafe { (x.pending)(x.display) } <= 0 {
                break;
            }
            unsafe { (x.next)(x.display, &mut event) };
            // Every event begins like this, and is at least as long.
            let cookie = unsafe { &*(&raw const event).cast::<Cookie>() };
            if cookie.kind != GENERIC_EVENT || cookie.extension != x.extension {
                continue;
            }
            match cookie.event {
                RAW_KEY_PRESS => self.out.write_key(audio_clock_ns(), true),
                RAW_KEY_RELEASE => self.out.write_key(audio_clock_ns(), false),
                _ => {}
            }
        }
        TURN
    }

    pub fn sees_keys(&self) -> bool {
        self.x.is_ok()
    }

    pub fn how(&self) -> &'static str {
        match &self.x {
            Ok(_) => "the X server tells of them",
            Err(why) => why,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::{offset_of, size_of};

    #[test]
    fn events_are_laid_out_as_in_the_headers_of_x() {
        assert_eq!(size_of::<Event>(), 24 * size_of::<c_long>());
        assert!(size_of::<Cookie>() <= size_of::<Event>());
        if size_of::<c_long>() == 8 {
            let places = [
                offset_of!(Cookie, kind),
                offset_of!(Cookie, serial),
                offset_of!(Cookie, sent),
                offset_of!(Cookie, display),
                offset_of!(Cookie, extension),
                offset_of!(Cookie, event),
                offset_of!(Cookie, cookie),
                offset_of!(Cookie, data),
            ];
            assert_eq!(places, [0, 8, 16, 24, 32, 36, 40, 48]);
            assert_eq!((size_of::<Mask>(), offset_of!(Mask, bits)), (16, 8));
        }
    }

    #[test]
    fn a_library_that_is_not_there_is_no_reason_to_fail() {
        assert!(Library::open(c"libkeycloak-no-such-library.so.9").is_none());
        let c = Library::open(c"libc.so.6").expect("the C library");
        let length: Option<unsafe extern "C" fn(*const c_char) -> usize> = unsafe { c.get(c"strlen") };
        assert_eq!(unsafe { length.unwrap()(c"four".as_ptr()) }, 4);
        let none: Option<unsafe extern "C" fn()> = unsafe { c.get(c"keycloak_no_such_function") };
        assert!(none.is_none());
    }
}

//! macOS: while a password field has the keyboard, the system keeps the keys from every program that listens to them
//! ("secure event input"), and says that it does. Asking needs no permission.

use std::ffi::{c_char, c_int, c_void};

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    fn IsSecureEventInputEnabled() -> u8;
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGSessionCopyCurrentDictionary() -> *const c_void;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFStringCreateWithCString(
        allocator: *const c_void,
        text: *const c_char,
        encoding: u32,
    ) -> *const c_void;
    fn CFDictionaryGetValue(dictionary: *const c_void, key: *const c_void) -> *const c_void;
    fn CFNumberGetValue(number: *const c_void, kind: isize, value: *mut c_void) -> u8;
    fn CFRelease(object: *const c_void);
}

unsafe extern "C" {
    fn proc_name(pid: c_int, name: *mut c_void, size: u32) -> c_int;
}

const UTF8: u32 = 0x0800_0100;
const INT32: isize = 3;

pub struct Focus;

impl Focus {
    pub fn new() -> Self {
        Self
    }

    /// Whether a password field has the keyboard.
    pub fn password(&mut self) -> bool {
        unsafe { IsSecureEventInputEnabled() != 0 }
    }

    /// Whether the system has to be asked again and again: macOS answers, and says nothing by itself.
    pub fn asks(&self) -> bool {
        true
    }

    pub fn how(&self) -> &'static str {
        "macOS says when one is typed (no permission needed)"
    }
}

/// The program that keeps the keys to itself at present, if one does. A program that never gives them back would
/// keep the shield on: this is how it is found.
fn keeper() -> Option<String> {
    unsafe {
        let session = CGSessionCopyCurrentDictionary();
        if session.is_null() {
            return None;
        }
        let key = CFStringCreateWithCString(std::ptr::null(), c"kCGSSessionSecureInputPID".as_ptr(), UTF8);
        let mut pid: c_int = 0;
        let found = !key.is_null() && {
            let number = CFDictionaryGetValue(session, key);
            !number.is_null() && CFNumberGetValue(number, INT32, (&raw mut pid).cast()) != 0
        };
        if !key.is_null() {
            CFRelease(key);
        }
        CFRelease(session);
        if !found || pid <= 0 {
            return None;
        }
        let mut name = [0u8; 256];
        let long = proc_name(pid, name.as_mut_ptr().cast(), name.len() as u32);
        let name = String::from_utf8_lossy(&name[..long.clamp(0, 255) as usize]).into_owned();
        Some(if name.is_empty() {
            format!("process {pid}")
        } else {
            format!("{name} (process {pid})")
        })
    }
}

/// For `--status`: what this system knows beyond what the filter is told.
pub fn about() -> Option<String> {
    if unsafe { IsSecureEventInputEnabled() } == 0 {
        return None;
    }
    Some(match keeper() {
        Some(program) => format!("a password is being typed, says macOS: in {program}"),
        None => "a password is being typed, says macOS".into(),
    })
}

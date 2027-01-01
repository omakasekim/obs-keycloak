//! Windows: only one at a time, stopped through an event that has a name, and waiting for messages in between.

use crate::focus::Focus;
use keycloak_hook::Watcher;
use keycloak_ipc::{segment_name, SHM_NAME_WINDOWS};
use std::{
    ffi::c_void,
    sync::atomic::{AtomicIsize, Ordering::Relaxed},
    time::{Duration, Instant},
};
use windows::{
    core::HSTRING,
    Win32::{
        Foundation::{
            CloseHandle, GetLastError, BOOL, ERROR_ALREADY_EXISTS, HANDLE, WAIT_FAILED, WAIT_OBJECT_0,
        },
        System::{
            Console::SetConsoleCtrlHandler,
            Threading::{
                CreateEventW, CreateMutexW, OpenEventW, OpenMutexW, ResetEvent, SetEvent, EVENT_MODIFY_STATE,
                SYNCHRONIZATION_SYNCHRONIZE,
            },
        },
        UI::WindowsAndMessaging::{
            DispatchMessageW, MsgWaitForMultipleObjectsEx, PeekMessageW, MSG, MWMO_INPUTAVAILABLE, PM_REMOVE,
            QS_ALLINPUT, WM_QUIT,
        },
    },
};

/// What the one that runs is known by, and what it is stopped through. Both belong to the session of one user.
fn names() -> (HSTRING, HSTRING) {
    let name = segment_name();
    if format!("Local\\{name}") == SHM_NAME_WINDOWS {
        (
            "Local\\obs_keycloak_sentinel_mutex_v1".into(),
            "Local\\obs_keycloak_sentinel_stop_v1".into(),
        )
    } else {
        // A helper that is only being tried out is not in the way of the real one.
        (
            format!("Local\\{name}_mutex").as_str().into(),
            format!("Local\\{name}_stop").as_str().into(),
        )
    }
}

/// Held by the one that runs. Windows takes it away when the program ends, however it ends.
pub struct Single(HANDLE);

impl Single {
    /// None if another one runs already.
    pub fn take() -> Result<Option<Self>, String> {
        let (mutex, _) = names();
        let handle = unsafe { CreateMutexW(None, false, &mutex) }.map_err(|e| format!("no mutex: {e}"))?;
        // Windows says so with a handle that is good all the same.
        if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
            let _ = unsafe { CloseHandle(handle) };
            return Ok(None);
        }
        Ok(Some(Self(handle)))
    }
}

impl Drop for Single {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// Ends the one that runs. False if none did.
pub fn stop_running() -> Result<bool, String> {
    let (mutex, stop) = names();
    let Ok(event) = (unsafe { OpenEventW(EVENT_MODIFY_STATE, false, &stop) }) else {
        return Ok(false);
    };
    unsafe {
        let _ = SetEvent(event);
        let _ = CloseHandle(event);
    }
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(5) {
        match unsafe { OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, &mutex) } {
            Ok(handle) => {
                let _ = unsafe { CloseHandle(handle) };
            }
            // Nobody holds it any more.
            Err(_) => return Ok(true),
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    Err("the keycloak-sentinel that runs does not end".into())
}

/// The event through which the program is stopped, for the thread in which Windows says that the console closes. A
/// number, which every thread may read, and not a pointer that one of them could find half written.
static STOP: AtomicIsize = AtomicIsize::new(0);

unsafe extern "system" fn on_console(_: u32) -> BOOL {
    let event = STOP.load(Relaxed);
    if event != 0 {
        let _ = unsafe { SetEvent(HANDLE(event as *mut c_void)) };
    }
    true.into()
}

/// Knows when the program is to end: after `--stop`, Ctrl+C, or when the user logs off.
pub struct Stop(HANDLE);

impl Stop {
    pub fn new() -> Result<Self, String> {
        let (_, stop) = names();
        let event = unsafe { CreateEventW(None, true, false, &stop) }
            .map_err(|e| format!("no way to be stopped: {e}"))?;
        unsafe {
            let _ = ResetEvent(event);
            STOP.store(event.0 as isize, Relaxed);
            // Fails where there is no console, and then there is nobody to press Ctrl+C either.
            let _ = SetConsoleCtrlHandler(Some(Some(on_console)), true);
        }
        Ok(Self(event))
    }
}

impl Drop for Stop {
    fn drop(&mut self) {
        STOP.store(0, Relaxed);
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// Waits for `most` at most, and less if another field gets the keyboard. Windows calls the keyboard hook of this
/// thread from in here. True if the program is to end.
pub fn wait(stop: &Stop, most: Duration, _: &Watcher, focus: &Focus) -> bool {
    let until = Instant::now() + most;
    // Windows does not wait for a handle that is none.
    let (both, one) = ([stop.0, focus.wake()], [stop.0]);
    let handles = if focus.wake().is_invalid() {
        &one[..]
    } else {
        &both[..]
    };
    loop {
        let left = until.saturating_duration_since(Instant::now());
        let ms = left.as_micros().div_ceil(1000).min(60_000) as u32;
        let woke =
            unsafe { MsgWaitForMultipleObjectsEx(Some(handles), ms, QS_ALLINPUT, MWMO_INPUTAVAILABLE) };
        if woke == WAIT_OBJECT_0 {
            return true;
        }
        if woke == WAIT_FAILED {
            std::thread::sleep(left);
            return false;
        }
        if woke.0 != WAIT_OBJECT_0.0 + handles.len() as u32 {
            // The time is up, or another field has the keyboard.
            return false;
        }
        let mut message = MSG::default();
        while unsafe { PeekMessageW(&mut message, None, 0, 0, PM_REMOVE) }.as_bool() {
            if message.message == WM_QUIT {
                return true;
            }
            unsafe { DispatchMessageW(&message) };
        }
        if left.is_zero() {
            return false;
        }
    }
}

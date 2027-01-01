//! Windows: a low-level keyboard hook. It passes every key on unchanged, and Windows calls it while the thread that
//! made the [`Watcher`] waits for messages.

use keycloak_ipc::{audio_clock_ns, current_time_ms, ShmPulseWriter};
use std::{
    ptr::{null, null_mut},
    sync::{
        atomic::{AtomicBool, Ordering::Relaxed},
        OnceLock,
    },
    time::Duration,
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE, LPARAM, LRESULT, WPARAM},
    Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY},
    System::{
        LibraryLoader::GetModuleHandleW,
        Threading::{
            GetCurrentProcess, GetCurrentThread, OpenProcess, OpenProcessToken, SetThreadPriority,
            PROCESS_QUERY_LIMITED_INFORMATION, THREAD_PRIORITY_TIME_CRITICAL,
        },
    },
    UI::WindowsAndMessaging::{
        CallNextHookEx, GetForegroundWindow, GetWindowThreadProcessId, SetWindowsHookExW,
        UnhookWindowsHookEx, HC_ACTION, HHOOK, KBDLLHOOKSTRUCT, WH_KEYBOARD_LL, WM_KEYDOWN, WM_KEYUP,
        WM_SYSKEYDOWN, WM_SYSKEYUP,
    },
};

/// So often is looked whether Windows hides the keys. The keys themselves come as they are pressed, see `on_key`.
const TURN: Duration = Duration::from_millis(100);
/// Windows drops a hook that once was too slow, without a word: so often a fresh one is made.
const FRESH_MS: u64 = 60_000;

static OUT: OnceLock<ShmPulseWriter> = OnceLock::new();
/// Which keys are held down, only to leave out repeats: they make no sound. It never leaves this program, and is
/// forgotten every minute.
static HELD: [AtomicBool; 256] = [const { AtomicBool::new(false) }; 256];

unsafe extern "system" fn on_key(code: i32, kind: WPARAM, key: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        // Windows gives a KBDLLHOOKSTRUCT with every key.
        let held = &HELD[unsafe { &*(key as *const KBDLLHOOKSTRUCT) }.vkCode as usize & 255];
        let pressed = match kind as u32 {
            WM_KEYDOWN | WM_SYSKEYDOWN => (!held.swap(true, Relaxed)).then_some(true),
            WM_KEYUP | WM_SYSKEYUP => {
                held.store(false, Relaxed);
                Some(false)
            }
            _ => None,
        };
        if let (Some(pressed), Some(out)) = (pressed, OUT.get()) {
            out.write_key(audio_clock_ns(), pressed);
        }
    }
    unsafe { CallNextHookEx(null_mut(), code, kind, key) }
}

/// Null if Windows gives no access to key presses.
fn hook() -> HHOOK {
    unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(on_key), GetModuleHandleW(null()), 0) }
}

/// A key that comes up while Windows hides it would seem to be held for ever, and its next press be left out.
fn forget() {
    HELD.iter().for_each(|held| held.store(false, Relaxed));
}

/// Whether a process runs as administrator, if that can be found out.
fn elevated(process: HANDLE) -> Option<bool> {
    let (mut token, mut answer, mut long) = (null_mut(), TOKEN_ELEVATION { TokenIsElevated: 0 }, 0);
    let size = size_of::<TOKEN_ELEVATION>() as u32;
    unsafe {
        if OpenProcessToken(process, TOKEN_QUERY, &mut token) == 0 {
            return None;
        }
        let got = GetTokenInformation(token, TokenElevation, (&raw mut answer).cast(), size, &mut long);
        CloseHandle(token);
        (got != 0).then_some(answer.TokenIsElevated != 0)
    }
}

/// Whether the program with this number runs as administrator. Then Windows keeps its keys from programs that do not.
fn hides(id: u32) -> bool {
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, id) };
    if process.is_null() {
        // The programs of an administrator do not show their rights to others.
        return true;
    }
    let answer = elevated(process);
    unsafe { CloseHandle(process) };
    answer != Some(false)
}

pub struct Watcher {
    out: &'static ShmPulseWriter,
    hook: HHOOK,
    fresh_at: u64,
    seen: bool,
    /// Whether this program runs as administrator itself: then Windows hides no keys from it.
    elevated: bool,
    /// The window in front and its program when it was last asked about, and the answer.
    front: (usize, u32, bool),
}

impl Watcher {
    /// The thread that calls this has to wait for messages from then on, and to call [`Watcher::turn`] in between.
    pub fn new(out: ShmPulseWriter) -> Self {
        let out = OUT.get_or_init(|| out);
        // A game must not keep the reports waiting.
        unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL) };
        let mut watcher = Self {
            out,
            hook: hook(),
            fresh_at: current_time_ms() + FRESH_MS,
            seen: false,
            elevated: elevated(unsafe { GetCurrentProcess() }) == Some(true),
            front: (0, 0, false),
        };
        watcher.seen = !watcher.hook.is_null() && !watcher.hidden();
        out.set_keys_seen(watcher.seen);
        watcher
    }

    /// Whether Windows hides the keys: in front is a window of an administrator's program, or the screen to log in.
    /// A program is asked about once, and not again for as long as its window stays in front.
    fn hidden(&mut self) -> bool {
        let window = unsafe { GetForegroundWindow() };
        if window.is_null() {
            return true;
        }
        if self.elevated {
            return false;
        }
        let mut id = 0;
        unsafe { GetWindowThreadProcessId(window, &mut id) };
        if (self.front.0, self.front.1) != (window as usize, id) {
            self.front = (window as usize, id, hides(id));
        }
        self.front.2
    }

    pub fn turn(&mut self) -> Duration {
        let now = current_time_ms();
        if now >= self.fresh_at {
            self.fresh_at = now + FRESH_MS;
            let fresh = hook();
            if !fresh.is_null() {
                if !self.hook.is_null() {
                    unsafe { UnhookWindowsHookEx(self.hook) };
                }
                self.hook = fresh;
                forget();
            }
        }
        let seen = !self.hook.is_null() && !self.hidden();
        if seen != self.seen {
            forget();
            self.out.set_keys_seen(seen);
            self.seen = seen;
        }
        TURN
    }

    pub fn sees_keys(&self) -> bool {
        self.seen
    }

    pub fn how(&self) -> &'static str {
        if self.hook.is_null() {
            "Windows gives no access to them"
        } else {
            "a keyboard hook that only listens"
        }
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        self.out.set_keys_seen(false);
        if !self.hook.is_null() {
            unsafe { UnhookWindowsHookEx(self.hook) };
        }
    }
}

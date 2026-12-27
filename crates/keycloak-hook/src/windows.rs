//! Windows: a low-level keyboard hook. It passes every key on unchanged.

use crate::{running, Report, Sender};
use std::{
    ptr::{null, null_mut},
    sync::{
        atomic::{AtomicBool, Ordering::Relaxed},
        OnceLock,
    },
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, GetLastError, HANDLE, LPARAM, LRESULT, WPARAM},
    Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY},
    System::{
        LibraryLoader::GetModuleHandleW,
        Threading::{
            GetCurrentProcess, GetCurrentThread, OpenProcess, OpenProcessToken, SetThreadPriority,
            PROCESS_QUERY_LIMITED_INFORMATION, THREAD_PRIORITY_TIME_CRITICAL,
        },
    },
    UI::WindowsAndMessaging::{
        CallNextHookEx, DispatchMessageW, GetForegroundWindow, GetMessageW, GetWindowThreadProcessId,
        SetTimer, SetWindowsHookExW, UnhookWindowsHookEx, HC_ACTION, HHOOK, KBDLLHOOKSTRUCT, MSG,
        WH_KEYBOARD_LL, WM_KEYDOWN, WM_KEYUP, WM_SYSKEYDOWN, WM_SYSKEYUP, WM_TIMER,
    },
};

/// So often the program looks whether Windows hides the keys. Once a second it says that it still runs.
const TURN_MS: u32 = 50;

static SENDER: OnceLock<Sender> = OnceLock::new();
/// Which keys are held down, only to leave out repeats: they make no sound. It never leaves this program, and is
/// forgotten every minute.
static HELD: [AtomicBool; 256] = [const { AtomicBool::new(false) }; 256];

unsafe extern "system" fn on_key(code: i32, kind: WPARAM, key: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        // Windows gives a KBDLLHOOKSTRUCT with every key.
        let held = &HELD[unsafe { &*(key as *const KBDLLHOOKSTRUCT) }.vkCode as usize & 255];
        let report = match kind as u32 {
            WM_KEYDOWN | WM_SYSKEYDOWN => (!held.swap(true, Relaxed)).then_some(Report::Press),
            WM_KEYUP | WM_SYSKEYUP => {
                held.store(false, Relaxed);
                Some(Report::Release)
            }
            _ => None,
        };
        if let (Some(report), Some(sender)) = (report, SENDER.get()) {
            sender.send(report);
        }
    }
    unsafe { CallNextHookEx(null_mut(), code, kind, key) }
}

fn hook() -> Result<HHOOK, String> {
    let hook = unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(on_key), GetModuleHandleW(null()), 0) };
    if hook.is_null() {
        return Err(format!(
            "Windows gives no access to key presses (error {})",
            unsafe { GetLastError() }
        ));
    }
    Ok(hook)
}

pub fn check() -> Result<String, String> {
    unsafe { UnhookWindowsHookEx(hook()?) };
    let more = if elevated(unsafe { GetCurrentProcess() }) == Some(true) {
        ""
    } else {
        "\nIn windows of programs that run as administrator it does not. Start it as administrator for these too;\n\
         otherwise the filter goes by ear while such a window is in front."
    };
    Ok(format!(
        "Windows allows this program to notice key presses.{more}"
    ))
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

/// Whether Windows hides the keys: in front is a window of an administrator's program, or the screen to log in.
fn hidden() -> bool {
    let window = unsafe { GetForegroundWindow() };
    if window.is_null() {
        return true;
    }
    if elevated(unsafe { GetCurrentProcess() }) == Some(true) {
        return false;
    }
    let mut id = 0;
    unsafe { GetWindowThreadProcessId(window, &mut id) };
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, id) };
    if process.is_null() {
        return true;
    }
    let answer = elevated(process);
    unsafe { CloseHandle(process) };
    // The programs of an administrator do not show their rights to others.
    answer != Some(false)
}

pub fn run(sender: Sender) -> Result<(), String> {
    let sender = SENDER.get_or_init(|| sender);
    // A game must not keep the reports waiting.
    unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL) };
    let mut current = hook()?;
    if unsafe { SetTimer(null_mut(), 0, TURN_MS, None) } == 0 {
        return Err("Windows gives no timer".into());
    }
    running();
    // A key that comes up while Windows hides it would seem to be held for ever, and its next press be left out.
    let forget = || HELD.iter().for_each(|h| h.store(false, Relaxed));
    let (mut turns, mut said) = (0u32, Report::Alive);
    sender.send(said);
    let mut message: MSG = unsafe { std::mem::zeroed() };
    // Windows calls `on_key` while this waits.
    while unsafe { GetMessageW(&mut message, null_mut(), 0, 0) } > 0 {
        if message.message == WM_TIMER {
            turns = turns.wrapping_add(1);
            let state = if hidden() { Report::Hidden } else { Report::Alive };
            if state != said {
                forget();
            }
            if state != said || turns % (1000 / TURN_MS) == 0 {
                sender.send(state);
                said = state;
            }
            if turns % (60_000 / TURN_MS) == 0 {
                // Windows drops a hook that once was too slow, without a word: a fresh one every minute.
                let fresh = hook()?;
                unsafe { UnhookWindowsHookEx(current) };
                current = fresh;
                forget();
            }
        }
        unsafe { DispatchMessageW(&message) };
    }
    Ok(())
}

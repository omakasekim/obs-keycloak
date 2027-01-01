//! Presses a key for whoever sits at this computer, as the system itself would: for the tests that need a real key.
//! It is a key that no keyboard has, or one that does nothing by itself, and it only happens where it is wanted.

/// Whether tests may press keys here: with `KEYCLOAK_PRESS_KEYS=1`.
pub fn allowed() -> bool {
    std::env::var("KEYCLOAK_PRESS_KEYS").as_deref() == Ok("1")
}

/// F24 goes down or comes up. False if that could not be done.
#[cfg(windows)]
pub fn key(down: bool) -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, VK_F24,
    };
    let key = KEYBDINPUT {
        wVk: VK_F24,
        wScan: 0,
        dwFlags: if down { 0 } else { KEYEVENTF_KEYUP },
        time: 0,
        dwExtraInfo: 0,
    };
    let input = INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 { ki: key },
    };
    unsafe { SendInput(1, &input, size_of::<INPUT>() as i32) == 1 }
}

/// F20 goes down or comes up, as if a keyboard had sent it. False if that could not be done.
#[cfg(target_os = "macos")]
pub fn key(down: bool) -> bool {
    use core_graphics::{
        event::{CGEvent, CGEventTapLocation, KeyCode},
        event_source::{CGEventSource, CGEventSourceStateID},
    };
    let Ok(source) = CGEventSource::new(CGEventSourceStateID::HIDSystemState) else {
        return false;
    };
    let Ok(event) = CGEvent::new_keyboard_event(source, KeyCode::F20, down) else {
        return false;
    };
    event.post(CGEventTapLocation::HID);
    true
}

/// F20 goes down or comes up, by the program that tests of X use for it. False without that program. (Not a key
/// like Shift: that program lets go of those twice.)
#[cfg(target_os = "linux")]
pub fn key(down: bool) -> bool {
    let how = if down { "keydown" } else { "keyup" };
    std::process::Command::new("xdotool")
        .args([how, "F20"])
        .status()
        .is_ok_and(|status| status.success())
}

#[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
pub fn key(_: bool) -> bool {
    false
}

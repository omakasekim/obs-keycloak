//! The real program with real key presses, made by the system itself.
//!
//! It presses F20 or F24, which no keyboard has, for whoever sits at this computer. So it only runs where that is
//! wanted, with `KEYCLOAK_PRESS_KEYS=1`, and says so where it does not.
#![cfg(any(windows, target_os = "macos"))]

use std::{
    net::UdpSocket,
    process::Command,
    time::{Duration, Instant},
};

const HOOK: &str = env!("CARGO_BIN_EXE_keycloak-hook");

#[cfg(windows)]
fn press(up: bool, _again: bool) {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, VK_F24,
    };
    let key = KEYBDINPUT {
        wVk: VK_F24,
        wScan: 0,
        dwFlags: if up { KEYEVENTF_KEYUP } else { 0 },
        time: 0,
        dwExtraInfo: 0,
    };
    let input = INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 { ki: key },
    };
    assert_eq!(unsafe { SendInput(1, &input, size_of::<INPUT>() as i32) }, 1);
}

#[cfg(target_os = "macos")]
fn press(up: bool, again: bool) {
    use core_graphics::{
        event::{CGEvent, CGEventTapLocation, EventField, KeyCode},
        event_source::{CGEventSource, CGEventSourceStateID},
    };
    let source = CGEventSource::new(CGEventSourceStateID::HIDSystemState).unwrap();
    let event = CGEvent::new_keyboard_event(source, KeyCode::F20, !up).unwrap();
    event.set_integer_value_field(EventField::KEYBOARD_EVENT_AUTOREPEAT, again.into());
    event.post(CGEventTapLocation::HID);
}

#[test]
fn a_key_is_reported_once_however_long_it_is_held() {
    if std::env::var("KEYCLOAK_PRESS_KEYS").as_deref() != Ok("1") {
        eprintln!("SKIPPED: this test presses a key. KEYCLOAK_PRESS_KEYS=1 allows it.");
        return;
    }
    let check = Command::new(HOOK).arg("--check").output().unwrap();
    assert!(
        check.status.success(),
        "{}",
        String::from_utf8_lossy(&check.stderr)
    );

    let obs = UdpSocket::bind("127.0.0.1:0").unwrap();
    obs.set_read_timeout(Some(Duration::from_millis(50))).unwrap();
    let port = obs.local_addr().unwrap().port().to_string();
    let mut hook = Command::new(HOOK).args(["--port", &port]).spawn().unwrap();
    let next = |most: Duration| {
        let (start, mut packet) = (Instant::now(), [0u8; 4]);
        while start.elapsed() < most {
            if let Ok(long) = obs.recv(&mut packet) {
                assert_eq!(long, 1);
                return Some(packet[0]);
            }
        }
        None
    };
    // The first sign of life: from now on keys are noticed.
    let alive = next(Duration::from_secs(20));
    let mut keys = Vec::new();
    // Down, twice more as when a held key repeats, and up.
    for (up, again) in [
        (false, false),
        (false, true),
        (false, true),
        (true, false),
        (false, false),
        (true, false),
    ] {
        press(up, again);
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(300) {
            keys.extend(next(Duration::from_millis(50)).filter(|b| *b == 1 || *b == 2));
        }
    }
    hook.kill().unwrap();
    hook.wait().unwrap();
    assert!(matches!(alive, Some(0 | 3)), "{alive:?}");
    assert_eq!(keys, [1, 2, 1, 2]);
}

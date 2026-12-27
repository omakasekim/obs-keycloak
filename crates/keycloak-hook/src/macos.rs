//! macOS: an event tap that only listens. It cannot change or hold back a key, and it never asks which one it was: of
//! letters it learns that one moved, of Shift, Command and the like how many are down.

use crate::{running, Report, Sender};
use core_foundation::{
    base::TCFType,
    mach_port::CFMachPortRef,
    runloop::{kCFRunLoopCommonModes, kCFRunLoopDefaultMode, CFRunLoop},
};
use core_graphics::event::{
    CGEvent, CGEventFlags, CGEventTap, CGEventTapLocation, CGEventTapOptions, CGEventTapPlacement,
    CGEventType, CallbackResult, EventField,
};
use std::{
    sync::{
        atomic::{AtomicBool, AtomicU32, Ordering::Relaxed},
        Arc,
    },
    thread,
    time::Duration,
};

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGPreflightListenEventAccess() -> bool;
    fn CGRequestListenEventAccess() -> bool;
    fn CGEventTapIsEnabled(tap: CFMachPortRef) -> bool;
}

unsafe extern "C" {
    fn pthread_set_qos_class_self_np(class: u32, relative: i32) -> i32;
}
const QOS_CLASS_USER_INTERACTIVE: u32 = 0x21;

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    fn IsSecureEventInputEnabled() -> u8;
}

/// So often the program looks whether macOS hides the keys: the first letter of a password counts as well. Every so
/// many turns, once a second, it says that it still runs.
const TURN: Duration = Duration::from_millis(50);
const TURNS: u32 = 20;

const PERMISSION: &str = "\
macOS has to allow this program to notice key presses:

  1. Open System Settings > Privacy & Security > Input Monitoring.
  2. Switch on the program you started keycloak-hook from (for example Terminal), or keycloak-hook itself.
  3. End that program and start it again: macOS asks only then.

It learns that a key moved, never which one.";

pub fn check() -> Result<String, String> {
    if unsafe { CGPreflightListenEventAccess() } {
        Ok("macOS allows this program to notice key presses.".into())
    } else {
        Err(PERMISSION.into())
    }
}

pub fn run(sender: Sender) -> Result<(), String> {
    if !unsafe { CGPreflightListenEventAccess() } {
        eprintln!("{PERMISSION}\n\nWaiting for it. Ctrl+C ends this program.");
        unsafe { CGRequestListenEventAccess() };
        while !unsafe { CGPreflightListenEventAccess() } {
            thread::sleep(Duration::from_secs(1));
        }
    }
    let sender = Arc::new(sender);
    let stopped = Arc::new(AtomicBool::new(false));
    let tap = [CGEventTapLocation::HID, CGEventTapLocation::Session]
        .into_iter()
        .find_map(|place| tap(place, &sender, &stopped))
        .ok_or("macOS gives no access to key presses. Try --check.")?;
    let source = tap
        .mach_port()
        .create_runloop_source(0)
        .map_err(|()| "macOS gives no place to listen")?;
    CFRunLoop::get_current().add_source(&source, unsafe { kCFRunLoopCommonModes });
    // A game must not keep the reports waiting.
    unsafe { pthread_set_qos_class_self_np(QOS_CLASS_USER_INTERACTIVE, 0) };
    tap.enable();
    running();
    let (mut allowed, mut said, mut turns) = (true, None, 0u32);
    loop {
        // While a password is typed, macOS keeps all keys to itself. And the permission can be taken back.
        if turns % TURNS == 0 {
            allowed = unsafe { CGPreflightListenEventAccess() };
        }
        let seen = unsafe {
            IsSecureEventInputEnabled() == 0 && CGEventTapIsEnabled(tap.mach_port().as_concrete_TypeRef())
        };
        let state = if allowed && seen {
            Report::Alive
        } else {
            Report::Hidden
        };
        if turns % TURNS == 0 || said != Some(state) {
            sender.send(state);
            said = Some(state);
        }
        turns = turns.wrapping_add(1);
        CFRunLoop::run_in_mode(unsafe { kCFRunLoopDefaultMode }, TURN, false);
        if stopped.swap(false, Relaxed) {
            // macOS found it too slow, or took the permission away. Then it would stop it again and again.
            thread::sleep(Duration::from_millis(5));
            tap.enable();
        }
    }
}

fn tap(
    place: CGEventTapLocation,
    sender: &Arc<Sender>,
    stopped: &Arc<AtomicBool>,
) -> Option<CGEventTap<'static>> {
    let (sender, stopped, held) = (sender.clone(), stopped.clone(), AtomicU32::new(0));
    let on_key = move |_, kind: CGEventType, event: &CGEvent| {
        match kind {
            CGEventType::TapDisabledByTimeout | CGEventType::TapDisabledByUserInput => {
                stopped.store(true, Relaxed);
                // Ends the wait in `run`, which listens again at once.
                CFRunLoop::get_current().stop();
            }
            _ => {
                let again = event.get_integer_value_field(EventField::KEYBOARD_EVENT_AUTOREPEAT) != 0;
                if let Some(report) = report(kind, again, event.get_flags(), &held) {
                    sender.send(report);
                }
            }
        }
        CallbackResult::Keep
    };
    CGEventTap::new(
        place,
        CGEventTapPlacement::HeadInsertEventTap,
        CGEventTapOptions::ListenOnly,
        vec![
            CGEventType::KeyDown,
            CGEventType::KeyUp,
            CGEventType::FlagsChanged,
        ],
        on_key,
    )
    .ok()
}

/// Caps Lock, Shift, Control, Option, Command and Fn, and further down which of two such keys it is.
const MODIFIERS: u64 = 0x9f_207f;

/// A key that is held down repeats without a sound. `held` counts Shift, Command and the like: of these, macOS
/// only tells which ones are down now.
fn report(kind: CGEventType, again: bool, flags: CGEventFlags, held: &AtomicU32) -> Option<Report> {
    match kind {
        CGEventType::KeyDown => (!again).then_some(Report::Press),
        CGEventType::KeyUp => Some(Report::Release),
        CGEventType::FlagsChanged => {
            let now = (flags.bits() & MODIFIERS).count_ones();
            Some(if now > held.swap(now, Relaxed) {
                Report::Press
            } else {
                Report::Release
            })
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeats_are_left_out_and_modifiers_go_down_and_up() {
        let (held, none) = (AtomicU32::new(0), CGEventFlags::empty());
        assert_eq!(
            report(CGEventType::KeyDown, false, none, &held),
            Some(Report::Press)
        );
        assert_eq!(report(CGEventType::KeyDown, true, none, &held), None);
        assert_eq!(
            report(CGEventType::KeyUp, false, none, &held),
            Some(Report::Release)
        );
        assert_eq!(report(CGEventType::MouseMoved, false, none, &held), None);
        let shift = CGEventFlags::from_bits_retain(0x2_0002);
        let both = CGEventFlags::from_bits_retain(0x2_0006);
        // An arrow key held at the same time is no modifier.
        let arrow = CGEventFlags::from_bits_retain(0x22_0102);
        for (flags, want) in [
            (shift, Report::Press),
            (both, Report::Press),
            (arrow, Report::Release),
            (both, Report::Press),
            (shift, Report::Release),
            (none, Report::Release),
        ] {
            assert_eq!(report(CGEventType::FlagsChanged, false, flags, &held), Some(want));
        }
    }
}

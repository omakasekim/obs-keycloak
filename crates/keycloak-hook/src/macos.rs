//! macOS: the window server counts the key events of the keyboards and knows how many keys are down. Any program may
//! read both, without a permission and without a question on the screen. Neither says which key it was, and this
//! program does not ask: of the keys that are down it only takes their number.

use keycloak_ipc::{audio_clock_ns, ShmPulseWriter};
use std::time::Duration;

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGEventSourceCounterForEventType(state: i32, kind: u32) -> u32;
    fn CGEventSourceKeyState(state: i32, key: u16) -> bool;
    fn CGEventSourceSecondsSinceLastEventType(state: i32, kind: u32) -> f64;
}

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    fn IsSecureEventInputEnabled() -> u8;
}

unsafe extern "C" {
    fn pthread_set_qos_class_self_np(class: u32, relative: i32) -> i32;
}
const QOS_CLASS_USER_INTERACTIVE: u32 = 0x21;

/// The keyboards themselves. What a program types for somebody makes no sound.
const KEYBOARDS: i32 = 1;
/// A key went down, a key came up, and Shift, Command or the like changed.
const KINDS: [u32; 3] = [10, 11, 12];
/// Command, Shift, Caps Lock, Option and Control on both sides, and Fn.
const MODIFIERS: std::ops::RangeInclusive<u16> = 54..=63;

/// While nobody types, so often is looked whether somebody does. The system says when a key moved, so its time is
/// known better than that; where it does not say, the key counts as having moved at the look before, which is early
/// by this much at most. Early is the safe side: the cover begins before the key in any case.
const IDLE: Duration = Duration::from_millis(30);
const TYPING: Duration = Duration::from_millis(8);
/// After a key, the next one is expected for this long.
const TYPING_NS: u64 = 2_000_000_000;
/// A key that was not noticed for longer than this is reported as if it had moved this long ago.
const LATEST_NS: u64 = 100_000_000;
/// The clock of the window server and this one may be this far apart.
const APART_NS: u64 = 1_000_000;

/// How many keys are down: those that make a letter or the like, and those like Shift.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Held {
    keys: u32,
    modifiers: u32,
}

fn held() -> Held {
    let mut held = Held::default();
    for key in 0..128 {
        if unsafe { CGEventSourceKeyState(KEYBOARDS, key) } {
            if MODIFIERS.contains(&key) {
                held.modifiers += 1;
            } else {
                held.keys += 1;
            }
        }
    }
    held
}

fn counters() -> [u32; 3] {
    KINDS.map(|kind| unsafe { CGEventSourceCounterForEventType(KEYBOARDS, kind) })
}

/// What moved, from how far the three counters went on and how many keys were down before and are down now: keys
/// that went down, keys that came up, and the same for Shift and the like.
///
/// A key that is held down repeats, and every time counts as "down" once more. But no more keys are down after it,
/// and it makes no sound. Of Shift and the like the system only counts that one of them moved.
fn moved(before: Held, now: Held, [down, up, flags]: [u32; 3]) -> [u32; 4] {
    let presses = (now.keys + up).saturating_sub(before.keys).min(down);
    let more = i64::from(now.modifiers) - i64::from(before.modifiers);
    let modifier_presses = ((i64::from(flags) + more).max(0) / 2).min(i64::from(flags)) as u32;
    [presses, up, modifier_presses, flags - modifier_presses]
}

pub struct Watcher {
    out: ShmPulseWriter,
    counters: [u32; 3],
    held: Held,
    /// When the counters were read last.
    read_at: u64,
    typing_until: u64,
    /// While a password is typed, macOS hides the keys from programs that listen to them. Whether it also stops
    /// counting them is only known once one was counted.
    counted_in_hiding: bool,
    seen: bool,
}

impl Watcher {
    pub fn new(out: ShmPulseWriter) -> Self {
        // A game must not keep the reports waiting.
        unsafe { pthread_set_qos_class_self_np(QOS_CLASS_USER_INTERACTIVE, 0) };
        let hidden = unsafe { IsSecureEventInputEnabled() } != 0;
        out.set_keys_seen(!hidden);
        Self {
            out,
            counters: counters(),
            held: held(),
            read_at: audio_clock_ns(),
            typing_until: 0,
            counted_in_hiding: false,
            seen: !hidden,
        }
    }

    /// When the one event of `kind` since the last look happened. The system says how long ago that was; if that
    /// cannot be, it was at some moment since the last look, and then it counts as the earliest one.
    fn time_of(kind: usize, earliest: u64) -> u64 {
        // By the clock of this moment: since the look began, asking for the keys that are down may have taken a while.
        let now = audio_clock_ns();
        let ago = unsafe { CGEventSourceSecondsSinceLastEventType(KEYBOARDS, KINDS[kind]) };
        if !(0.0..10.0).contains(&ago) {
            return earliest;
        }
        let at = now.saturating_sub((ago * 1e9) as u64);
        if at + APART_NS < earliest {
            earliest
        } else {
            at
        }
    }

    pub fn turn(&mut self) -> Duration {
        let now = audio_clock_ns();
        let mut counted = counters();
        let hidden = unsafe { IsSecureEventInputEnabled() } != 0;
        if counted != self.counters {
            // How many keys are down only belongs to these numbers if none moved while it was asked.
            let mut down = held();
            for _ in 0..3 {
                let after = counters();
                if after == counted {
                    break;
                }
                (counted, down) = (after, held());
            }
            let more = [0, 1, 2].map(|kind| counted[kind].wrapping_sub(self.counters[kind]));
            let earliest = self.read_at.max(now.saturating_sub(LATEST_NS));
            // Of several at once, only the time of the last one could be asked for.
            let at = [0, 1, 2].map(|kind| {
                if more[kind] == 1 {
                    Self::time_of(kind, earliest)
                } else {
                    earliest
                }
            });
            let [presses, releases, modifier_presses, modifier_releases] = moved(self.held, down, more);
            for (count, at, pressed) in [
                (presses, at[0], true),
                (modifier_presses, at[2], true),
                (releases, at[1], false),
                (modifier_releases, at[2], false),
            ] {
                // Nobody moves more keys than that between two looks.
                for _ in 0..count.min(16) {
                    self.out.write_key(at, pressed);
                }
            }
            (self.counters, self.held) = (counted, down);
            // A key that is held down repeats for as long as a game takes: that is no typing.
            if presses + releases + modifier_presses + modifier_releases > 0 {
                self.typing_until = now + TYPING_NS;
            }
            self.counted_in_hiding |= hidden;
        }
        self.read_at = now;
        let seen = !hidden || self.counted_in_hiding;
        if seen != self.seen {
            self.out.set_keys_seen(seen);
            self.seen = seen;
        }
        if now < self.typing_until {
            TYPING
        } else {
            IDLE
        }
    }

    pub fn sees_keys(&self) -> bool {
        self.seen
    }

    pub fn how(&self) -> &'static str {
        "the window server counts them (no permission needed)"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn held(keys: u32, modifiers: u32) -> Held {
        Held { keys, modifiers }
    }

    #[test]
    fn a_key_counts_once_however_long_it_is_held() {
        let none = held(0, 0);
        // Down, three repeats, up.
        assert_eq!(moved(none, held(1, 0), [1, 0, 0]), [1, 0, 0, 0]);
        assert_eq!(moved(held(1, 0), held(1, 0), [3, 0, 0]), [0, 0, 0, 0]);
        assert_eq!(moved(held(1, 0), none, [0, 1, 0]), [0, 1, 0, 0]);
        // The last repeat and the release between two looks.
        assert_eq!(moved(held(1, 0), none, [2, 1, 0]), [0, 1, 0, 0]);
    }

    #[test]
    fn a_key_pressed_while_another_repeats_counts() {
        // W is held in a game and repeats; D goes down, and later up again.
        assert_eq!(moved(held(1, 0), held(2, 0), [1, 0, 0]), [1, 0, 0, 0]);
        assert_eq!(moved(held(1, 0), held(2, 0), [2, 0, 0]), [1, 0, 0, 0]);
        assert_eq!(moved(held(2, 0), held(1, 0), [0, 1, 0]), [0, 1, 0, 0]);
        // Two fingers at the same moment.
        assert_eq!(moved(held(1, 0), held(3, 0), [2, 0, 0]), [2, 0, 0, 0]);
        // One key up and another one down between two looks.
        assert_eq!(moved(held(1, 0), held(1, 0), [1, 1, 0]), [1, 1, 0, 0]);
    }

    #[test]
    fn a_key_that_was_down_for_a_moment_only_counts_down_and_up() {
        assert_eq!(moved(held(0, 0), held(0, 0), [1, 1, 0]), [1, 1, 0, 0]);
        // With Command: both went down and came up between two looks.
        assert_eq!(moved(held(0, 0), held(0, 0), [1, 1, 2]), [1, 1, 1, 1]);
    }

    #[test]
    fn shift_and_the_like_go_down_and_up() {
        let none = held(0, 0);
        assert_eq!(moved(none, held(0, 1), [0, 0, 1]), [0, 0, 1, 0]);
        assert_eq!(moved(held(0, 1), held(0, 2), [0, 0, 1]), [0, 0, 1, 0]);
        assert_eq!(moved(held(0, 2), held(0, 1), [0, 0, 1]), [0, 0, 0, 1]);
        assert_eq!(moved(held(0, 1), none, [0, 0, 1]), [0, 0, 0, 1]);
        // Shift down and a letter with it.
        assert_eq!(moved(none, held(1, 1), [1, 0, 1]), [1, 0, 1, 0]);
        // Caps Lock says that it changed, and is not down afterwards.
        assert_eq!(moved(none, none, [0, 0, 1]), [0, 0, 0, 1]);
    }

    #[test]
    fn numbers_that_do_not_fit_together_invent_nothing() {
        // More keys were thought to be down than are: they came up unnoticed.
        assert_eq!(moved(held(3, 2), held(0, 0), [0, 0, 0]), [0, 0, 0, 0]);
        assert_eq!(moved(held(3, 2), held(0, 0), [1, 0, 1]), [0, 0, 0, 1]);
        // More keys are down than ever went down by the count.
        assert_eq!(moved(held(0, 0), held(5, 3), [1, 0, 1]), [1, 0, 1, 0]);
        assert_eq!(moved(held(0, 0), held(5, 3), [0, 0, 0]), [0, 0, 0, 0]);
    }

    #[test]
    fn the_system_answers_without_a_permission() {
        // Whatever the numbers are: asking must neither fail nor take long. It is done up to 500 times a second.
        let start = std::time::Instant::now();
        let before = counters();
        let down = super::held();
        assert!(down.keys + down.modifiers <= 128);
        let _ = Watcher::time_of(0, audio_clock_ns());
        assert!(counters()
            .iter()
            .zip(before)
            .all(|(now, then)| now.wrapping_sub(then) < 1000));
        assert!(start.elapsed() < Duration::from_millis(250));
    }
}

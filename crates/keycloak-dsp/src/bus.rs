use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};

const SLOTS: u64 = 64;

/// Times of key presses and releases, from one writing thread to any number of engines. Nobody ever waits: a reader that
/// falls 64 presses behind skips the oldest ones.
pub struct TriggerBus {
    slots: [AtomicU64; SLOTS as usize],
    head: AtomicU64,
    alive: AtomicBool,
}

impl TriggerBus {
    pub const fn new() -> Self {
        Self {
            slots: [const { AtomicU64::new(0) }; SLOTS as usize],
            head: AtomicU64::new(0),
            alive: AtomicBool::new(false),
        }
    }

    /// A key went down or came up at `time_ns`, on the clock of the audio timestamps. For one thread only.
    pub fn push(&self, time_ns: u64, pressed: bool) {
        let head = self.head.load(Ordering::Relaxed);
        let slot = &self.slots[(head % SLOTS) as usize];
        slot.store(time_ns << 1 | u64::from(pressed), Ordering::Release);
        self.head.store(head.wrapping_add(1), Ordering::Release);
    }

    /// Whether the one who reports key presses is there at all.
    pub fn set_alive(&self, alive: bool) {
        self.alive.store(alive, Ordering::Relaxed);
    }

    pub fn alive(&self) -> bool {
        self.alive.load(Ordering::Relaxed)
    }

    /// Where a reader begins that wants only what comes from now on.
    pub fn end(&self) -> u64 {
        self.head.load(Ordering::Acquire)
    }

    /// The next time after `cursor`, which moves on, and whether the key went down.
    pub fn next(&self, cursor: &mut u64) -> Option<(u64, bool)> {
        loop {
            let behind = self.head.load(Ordering::Acquire).wrapping_sub(*cursor);
            if behind == 0 {
                return None;
            }
            if behind >= SLOTS {
                *cursor = cursor.wrapping_add(behind - (SLOTS - 1));
            }
            let entry = self.slots[(*cursor % SLOTS) as usize].load(Ordering::Acquire);
            // Unless the writer has come round to this very place meanwhile.
            if self.head.load(Ordering::Relaxed).wrapping_sub(*cursor) < SLOTS {
                *cursor = cursor.wrapping_add(1);
                return Some((entry >> 1, entry & 1 == 1));
            }
        }
    }
}

impl Default for TriggerBus {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_reader_gets_every_press_in_order() {
        let bus = TriggerBus::new();
        let (mut a, mut b) = (bus.end(), bus.end());
        for t in 1..=5 {
            bus.push(t, t % 2 == 0);
        }
        for t in 1..=5 {
            assert_eq!(bus.next(&mut a), Some((t, t % 2 == 0)));
        }
        assert_eq!(bus.next(&mut a), None);
        assert_eq!(bus.next(&mut b), Some((1, false)));
    }

    #[test]
    fn a_reader_far_behind_gets_the_latest() {
        let bus = TriggerBus::new();
        let mut cursor = bus.end();
        for t in 0..200 {
            bus.push(t, t % 2 == 0);
        }
        assert_eq!(bus.next(&mut cursor), Some((201 - SLOTS, false)));
        assert_eq!(
            core::iter::from_fn(|| bus.next(&mut cursor)).last(),
            Some((199, false))
        );
    }
}

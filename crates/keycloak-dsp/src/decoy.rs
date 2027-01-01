use alloc::vec::Vec;
use core::f32::consts::PI;

const KINDS: usize = 4;
const VOICES: usize = 4;
const MILLIS: f32 = 80.0;
/// From one invented keystroke to the next, in milliseconds.
const GAP_MS: (f32, f32) = (45.0, 155.0);
const SPEED: (f32, f32) = (0.78, 1.26);
const GAIN: (f32, f32) = (0.45, 1.0);

/// What one kind of key sounds like: when it reaches the bottom after it was touched (ms), how loud the touch is beside
/// that, and the resonances of its case (frequency, loudness, time constant in ms). All made up: nothing of it comes
/// from a real keyboard.
type Kind = (f32, f32, [(f32, f32, f32); 4]);
const SOUNDS: [Kind; KINDS] = [
    (
        9.0,
        0.55,
        [
            (1450.0, 0.7, 11.0),
            (2600.0, 1.0, 7.0),
            (4100.0, 0.6, 4.5),
            (6900.0, 0.35, 2.5),
        ],
    ),
    (
        12.0,
        0.4,
        [
            (980.0, 0.8, 14.0),
            (2150.0, 0.9, 8.0),
            (3650.0, 0.7, 5.0),
            (5800.0, 0.4, 3.0),
        ],
    ),
    (
        7.5,
        0.7,
        [
            (1800.0, 0.6, 9.0),
            (3100.0, 1.0, 6.0),
            (4700.0, 0.75, 4.0),
            (8200.0, 0.3, 2.0),
        ],
    ),
    (
        10.5,
        0.5,
        [
            (1200.0, 0.9, 12.0),
            (2350.0, 0.7, 9.0),
            (3900.0, 0.8, 5.5),
            (6300.0, 0.45, 2.8),
        ],
    ),
];

#[derive(Clone, Copy, Default)]
struct Voice {
    kind: usize,
    pos: f32,
    speed: f32,
    /// Nothing plays while this is 0.
    gain: f32,
}

/// A flood of keystrokes that nobody made, for the time a password is typed. Four sounds are made once; after that each
/// one is played a little faster or slower, louder or softer, and at a moment of its own, so that neither their
/// number nor their rhythm says anything about the keys that are really pressed.
pub struct DecoyPool {
    bank: Vec<f32>,
    len: usize,
    rate: f32,
    voices: [Voice; VOICES],
    next: usize,
    /// Samples until the next one begins.
    wait: u32,
    dice: u32,
}

impl DecoyPool {
    /// Reserves and makes all the sounds. `seed` should be different every time.
    pub fn new(rate: f32, seed: u32) -> Self {
        let len = (MILLIS * 0.001 * rate) as usize;
        let mut bank = Vec::with_capacity(KINDS * len);
        for (k, (bottom, touch, tones)) in SOUNDS.iter().enumerate() {
            // The hiss of each kind is the same on every computer.
            let mut hiss = 0x9e37_79b9u32.wrapping_mul(k as u32 + 1) | 1;
            let from = bank.len();
            for i in 0..len {
                let ms = i as f32 * 1000.0 / rate;
                hiss = xorshift(hiss);
                let noise = (hiss >> 8) as f32 / (1u32 << 23) as f32 - 1.0;
                // Touched, and a moment later at the bottom.
                let mut x = 0.0;
                for (since, loud) in [(ms, *touch), (ms - bottom, 1.0)] {
                    if since < 0.0 {
                        continue;
                    }
                    let body: f32 = tones
                        .iter()
                        .map(|&(freq, gain, fall)| {
                            gain * libm::sinf(2.0 * PI * freq * since * 0.001) * libm::expf(-since / fall)
                        })
                        .sum();
                    let rise = (since / 0.3).min(1.0);
                    x += loud * rise * (body + 0.4 * noise * libm::expf(-since / 1.6));
                }
                bank.push(x * ((MILLIS - ms) / 6.0).min(1.0));
            }
            let peak = bank[from..].iter().fold(1e-9f32, |p, x| p.max(x.abs()));
            bank[from..].iter_mut().for_each(|x| *x /= peak);
        }
        Self {
            bank,
            len,
            rate,
            voices: [Voice::default(); VOICES],
            next: 0,
            wait: 0,
            dice: seed | 1,
        }
    }

    fn unit(&mut self) -> f32 {
        self.dice = xorshift(self.dice);
        (self.dice >> 8) as f32 / (1u32 << 24) as f32
    }

    fn range(&mut self, (low, high): (f32, f32)) -> f32 {
        low + (high - low) * self.unit()
    }

    /// The next sample of the flood, with its loudest keystrokes at 1. Never allocates.
    #[inline]
    pub fn next_sample(&mut self) -> f32 {
        if self.wait == 0 {
            let up = self.unit() < 0.5;
            let gain = self.range(GAIN);
            self.voices[self.next] = Voice {
                kind: (self.unit() * KINDS as f32) as usize % KINDS,
                pos: 0.0,
                speed: self.range(SPEED),
                gain: if up { gain } else { -gain },
            };
            self.next = (self.next + 1) % VOICES;
            self.wait = (self.range(GAP_MS) * 0.001 * self.rate) as u32;
        }
        self.wait -= 1;
        let mut sum = 0.0;
        for v in self.voices.iter_mut().filter(|v| v.gain != 0.0) {
            let at = v.pos as usize;
            if at + 1 >= self.len {
                v.gain = 0.0;
                continue;
            }
            let (t, wave) = (v.pos - at as f32, &self.bank[v.kind * self.len..][..self.len]);
            sum += v.gain * (wave[at] * (1.0 - t) + wave[at + 1] * t);
            v.pos += v.speed;
        }
        sum
    }

    /// Ends every sound: the next flood begins with a keystroke of its own.
    pub fn clear(&mut self) {
        self.voices = [Voice::default(); VOICES];
        self.wait = 0;
    }
}

fn xorshift(mut x: u32) -> u32 {
    x ^= x << 13;
    x ^= x >> 17;
    x ^= x << 5;
    x
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_flood_is_loud_enough_and_never_too_loud() {
        for (rate, seed) in [
            (48_000.0, 1),
            (44_100.0, 77),
            (96_000.0, 0),
            (16_000.0, 0xffff_ffff),
        ] {
            let mut pool = DecoyPool::new(rate, seed);
            let sound: Vec<f32> = (0..(20.0 * rate) as usize).map(|_| pool.next_sample()).collect();
            let peak = sound.iter().fold(0.0f32, |p, x| p.max(x.abs()));
            // One keystroke peaks at 1 at most; the end of the one before may add a little.
            assert!((0.8..=1.5).contains(&peak), "{rate}: {peak}");
            assert!(sound.iter().all(|x| x.is_finite()));
            let power = sound.iter().map(|x| x * x).sum::<f32>() / sound.len() as f32;
            assert!(power > 1e-3, "{rate}: {power}");
        }
    }

    #[test]
    fn keystrokes_come_six_to_twenty_two_times_a_second_and_never_in_step() {
        let mut pool = DecoyPool::new(48_000.0, 5);
        let mut starts = Vec::new();
        for i in 0..48_000 * 30 {
            let before = pool.next;
            pool.next_sample();
            if pool.next != before {
                starts.push(i);
            }
        }
        let gaps: Vec<usize> = starts.windows(2).map(|w| w[1] - w[0]).collect();
        assert!(gaps.iter().all(|g| (2160..=7440).contains(g)), "{gaps:?}");
        let mean = gaps.iter().sum::<usize>() as f32 / gaps.len() as f32;
        assert!((4300.0..5300.0).contains(&mean), "{mean}");
        let mut different = gaps.clone();
        different.sort_unstable();
        different.dedup();
        assert!(different.len() > gaps.len() / 2);
    }

    #[test]
    fn two_floods_are_never_the_same_and_a_flood_begins_with_a_keystroke() {
        let sound = |seed| {
            let mut pool = DecoyPool::new(48_000.0, seed);
            (0..4800).map(|_| pool.next_sample()).collect::<Vec<f32>>()
        };
        assert_ne!(sound(1), sound(3));
        assert_eq!(sound(9), sound(9));
        let mut pool = DecoyPool::new(48_000.0, 2);
        for _ in 0..20_000 {
            pool.next_sample();
        }
        pool.clear();
        let begin: Vec<f32> = (0..960).map(|_| pool.next_sample()).collect();
        assert!(begin.iter().any(|x| x.abs() > 0.3));
        assert!(begin[0].abs() < 0.05);
    }
}

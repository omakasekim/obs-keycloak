use crate::rng::Rng;
use core::f32::consts::PI;

const TONES: usize = 8;
const STRIKES: usize = 8;
const LOWEST: f32 = 200.0;
const HIGHEST: f32 = 8500.0;

/// One dying tone, turned on by a complex multiplication per sample.
#[derive(Clone, Copy, Default)]
struct Tone {
    wait: u32,
    re: f32,
    im: f32,
    turn: (f32, f32),
}

/// Little keystrokes that no keyboard ever made: a handful of dying tones, others every time.
pub struct Hash {
    tones: [[Tone; TONES]; STRIKES],
    oldest: usize,
}

impl Hash {
    pub fn new() -> Self {
        Self {
            tones: [[Tone::default(); TONES]; STRIKES],
            oldest: 0,
        }
    }

    /// `loudness` is that of the loudest tone.
    pub fn strike(&mut self, rate: f32, wait: u32, rng: &mut Rng, loudness: f32) {
        for t in &mut self.tones[self.oldest] {
            let freq = (LOWEST * libm::powf(HIGHEST / LOWEST, rng.unit())).min(rate * 0.45);
            let (angle, start) = (2.0 * PI * freq / rate, rng.range(0.0, 2.0 * PI));
            let fall = libm::expf(-1000.0 / (rng.range(3.0, 12.0) * rate));
            let gain = loudness * rng.range(0.3, 1.0);
            *t = Tone {
                wait: wait + (rng.range(0.0, 0.002) * rate) as u32,
                re: gain * libm::cosf(start),
                im: gain * libm::sinf(start),
                turn: (fall * libm::cosf(angle), fall * libm::sinf(angle)),
            };
        }
        self.oldest = (self.oldest + 1) % STRIKES;
    }

    #[inline]
    pub fn next(&mut self) -> f32 {
        let mut sum = 0.0;
        for t in self
            .tones
            .iter_mut()
            .flatten()
            .filter(|t| t.re != 0.0 || t.im != 0.0)
        {
            if t.wait > 0 {
                t.wait -= 1;
                continue;
            }
            sum += t.im;
            (t.re, t.im) = (
                t.re * t.turn.0 - t.im * t.turn.1,
                t.re * t.turn.1 + t.im * t.turn.0,
            );
            if t.re.abs() + t.im.abs() < 1e-6 {
                (t.re, t.im) = (0.0, 0.0);
            }
        }
        sum
    }

    pub fn clear(&mut self) {
        *self = Self::new();
    }
}

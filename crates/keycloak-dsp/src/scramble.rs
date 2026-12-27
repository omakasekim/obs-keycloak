use crate::{
    filters::{Biquad, Line},
    rng::Rng,
    MAX_CHANNELS,
};
use core::f32::consts::PI;

const GRAIN_MS: f32 = 8.0;
const PHASES: usize = 6;
const COLOURS: usize = 5;
const STAGES: usize = PHASES + COLOURS;

#[derive(Clone, Copy, Default)]
struct Grain {
    age: u32,
    pitch: f32,
    shift: f32,
}

/// Cuts the sound into overlapping pieces of 8 ms, plays each at another random pitch, and smears the result
/// with random all-pass filters. Random gains per band blur what pitch and phase leave of the spectrum.
pub struct Scramble {
    rate: f32,
    len: u32,
    grains: [Grain; 2],
    smear: [[Biquad; STAGES]; MAX_CHANNELS],
}

/// Where the pieces of this sample are read, the same for all channels.
#[derive(Clone, Copy)]
pub struct Taps([(f32, f32); 2]);

impl Scramble {
    pub fn new(rate: f32) -> Self {
        let len = ((GRAIN_MS * 0.001 * rate) as u32).max(2) & !1;
        Self {
            rate,
            len,
            grains: Default::default(),
            smear: [[Biquad::default(); STAGES]; MAX_CHANNELS],
        }
    }

    fn grain(rate: f32, rng: &mut Rng, age: u32) -> Grain {
        Grain {
            age,
            pitch: rng.pitch(),
            shift: rng.range(-1.5, 1.5) * 0.001 * rate,
        }
    }

    /// New random numbers for a new keystroke.
    pub fn begin(&mut self, rng: &mut Rng) {
        self.grains = [
            Self::grain(self.rate, rng, 0),
            Self::grain(self.rate, rng, self.len / 2),
        ];
        let mut stages = [Biquad::default(); STAGES];
        let (phases, colours) = stages.split_at_mut(PHASES);
        for s in phases {
            // Evenly over the octaves from 1.2 to 9.6 kHz.
            let freq = 1200.0 * libm::powf(2.0, rng.range(0.0, 3.0));
            *s = Biquad::all_pass(self.rate, freq, rng.range(0.7, 3.0));
        }
        for (i, s) in colours.iter_mut().enumerate() {
            let freq = 400.0 * libm::powf(2.0, i as f32 + rng.range(-0.5, 0.5));
            *s = Biquad::peak(self.rate, freq, rng.range(0.8, 2.5), rng.range(-15.0, 9.0));
        }
        self.smear = [stages; MAX_CHANNELS];
    }

    /// Moves on by one sample. The pieces lie around 4 ms ago, so that those played faster do not run out.
    #[inline]
    pub fn step(&mut self, rng: &mut Rng) -> Taps {
        let delay = 0.004 * self.rate;
        let mut taps = [(0.0, 0.0); 2];
        for (g, tap) in self.grains.iter_mut().zip(&mut taps) {
            if g.age >= self.len {
                *g = Self::grain(self.rate, rng, 0);
            }
            let from_middle = g.age as f32 - (self.len / 2) as f32;
            let at = delay + g.shift - from_middle * (g.pitch - 1.0);
            let weight = 0.5 - 0.5 * libm::cosf(2.0 * PI * g.age as f32 / self.len as f32);
            *tap = (at.max(1.0), weight);
            g.age += 1;
        }
        Taps(taps)
    }

    #[inline]
    pub fn read(&mut self, channel: usize, taps: Taps, key: &Line) -> f32 {
        let sum = taps
            .0
            .iter()
            .map(|(at, weight)| weight * key.read_between(*at))
            .sum::<f32>();
        self.smear[channel].iter_mut().fold(sum, |x, stage| stage.run(x))
    }
}

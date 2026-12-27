use crate::rng::Rng;
use alloc::vec::Vec;
use core::f32::consts::PI;

/// The one keystroke that stands in for all others. It is made from fixed numbers, so it is the same in
/// every installation, and nothing in it comes from the user's keyboard.
pub struct Click(Vec<f32>);

const MILLIS: f32 = 45.0;
/// Frequency, loudness and time constant (ms) of each resonance.
const TONES: [(f32, f32, f32); 5] = [
    (1900.0, 0.5, 9.0),
    (2750.0, 0.8, 7.0),
    (3900.0, 0.7, 5.0),
    (5600.0, 0.45, 3.5),
    (7800.0, 0.3, 2.5),
];

impl Click {
    pub fn new(rate: f32) -> Self {
        let len = (MILLIS * 0.001 * rate) as usize;
        let mut noise = Rng::new(0x004b_6579_436c_6f61);
        let mut wave: Vec<f32> = (0..len)
            .map(|i| {
                let ms = i as f32 * 1000.0 / rate;
                let tones: f32 = TONES
                    .iter()
                    .map(|&(freq, gain, fall)| {
                        gain * libm::sinf(2.0 * PI * freq * ms * 0.001) * libm::expf(-ms / fall)
                    })
                    .sum();
                let hiss = noise.range(-1.0, 1.0) * 0.35 * libm::expf(-ms / 1.8);
                let (rise, end) = ((ms / 0.4).min(1.0), ((MILLIS - ms) / 5.0).min(1.0));
                (tones + hiss) * rise * end
            })
            .collect();
        let peak = wave.iter().fold(0.0f32, |p, x| p.max(x.abs()));
        wave.iter_mut().for_each(|x| *x /= peak);
        Self(wave)
    }
}

#[derive(Clone, Copy, Default)]
struct Voice {
    /// Samples until it begins, then the place in the click.
    wait: u32,
    pos: f32,
    speed: f32,
    gain: f32,
}

/// Plays up to 16 clicks at a time.
pub struct Player {
    click: Click,
    voices: [Voice; 16],
    oldest: usize,
}

impl Player {
    pub fn new(rate: f32) -> Self {
        Self {
            click: Click::new(rate),
            voices: [Voice::default(); 16],
            oldest: 0,
        }
    }

    pub fn play(&mut self, wait: u32, speed: f32, gain: f32) {
        self.voices[self.oldest] = Voice {
            wait,
            pos: 0.0,
            speed,
            gain,
        };
        self.oldest = (self.oldest + 1) % self.voices.len();
    }

    #[inline]
    pub fn next(&mut self) -> f32 {
        let wave = &self.click.0;
        let mut sum = 0.0;
        for v in self.voices.iter_mut().filter(|v| v.gain > 0.0) {
            if v.wait > 0 {
                v.wait -= 1;
                continue;
            }
            let at = v.pos as usize;
            if at + 1 >= wave.len() {
                v.gain = 0.0;
                continue;
            }
            let t = v.pos - at as f32;
            sum += v.gain * (wave[at] * (1.0 - t) + wave[at + 1] * t);
            v.pos += v.speed;
        }
        sum
    }

    pub fn clear(&mut self) {
        self.voices = [Voice::default(); 16];
    }
}

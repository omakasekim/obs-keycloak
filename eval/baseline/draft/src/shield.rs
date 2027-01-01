/// ~5 ms click-free gain ramp (240 samples at 48 kHz, 221 samples at 44.1 kHz).
pub struct GainRamp {
    current: f32,
    target: f32,
    step: f32,
}

impl GainRamp {
    pub fn new(sample_rate: u32) -> Self {
        let mut r = Self {
            current: 1.0,
            target: 1.0,
            step: 1.0 / 240.0,
        };
        r.set_sample_rate(sample_rate);
        r
    }

    #[inline]
    pub fn set_sample_rate(&mut self, sample_rate: u32) {
        let samples = ((sample_rate as f32) * 0.005).max(1.0);
        self.step = 1.0 / samples;
    }

    #[inline]
    pub fn set_muted(&mut self, muted: bool) {
        self.target = if muted { 0.0 } else { 1.0 };
    }

    /// Returns smooth raised-cosine gain in [0.0, 1.0].
    #[inline]
    pub fn next_gain(&mut self) -> f32 {
        if (self.current - self.target).abs() <= self.step {
            self.current = self.target;
        } else if self.current < self.target {
            self.current += self.step;
        } else {
            self.current -= self.step;
        }
        // Smooth S-curve without libm trig overhead inside the hot loop: 3x^2 - 2x^3.
        let x = self.current;
        x * x * (3.0 - 2.0 * x)
    }
}

/// Pre-allocated synthetic click pool for DecoyFlood (allocated once in `create()`).
pub struct DecoyPool {
    samples: Box<[f32]>,
    cursor: usize,
    rng_state: u32,
    cooldown_samples: u32,
}

impl DecoyPool {
    pub fn new(sample_rate: u32) -> Self {
        let len = ((sample_rate as usize) * 8 / 100).max(256); // 80 ms click tail
        let mut buf = vec![0.0f32; len];
        let mut x: u32 = 0x9E37_79B9;
        for (i, s) in buf.iter_mut().enumerate() {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            let noise = (x as f32 / u32::MAX as f32) * 2.0 - 1.0;
            let env = (-(i as f32) / (sample_rate as f32 * 0.008)).exp();
            *s = noise * env * 0.12;
        }
        Self {
            samples: buf.into_boxed_slice(),
            cursor: len,
            rng_state: 0xA341_316C,
            cooldown_samples: 0,
        }
    }

    #[inline]
    pub fn next_sample(&mut self, sample_rate: u32) -> f32 {
        if self.cursor < self.samples.len() {
            let v = self.samples[self.cursor];
            self.cursor += 1;
            return v;
        }
        if self.cooldown_samples > 0 {
            self.cooldown_samples -= 1;
            return 0.0;
        }
        self.rng_state ^= self.rng_state << 13;
        self.rng_state ^= self.rng_state >> 17;
        self.rng_state ^= self.rng_state << 5;
        let delay_ms = 60 + (self.rng_state % 90);
        self.cooldown_samples = (sample_rate * delay_ms) / 1_000;
        self.cursor = 0;
        0.0
    }
}

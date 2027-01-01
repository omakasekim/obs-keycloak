/// How long a fade lasts.
const FADE_MS: f32 = 5.0;

/// Fades something in and out within about 5 ms, along `3x² - 2x³`: no step in the sound and none in its slope, so
/// nothing clicks.
pub struct GainRamp {
    len: u32,
    at: u32,
    on: bool,
}

impl GainRamp {
    pub fn new(rate: f32) -> Self {
        Self {
            // 240 samples at 48 kHz, 221 at 44.1 kHz.
            len: ((rate * FADE_MS * 0.001 + 0.5) as u32).max(1),
            at: 0,
            on: false,
        }
    }

    /// Samples from one end to the other.
    pub fn samples(&self) -> usize {
        self.len as usize
    }

    /// Where it goes from now on: all the way in, or all the way out.
    #[inline]
    pub fn set(&mut self, on: bool) {
        self.on = on;
    }

    /// There at once, without a fade.
    pub fn jump(&mut self, on: bool) {
        self.on = on;
        self.at = if on { self.len } else { 0 };
    }

    /// Moves on by one sample: 0 is all the way out, 1 all the way in.
    #[inline]
    pub fn step(&mut self) -> f32 {
        if self.on {
            self.at = (self.at + 1).min(self.len);
        } else {
            self.at = self.at.saturating_sub(1);
        }
        if self.at == 0 {
            return 0.0;
        }
        if self.at == self.len {
            return 1.0;
        }
        let x = self.at as f32 / self.len as f32;
        x * x * (3.0 - 2.0 * x)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fade(rate: f32) -> alloc::vec::Vec<f32> {
        let mut ramp = GainRamp::new(rate);
        ramp.set(true);
        (0..ramp.samples()).map(|_| ramp.step()).collect()
    }

    #[test]
    fn a_fade_lasts_five_milliseconds_at_every_rate() {
        for (rate, samples) in [(48_000.0, 240), (44_100.0, 221), (96_000.0, 480), (8000.0, 40)] {
            let gains = fade(rate);
            assert_eq!(gains.len(), samples);
            assert_eq!(gains[samples - 1], 1.0, "{rate}");
            assert!(gains[samples - 2] < 1.0, "{rate}");
        }
    }

    #[test]
    fn it_rises_without_a_step_and_comes_back_the_same_way() {
        let mut ramp = GainRamp::new(48_000.0);
        assert_eq!(ramp.step(), 0.0);
        ramp.set(true);
        let up: alloc::vec::Vec<f32> = (0..240).map(|_| ramp.step()).collect();
        assert!(up.windows(2).all(|w| w[1] > w[0]));
        // The steepest place is the middle, and even there it is gentle.
        let steepest = up.windows(2).map(|w| w[1] - w[0]).fold(0.0f32, f32::max);
        assert!(steepest < 1.6 / 240.0, "{steepest}");
        assert!(up[0] < 1e-4 && up[119] > 0.49 && up[119] < 0.51);
        assert_eq!(ramp.step(), 1.0);
        ramp.set(false);
        let down: alloc::vec::Vec<f32> = (0..240).map(|_| ramp.step()).collect();
        assert_eq!(down[239], 0.0);
        for (a, b) in up.iter().rev().skip(1).zip(&down) {
            assert!((a - b).abs() < 1e-6);
        }
        // Turned round in the middle, it goes on from where it is.
        ramp.set(true);
        for _ in 0..100 {
            ramp.step();
        }
        ramp.set(false);
        let first = ramp.step();
        assert!(first > 0.3 && first < 0.4, "{first}");
    }

    #[test]
    fn a_jump_needs_no_time() {
        let mut ramp = GainRamp::new(44_100.0);
        ramp.jump(true);
        assert_eq!(ramp.step(), 1.0);
        ramp.jump(false);
        assert_eq!(ramp.step(), 0.0);
    }
}

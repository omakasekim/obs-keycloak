/// SplitMix64: small, quick, and good enough to make every keystroke different.
#[derive(Clone)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(seed)
    }

    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let z = (self.0 ^ (self.0 >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        let z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// Evenly spread from 0 up to, but not including, 1.
    pub fn unit(&mut self) -> f32 {
        (self.next() >> 40) as f32 / (1u32 << 24) as f32
    }

    pub fn range(&mut self, low: f32, high: f32) -> f32 {
        low + (high - low) * self.unit()
    }

    /// Spread like noise: around 0, with half of its power in each of two such numbers.
    pub fn normal(&mut self) -> f32 {
        libm::sqrtf(-libm::logf(1.0 - self.unit())) * libm::cosf(2.0 * core::f32::consts::PI * self.unit())
    }

    /// The wait until the next event of a Poisson process with `rate` events per unit of time.
    pub fn wait(&mut self, rate: f32) -> f32 {
        -libm::logf(1.0 - self.unit()) / rate
    }

    /// A change of pitch by 3 to 6 semitones, up or down, as a ratio.
    pub fn pitch(&mut self) -> f32 {
        let semitones = self.range(3.0, 6.0);
        let up = self.next() >> 63 == 1;
        libm::powf(2.0, if up { semitones } else { -semitones } / 12.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pitch_stays_between_three_and_six_semitones() {
        let mut rng = Rng::new(1);
        let (mut up, mut down) = (0, 0);
        for _ in 0..10_000 {
            let st = 12.0 * libm::log2f(rng.pitch());
            assert!((2.999..=6.001).contains(&st.abs()), "{st}");
            if st > 0.0 {
                up += 1
            } else {
                down += 1
            }
        }
        assert!(up > 4500 && down > 4500);
    }

    #[test]
    fn waits_have_the_mean_and_spread_of_a_poisson_process() {
        let mut rng = Rng::new(2);
        let n = 100_000;
        let (mut sum, mut squares) = (0.0f64, 0.0f64);
        for _ in 0..n {
            let w = f64::from(rng.wait(4.0));
            sum += w;
            squares += w * w;
        }
        let mean = sum / f64::from(n);
        let variance = squares / f64::from(n) - mean * mean;
        assert!((mean - 0.25).abs() < 0.005, "{mean}");
        assert!((variance - 0.0625).abs() < 0.003, "{variance}");
    }
}

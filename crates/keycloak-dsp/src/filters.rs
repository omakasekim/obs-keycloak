use alloc::{vec, vec::Vec};
use core::f32::consts::PI;

/// A second-order filter (transposed direct form II).
#[derive(Clone, Copy, Default)]
pub struct Biquad {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    s1: f32,
    s2: f32,
}

impl Biquad {
    fn angle(rate: f32, freq: f32, q: f32) -> (f32, f32) {
        let w = 2.0 * PI * freq.min(rate * 0.45) / rate;
        (libm::cosf(w), libm::sinf(w) / (2.0 * q))
    }

    pub fn high_pass(rate: f32, freq: f32, q: f32) -> Self {
        let (cos, alpha) = Self::angle(rate, freq, q);
        let n = 1.0 / (1.0 + alpha);
        let b = (1.0 + cos) * 0.5 * n;
        Self {
            b0: b,
            b1: -2.0 * b,
            b2: b,
            a1: -2.0 * cos * n,
            a2: (1.0 - alpha) * n,
            ..Self::default()
        }
    }

    pub fn low_pass(rate: f32, freq: f32, q: f32) -> Self {
        let (cos, alpha) = Self::angle(rate, freq, q);
        let n = 1.0 / (1.0 + alpha);
        let b = (1.0 - cos) * 0.5 * n;
        Self {
            b0: b,
            b1: 2.0 * b,
            b2: b,
            a1: -2.0 * cos * n,
            a2: (1.0 - alpha) * n,
            ..Self::default()
        }
    }

    /// Leaves every level as it is and only moves the phase, most of all around `freq`.
    pub fn all_pass(rate: f32, freq: f32, q: f32) -> Self {
        let (cos, alpha) = Self::angle(rate, freq, q);
        let n = 1.0 / (1.0 + alpha);
        let (a1, a2) = (-2.0 * cos * n, (1.0 - alpha) * n);
        Self {
            b0: a2,
            b1: a1,
            b2: 1.0,
            a1,
            a2,
            ..Self::default()
        }
    }

    /// Raises or lowers the band around `freq` by `db`.
    pub fn peak(rate: f32, freq: f32, q: f32, db: f32) -> Self {
        let (cos, alpha) = Self::angle(rate, freq, q);
        let a = libm::powf(10.0, db / 40.0);
        let n = 1.0 / (1.0 + alpha / a);
        let b1 = -2.0 * cos * n;
        let (b0, b2) = ((1.0 + alpha * a) * n, (1.0 - alpha * a) * n);
        Self {
            b0,
            b1,
            b2,
            a1: b1,
            a2: (1.0 - alpha / a) * n,
            ..Self::default()
        }
    }

    #[inline]
    pub fn run(&mut self, x: f32) -> f32 {
        let y = self.b0 * x + self.s1;
        self.s1 = settle(self.b1 * x - self.a1 * y + self.s2);
        self.s2 = settle(self.b2 * x - self.a2 * y);
        y
    }

    pub fn clear(&mut self) {
        (self.s1, self.s2) = (0.0, 0.0);
    }
}

/// Numbers next to zero are slow on some processors, and inaudible.
#[inline]
fn settle(x: f32) -> f32 {
    if x.abs() < 1e-20 {
        0.0
    } else {
        x
    }
}

/// Fourth-order Butterworth high-pass.
#[derive(Clone, Copy)]
pub struct Split([Biquad; 2]);

impl Split {
    pub fn new(rate: f32, freq: f32) -> Self {
        Self([
            Biquad::high_pass(rate, freq, 0.541_196_1),
            Biquad::high_pass(rate, freq, 1.306_563),
        ])
    }

    #[inline]
    pub fn run(&mut self, x: f32) -> f32 {
        let y = self.0[0].run(x);
        self.0[1].run(y)
    }

    pub fn clear(&mut self) {
        self.0.iter_mut().for_each(Biquad::clear);
    }
}

/// A delay line. Its memory is reserved once.
pub struct Line {
    buf: Vec<f32>,
    pos: usize,
}

impl Line {
    pub fn new(longest: usize) -> Self {
        Self {
            buf: vec![0.0; (longest + 4).next_power_of_two()],
            pos: 0,
        }
    }

    #[inline]
    pub fn write(&mut self, x: f32) {
        self.pos = (self.pos + 1) & (self.buf.len() - 1);
        self.buf[self.pos] = x;
    }

    /// What was written `delay` samples before the latest one.
    #[inline]
    pub fn read(&self, delay: usize) -> f32 {
        self.buf[self.pos.wrapping_sub(delay) & (self.buf.len() - 1)]
    }

    /// The same between two samples, by a cubic through the four around it. `delay` is at least 1.
    #[inline]
    pub fn read_between(&self, delay: f32) -> f32 {
        let whole = delay as usize;
        let t = delay - whole as f32;
        let (a, b) = (self.read(whole.saturating_sub(1)), self.read(whole));
        let (c, d) = (self.read(whole + 1), self.read(whole + 2));
        let c1 = 0.5 * (c - a);
        let c2 = a - 2.5 * b + 2.0 * c - 0.5 * d;
        let c3 = 0.5 * (d - a) + 1.5 * (b - c);
        ((c3 * t + c2) * t + c1) * t + b
    }

    pub fn clear(&mut self) {
        self.buf.fill(0.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn level(mut f: impl FnMut(f32) -> f32, freq: f32) -> f32 {
        let mut peak = 0.0f32;
        for i in 0..48_000 {
            let y = f(libm::sinf(2.0 * PI * freq * i as f32 / 48_000.0));
            if i > 24_000 {
                peak = peak.max(y.abs());
            }
        }
        20.0 * libm::log10f(peak)
    }

    #[test]
    fn the_split_keeps_highs_and_drops_lows() {
        let at = |freq| {
            let mut s = Split::new(48_000.0, 1500.0);
            level(|x| s.run(x), freq)
        };
        assert!(at(5000.0).abs() < 0.2);
        assert!((at(1500.0) + 3.0).abs() < 0.2);
        assert!(at(300.0) < -50.0);
    }

    #[test]
    fn an_all_pass_changes_no_level() {
        for freq in [500.0, 3000.0, 9000.0] {
            let mut a = Biquad::all_pass(48_000.0, 3000.0, 1.0);
            assert!(level(|x| a.run(x), freq).abs() < 0.1);
        }
    }

    #[test]
    fn a_line_gives_back_what_was_written() {
        let mut line = Line::new(100);
        (0..500).for_each(|i| line.write(i as f32));
        assert_eq!(line.read(0), 499.0);
        assert_eq!(line.read(100), 399.0);
        assert!((line.read_between(10.25) - 488.75).abs() < 1e-3);
    }
}

use alloc::vec::Vec;
use core::f32::consts::PI;

/// A Fourier transform of one size (a power of two), in place, with its tables made in advance.
pub struct Fft {
    turns: Vec<(f32, f32)>,
    swaps: Vec<(u32, u32)>,
}

impl Fft {
    pub fn new(size: usize) -> Self {
        let bits = size.trailing_zeros();
        let swaps = (0..size as u32)
            .map(|i| (i, i.reverse_bits() >> (32 - bits)))
            .filter(|(i, j)| i < j)
            .collect();
        let turn = |k: usize| -2.0 * PI * k as f32 / size as f32;
        let turns = (0..size / 2)
            .map(|k| (libm::cosf(turn(k)), libm::sinf(turn(k))))
            .collect();
        Self { turns, swaps }
    }

    /// Forward. With the two parts exchanged it is the way back, `size` times too large.
    pub fn run(&self, re: &mut [f32], im: &mut [f32]) {
        for &(i, j) in &self.swaps {
            re.swap(i as usize, j as usize);
            im.swap(i as usize, j as usize);
        }
        let size = re.len();
        let mut half = 1;
        while half < size {
            let stride = size / (2 * half);
            for start in (0..size).step_by(2 * half) {
                for k in 0..half {
                    let (cos, sin) = self.turns[k * stride];
                    let (a, b) = (start + k, start + k + half);
                    let (r, i) = (re[b] * cos - im[b] * sin, re[b] * sin + im[b] * cos);
                    (re[b], im[b]) = (re[a] - r, im[a] - i);
                    re[a] += r;
                    im[a] += i;
                }
            }
            half *= 2;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    #[test]
    fn a_tone_lands_in_its_bin_and_comes_back() {
        let size = 512;
        let fft = Fft::new(size);
        let tone: Vec<f32> = (0..size)
            .map(|i| libm::cosf(2.0 * PI * 20.0 * i as f32 / size as f32))
            .collect();
        let (mut re, mut im) = (tone.clone(), vec![0.0; size]);
        fft.run(&mut re, &mut im);
        for f in 0..size {
            let level = libm::hypotf(re[f], im[f]);
            let want = if f == 20 || f == size - 20 { 256.0 } else { 0.0 };
            assert!((level - want).abs() < 1e-2, "{f}: {level}");
        }
        fft.run(&mut im, &mut re);
        assert!(re
            .iter()
            .zip(&tone)
            .all(|(a, b)| (a / size as f32 - b).abs() < 1e-5));
    }
}

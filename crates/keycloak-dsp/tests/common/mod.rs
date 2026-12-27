#![allow(dead_code)] // Every test program uses another part of this.

use keycloak_dsp::{Engine, Params, SharedParams, TriggerBus};
use std::f32::consts::PI;

pub const RATE: u32 = 48_000;

/// A made-up keystroke: resonances (frequency, loudness) that die away within `fall` ms, after a sharp start.
pub fn key(peaks: &[(f32, f32)], fall: f32) -> Vec<f32> {
    (0..RATE as usize * 60 / 1000)
        .map(|i| {
            let t = i as f32 / RATE as f32;
            let rise = (t * 2000.0).min(1.0);
            let body: f32 = peaks.iter().map(|(f, g)| g * (2.0 * PI * f * t).sin()).sum();
            0.2 * rise * body * (-t * 1000.0 / fall).exp()
        })
        .collect()
}

pub fn add(signal: &mut [f32], at: usize, what: &[f32], gain: f32) {
    signal[at..]
        .iter_mut()
        .zip(what)
        .for_each(|(s, w)| *s += gain * w);
}

/// Runs a mono signal through in blocks of 480, with key presses reported by the hook at `presses` (samples).
pub fn run(engine: &mut Engine, p: Params, signal: &[f32], presses: &[usize]) -> Vec<f32> {
    let reports: Vec<_> = presses.iter().map(|at| (*at, true)).collect();
    run_reports(engine, p, signal, &reports)
}

/// The same with releases (`false`) too. The hook counts as running if it reports anything at all.
pub fn run_reports(engine: &mut Engine, p: Params, signal: &[f32], reports: &[(usize, bool)]) -> Vec<f32> {
    let (shared, bus) = (SharedParams::new(p), TriggerBus::new());
    let ns = |sample: usize| 1_000_000_000 + sample as u64 * 1_000_000_000 / u64::from(RATE);
    bus.set_alive(!reports.is_empty());
    let mut out = signal.to_vec();
    engine.process_block(&mut [&mut [][..]], &shared, &bus, ns(0));
    for (b, block) in out.chunks_mut(480).enumerate() {
        let from = b * 480;
        for (at, pressed) in reports.iter().filter(|(at, _)| (from..from + 480).contains(at)) {
            bus.push(ns(*at), *pressed);
        }
        engine.process_block(&mut [block], &shared, &bus, ns(from));
    }
    out
}

/// The level of one frequency (Goertzel).
fn tone_level(x: &[f32], freq: f32) -> f32 {
    let turn = 2.0 * (2.0 * PI * freq / RATE as f32).cos();
    let (mut a, mut b) = (0.0f32, 0.0f32);
    for s in x {
        (a, b) = (s + turn * a - b, a);
    }
    (a * a + b * b - turn * a * b).max(0.0)
}

/// Loudness per band of a sixth of an octave, from 200 Hz to 12 kHz.
pub fn spectrum(x: &[f32]) -> Vec<f32> {
    let band = |b: usize| {
        let freq = |part: usize| 200.0 * 2f32.powf((b as f32 + part as f32 / 3.0) / 6.0);
        (0..3).map(|part| tone_level(x, freq(part))).sum::<f32>().sqrt()
    };
    (0..36).map(band).collect()
}

/// How alike two spectra are: 1 is the same shape.
pub fn alike(a: &[f32], b: &[f32]) -> f32 {
    let dot = |a: &[f32], b: &[f32]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f32>();
    dot(a, b) / (dot(a, a) * dot(b, b)).sqrt()
}

pub fn snr_db(clean: &[f32], noisy: &[f32]) -> f32 {
    let signal: f32 = clean.iter().map(|x| x * x).sum();
    let noise: f32 = clean.iter().zip(noisy).map(|(a, b)| (a - b) * (a - b)).sum();
    10.0 * (signal / noise.max(1e-20)).log10()
}

/// By how many dB the bands of a voice are off on average, in the 60 ms after each of `presses`. Bands that are
/// 30 dB softer than the loudest one do not count: nobody hears them next to it.
pub fn colour_db(voice: &[f32], out: &[f32], presses: impl Iterator<Item = usize>) -> f32 {
    let (mut sum, mut count) = (0.0, 0.0);
    let level = |x: &[f32], g: usize| (x[3 * g..3 * g + 3].iter().map(|x| x * x).sum::<f32>() + 1e-6).sqrt();
    for part in presses.flat_map(|at| (0..4).map(move |k| at + 720 * k..at + 720 * (k + 1))) {
        let (a, b) = (spectrum(&voice[part.clone()]), spectrum(&out[part]));
        let loudest = a.iter().fold(0.0f32, |m, x| m.max(*x));
        // Half-octaves.
        for g in (0..12).filter(|g| loudest > 0.5 && level(&a, *g) > 0.03 * loudest) {
            sum += (20.0 * (level(&a, g) / level(&b, g)).log10()).abs();
            count += 1.0;
        }
    }
    sum / count
}

/// Vowel-like sound: harmonics of 120 Hz up to 1.5 kHz, louder and softer four times a second.
pub fn voice(len: usize) -> Vec<f32> {
    (0..len)
        .map(|i| {
            let t = i as f32 / RATE as f32;
            let tone: f32 = (3..=12)
                .map(|h| (2.0 * PI * 120.0 * h as f32 * t + h as f32).sin() / h as f32)
                .sum();
            0.15 * tone * (0.6 - 0.4 * (2.0 * PI * 4.0 * t).cos()) * (t * 20.0).min(1.0)
        })
        .collect()
}

/// Random numbers that are the same on every computer.
pub struct Dice(pub u64);

impl Dice {
    pub fn roll(&mut self, low: f32, high: f32) -> f32 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        low + (high - low) * ((self.0 >> 40) as f32 / 16_777_216.0)
    }
}

/// Two poles: rings at `freq`, `width` Hz wide.
#[derive(Default)]
struct Ring(f32, f32);

impl Ring {
    fn run(&mut self, x: f32, freq: f32, width: f32) -> f32 {
        let r = (-PI * width / RATE as f32).exp();
        let y = x * (1.0 - r) + 2.0 * r * (2.0 * PI * freq / RATE as f32).cos() * self.0 - r * r * self.1;
        (self.0, self.1) = (y, self.0);
        y
    }
}

/// Babble with all that makes speech hard: vowels that glide, a pitch that wanders, hisses, bursts and pauses.
pub fn speech(len: usize, seed: u64) -> Vec<f32> {
    let mut dice = Dice(seed);
    let (mut out, mut rings) = (Vec::with_capacity(len), <[Ring; 5]>::default());
    let (mut phase, mut pitch) = (0.0f32, 120.0f32);
    let mut formants = [500.0f32, 1500.0, 2500.0];
    let (mut tone, mut hiss) = (0.0f32, 0.0f32);
    while out.len() < len {
        let kind = dice.roll(0.0, 1.0);
        // Loudness of the tone and of the hiss, and how long: vowel, "s", "t", pause.
        let (to_tone, to_hiss, ms) = match kind {
            k if k < 0.55 => (1.0, 0.02, dice.roll(80.0, 220.0)),
            k if k < 0.75 => (0.0, 1.0, dice.roll(60.0, 130.0)),
            k if k < 0.85 => (0.0, 1.4, dice.roll(8.0, 25.0)),
            _ => (0.0, 0.0, dice.roll(40.0, 250.0)),
        };
        let goal = [
            dice.roll(280.0, 800.0),
            dice.roll(900.0, 2300.0),
            dice.roll(2300.0, 3200.0),
        ];
        let (goal_pitch, sharp) = (dice.roll(90.0, 220.0), if ms < 26.0 { 0.02 } else { 0.0015 });
        for _ in 0..(ms * RATE as f32 / 1000.0) as usize {
            tone += 0.0015 * (to_tone - tone);
            hiss += sharp * (to_hiss - hiss);
            pitch += 0.0003 * (goal_pitch - pitch);
            formants
                .iter_mut()
                .zip(goal)
                .for_each(|(f, g)| *f += 0.0004 * (g - *f));
            phase += pitch / RATE as f32;
            let pulse = if phase >= 1.0 { 1.0 } else { 0.0 };
            phase -= pulse;
            let noise = dice.roll(-1.0, 1.0);
            let glottis = tone * (30.0 * pulse + 0.05 * noise);
            let mut y = 0.0;
            for (k, gain) in [1.0, 0.6, 0.35].into_iter().enumerate() {
                y += gain * rings[k].run(glottis, formants[k], 80.0 + 40.0 * k as f32);
            }
            y += rings[3].run(hiss * noise, 5200.0, 1800.0) + rings[4].run(hiss * noise, 7800.0, 2500.0);
            out.push(y);
        }
    }
    out.truncate(len);
    let power = (out.iter().map(|x| x * x).sum::<f32>() / len as f32).sqrt();
    // The usual level of a voice in a stream: -23 dBFS on average.
    out.iter_mut()
        .for_each(|x| *x = (*x * 0.07 / power).clamp(-0.9, 0.9));
    out
}

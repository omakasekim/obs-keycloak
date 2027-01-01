//! RECONSTRUCTION, NOT THE ORIGINAL.
//!
//! The fork's `hybrid_gate.rs` was never available (it was inside a zip that is gone). This module is the
//! drafts' `HybridChannelProcessor` (transcript lines 3480-3659, copied as it is) with the three changes
//! that the fork's report (transcript lines 8015-8026) and the specification (lines 155-158) name:
//!
//! 1. the dry `voice_presence` mix is held back during a detected transient and comes back smoothly after it,
//! 2. at every transient onset a second-order notch is retuned to a random centre (1,100-4,900 Hz) and
//!    Q (0.7-2.1),
//! 3. a short decaying broadband + tone burst, the same for every key, is mixed in, scaled by the preset's
//!    `decorrelation`.
//!
//! Everything that the two texts do not give is a choice made here, not a fact about the fork: the
//! `decorrelation` value of each preset, the length of the tail, the length, level and tone of the burst,
//! how an onset is told from a transient that goes on, where in the chain the notch sits, and the random
//! generator.

use keycloak_dsp::{ProtectionPreset, StemBlend, RNNOISE_FRAME_SIZE};
use nnnoiseless::DenoiseState;

const PCM16_SCALE: f32 = 32_768.0;
const INV_PCM16_SCALE: f32 = 1.0 / 32_768.0;
const SILENCE_THRESHOLD_RMS: f32 = 0.000_562_3;
const SILENCE_HOLD_SAMPLES_48K: u32 = 9_600;

pub const NOTCH_MIN_HZ: f32 = 1_100.0;
pub const NOTCH_MAX_HZ: f32 = 4_900.0;
pub const NOTCH_MIN_Q: f32 = 0.7;
pub const NOTCH_MAX_Q: f32 = 2.1;

// Choices of this reconstruction.
const TAIL_SECONDS: f32 = 0.030;
const ONSET_REARM_SECONDS: f32 = 0.005;
const BURST_DECAY_SECONDS: f32 = 0.006;
const BURST_PEAK: f32 = 0.03;
const BURST_TONE_HZ: f32 = 2_600.0;
const BURST_NOISE_SHARE: f32 = 0.7;
const BURST_FLOOR: f32 = 1.0e-5;

#[derive(Debug, Clone, Copy)]
pub struct ForkBlend {
    pub stem: StemBlend,
    pub decorrelation: f32,
}

impl ForkBlend {
    pub fn from_preset_and_sensitivity(preset: ProtectionPreset, sensitivity: f32) -> Self {
        let decorrelation = match preset {
            ProtectionPreset::Light => 0.25,
            ProtectionPreset::Balanced => 0.60,
            ProtectionPreset::MaximumPrivacy => 0.90,
            ProtectionPreset::Custom => sensitivity.clamp(0.0, 1.0),
        };
        Self {
            stem: StemBlend::from_preset_and_sensitivity(preset, sensitivity),
            decorrelation,
        }
    }
}

/// xorshift64*, seeded through one round of splitmix64 so that every seed (0 too) gives a live state.
#[derive(Debug, Clone)]
pub struct SmallRng(u64);

impl SmallRng {
    pub fn new(seed: u64) -> Self {
        let mut z = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^= z >> 31;
        Self(if z == 0 { 0x9E37_79B9_7F4A_7C15 } else { z })
    }

    #[inline]
    fn next_u32(&mut self) -> u32 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        (self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 32) as u32
    }

    /// Uniform in [0, 1).
    #[inline]
    pub fn unit(&mut self) -> f32 {
        (self.next_u32() >> 8) as f32 * (1.0 / 16_777_216.0)
    }

    /// Uniform in [-1, 1).
    #[inline]
    pub fn bipolar(&mut self) -> f32 {
        self.unit() * 2.0 - 1.0
    }
}

#[derive(Debug, Clone, Copy)]
struct NotchBiquad {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    z1: f32,
    z2: f32,
}

impl NotchBiquad {
    fn pass_through() -> Self {
        Self {
            b0: 1.0,
            b1: 0.0,
            b2: 0.0,
            a1: 0.0,
            a2: 0.0,
            z1: 0.0,
            z2: 0.0,
        }
    }

    fn retune(&mut self, sample_rate: f32, centre_hz: f32, q: f32) {
        let centre = centre_hz.min(sample_rate * 0.45);
        let w0 = core::f32::consts::TAU * centre / sample_rate;
        let (sin_w0, cos_w0) = w0.sin_cos();
        let alpha = sin_w0 / (2.0 * q);
        let inv_a0 = 1.0 / (1.0 + alpha);
        self.b0 = inv_a0;
        self.b1 = -2.0 * cos_w0 * inv_a0;
        self.b2 = inv_a0;
        self.a1 = -2.0 * cos_w0 * inv_a0;
        self.a2 = (1.0 - alpha) * inv_a0;
    }

    #[inline]
    fn process(&mut self, x: f32) -> f32 {
        let y = self.b0 * x + self.z1;
        self.z1 = self.b1 * x - self.a1 * y + self.z2;
        self.z2 = self.b2 * x - self.a2 * y;
        y
    }
}

pub struct ForkChannelProcessor {
    denoiser: Box<DenoiseState<'static>>,
    in_ring: [f32; RNNOISE_FRAME_SIZE],
    out_ring: [f32; RNNOISE_FRAME_SIZE],
    ring_pos: usize,
    silence_run: u32,
    fast_env: f32,
    slow_env: f32,
    last_vad: f32,
    attack_coeff: f32,
    release_coeff: f32,
    slow_coeff: f32,

    sample_rate: f32,
    rng: SmallRng,
    notch: NotchBiquad,
    transient_env: f32,
    tail_coeff: f32,
    quiet_run: u32,
    rearm_samples: u32,
    burst_env: f32,
    burst_coeff: f32,
    burst_phase: f32,
    burst_phase_step: f32,
    onsets: u64,
    last_notch: (f32, f32),
}

impl ForkChannelProcessor {
    pub fn new(sample_rate: u32, seed: u64) -> Self {
        let mut p = Self {
            denoiser: DenoiseState::new(),
            in_ring: [0.0; RNNOISE_FRAME_SIZE],
            out_ring: [0.0; RNNOISE_FRAME_SIZE],
            ring_pos: 0,
            silence_run: SILENCE_HOLD_SAMPLES_48K,
            fast_env: 0.0,
            slow_env: 0.0,
            last_vad: 0.0,
            attack_coeff: 0.0,
            release_coeff: 0.0,
            slow_coeff: 0.0,

            sample_rate: 48_000.0,
            rng: SmallRng::new(seed),
            notch: NotchBiquad::pass_through(),
            transient_env: 0.0,
            tail_coeff: 0.0,
            quiet_run: u32::MAX,
            rearm_samples: 0,
            burst_env: 0.0,
            burst_coeff: 0.0,
            burst_phase: 0.0,
            burst_phase_step: 0.0,
            onsets: 0,
            last_notch: (0.0, 0.0),
        };
        p.set_sample_rate(sample_rate);
        p
    }

    pub fn set_sample_rate(&mut self, sample_rate: u32) {
        let sr = (sample_rate.max(8_000)) as f32;
        self.attack_coeff = (-1.0 / (sr * 0.0004)).exp();
        self.release_coeff = (-1.0 / (sr * 0.025)).exp();
        self.slow_coeff = (-1.0 / (sr * 0.040)).exp();

        self.sample_rate = sr;
        self.tail_coeff = (-1.0 / (sr * TAIL_SECONDS)).exp();
        self.rearm_samples = (sr * ONSET_REARM_SECONDS) as u32;
        self.burst_coeff = (-1.0 / (sr * BURST_DECAY_SECONDS)).exp();
        self.burst_phase_step = core::f32::consts::TAU * BURST_TONE_HZ.min(sr * 0.45) / sr;
    }

    pub fn last_vad_prob(&self) -> f32 {
        self.last_vad
    }

    /// Number of transient onsets seen so far.
    pub fn onsets(&self) -> u64 {
        self.onsets
    }

    /// Centre (Hz) and Q of the notch chosen at the last onset; (0, 0) before the first one.
    pub fn last_notch(&self) -> (f32, f32) {
        self.last_notch
    }

    pub fn process_in_place(&mut self, buf: &mut [f32], sample_rate: u32, blend: ForkBlend) {
        let stem = blend.stem;
        let use_neural = stem.enable_neural && sample_rate == 48_000;

        for sample in buf.iter_mut() {
            let dry = *sample;
            let abs_s = dry.abs();

            let coeff = if abs_s > self.fast_env {
                self.attack_coeff
            } else {
                self.release_coeff
            };
            self.fast_env = coeff * self.fast_env + (1.0 - coeff) * abs_s;
            self.slow_env = self.slow_coeff * self.slow_env + (1.0 - self.slow_coeff) * abs_s;

            let crest_ratio = self.fast_env / (self.slow_env + 1e-6);
            let is_transient = crest_ratio > 3.2 && self.fast_env > 0.015;

            if is_transient {
                if self.quiet_run >= self.rearm_samples {
                    // Change 2: a new random notch for every onset.
                    let centre = NOTCH_MIN_HZ + (NOTCH_MAX_HZ - NOTCH_MIN_HZ) * self.rng.unit();
                    let q = NOTCH_MIN_Q + (NOTCH_MAX_Q - NOTCH_MIN_Q) * self.rng.unit();
                    self.notch.retune(self.sample_rate, centre, q);
                    self.last_notch = (centre, q);
                    // Change 3: start the burst.
                    self.burst_env = 1.0;
                    self.burst_phase = 0.0;
                    self.onsets += 1;
                }
                self.quiet_run = 0;
                self.transient_env = 1.0;
            } else {
                self.quiet_run = self.quiet_run.saturating_add(1);
                self.transient_env *= self.tail_coeff;
            }

            let neural_out = if use_neural {
                if abs_s < SILENCE_THRESHOLD_RMS {
                    self.silence_run = self.silence_run.saturating_add(1);
                } else {
                    self.silence_run = 0;
                }

                let idx = self.ring_pos;
                let out_sample = self.out_ring[idx];
                self.in_ring[idx] = dry * PCM16_SCALE;
                self.ring_pos += 1;

                if self.ring_pos == RNNOISE_FRAME_SIZE {
                    self.ring_pos = 0;
                    if self.silence_run >= SILENCE_HOLD_SAMPLES_48K {
                        self.out_ring.fill(0.0);
                        self.last_vad = 0.0;
                    } else {
                        let mut frame_out = [0.0f32; RNNOISE_FRAME_SIZE];
                        self.last_vad = self.denoiser.process_frame(&mut frame_out, &self.in_ring);
                        for (dst, src) in self.out_ring.iter_mut().zip(frame_out.iter()) {
                            *dst = *src * INV_PCM16_SCALE;
                        }
                    }
                }
                dry * (1.0 - stem.ambience_reduction) + out_sample * stem.ambience_reduction
            } else {
                dry
            };

            let mut processed = neural_out;
            if is_transient {
                let speech_guard = if use_neural {
                    (1.0 - self.last_vad * 0.65).clamp(0.25, 1.0)
                } else {
                    1.0
                };
                let cut = stem.click_suppression * speech_guard;
                processed *= 1.0 - cut.clamp(0.0, 0.96);
            }

            // Change 2: the notch, faded in and out with the transient.
            let notched = self.notch.process(processed);
            processed += self.transient_env * (notched - processed);

            // Change 3: the burst. Nothing in it comes from the signal.
            if self.burst_env > BURST_FLOOR {
                let noise = self.rng.bipolar();
                let tone = self.burst_phase.sin();
                self.burst_phase += self.burst_phase_step;
                if self.burst_phase > core::f32::consts::TAU {
                    self.burst_phase -= core::f32::consts::TAU;
                }
                let shape = BURST_NOISE_SHARE * noise + (1.0 - BURST_NOISE_SHARE) * tone;
                processed += blend.decorrelation * BURST_PEAK * self.burst_env * shape;
                self.burst_env *= self.burst_coeff;
            }

            // Change 1: no dry signal during the transient; it comes back along the tail.
            let dry_gain = 1.0 - self.transient_env;
            let out = processed * (1.0 - stem.voice_presence) + dry * stem.voice_presence * dry_gain;
            *sample = out.clamp(-1.0, 1.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use keycloak_dsp::HybridChannelProcessor;

    fn click_block(len: usize, at: usize) -> Vec<f32> {
        let mut block = vec![0.001f32; len];
        block[at] = 0.85;
        block[at + 1] = -0.80;
        block
    }

    #[test]
    fn without_transients_the_fork_equals_the_draft() {
        // Nothing here reaches the detector's floor of 0.015, so none of the three changes may act and the
        // copied part must give the draft's output bit for bit, with and without the neural path.
        for (sr, preset) in [
            (48_000u32, ProtectionPreset::Balanced),
            (48_000, ProtectionPreset::MaximumPrivacy),
            (44_100, ProtectionPreset::Light),
        ] {
            let input: Vec<f32> = (0..sr as usize)
                .map(|i| {
                    let t = i as f32 / sr as f32;
                    let swell = 0.5 - 0.5 * (core::f32::consts::TAU * 2.0 * t).cos();
                    0.012 * swell * (core::f32::consts::TAU * 180.0 * t).sin()
                        + 0.002 * (core::f32::consts::TAU * 1_900.0 * t).sin()
                })
                .collect();
            let mut draft_out = input.clone();
            HybridChannelProcessor::new(sr).process_in_place(
                &mut draft_out,
                sr,
                StemBlend::from_preset_and_sensitivity(preset, 0.7),
            );
            let mut fork = ForkChannelProcessor::new(sr, 1);
            let mut fork_out = input.clone();
            fork.process_in_place(
                &mut fork_out,
                sr,
                ForkBlend::from_preset_and_sensitivity(preset, 0.7),
            );
            assert_eq!(fork.onsets(), 0);
            assert!(draft_out.iter().any(|&v| v != 0.0));
            assert_eq!(fork_out, draft_out, "{preset:?} at {sr} Hz");
        }
    }

    #[test]
    fn rng_is_deterministic_and_in_range() {
        let mut a = SmallRng::new(7);
        let mut b = SmallRng::new(7);
        let mut c = SmallRng::new(8);
        let mut differs = false;
        for _ in 0..10_000 {
            let x = a.unit();
            assert_eq!(x, b.unit());
            assert!((0.0..1.0).contains(&x));
            differs |= x != c.unit();
        }
        assert!(differs);
        let mut z = SmallRng::new(0);
        assert!((0..16).any(|_| z.unit() != 0.0));
    }

    #[test]
    fn notch_is_deep_at_its_centre_and_flat_far_away() {
        let sr = 48_000.0f32;
        let gain_at = |hz: f32| {
            let mut n = NotchBiquad::pass_through();
            n.retune(sr, 2_000.0, 1.4);
            let mut peak = 0.0f32;
            for i in 0..48_000 {
                let y = n.process((core::f32::consts::TAU * hz * i as f32 / sr).sin());
                if i > 24_000 {
                    peak = peak.max(y.abs());
                }
            }
            peak
        };
        assert!(gain_at(2_000.0) < 0.01);
        assert!(gain_at(100.0) > 0.97);
        assert!(gain_at(15_000.0) > 0.97);
    }

    #[test]
    fn every_onset_draws_a_notch_inside_the_stated_ranges() {
        let mut p = ForkChannelProcessor::new(44_100, 3);
        let blend = ForkBlend::from_preset_and_sensitivity(ProtectionPreset::Balanced, 0.7);
        let mut seen = Vec::new();
        for _ in 0..50 {
            let mut block = click_block(8_820, 4_000);
            p.process_in_place(&mut block, 44_100, blend);
            seen.push(p.last_notch());
        }
        assert_eq!(p.onsets(), 50);
        for &(hz, q) in &seen {
            assert!((NOTCH_MIN_HZ..=NOTCH_MAX_HZ).contains(&hz));
            assert!((NOTCH_MIN_Q..=NOTCH_MAX_Q).contains(&q));
        }
        seen.dedup();
        assert!(seen.len() > 40);
    }

    #[test]
    fn dry_mix_is_held_back_on_the_click_and_back_after_the_tail() {
        // Light at 44.1 kHz has no neural path, so the draft's output on the click sample is
        // dry * ((1 - cut) * (1 - presence) + presence); the fork's has no second part: it is at most the
        // first part (the notch can only lower it on its first sample) plus the burst.
        let sr = 44_100;
        let stem = StemBlend::from_preset_and_sensitivity(ProtectionPreset::Light, 0.7);
        let blend = ForkBlend::from_preset_and_sensitivity(ProtectionPreset::Light, 0.7);
        let at = 4_000;

        let mut draft_out = click_block(22_050, at);
        HybridChannelProcessor::new(sr).process_in_place(&mut draft_out, sr, stem);
        let mut fork_out = click_block(22_050, at);
        ForkChannelProcessor::new(sr, 1).process_in_place(&mut fork_out, sr, blend);

        let cut = stem.click_suppression;
        let expected_draft = 0.85 * ((1.0 - cut) * (1.0 - stem.voice_presence) + stem.voice_presence);
        assert!((draft_out[at] - expected_draft).abs() < 1e-4);
        let without_dry = 0.85 * (1.0 - cut) * (1.0 - stem.voice_presence);
        let burst_bound = blend.decorrelation * BURST_PEAK;
        assert!(fork_out[at].abs() <= without_dry + burst_bound + 1e-4);
        assert!(expected_draft - without_dry > 2.0 * burst_bound);

        // Ten tail lengths later the steady input passes as in the draft.
        let late = at + (sr as f32 * TAIL_SECONDS * 10.0) as usize;
        assert!((fork_out[late] - draft_out[late]).abs() < 1e-5);
    }

    #[test]
    fn burst_does_not_depend_on_the_click_and_scales_with_decorrelation() {
        let sr = 44_100;
        let at = 4_000;
        let run = |level: f32, decorrelation: f32| {
            let mut block = vec![0.0f32; 12_000];
            block[at] = level;
            let mut blend = ForkBlend::from_preset_and_sensitivity(ProtectionPreset::MaximumPrivacy, 1.0);
            blend.stem.click_suppression = 1.0;
            blend.stem.voice_presence = 0.0;
            blend.decorrelation = decorrelation;
            ForkChannelProcessor::new(sr, 5).process_in_place(&mut block, sr, blend);
            block
        };
        // The input is silent after the lone sample, so once the notch has rung out (well before 400
        // samples) only the burst is left.
        let loud = run(0.9, 1.0);
        let soft = run(0.45, 1.0);
        let half = run(0.9, 0.5);
        let none = run(0.9, 0.0);
        let tail = at + 400..at + 1_200;
        let energy = |x: &[f32]| x[tail.clone()].iter().map(|v| v * v).sum::<f32>();
        assert!(energy(&loud) > 0.0);
        for i in tail.clone() {
            assert!(
                (loud[i] - soft[i]).abs() < 1e-6,
                "burst changed with the click level at {i}"
            );
            assert!((half[i] - 0.5 * loud[i]).abs() < 1e-6);
            assert!(none[i].abs() < 1e-6);
            assert!(loud[i].abs() <= BURST_PEAK + 1e-6);
        }
    }

    #[test]
    fn same_seed_same_output_other_seed_other_output() {
        let blend = ForkBlend::from_preset_and_sensitivity(ProtectionPreset::Balanced, 0.7);
        let run = |seed: u64| {
            let mut block = click_block(9_600, 2_000);
            ForkChannelProcessor::new(48_000, seed).process_in_place(&mut block, 48_000, blend);
            block
        };
        assert_eq!(run(1), run(1));
        assert_ne!(run(1), run(2));
    }

    #[test]
    fn silence_stays_silent_and_skips_the_network() {
        let mut p = ForkChannelProcessor::new(48_000, 1);
        let blend = ForkBlend::from_preset_and_sensitivity(ProtectionPreset::Balanced, 0.7);
        let mut block = [0.0f32; 960];
        p.process_in_place(&mut block, 48_000, blend);
        assert!(block.iter().all(|&s| s == 0.0));
        assert_eq!(p.last_vad_prob(), 0.0);
        assert_eq!(p.onsets(), 0);
    }
}

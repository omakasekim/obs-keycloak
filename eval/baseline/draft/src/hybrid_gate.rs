use nnnoiseless::DenoiseState;

pub const RNNOISE_FRAME_SIZE: usize = DenoiseState::FRAME_SIZE; // 480 samples (10 ms @ 48 kHz)
const PCM16_SCALE: f32 = 32_768.0;
const INV_PCM16_SCALE: f32 = 1.0 / 32_768.0;
const SILENCE_THRESHOLD_RMS: f32 = 0.000_562_3; // ~ -65 dBFS
const SILENCE_HOLD_SAMPLES_48K: u32 = 9_600; // 200 ms @ 48 kHz

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProtectionPreset {
    Light,
    Balanced,
    MaximumPrivacy,
    Custom,
}

/// Supertone Clear-inspired 3-dial DSP blend collapsed behind 1 user slider.
#[derive(Debug, Clone, Copy)]
pub struct StemBlend {
    /// 0.0..=1.0 dry-vs-denoised mix for steady background noise.
    pub ambience_reduction: f32,
    /// 0.0..=1.0 transient attenuation depth for mechanical key clicks.
    pub click_suppression: f32,
    /// 0.0..=1.0 dry vocal presence kept on top of processed output.
    pub voice_presence: f32,
    /// Enables Tier 2 pure-Rust RNNoise neural frame pass (48 kHz only).
    pub enable_neural: bool,
}

impl StemBlend {
    pub fn from_preset_and_sensitivity(preset: ProtectionPreset, sensitivity: f32) -> Self {
        let s = sensitivity.clamp(0.0, 1.0);
        match preset {
            ProtectionPreset::Light => Self {
                ambience_reduction: 0.30 + 0.20 * s,
                click_suppression: 0.35 + 0.25 * s,
                voice_presence: 0.35,
                enable_neural: false,
            },
            ProtectionPreset::Balanced => Self {
                ambience_reduction: 0.65 + 0.25 * s,
                click_suppression: 0.60 + 0.30 * s,
                voice_presence: 0.15,
                enable_neural: true,
            },
            ProtectionPreset::MaximumPrivacy => Self {
                ambience_reduction: 0.90 + 0.10 * s,
                click_suppression: 0.85 + 0.15 * s,
                voice_presence: 0.05,
                enable_neural: true,
            },
            ProtectionPreset::Custom => Self {
                ambience_reduction: s,
                click_suppression: s,
                voice_presence: (1.0 - s) * 0.40,
                enable_neural: s > 0.20,
            },
        }
    }
}

/// Pre-allocated, lock-free hybrid processor for one mono channel.
/// Performs zero heap allocations after `new()`.
pub struct HybridChannelProcessor {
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
}

impl HybridChannelProcessor {
    pub fn new(sample_rate: u32) -> Self {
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
        };
        p.set_sample_rate(sample_rate);
        p
    }

    #[inline]
    pub fn set_sample_rate(&mut self, sample_rate: u32) {
        let sr = (sample_rate.max(8_000)) as f32;
        // ~0.4 ms fast envelope catches sharp switch clicks; ~40 ms tracks voice floor.
        self.attack_coeff = (-1.0 / (sr * 0.0004)).exp();
        self.release_coeff = (-1.0 / (sr * 0.025)).exp();
        self.slow_coeff = (-1.0 / (sr * 0.040)).exp();
    }

    #[inline]
    pub fn last_vad_prob(&self) -> f32 {
        self.last_vad
    }

    /// Processes a single channel buffer in-place without allocating.
    /// Runs `nnnoiseless` natively at 48 kHz; falls back cleanly to Tier 1 DSP on other rates.
    #[inline]
    pub fn process_in_place(&mut self, buf: &mut [f32], sample_rate: u32, blend: StemBlend) {
        let use_neural = blend.enable_neural && sample_rate == 48_000;

        for sample in buf.iter_mut() {
            let dry = *sample;
            let abs_s = dry.abs();

            // Tier 1: Dual-envelope transient detector (low CPU across all sample rates).
            let coeff = if abs_s > self.fast_env {
                self.attack_coeff
            } else {
                self.release_coeff
            };
            self.fast_env = coeff * self.fast_env + (1.0 - coeff) * abs_s;
            self.slow_env = self.slow_coeff * self.slow_env + (1.0 - self.slow_coeff) * abs_s;

            let crest_ratio = self.fast_env / (self.slow_env + 1e-6);
            let is_transient = crest_ratio > 3.2 && self.fast_env > 0.015;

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
                        // Sustained digital silence: skip RNN inference to save CPU.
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
                dry * (1.0 - blend.ambience_reduction) + out_sample * blend.ambience_reduction
            } else {
                dry
            };

            // Attenuate sharp impulsive transients primarily when VAD confidence is low.
            let mut processed = neural_out;
            if is_transient {
                let speech_guard = if use_neural {
                    (1.0 - self.last_vad * 0.65).clamp(0.25, 1.0)
                } else {
                    1.0
                };
                let cut = blend.click_suppression * speech_guard;
                processed *= 1.0 - cut.clamp(0.0, 0.96);
            }

            let out = processed * (1.0 - blend.voice_presence) + dry * blend.voice_presence;
            *sample = out.clamp(-1.0, 1.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn silence_bypass_produces_zero_and_skips_rnn() {
        let mut proc = HybridChannelProcessor::new(48_000);
        let blend = StemBlend::from_preset_and_sensitivity(ProtectionPreset::Balanced, 0.7);
        let mut block = [0.0f32; 960];
        proc.process_in_place(&mut block, 48_000, blend);
        assert!(block.iter().all(|&s| s == 0.0));
        assert_eq!(proc.last_vad_prob(), 0.0);
    }

    #[test]
    fn transient_click_is_attenuated_at_44k1_and_48k() {
        for sr in [44_100u32, 48_000u32] {
            let mut proc = HybridChannelProcessor::new(sr);
            let blend = StemBlend::from_preset_and_sensitivity(ProtectionPreset::MaximumPrivacy, 1.0);
            let mut block = vec![0.001f32; 1_024];
            block[512] = 0.85;
            block[513] = -0.80;
            proc.process_in_place(&mut block, sr, blend);
            assert!(block[512].abs() < 0.85, "expected click attenuation at {sr} Hz");
        }
    }
}

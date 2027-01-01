use crate::fork_gate::{ForkBlend, ForkChannelProcessor};
use keycloak_dsp::{
    DecoyPool, GainRamp, HybridChannelProcessor, ProtectionPreset, StemBlend, RNNOISE_FRAME_SIZE,
};
use nnnoiseless::DenoiseState;

/// "Keyboard Sensitivity" default of the specification (section 4, phase 5).
pub const DEFAULT_SENSITIVITY: f32 = 0.70;
pub const RNNOISE_SAMPLE_RATE: u32 = 48_000;
/// Delay of `DenoiseState::process_frame` itself when frames are fed without any buffering: its
/// overlap-add puts every input frame out one frame later. Checked by `tests::rnnoise_delay_is_one_frame`.
pub const RNNOISE_LATENCY: usize = RNNOISE_FRAME_SIZE;
/// Delay of the denoised part in the drafts' processor when its neural path runs: one frame in its own
/// ring buffer plus the one inside RNNoise. The dry part of its mix is not delayed at all.
pub const HYBRID_NEURAL_LATENCY: usize = 2 * RNNOISE_FRAME_SIZE;
const BLOCK: usize = 480;
const PCM16_SCALE: f32 = 32_768.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Processor {
    Rnnoise,
    Draft(ProtectionPreset),
    Fork(ProtectionPreset),
    DraftHardMute,
    DraftDecoy,
}

pub const PROCESSOR_NAMES: [&str; 9] = [
    "rnnoise",
    "draft-light",
    "draft-balanced",
    "draft-max",
    "fork-light",
    "fork-balanced",
    "fork-max",
    "draft-hardmute",
    "draft-decoy",
];

impl Processor {
    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "rnnoise" => Self::Rnnoise,
            "draft-light" => Self::Draft(ProtectionPreset::Light),
            "draft-balanced" => Self::Draft(ProtectionPreset::Balanced),
            "draft-max" => Self::Draft(ProtectionPreset::MaximumPrivacy),
            "fork-light" => Self::Fork(ProtectionPreset::Light),
            "fork-balanced" => Self::Fork(ProtectionPreset::Balanced),
            "fork-max" => Self::Fork(ProtectionPreset::MaximumPrivacy),
            "draft-hardmute" => Self::DraftHardMute,
            "draft-decoy" => Self::DraftDecoy,
            _ => return None,
        })
    }

    pub fn check_sample_rate(self, sample_rate: u32) -> Result<(), String> {
        if self == Self::Rnnoise && sample_rate != RNNOISE_SAMPLE_RATE {
            return Err(format!(
                "processor rnnoise works at {RNNOISE_SAMPLE_RATE} Hz only, the input has {sample_rate} Hz"
            ));
        }
        if sample_rate == 0 {
            return Err("the input has a sample rate of 0 Hz".into());
        }
        Ok(())
    }

    /// Whether the neural path of the drafts' processor runs for this processor at this rate.
    pub fn neural_path_runs(self, sample_rate: u32) -> bool {
        match self {
            Self::Draft(preset) | Self::Fork(preset) => {
                StemBlend::from_preset_and_sensitivity(preset, DEFAULT_SENSITIVITY).enable_neural
                    && sample_rate == RNNOISE_SAMPLE_RATE
            }
            _ => false,
        }
    }

    /// The delay that `run_channel` takes out again.
    pub fn latency_samples(self, sample_rate: u32) -> usize {
        match self {
            Self::Rnnoise => RNNOISE_LATENCY,
            Self::Draft(_) | Self::Fork(_) if self.neural_path_runs(sample_rate) => HYBRID_NEURAL_LATENCY,
            _ => 0,
        }
    }

    pub fn uses_seed(self) -> bool {
        matches!(self, Self::Fork(_))
    }

    /// Runs the processor over `buf` as a stream, with no compensation of its delay.
    pub fn run_raw(self, buf: &mut [f32], sample_rate: u32, seed: u64) {
        match self {
            Self::Rnnoise => {
                let mut state = DenoiseState::new();
                let mut frame_in = [0.0f32; RNNOISE_FRAME_SIZE];
                let mut frame_out = [0.0f32; RNNOISE_FRAME_SIZE];
                for chunk in buf.chunks_mut(RNNOISE_FRAME_SIZE) {
                    frame_in.fill(0.0);
                    for (dst, src) in frame_in.iter_mut().zip(chunk.iter()) {
                        *dst = *src * PCM16_SCALE;
                    }
                    state.process_frame(&mut frame_out, &frame_in);
                    for (dst, src) in chunk.iter_mut().zip(frame_out.iter()) {
                        *dst = *src / PCM16_SCALE;
                    }
                }
            }
            Self::Draft(preset) => {
                let blend = StemBlend::from_preset_and_sensitivity(preset, DEFAULT_SENSITIVITY);
                let mut processor = HybridChannelProcessor::new(sample_rate);
                for chunk in buf.chunks_mut(BLOCK) {
                    processor.process_in_place(chunk, sample_rate, blend);
                }
            }
            Self::Fork(preset) => {
                let blend = ForkBlend::from_preset_and_sensitivity(preset, DEFAULT_SENSITIVITY);
                let mut processor = ForkChannelProcessor::new(sample_rate, seed);
                for chunk in buf.chunks_mut(BLOCK) {
                    processor.process_in_place(chunk, sample_rate, blend);
                }
            }
            Self::DraftHardMute => {
                let mut ramp = GainRamp::new(sample_rate);
                ramp.set_muted(true);
                for sample in buf.iter_mut() {
                    *sample *= ramp.next_gain();
                }
            }
            Self::DraftDecoy => {
                let mut ramp = GainRamp::new(sample_rate);
                let mut decoy = DecoyPool::new(sample_rate);
                ramp.set_muted(true);
                for sample in buf.iter_mut() {
                    *sample = *sample * ramp.next_gain() + decoy.next_sample(sample_rate);
                }
            }
        }
    }

    /// Output of the same length as `input` and aligned with it: zeros are fed after the end and the
    /// delay is dropped at the start.
    pub fn run_channel(self, input: &[f32], sample_rate: u32, seed: u64) -> Vec<f32> {
        let latency = self.latency_samples(sample_rate);
        let mut buf = Vec::with_capacity(input.len() + latency);
        buf.extend_from_slice(input);
        buf.resize(input.len() + latency, 0.0);
        self.run_raw(&mut buf, sample_rate, seed);
        buf.drain(..latency);
        buf
    }
}

/// One seed for each channel, so that the channels of one file do not get the same random choices.
pub fn channel_seed(seed: u64, channel: usize) -> u64 {
    seed.wrapping_add((channel as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [Processor; 9] = [
        Processor::Rnnoise,
        Processor::Draft(ProtectionPreset::Light),
        Processor::Draft(ProtectionPreset::Balanced),
        Processor::Draft(ProtectionPreset::MaximumPrivacy),
        Processor::Fork(ProtectionPreset::Light),
        Processor::Fork(ProtectionPreset::Balanced),
        Processor::Fork(ProtectionPreset::MaximumPrivacy),
        Processor::DraftHardMute,
        Processor::DraftDecoy,
    ];

    /// Vowel-like test signal: a pulse train near 140 Hz (every period a little different, so that the
    /// signal fits itself at lag 0 only) through two resonances, with syllable-like swells.
    pub(crate) fn voiced(sample_rate: u32, len: usize) -> Vec<f32> {
        let sr = sample_rate as f32;
        let base_period = (sr / 140.0) as usize;
        let mut lcg = 0x1234_5678u32;
        let mut next_pulse = 0usize;
        let mut out = vec![0.0f32; len];
        let mut state = [[0.0f32; 2]; 2];
        let formants = [(700.0f32, 0.995f32), (1_200.0f32, 0.993f32)];
        for (i, slot) in out.iter_mut().enumerate() {
            let t = i as f32 / sr;
            let swell = 0.5 - 0.5 * (core::f32::consts::TAU * 3.1 * t).cos();
            let pulse = if i == next_pulse {
                lcg = lcg.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let jitter = (lcg >> 16) as usize % (base_period / 4);
                next_pulse += base_period - base_period / 8 + jitter;
                swell
            } else {
                0.0
            };
            let mut sum = 0.0;
            for (k, &(hz, r)) in formants.iter().enumerate() {
                let a1 = 2.0 * r * (core::f32::consts::TAU * hz / sr).cos();
                let y = pulse + a1 * state[k][0] - r * r * state[k][1];
                state[k][1] = state[k][0];
                state[k][0] = y;
                sum += y;
            }
            *slot = sum * 0.02;
        }
        out
    }

    /// Lag (in samples, within `-max..=max`) at which `out` fits `input` best.
    pub(crate) fn best_lag(input: &[f32], out: &[f32], max: isize) -> isize {
        let mut best = (f64::MIN, 0);
        for lag in -max..=max {
            let mut sum = 0.0f64;
            for (i, &x) in input.iter().enumerate() {
                let j = i as isize + lag;
                if j >= 0 && (j as usize) < out.len() {
                    sum += x as f64 * out[j as usize] as f64;
                }
            }
            if sum > best.0 {
                best = (sum, lag);
            }
        }
        best.1
    }

    #[test]
    fn names_round_trip() {
        for (name, processor) in PROCESSOR_NAMES.iter().zip(ALL) {
            assert_eq!(Processor::from_name(name), Some(processor));
        }
        assert_eq!(Processor::from_name("rnnoise "), None);
        assert_eq!(Processor::from_name("fork"), None);
    }

    #[test]
    fn rnnoise_delay_is_one_frame() {
        let input = voiced(48_000, 48_000);
        let mut raw = input.clone();
        Processor::Rnnoise.run_raw(&mut raw, 48_000, 1);
        assert_eq!(best_lag(&input, &raw, 1_500), RNNOISE_LATENCY as isize);
        let aligned = Processor::Rnnoise.run_channel(&input, 48_000, 1);
        assert_eq!(best_lag(&input, &aligned, 1_500), 0);
    }

    #[test]
    fn rnnoise_keeps_an_impulse_at_its_sample_index() {
        // The impulse sits in the middle of two seconds of silence, far from the start, the end and
        // any frame edge that matters.
        let at = 48_000 + 137;
        let mut input = vec![0.0f32; 96_000];
        input[at] = 0.5;
        let out = Processor::Rnnoise.run_channel(&input, 48_000, 1);
        assert_eq!(out.len(), input.len());
        let (peak_at, peak) =
            out.iter().enumerate().fold(
                (0, 0.0f32),
                |best, (i, v)| if v.abs() > best.1 { (i, v.abs()) } else { best },
            );
        assert!(peak > 0.0, "rnnoise removed the impulse completely");
        assert_eq!(peak_at, at);
    }

    #[test]
    fn hybrid_denoised_part_is_rnnoise_one_more_frame_late() {
        // With a blend that lets only the denoised part through, the drafts' processor must give exactly
        // what RNNoise gives, one frame (its ring buffer) later.
        let input = voiced(48_000, 48_000);
        let mut rnnoise = input.clone();
        Processor::Rnnoise.run_raw(&mut rnnoise, 48_000, 1);
        let blend = StemBlend {
            ambience_reduction: 1.0,
            click_suppression: 0.0,
            voice_presence: 0.0,
            enable_neural: true,
        };
        let mut hybrid = input.clone();
        HybridChannelProcessor::new(48_000).process_in_place(&mut hybrid, 48_000, blend);
        assert!(hybrid[..RNNOISE_FRAME_SIZE].iter().all(|&v| v == 0.0));
        assert!(rnnoise.iter().any(|&v| v.abs() > 0.01));
        for i in RNNOISE_FRAME_SIZE..input.len() {
            assert_eq!(
                hybrid[i],
                rnnoise[i - RNNOISE_FRAME_SIZE].clamp(-1.0, 1.0),
                "sample {i}"
            );
        }
        assert_eq!(HYBRID_NEURAL_LATENCY, RNNOISE_LATENCY + RNNOISE_FRAME_SIZE);
    }

    #[test]
    fn neural_draft_and_fork_are_aligned_on_their_denoised_part() {
        for processor in [
            Processor::Draft(ProtectionPreset::Balanced),
            Processor::Draft(ProtectionPreset::MaximumPrivacy),
            Processor::Fork(ProtectionPreset::Balanced),
            Processor::Fork(ProtectionPreset::MaximumPrivacy),
        ] {
            assert_eq!(processor.latency_samples(48_000), HYBRID_NEURAL_LATENCY);
            // The fork's notch bends the phase while it is faded in, which can move the best fit by a sample.
            let slack = if processor.uses_seed() { 2 } else { 0 };
            let input = voiced(48_000, 48_000);
            let mut raw = input.clone();
            processor.run_raw(&mut raw, 48_000, 1);
            let lag = best_lag(&input, &raw, 1_500);
            assert!(
                (lag - HYBRID_NEURAL_LATENCY as isize).abs() <= slack,
                "{processor:?}: raw lag {lag}"
            );
            let aligned = processor.run_channel(&input, 48_000, 1);
            let lag = best_lag(&input, &aligned, 1_500);
            assert!(lag.abs() <= slack, "{processor:?}: aligned lag {lag}");
        }
        for processor in [
            Processor::Draft(ProtectionPreset::Light),
            Processor::Fork(ProtectionPreset::Light),
        ] {
            assert_eq!(processor.latency_samples(48_000), 0);
            let slack = if processor.uses_seed() { 2 } else { 0 };
            let input = voiced(48_000, 48_000);
            let lag = best_lag(&input, &processor.run_channel(&input, 48_000, 1), 1_500);
            assert!(lag.abs() <= slack, "{processor:?}: lag {lag}");
        }
    }

    #[test]
    fn output_length_equals_input_length() {
        for processor in ALL {
            for len in [0usize, 1, 479, 480, 481, 5_000] {
                let input = voiced(48_000, len);
                assert_eq!(
                    processor.run_channel(&input, 48_000, 1).len(),
                    len,
                    "{processor:?} {len}"
                );
            }
        }
    }

    #[test]
    fn every_processor_runs_on_48k_mono_and_stereo() {
        let left = voiced(48_000, 24_000);
        let right: Vec<f32> = left.iter().rev().copied().collect();
        for processor in ALL {
            assert!(processor.check_sample_rate(48_000).is_ok());
            for (channel, input) in [&left, &right].into_iter().enumerate() {
                let out = processor.run_channel(input, 48_000, channel_seed(1, channel));
                assert_eq!(out.len(), input.len());
                assert!(out.iter().all(|v| v.is_finite()), "{processor:?}");
            }
        }
    }

    #[test]
    fn draft_and_fork_work_at_44k1_and_rnnoise_refuses() {
        let mut input = vec![0.001f32; 22_050];
        input[10_000] = 0.8;
        input[10_001] = -0.7;
        for processor in ALL {
            if processor == Processor::Rnnoise {
                assert!(processor.check_sample_rate(44_100).is_err());
                continue;
            }
            assert!(processor.check_sample_rate(44_100).is_ok());
            assert_eq!(processor.latency_samples(44_100), 0);
            let out = processor.run_channel(&input, 44_100, 1);
            assert_eq!(out.len(), input.len());
            assert!(out.iter().all(|v| v.is_finite()), "{processor:?}");
            if matches!(processor, Processor::Draft(_) | Processor::Fork(_)) {
                assert!(out[10_000].abs() < 0.8, "{processor:?} did not lower the click");
            }
        }
    }

    #[test]
    fn hardmute_ramps_to_silence_in_about_5_ms() {
        let input = vec![0.5f32; 4_800];
        let out = Processor::DraftHardMute.run_channel(&input, 48_000, 1);
        assert!(out[0] > 0.49);
        assert!(out.windows(2).all(|w| w[1] <= w[0]));
        assert!(out[238] > 0.0);
        assert!(out[240..].iter().all(|&v| v == 0.0));
    }

    #[test]
    fn decoy_replaces_the_input_with_clicks() {
        let input = vec![0.5f32; 96_000];
        let out = Processor::DraftDecoy.run_channel(&input, 48_000, 1);
        let late = &out[4_800..];
        let peak = late.iter().fold(0.0f32, |m, v| m.max(v.abs()));
        assert!(peak > 0.01 && peak <= 0.12 + 1e-6);
        assert!(late.iter().filter(|&&v| v == 0.0).count() > 1_000);
    }

    #[test]
    fn fork_output_depends_on_the_seed_only_for_fork() {
        let mut input = vec![0.001f32; 24_000];
        input[12_000] = 0.8;
        for processor in ALL {
            let a = processor.run_channel(&input, 48_000, 1);
            let b = processor.run_channel(&input, 48_000, 2);
            assert_eq!(a != b, processor.uses_seed(), "{processor:?}");
        }
    }
}

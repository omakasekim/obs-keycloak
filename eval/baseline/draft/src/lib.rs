pub mod hybrid_gate;
pub mod shield;

pub use hybrid_gate::{HybridChannelProcessor, ProtectionPreset, StemBlend, RNNOISE_FRAME_SIZE};
pub use shield::{DecoyPool, GainRamp};

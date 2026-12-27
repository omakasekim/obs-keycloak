//! The sound engine of KeyCloak: it finds keystrokes in a microphone signal and hides which key they came from.
//!
//! [`Engine::new`] reserves all memory. [`Engine::process_block`] never allocates, locks or waits, so it can
//! run on an audio thread. Settings arrive through [`SharedParams`] and key presses through [`TriggerBus`],
//! both made of plain atomics.
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

mod bus;
mod click;
mod detector;
mod engine;
mod fft;
mod filters;
mod hash;
mod params;
mod repair;
mod rng;
mod scramble;

pub use bus::TriggerBus;
pub use engine::{Engine, MAX_CHANNELS};
pub use params::{HybridBase, Mode, Params, SharedParams, TriggerSource, LONGEST_DELAY_MS};

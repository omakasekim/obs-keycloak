use core::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};

/// The most that [`Params::lookahead_ms`] can be.
pub const LONGEST_DELAY_MS: f32 = 400.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Mode {
    /// Random pitch and phase for the time of the keystroke.
    Scramble = 0,
    /// The same artificial click instead of every keystroke.
    Uniform = 1,
    /// One of the two, and invented keystrokes in between.
    Hybrid = 2,
    /// Every keystroke taken out, nothing put in its place.
    Mute = 3,
}

/// What [`Mode::Hybrid`] does to the real keystrokes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum HybridBase {
    Uniform = 0,
    Scramble = 1,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum TriggerSource {
    Audio = 0,
    Hook = 1,
    Both = 2,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Params {
    pub mode: Mode,
    pub hybrid_base: HybridBase,
    pub source: TriggerSource,
    /// From 0 (only loud, sharp keystrokes) to 1 (also faint ones, and more false alarms).
    pub sensitivity: f32,
    /// How long after its onset a keystroke is covered: 30 to 100 ms.
    pub window_ms: f32,
    /// From 0 (none) to 1 (eight invented keystrokes per second while typing).
    pub decoy_rate: f32,
    /// The delay of the whole signal: 15 to 400 ms. From about 200 ms on, the sound after a key helps to repair
    /// the voice.
    pub lookahead_ms: f32,
    /// Loudness of the artificial click, as its peak in dBFS: -60 to -6.
    pub click_db: f32,
    /// While someone speaks, less of a key has to rise above the voice for it to be taken out. It hides loud keys better
    /// and costs a little of the voice.
    pub strict: bool,
    /// The signal only delayed, otherwise untouched.
    pub bypass: bool,
    /// Acts as if a key were pressed twice a second.
    pub test: bool,
    /// While a password is typed, nothing of the microphone comes out at all. This counts even while `bypass` is on.
    pub shield: bool,
    /// Then keystrokes that nobody made are heard instead of silence.
    pub shield_decoys: bool,
    /// The shield stays for as long as the password field has the keyboard, and not only while keys move in it.
    pub shield_whole: bool,
}

impl Default for Params {
    fn default() -> Self {
        Self {
            mode: Mode::Mute,
            hybrid_base: HybridBase::Uniform,
            source: TriggerSource::Both,
            sensitivity: 0.5,
            window_ms: 60.0,
            decoy_rate: 0.3,
            lookahead_ms: 250.0,
            click_db: -30.0,
            strict: false,
            bypass: false,
            test: false,
            shield: true,
            shield_decoys: false,
            shield_whole: false,
        }
    }
}

impl Params {
    /// Everything inside its limits. A value that is not a number becomes the default.
    #[must_use]
    pub fn limited(self) -> Self {
        let d = Self::default();
        let fit = |x: f32, low, high, other| if x.is_finite() { x.clamp(low, high) } else { other };
        Self {
            sensitivity: fit(self.sensitivity, 0.0, 1.0, d.sensitivity),
            window_ms: fit(self.window_ms, 30.0, 100.0, d.window_ms),
            decoy_rate: fit(self.decoy_rate, 0.0, 1.0, d.decoy_rate),
            lookahead_ms: fit(self.lookahead_ms, 15.0, LONGEST_DELAY_MS, d.lookahead_ms),
            click_db: fit(self.click_db, -60.0, -6.0, d.click_db),
            ..self
        }
    }
}

/// The settings, written by one thread and read by the audio thread without a lock.
pub struct SharedParams {
    mode: AtomicU32,
    hybrid_base: AtomicU32,
    source: AtomicU32,
    sensitivity: AtomicU32,
    window_ms: AtomicU32,
    decoy_rate: AtomicU32,
    lookahead_ms: AtomicU32,
    click_db: AtomicU32,
    strict: AtomicBool,
    bypass: AtomicBool,
    test: AtomicBool,
    shield: AtomicBool,
    shield_decoys: AtomicBool,
    shield_whole: AtomicBool,
}

impl SharedParams {
    pub fn new(p: Params) -> Self {
        let p = p.limited();
        let float = |x: f32| AtomicU32::new(x.to_bits());
        Self {
            mode: AtomicU32::new(p.mode as u32),
            hybrid_base: AtomicU32::new(p.hybrid_base as u32),
            source: AtomicU32::new(p.source as u32),
            sensitivity: float(p.sensitivity),
            window_ms: float(p.window_ms),
            decoy_rate: float(p.decoy_rate),
            lookahead_ms: float(p.lookahead_ms),
            click_db: float(p.click_db),
            strict: AtomicBool::new(p.strict),
            bypass: AtomicBool::new(p.bypass),
            test: AtomicBool::new(p.test),
            shield: AtomicBool::new(p.shield),
            shield_decoys: AtomicBool::new(p.shield_decoys),
            shield_whole: AtomicBool::new(p.shield_whole),
        }
    }

    pub fn store(&self, p: Params) {
        let p = p.limited();
        self.mode.store(p.mode as u32, Relaxed);
        self.hybrid_base.store(p.hybrid_base as u32, Relaxed);
        self.source.store(p.source as u32, Relaxed);
        self.sensitivity.store(p.sensitivity.to_bits(), Relaxed);
        self.window_ms.store(p.window_ms.to_bits(), Relaxed);
        self.decoy_rate.store(p.decoy_rate.to_bits(), Relaxed);
        self.lookahead_ms.store(p.lookahead_ms.to_bits(), Relaxed);
        self.click_db.store(p.click_db.to_bits(), Relaxed);
        self.strict.store(p.strict, Relaxed);
        self.bypass.store(p.bypass, Relaxed);
        self.test.store(p.test, Relaxed);
        self.shield.store(p.shield, Relaxed);
        self.shield_decoys.store(p.shield_decoys, Relaxed);
        self.shield_whole.store(p.shield_whole, Relaxed);
    }

    pub fn load(&self) -> Params {
        let float = |x: &AtomicU32| f32::from_bits(x.load(Relaxed));
        Params {
            mode: match self.mode.load(Relaxed) {
                0 => Mode::Scramble,
                1 => Mode::Uniform,
                2 => Mode::Hybrid,
                _ => Mode::Mute,
            },
            hybrid_base: match self.hybrid_base.load(Relaxed) {
                0 => HybridBase::Uniform,
                _ => HybridBase::Scramble,
            },
            source: match self.source.load(Relaxed) {
                0 => TriggerSource::Audio,
                1 => TriggerSource::Hook,
                _ => TriggerSource::Both,
            },
            sensitivity: float(&self.sensitivity),
            window_ms: float(&self.window_ms),
            decoy_rate: float(&self.decoy_rate),
            lookahead_ms: float(&self.lookahead_ms),
            click_db: float(&self.click_db),
            strict: self.strict.load(Relaxed),
            bypass: self.bypass.load(Relaxed),
            test: self.test.load(Relaxed),
            shield: self.shield.load(Relaxed),
            shield_decoys: self.shield_decoys.load(Relaxed),
            shield_whole: self.shield_whole.load(Relaxed),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_stored_comes_back_within_its_limits() {
        let p = Params {
            mode: Mode::Hybrid,
            hybrid_base: HybridBase::Scramble,
            source: TriggerSource::Hook,
            sensitivity: f32::NAN,
            window_ms: 5000.0,
            decoy_rate: -1.0,
            lookahead_ms: 1.0,
            click_db: 20.0,
            strict: true,
            bypass: true,
            test: true,
            shield: false,
            shield_decoys: true,
            shield_whole: true,
        };
        let shared = SharedParams::new(Params::default());
        assert_eq!(shared.load(), Params::default());
        shared.store(p);
        let want = Params {
            sensitivity: 0.5,
            window_ms: 100.0,
            decoy_rate: 0.0,
            lookahead_ms: 15.0,
            click_db: -6.0,
            ..p
        };
        assert_eq!(shared.load(), want);
    }
}

use crate::{decoy::DecoyPool, params::Params, ramp::GainRamp, rng::Rng};

/// A key sounds before the system knows of it, so this much before its report is covered as well.
const LEAD_MS: f32 = 120.0;
/// After the last key the cover stays for the first number of milliseconds, and for up to the second one on top, another
/// time every time: how long the cover lasts should not say how long the password is.
const HOLD_MS: (f32, f32) = (1200.0, 800.0);
/// With less delay than this, the beginning of a key could be out before its report arrives: a key sounds up to 50 ms
/// before the system knows of it, and the helper may take another 30 ms to notice. Then the cover lasts for as long
/// as the password field has the keyboard.
pub const GATED_FROM_MS: f32 = 150.0;
/// A password field that keeps the keyboard for longer than this covers nothing by itself any more: some programs
/// never give it back, and nobody should stay silent for the rest of a stream because of them.
const LONGEST_MS: f32 = 30_000.0;

/// Long before the first sample: no stretch is covered.
const NEVER: i64 = i64::MIN / 4;

/// What is done to the sound while a password is typed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u32)]
pub enum ShieldMode {
    /// Nothing: no password field has the keyboard.
    #[default]
    Normal = 0,
    /// Silence instead of the microphone.
    HardMute = 1,
    /// Keystrokes that nobody made instead of the microphone.
    DecoyFlood = 2,
}

impl ShieldMode {
    /// A number that is none of these means `Normal`.
    pub fn from_raw(raw: u32) -> Self {
        match raw {
            1 => Self::HardMute,
            2 => Self::DecoyFlood,
            _ => Self::Normal,
        }
    }
}

/// Takes the microphone away while a password is typed, whatever else the filter is set to.
///
/// All places are numbers of input samples. What comes out is later by the delay of the engine, so a stretch can be
/// covered from before the moment it was asked for.
pub(crate) struct Shield {
    rate: f32,
    ramp: GainRamp,
    decoys: DecoyPool,
    /// What the helper says at present.
    mode: ShieldMode,
    /// Since when a password field has had the keyboard.
    since: Option<i64>,
    /// The stretch to cover: none if it ends before it begins.
    from: i64,
    to: i64,
    hold: i64,
    flood: bool,
    sounding: bool,
}

impl Shield {
    pub fn new(rate: f32, seed: u32) -> Self {
        Self {
            rate,
            ramp: GainRamp::new(rate),
            decoys: DecoyPool::new(rate, seed),
            mode: ShieldMode::Normal,
            since: None,
            from: NEVER,
            to: NEVER,
            hold: 0,
            flood: false,
            sounding: false,
        }
    }

    fn samples(&self, ms: f32) -> i64 {
        (ms * 0.001 * self.rate) as i64
    }

    pub fn tell(&mut self, mode: ShieldMode) {
        self.mode = mode;
    }

    /// Before each block of `frames` samples, the first of which is number `now`, while number `out` comes out.
    /// `whole`: for as long as the field has the keyboard, and not only while keys move.
    pub fn block(&mut self, now: i64, frames: usize, out: i64, p: &Params, whole: bool, rng: &mut Rng) {
        if !p.shield || self.mode == ShieldMode::Normal {
            self.since = None;
            return;
        }
        let since = *self.since.get_or_insert(now);
        self.flood = p.shield_decoys || self.mode == ShieldMode::DecoyFlood;
        if whole && now - since <= self.samples(LONGEST_MS) {
            self.cover(now - self.samples(LEAD_MS), now + frames as i64, out, rng);
        }
    }

    /// A key moved at `at`. It only counts while a password field has the keyboard.
    pub fn key(&mut self, at: i64, out: i64, rng: &mut Rng) {
        if self.since.is_some() {
            self.cover(at - self.samples(LEAD_MS), at, out, rng);
            self.to = self.to.max(at + self.hold);
        }
    }

    fn cover(&mut self, from: i64, to: i64, out: i64, rng: &mut Rng) {
        // What has not come out yet stays covered, and a pause too short to hear is none.
        if out < self.to || from <= self.to + self.ramp.samples() as i64 {
            self.from = self.from.min(from);
            self.to = self.to.max(to);
        } else {
            (self.from, self.to) = (from, to);
            self.hold = self.samples(HOLD_MS.0 + rng.range(0.0, HOLD_MS.1));
        }
    }

    /// For the sample number `out` that comes out now: how much of the microphone is left, from 0 to 1, and what is
    /// added to it, with the loudest of the invented keystrokes at 1.
    #[inline]
    pub fn next(&mut self, out: i64) -> (f32, f32) {
        // The fade is over when the stretch begins.
        self.ramp
            .set(out < self.to && out + self.ramp.samples() as i64 >= self.from);
        let covered = self.ramp.step();
        if covered == 0.0 {
            if self.sounding {
                self.decoys.clear();
                self.sounding = false;
            }
            return (1.0, 0.0);
        }
        if !self.flood {
            return (1.0 - covered, 0.0);
        }
        self.sounding = true;
        (1.0 - covered, covered * self.decoys.next_sample())
    }

    // Drop any remaining randomized hold when the heartbeat expires. Keep covering
    // audio already buffered before expiry, then use the usual release ramp.
    pub fn helper_lost(&mut self, now: i64) {
        self.to = self.to.min(now);
    }

    pub fn idle(&self, out: i64) -> bool {
        self.since.is_none() && !self.sounding && out > self.to + self.ramp.samples() as i64
    }

    pub fn clear(&mut self) {
        self.since = None;
        (self.from, self.to) = (NEVER, NEVER);
        self.ramp.jump(false);
        self.decoys.clear();
        self.sounding = false;
    }
}

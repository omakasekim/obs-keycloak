use crate::{
    filters::{Biquad, Split},
    MAX_CHANNELS,
};

/// Half-millisecond steps kept to see how fast a sound rises.
const PAST: usize = 12;
/// A keystroke is at its loudest within about 2 ms; an "s" takes ten times as long.
const RISE_STEPS: usize = 8;
/// After a sudden rise the detector listens on for this many steps: a struck key does not swell any more.
const CHECK_STEPS: u32 = 12;
const SWELL_FROM: u32 = 6;

/// A rise that may be a keystroke.
#[derive(Clone, Copy)]
struct Rise {
    steps: u32,
    energy: f32,
    struck: bool,
}

/// What the ear caught.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Onset {
    /// Something struck, like a key.
    Struck,
    /// Some sound began. In a silent room this may be a key as well: many are more of a thump than of a click.
    Stirred,
}

/// Loudness now, and the usual one.
#[derive(Clone, Copy, Default)]
struct Level {
    fast: f32,
    room: f32,
    past: [f32; PAST],
    /// Samples until it may report again.
    rest: u32,
}

/// Finds the sudden onset of a keystroke between 2 and 8 kHz, and the beginning of any sound.
pub struct Detector {
    /// Steep towards the voice, which is far louder than a key.
    bands: [(Split, Biquad); MAX_CHANNELS],
    /// All but the rumble of the room.
    whole: [Biquad; MAX_CHANNELS],
    any: Level,
    any_attack: f32,
    any_release: f32,
    any_up: f32,
    any_over: f32,
    any_floor: f32,
    attack: f32,
    release: f32,
    room_up: f32,
    room_down: f32,
    fast: f32,
    room: f32,
    past: [f32; PAST],
    at: usize,
    step: u32,
    until_step: u32,
    rest: u32,
    rest_len: u32,
    rise: Option<Rise>,
    over_room: f32,
    over_past: f32,
    floor: f32,
}

fn power(db: f32) -> f32 {
    libm::powf(10.0, db / 10.0)
}

impl Detector {
    pub fn new(rate: f32) -> Self {
        let near = |ms: f32| 1.0 - libm::expf(-1000.0 / (ms * rate));
        let band = (Split::new(rate, 2000.0), Biquad::low_pass(rate, 8000.0, 0.707));
        let mut d = Self {
            bands: [band; MAX_CHANNELS],
            whole: [Biquad::high_pass(rate, 150.0, 0.707); MAX_CHANNELS],
            any: Level::default(),
            any_attack: near(1.0),
            any_release: near(8.0),
            any_up: near(400.0),
            any_over: 0.0,
            any_floor: 0.0,
            attack: near(0.4),
            release: near(4.0),
            room_up: near(250.0),
            room_down: near(60.0),
            fast: 0.0,
            room: 0.0,
            past: [0.0; PAST],
            at: 0,
            step: ((rate * 0.0005) as u32).max(1),
            until_step: 0,
            rest: 0,
            rest_len: (rate * 0.025) as u32,
            rise: None,
            over_room: 0.0,
            over_past: 0.0,
            floor: 0.0,
        };
        d.set_sensitivity(0.5);
        d
    }

    pub fn set_sensitivity(&mut self, s: f32) {
        self.over_room = power(22.0 - 16.0 * s);
        self.over_past = power(14.0 - 8.0 * s);
        self.floor = power(-52.0 - 24.0 * s);
        self.any_over = power(14.0 - 8.0 * s);
        self.any_floor = power(-60.0 - 20.0 * s);
    }

    /// The energy of one channel's sample between 2 and 8 kHz, and of all but the rumble.
    #[inline]
    pub fn energy(&mut self, channel: usize, x: f32) -> (f32, f32) {
        let (high, low) = &mut self.bands[channel];
        let (y, all) = (low.run(high.run(x)), self.whole[channel].run(x));
        (y * y, all * all)
    }

    /// Takes the energy of all channels of one sample. Says that a key struck 6 to 9 ms after it began, and that a
    /// sound began at once.
    #[inline]
    pub fn hears(&mut self, (energy, all): (f32, f32)) -> Option<Onset> {
        let stirred = self.stirs(all);
        if self.strikes(energy) {
            Some(Onset::Struck)
        } else {
            stirred.then_some(Onset::Stirred)
        }
    }

    fn stirs(&mut self, energy: f32) -> bool {
        let any = &mut self.any;
        let near = if energy > any.fast {
            self.any_attack
        } else {
            self.any_release
        };
        any.fast += near * (energy - any.fast);
        let near = if energy > any.room {
            self.any_up
        } else {
            self.room_down
        };
        any.room += near * (energy - any.room);
        any.rest = any.rest.saturating_sub(1);
        // Before `strikes` moves on to the next step.
        if self.until_step != 0 {
            return false;
        }
        let now = (self.at + 1) % PAST;
        let before = any.past[(now + 1) % PAST];
        any.past[now] = any.fast;
        let sudden =
            any.fast > self.any_floor && any.fast > self.any_over * any.room && any.fast > 4.0 * before;
        if !sudden || any.rest > 0 {
            return false;
        }
        any.rest = self.rest_len;
        true
    }

    fn strikes(&mut self, energy: f32) -> bool {
        let near = if energy > self.fast {
            self.attack
        } else {
            self.release
        };
        self.fast += near * (energy - self.fast);
        let near = if energy > self.room {
            self.room_up
        } else {
            self.room_down
        };
        self.room += near * (energy - self.room);
        let mut struck = false;
        if self.until_step == 0 {
            self.until_step = self.step;
            self.at = (self.at + 1) % PAST;
            self.past[self.at] = self.fast;
            struck = self.check();
        }
        self.until_step -= 1;
        if self.rest > 0 {
            self.rest -= 1;
        } else if self.fast > self.floor
            && self.fast > self.over_room * self.room
            && self.fast > self.over_past * self.before(RISE_STEPS)
        {
            self.rest = self.rest_len;
            self.rise = Some(Rise {
                steps: 0,
                energy: 0.0,
                struck: false,
            });
        }
        struck
    }

    fn before(&self, steps: usize) -> f32 {
        self.past[(self.at + PAST - steps) % PAST]
    }

    /// Half a millisecond later: tells a key, which strikes, from an "s" or a tone, which swells.
    fn check(&mut self) -> bool {
        let Some(mut rise) = self.rise else { return false };
        rise.steps += 1;
        if rise.steps == SWELL_FROM {
            rise.energy = self.fast;
        } else if rise.steps > SWELL_FROM {
            // Another blow, such as the key reaching the bottom.
            rise.struck |= self.fast > 4.0 * self.before(3);
        }
        let done = rise.steps == CHECK_STEPS;
        self.rise = (!done).then_some(rise);
        done && (rise.struck || self.fast < 2.0 * rise.energy)
    }

    pub fn clear(&mut self) {
        for (high, low) in &mut self.bands {
            high.clear();
            low.clear();
        }
        self.whole.iter_mut().for_each(Biquad::clear);
        self.any = Level::default();
        (self.fast, self.room, self.rest) = (0.0, 0.0, 0);
        self.past = [0.0; PAST];
        self.rise = None;
    }
}

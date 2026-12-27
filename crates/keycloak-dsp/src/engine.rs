use crate::{
    click::Player,
    detector::{Detector, Onset},
    filters::Line,
    hash::Hash,
    params::{HybridBase, Mode, Params, SharedParams, TriggerSource, LONGEST_DELAY_MS},
    repair::{Kind, Repair, Strike},
    rng::Rng,
    scramble::Scramble,
    TriggerBus,
};
use alloc::vec::Vec;

pub const MAX_CHANNELS: usize = 8;

const FADE_MS: f32 = 2.0;
/// The ear reports a keystroke about this long after it began.
const HEARD_MS: f32 = 8.0;
/// A key sounds before the system reports it: the finger lands, the key travels, the computer takes its time.
const PRESS_LEAD_MS: f32 = 50.0;
const RELEASE_LEAD_MS: f32 = 30.0;
const EAR_LEAD_MS: f32 = 3.0;
/// In a silent room, the ear notices a sound so shortly after it began, and covers so much before it.
const STIRRED_MS: f32 = 2.0;
const STIRRED_LEAD_MS: f32 = 10.0;
/// By then the system would have reported what was heard.
const REPORT_MS: f32 = 60.0;
/// Unless the computer is very busy: then a report may come this much later than usual.
const LATE_MS: f32 = 200.0;
/// A report this far away from the sound comes from a clock that has nothing to do with it.
const OTHER_CLOCK_NS: u64 = 2_000_000_000;
/// A key is covered this many times as long as the window. It fades in that time: so does the cover.
const FADING: f32 = 2.5;
/// While it still rings, up to this many times as long as that: next to a voice, and while nobody speaks.
const LONGEST: (f32, f32) = (2.0, 3.5);
const DECOYS_PER_SECOND: f32 = 8.0;
const BURST_MS: f32 = 1200.0;
/// The scrambled sound rings on for this long.
const TAIL_MS: f32 = 25.0;
/// In what is heard instead of a key, this much is the key itself, scrambled, and this much a random one.
const SCRAMBLED: f32 = 0.12;
const SCRAMBLED_KEY: f32 = 0.6;

/// A stretch of the signal to be covered, counted in input samples.
#[derive(Clone, Copy)]
struct Cover {
    from: i64,
    to: i64,
    kind: Kind,
    /// When another sound takes its place, if one does.
    sound: Option<i64>,
    /// Whether the signal that comes out has got there.
    due: bool,
    /// Whether it is known that nothing rings on after it.
    over: bool,
    /// Whether the system reported it. What was only heard is looked at again when more is known.
    sure: bool,
}

pub(crate) struct Channel {
    pub all: Line,
    /// What came out, before any sound was added.
    pub past: Line,
    /// What was taken out.
    key: Line,
}

pub struct Engine {
    rate: f32,
    channels: Vec<Channel>,
    detector: Detector,
    repair: Repair,
    scramble: Scramble,
    player: Player,
    hash: Hash,
    rng: Rng,
    params: Params,
    /// Whether key presses are reported at present.
    alive: bool,
    /// Number of the next input sample.
    now: i64,
    cursor: Option<u64>,
    covers: [Option<Cover>; 32],
    /// When the last sounds began in the silent room.
    stirred: [i64; 8],
    /// How far the repaired signal is faded in, 0 to 1.
    gate: f32,
    delay: usize,
    next_delay: usize,
    /// Samples left of the change to another delay.
    change: i64,
    /// Samples left of the scrambled sound after its cover.
    tail: u32,
    last_key: i64,
    last_sound: i64,
    keys_in_burst: u32,
    next_decoy: f32,
    next_test: u32,
    /// How loud the keys of this keyboard are.
    loudness: f32,
}

const LONG_AGO: i64 = i64::MIN / 4;

impl Engine {
    /// Reserves everything the engine will ever need. `seed` should be different every time.
    pub fn new(sample_rate: u32, channels: usize, seed: u64) -> Self {
        let rate = sample_rate.clamp(8000, 384_000) as f32;
        let line = |ms: f32| Line::new((rate * ms * 0.001) as usize);
        let count = channels.clamp(1, MAX_CHANNELS);
        let params = Params::default();
        let delay = delay_of(rate, &params);
        Self {
            rate,
            channels: (0..count)
                .map(|_| Channel {
                    // One frame more: a cover is looked at until the last frame around it is over.
                    all: line(LONGEST_DELAY_MS + 14.0),
                    past: line(60.0),
                    key: line(30.0),
                })
                .collect(),
            detector: Detector::new(rate),
            repair: Repair::new(rate, count),
            scramble: Scramble::new(rate),
            player: Player::new(rate),
            hash: Hash::new(),
            rng: Rng::new(seed),
            params,
            alive: false,
            now: 0,
            cursor: None,
            covers: [None; 32],
            stirred: [LONG_AGO; 8],
            gate: 0.0,
            delay,
            next_delay: delay,
            change: 0,
            tail: 0,
            last_key: LONG_AGO,
            last_sound: LONG_AGO,
            keys_in_burst: 0,
            next_decoy: 0.0,
            next_test: 0,
            loudness: 0.0,
        }
    }

    /// The delay of the signal in samples.
    pub fn latency(&self) -> usize {
        self.delay
    }

    pub fn latency_ns(&self) -> u64 {
        (self.delay as f64 * 1e9 / f64::from(self.rate)) as u64
    }

    /// Forgets all sound, for a stream that begins anew.
    pub fn reset(&mut self) {
        for c in &mut self.channels {
            c.all.clear();
            c.key.clear();
            c.past.clear();
        }
        self.detector.clear();
        self.repair.clear();
        self.player.clear();
        self.hash.clear();
        self.repair.forget_room();
        self.covers = [None; 32];
        self.stirred = [LONG_AGO; 8];
        (self.gate, self.tail, self.loudness) = (0.0, 0, 0.0);
        (self.delay, self.change) = (self.next_delay, 0);
        (self.last_key, self.last_sound, self.keys_in_burst) = (LONG_AGO, LONG_AGO, 0);
    }

    fn samples(&self, ms: f32) -> i64 {
        (ms * 0.001 * self.rate) as i64
    }

    fn take(&mut self, p: Params) {
        if p.sensitivity != self.params.sensitivity {
            self.detector.set_sensitivity(p.sensitivity);
        }
        let delay = delay_of(self.rate, &p);
        if delay != self.next_delay && self.change == 0 {
            // Fade out, wait until the frames fit together again, fade in.
            self.next_delay = delay;
            self.change = self.silence() + 2 * self.samples(FADE_MS);
        }
        self.params = p;
    }

    fn silence(&self) -> i64 {
        2 * self.repair.size()
    }

    /// Works on one block in place. `planes` holds one slice per channel. `time_ns` is the time of the first
    /// sample, on the clock of `bus`.
    ///
    /// Never allocates, locks or waits.
    pub fn process_block(
        &mut self,
        planes: &mut [&mut [f32]],
        shared: &SharedParams,
        bus: &TriggerBus,
        time_ns: u64,
    ) {
        self.take(shared.load());
        self.alive = bus.alive() && self.params.source != TriggerSource::Audio;
        let frames = planes.iter().map(|p| p.len()).min().unwrap_or(0);
        self.read_bus(bus, time_ns, frames);
        // A channel nobody prepared for must not pass by uncovered.
        for plane in planes.iter_mut().skip(self.channels.len()) {
            plane.fill(0.0);
        }
        for i in 0..frames {
            self.sample(planes, i);
        }
    }

    fn read_bus(&mut self, bus: &TriggerBus, time_ns: u64, frames: usize) {
        let mut cursor = self.cursor.unwrap_or_else(|| bus.end());
        while let Some((time, pressed)) = bus.next(&mut cursor) {
            if self.params.source == TriggerSource::Audio || self.params.bypass {
                continue;
            }
            let apart = time.wrapping_sub(time_ns) as i64;
            // By another clock: it was just now.
            let place = if apart.unsigned_abs() > OTHER_CLOCK_NS {
                frames as i64
            } else {
                (apart as f64 * 1e-9 * f64::from(self.rate)) as i64
            };
            self.reported(self.now + place, pressed);
        }
        self.cursor = Some(cursor);
    }

    fn covered(&self) -> i64 {
        self.samples(FADING * self.params.window_ms)
    }

    /// The ear caught something that began at `at`.
    fn heard(&mut self, at: i64, lead_ms: f32) {
        // Part of a key that is known already, such as the way down before the hit.
        let inside = |c: &Cover| c.kind != Kind::Heard && c.from <= at && at < c.to;
        if self.covers.iter().flatten().any(inside) {
            return;
        }
        if !self.alive {
            self.typed(at);
        }
        self.cover(Cover {
            from: at - self.samples(lead_ms),
            to: at + self.covered(),
            kind: Kind::Heard,
            sound: Some(at),
            due: false,
            over: false,
            sure: false,
        });
    }

    /// Some sound began at `at` in the silent room.
    fn stirred(&mut self, at: i64) {
        self.stirred.rotate_right(1);
        self.stirred[0] = at;
        if !self.alive {
            // Without the reports, the ear is better than nothing.
            return self.heard(at, STIRRED_LEAD_MS);
        }
        // The sound comes later than the report, and is still older than that.
        let reported = |c: &&Cover| c.kind != Kind::Heard;
        for from in self.covers.map(|c| c.as_ref().filter(reported).map(|c| c.from)) {
            from.into_iter().for_each(|from| self.reach_back(from));
        }
    }

    /// The cover of a reported key begins at `from`. If the report was late, its sound began before that.
    fn reach_back(&mut self, from: i64) {
        let late = from - self.samples(LATE_MS)..from;
        let open = |at: &i64| {
            let mut covers = self.covers.iter().flatten();
            late.contains(at) && !covers.any(|c| c.sure && c.from <= *at && *at < c.to)
        };
        if let Some(first) = self.stirred.iter().copied().filter(open).min() {
            self.cover(Cover {
                from: first - self.samples(STIRRED_LEAD_MS),
                to: from + self.samples(FADE_MS),
                kind: Kind::Heard,
                sound: None,
                due: false,
                over: true,
                sure: true,
            });
        }
    }

    /// The system reported a key at `at`.
    fn reported(&mut self, at: i64, pressed: bool) {
        let (kind, lead) = if pressed {
            (Kind::Press, PRESS_LEAD_MS)
        } else {
            (Kind::Release, RELEASE_LEAD_MS)
        };
        let lead = self.samples(lead);
        if pressed {
            self.typed(at);
        }
        // What the ear caught of it no longer counts for itself.
        let same = |c: &Cover| !c.sure && !c.due && (c.from - at).abs() < lead;
        let mut to = at + self.covered();
        for c in &mut self.covers {
            to = to.max(c.filter(same).map_or(to, |c| c.to));
            *c = c.filter(|c| !same(c));
        }
        self.cover(Cover {
            from: at - lead,
            to,
            kind,
            sound: pressed.then_some(at),
            due: false,
            over: false,
            sure: true,
        });
        self.reach_back(at - lead);
    }

    fn cover(&mut self, new: Cover) {
        if new.to <= self.now - self.delay as i64 {
            return;
        }
        if let Some(free) = self.covers.iter_mut().find(|c| c.is_none()) {
            *free = Some(new);
        } else if let Some(last) = self.covers.iter_mut().flatten().max_by_key(|c| c.to) {
            // One cover for both. It must not be taken for something that was only heard.
            (last.from, last.to) = (last.from.min(new.from), last.to.max(new.to));
            last.kind = if new.kind == Kind::Heard {
                last.kind
            } else {
                new.kind
            };
            last.sound = last.sound.or(new.sound);
            last.over = false;
            last.sure |= new.sure;
        }
    }

    /// Counts the keys of a burst of typing, for the decoys.
    fn typed(&mut self, at: i64) {
        let in_burst = at - self.last_key <= self.samples(BURST_MS);
        self.keys_in_burst = if in_burst { self.keys_in_burst + 1 } else { 1 };
        if self.keys_in_burst == 2 {
            self.next_decoy = self.decoy_wait();
        }
        self.last_key = at;
    }

    fn decoy_wait(&mut self) -> f32 {
        let rate = self.params.decoy_rate * DECOYS_PER_SECOND;
        if rate > 0.0 {
            self.rng.wait(rate) * self.rate
        } else {
            f32::INFINITY
        }
    }

    fn invent(&mut self) {
        if self.params.test {
            if self.next_test == 0 {
                self.next_test = (self.rate * 0.5) as u32;
                self.reported(self.now, true);
            }
            self.next_test -= 1;
        } else {
            self.next_test = 0;
        }
        let typing = self.keys_in_burst >= 2 && self.now - self.last_key < self.samples(BURST_MS);
        if self.params.mode == Mode::Hybrid && typing && self.params.decoy_rate > 0.0 {
            if self.next_decoy.is_infinite() {
                self.next_decoy = self.decoy_wait();
            }
            self.next_decoy -= 1.0;
            if self.next_decoy <= 0.0 {
                self.next_decoy = self.decoy_wait();
                self.sound(0);
            }
        }
    }

    fn scrambles(&self) -> bool {
        match self.params.mode {
            Mode::Scramble => true,
            Mode::Uniform | Mode::Mute => false,
            Mode::Hybrid => self.params.hybrid_base == HybridBase::Scramble,
        }
    }

    /// Adds the sound that takes the place of a key, in `wait` samples.
    fn sound(&mut self, wait: i64) {
        if self.params.mode == Mode::Mute {
            return;
        }
        let mut wait = wait.max(0) as f32;
        if self.params.mode == Mode::Hybrid {
            wait += self.rng.range(0.0, 0.012) * self.rate;
        }
        let level = libm::powf(10.0, self.params.click_db / 20.0);
        if self.scrambles() {
            let known = if self.loudness > 0.0 { self.loudness } else { level };
            let loudness = SCRAMBLED_KEY * known * self.rng.range(0.6, 1.0);
            self.hash.strike(self.rate, wait as u32, &mut self.rng, loudness);
        } else {
            self.player.play(wait as u32, 1.0, level);
        }
    }

    /// Prepares the next frame of the signal that comes out, on the first `used` channels.
    fn frame(&mut self, used: usize) {
        let (start, size) = (self.now - self.delay as i64, self.repair.size());
        for k in 0..self.covers.len() {
            let Some(mut c) = self.covers[k] else { continue };
            if start > c.to + size {
                self.covers[k] = None;
            } else if !c.due && c.from < start + size {
                c.due = true;
                self.covers[k] = self.is_key(&c, used).then_some(c);
                if self.covers[k].is_some() {
                    self.begin(&c, start);
                }
            }
        }
        // Later than that, a key may sound that nobody knows of yet.
        let late = self.samples(if self.alive {
            REPORT_MS
        } else {
            HEARD_MS + EAR_LEAD_MS
        });
        let until = self.now + 1 - late;
        let longest = if self.repair.speaking() {
            LONGEST.0
        } else {
            LONGEST.1
        };
        let (longest, more) = (self.samples(longest * FADING * self.params.window_ms), size / 2);
        for c in self.covers.iter_mut().flatten().filter(|c| c.due && !c.over) {
            // One step at a time: each one takes some work.
            if self.repair.heard_out(c.to) <= until {
                c.over = c.to + more >= c.from + longest
                    || !self.repair.rings(&self.channels[..used], self.now, c.to);
                c.to += if c.over { 0 } else { more };
            }
        }
        let gap = self.gap(start);
        self.repair
            .begin(&self.channels[..used], self.now, until, start, gap);
        let mut strikes = [Strike {
            kind: Kind::Heard,
            from: i64::MAX / 2,
        }; 32];
        for (s, c) in strikes.iter_mut().zip(self.covers.iter().flatten()) {
            *s = Strike {
                kind: c.kind,
                from: c.from,
            };
        }
        // The same dice for all channels: one microphone on two channels stays in the middle.
        let dice = self.rng.clone();
        for (c, channel) in self.channels[..used].iter().enumerate() {
            self.rng = dice.clone();
            self.repair
                .frame(c, &channel.all, self.delay, &strikes, &mut self.rng);
        }
    }

    /// Whether this really is a key, now that more is known.
    fn is_key(&mut self, c: &Cover, used: usize) -> bool {
        if c.sure {
            return true;
        }
        let (channels, repair) = (&self.channels[..used], &mut self.repair);
        // The system would have reported it by now, unless it began to hide the keys this very moment.
        let silent = self.alive && self.now - c.from > (REPORT_MS * 0.001 * self.rate) as i64;
        if repair.speaking() {
            // Then it was a "t" or a "k".
            return !silent && !repair.holds(channels, self.now, c.from);
        }
        let voice = repair.voice_begins(channels, self.now, c.from);
        !(voice || silent && repair.holds(channels, self.now, c.from))
    }

    fn begin(&mut self, c: &Cover, start: i64) {
        if self.gate == 0.0 && self.tail == 0 {
            self.scramble.begin(&mut self.rng);
        }
        let Some(at) = c.sound else { return };
        // While someone speaks the ear may take a "t" for a key: that is no reason to click.
        let certain = c.kind == Kind::Press || !self.repair.speaking();
        if certain && (at - self.last_sound).abs() > self.samples(REPORT_MS) {
            self.last_sound = at;
            self.sound(at - start);
        }
    }

    /// The covers around the frame at `start` as one stretch, and where the next one begins.
    fn gap(&self, start: i64) -> Option<(core::ops::Range<i64>, i64)> {
        let size = self.repair.size();
        // A short pause between two keys shows how the voice goes on. Without a voice, it only shows how a key fades.
        let free = self.repair.free() * if self.repair.speaking() { 1 } else { 3 };
        let covers = || self.covers.iter().flatten();
        let first = covers().find(|c| c.due && c.from < start + size && start < c.to)?;
        let (mut from, mut to) = (first.from, first.to);
        loop {
            let near = |c: &&Cover| c.from < to + free && c.to > from - free && (c.from < from || c.to > to);
            let Some(c) = covers().find(near) else { break };
            (from, to) = (from.min(c.from), to.max(c.to));
        }
        let next = covers().map(|c| c.from).filter(|f| *f >= to).min();
        Some((from..to, next.unwrap_or(i64::MAX)))
    }

    /// The loudness of the signal while the delay changes.
    fn changing(&mut self) -> f32 {
        if self.change == 0 {
            return 1.0;
        }
        self.change -= 1;
        let (fade, silence) = (self.samples(FADE_MS), self.silence());
        if self.change == fade + silence {
            self.delay = self.next_delay;
            self.repair.clear();
        }
        let left = if self.change > fade {
            self.change - fade - silence
        } else {
            fade - self.change
        };
        (left as f32 / fade as f32).max(0.0)
    }

    #[inline]
    fn sample(&mut self, planes: &mut [&mut [f32]], i: usize) {
        let used = planes.len().min(self.channels.len());
        let mut energy = (0.0, 0.0);
        for (c, plane) in planes.iter().enumerate().take(used) {
            // No sound is as loud as that, and its square would be no number any more.
            let x = if plane[i].is_finite() {
                plane[i].clamp(-1e5, 1e5)
            } else {
                0.0
            };
            self.channels[c].all.write(x);
            let (band, all) = self.detector.energy(c, x);
            energy = (energy.0 + band, energy.1 + all);
        }
        let share = 1.0 / used.max(1) as f32;
        let onset = self.detector.hears((share * energy.0, share * energy.1));
        if self.params.bypass {
            self.covers = [None; 32];
            self.player.clear();
            self.hash.clear();
            self.tail = 0;
        } else {
            match onset {
                Some(Onset::Struck) if self.params.source != TriggerSource::Hook || !self.alive => {
                    self.heard(self.now - self.samples(HEARD_MS), EAR_LEAD_MS);
                }
                Some(Onset::Stirred) if !self.repair.speaking() => {
                    self.stirred(self.now - self.samples(STIRRED_MS));
                }
                _ => {}
            }
            self.invent();
        }
        if self.repair.step() {
            self.frame(used);
        }

        let fade = 1000.0 / (self.rate * FADE_MS);
        let goal = if self.repair.busy() {
            self.gate + fade
        } else {
            self.gate - fade
        };
        self.gate = goal.clamp(0.0, 1.0);
        let gate = self.gate * self.gate * (3.0 - 2.0 * self.gate);
        self.tail = if gate > 0.0 {
            self.samples(TAIL_MS) as u32
        } else {
            self.tail.saturating_sub(1)
        };
        let taps = (self.tail > 0 && self.scrambles()).then(|| self.scramble.step(&mut self.rng));
        let added = self.player.next() + self.hash.next();
        let changing = self.changing();
        let mut peak = 0.0f32;
        for (c, plane) in planes.iter_mut().enumerate().take(used) {
            let channel = &mut self.channels[c];
            let mut y = channel.all.read(self.delay);
            let mut key = 0.0;
            if gate > 0.0 {
                key = gate * (y - self.repair.clean(c));
                peak = peak.max(key.abs());
                y -= key;
            }
            channel.key.write(key);
            channel.past.write(y);
            if let Some(taps) = taps {
                y += SCRAMBLED * self.scramble.read(c, taps, &channel.key);
            }
            plane[i] = if changing == 1.0 {
                y + added
            } else {
                changing * y + added
            };
        }
        // Rises at once and falls over seconds.
        self.loudness = peak.max(self.loudness * (1.0 - 0.2 / self.rate));
        self.now += 1;
    }
}

fn delay_of(rate: f32, p: &Params) -> usize {
    (rate * p.lookahead_ms * 0.001 + 0.5) as usize
}

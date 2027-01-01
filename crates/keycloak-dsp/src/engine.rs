use crate::{
    click::Player,
    detector::{Detector, Onset},
    filters::Line,
    hash::Hash,
    params::{HybridBase, Mode, Params, SharedParams, TriggerSource, LONGEST_DELAY_MS},
    repair::{Kind, Repair, Strike},
    rng::Rng,
    scramble::Scramble,
    shield::{Shield, ShieldMode, GATED_FROM_MS},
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
/// Nobody moves more keys than this during one block, and reading them has to end whatever is written there.
const MOST_REPORTS: usize = 128;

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
    /// Whether it says how loud keys are: not if nothing sounded, and not if nobody pressed it.
    counts: bool,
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
    /// Whether a key was ever reported, and how many were heard since the last report that it should have told of. A
    /// helper that runs but sees no keys must not vouch for a sound being no key.
    reports: bool,
    missed: u32,
    /// Number of the next input sample.
    now: i64,
    quiet_frames: usize,
    cursor: Option<u64>,
    covers: [Option<Cover>; 32],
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
    /// How loud the artificial click is.
    click: f32,
    shield: Shield,
    /// How loud the invented keystrokes of the shield are. It stays what it was when the cover began: otherwise they
    /// would get louder with every hard key that is really pressed under it.
    flood: f32,
    /// Whether the helper is there at all.
    helper: bool,
}

/// After so many keys in a silent room that were heard and not reported, the helper counts as blind until it reports
/// one again.
const MISSED: u32 = 3;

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
            reports: false,
            missed: 0,
            now: 0,
            quiet_frames: 0,
            cursor: None,
            covers: [None; 32],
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
            click: level_of(&params),
            shield: Shield::new(rate, (seed ^ seed >> 32) as u32),
            flood: level_of(&params),
            helper: true,
        }
    }

    /// What the helper says about this moment: whether it is there, so that its reports of keys count, and whether a
    /// password is being typed. Without a call, it counts as there, and no password is typed.
    pub fn set_helper(&mut self, there: bool, shield: ShieldMode) {
        self.helper = there;
        if !there && shield == ShieldMode::Normal {
            self.shield.helper_lost(self.now);
        }
        self.shield.tell(shield);
    }

    /// The reports come from another place from now on: those of the old one are not looked at any more.
    pub fn forget_reports(&mut self) {
        self.cursor = None;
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
        self.quiet_frames = 0;
        self.detector.clear();
        self.repair.clear();
        self.player.clear();
        self.hash.clear();
        self.repair.forget_room();
        self.covers = [None; 32];
        self.shield.clear();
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
        if p.click_db != self.params.click_db {
            self.click = level_of(&p);
        }
        self.repair.set_strict(p.strict);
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
        let sees = self.helper && bus.alive() && self.missed < MISSED;
        let frames = planes.iter().map(|p| p.len()).min().unwrap_or(0);
        // Whoever does not see the keys, or cannot cover one from its beginning, covers all of the time a password
        // field has the keyboard.
        let whole = self.params.shield_whole || !sees || (self.delay as i64) < self.samples(GATED_FROM_MS);
        let out = self.now - self.delay as i64;
        self.shield
            .block(self.now, frames, out, &self.params, whole, &mut self.rng);
        let previous = self.cursor;
        self.read_bus(bus, time_ns, frames);
        // Only what reports keys can say that a sound was none.
        self.alive = sees && self.reports && self.params.source != TriggerSource::Audio;
        // Only exact digital silence can be left in place. Drain the delay, repair frames and
        // fades first. Read reports and focus on every block, including the first non-silent one.
        if self.params.mode == Mode::Mute
            && !self.params.test
            && self.change == 0
            && previous == self.cursor
            && self.shield.idle(out)
            && self.covers.iter().all(Option::is_none)
            && planes.len() == self.channels.len()
            && planes.iter().all(|p| p.iter().all(|&x| x == 0.0))
        {
            if self.quiet_frames >= self.samples(800.0) as usize && !self.repair.busy() && self.tail == 0 {
                self.now += frames as i64;
                self.loudness *= libm::powf(1.0 - 0.2 / self.rate, frames as f32);
                return;
            }
            self.quiet_frames = self.quiet_frames.saturating_add(frames);
        } else {
            self.quiet_frames = 0;
        }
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
        for _ in 0..MOST_REPORTS {
            let Some((time, pressed)) = bus.next(&mut cursor) else {
                break;
            };
            if !self.helper {
                continue;
            }
            let apart = time.wrapping_sub(time_ns) as i64;
            // By another clock: it was just now.
            let place = if apart.unsigned_abs() > OTHER_CLOCK_NS {
                frames as i64
            } else {
                (apart as f64 * 1e-9 * f64::from(self.rate)) as i64
            };
            let at = self.now + place;
            // A password is covered whatever else is switched off.
            self.shield.key(at, self.now - self.delay as i64, &mut self.rng);
            if self.params.source == TriggerSource::Audio || self.params.bypass {
                continue;
            }
            (self.reports, self.missed) = (true, 0);
            self.reported(at, pressed);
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
            counts: true,
        });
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
        let same = |c: &Cover| c.kind == Kind::Heard && !c.due && (c.from - at).abs() < lead;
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
            counts: !self.params.test,
        });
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
            last.counts &= new.counts;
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
        let level = self.click;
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
                c.counts &= self.repair.audible(self.now, c.from, used);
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
        let speaking = self.repair.speaking();
        let longest = if speaking { LONGEST.0 } else { LONGEST.1 };
        let (longest, more) = (self.samples(longest * FADING * self.params.window_ms), size / 2);
        for k in 0..self.covers.len() {
            let Some(mut c) = self.covers[k].filter(|c| c.due && !c.over) else {
                continue;
            };
            let heard_out = self.repair.heard_out(c.to);
            let others = || self.covers.iter().flatten();
            // What ends inside another cover needs no answer of its own.
            if heard_out > until || others().any(|o| o.from <= c.to && c.to < o.to) {
                continue;
            }
            let next = others().map(|o| o.from).filter(|from| *from > c.to).min();
            match next.filter(|next| *next < heard_out && !speaking) {
                // Too close to the next key to hear whether this one still sounds.
                Some(next) => (c.to, c.over) = (next, true),
                // One step at a time: each one takes some work.
                None => {
                    c.over = c.to + more >= c.from + longest
                        || !self.repair.rings(&self.channels[..used], self.now, c.to);
                    c.to += if c.over { 0 } else { more };
                }
            }
            self.covers[k] = Some(c);
        }
        let gap = self.gap(start);
        self.repair
            .begin(&self.channels[..used], self.now, until, start, gap);
        let mut strikes = [Strike {
            kind: Kind::Heard,
            from: i64::MAX / 2,
            counts: false,
        }; 32];
        for (s, c) in strikes.iter_mut().zip(self.covers.iter().flatten()) {
            *s = Strike {
                kind: c.kind,
                from: c.from,
                counts: c.counts,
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
        if c.kind != Kind::Heard {
            return true;
        }
        let (channels, repair) = (&self.channels[..used], &mut self.repair);
        if !repair.speaking() {
            let key = !repair.voice_begins(self.now, c.from, used);
            // Long enough ago that the system would have told of it.
            let told = self.now - c.from <= (REPORT_MS * 0.001 * self.rate) as i64;
            self.missed = self.missed.saturating_add(u32::from(key && self.alive && !told));
            return key;
        }
        // The system would have reported a key by now, unless it began to hide the keys this very moment. It was a "t"
        // or a "k".
        let silent = self.alive && self.now - c.from > (REPORT_MS * 0.001 * self.rate) as i64;
        !silent && !repair.holds(channels, self.now, c.from)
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
        // What is covered already stays so: it has not come out yet.
        if !self.params.bypass {
            // Without the reports, the ear is better than nothing.
            let by_ear = self.params.source != TriggerSource::Hook || !self.alive;
            match onset.filter(|_| by_ear) {
                Some(Onset::Struck) => self.heard(self.now - self.samples(HEARD_MS), EAR_LEAD_MS),
                // Whether reported or not: in a silent room there is nothing to lose.
                Some(Onset::Stirred) if !self.repair.speaking() => {
                    self.heard(self.now - self.samples(STIRRED_MS), STIRRED_LEAD_MS);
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
        let (kept, flood) = self.shield.next(self.now - self.delay as i64);
        if kept == 1.0 {
            self.flood = if self.loudness > 0.0 {
                self.loudness
            } else {
                self.click
            };
        }
        let flood = flood * self.flood;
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
            let out = if changing == 1.0 {
                y + added
            } else {
                changing * y + added
            };
            // Untouched unless a password is typed.
            plane[i] = if kept == 1.0 { out } else { kept * out + flood };
        }
        // Rises at once and falls over seconds.
        self.loudness = peak.max(self.loudness * (1.0 - 0.2 / self.rate));
        self.now += 1;
    }
}

fn delay_of(rate: f32, p: &Params) -> usize {
    (rate * p.lookahead_ms * 0.001 + 0.5) as usize
}

fn level_of(p: &Params) -> f32 {
    libm::powf(10.0, p.click_db / 20.0)
}

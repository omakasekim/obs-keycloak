use crate::{engine::Channel, fft::Fft, filters::Line, rng::Rng};
use alloc::{vec, vec::Vec};
use core::{f32::consts::PI, ops::Range};

/// Frames that are remembered.
const ROWS: usize = 32;
const BANDS: usize = 24;
/// How long the sound of a key is followed, in steps between two frames.
const AGES: usize = 128;
/// A key counts as heard at this age, about 64 ms: even the shortest cover lasts that long.
const COUNTED: usize = 24;
/// From so many keys on, their loudness is known.
const KNOWN: u32 = 4;
/// A key may sound this many steps earlier or later than usual, about 16 ms.
const LATE: usize = 6;
/// The voice next to a gap is judged by this much sound, and carried on from this much.
const BESIDE_MS: f32 = 40.0;
/// This much sound has to fit when the voice is carried on.
const FIT_MS: f32 = 12.0;
/// The voice is repeated at this distance at least, or it would buzz.
const NEAR_MS: f32 = 8.0;
/// The voice is carried on over this much at most. After that it goes on from what came out.
const PIECE_MS: f32 = 100.0;
/// A band this far (as power) above the noise of the room belongs to the voice.
const VOICED: f32 = 8.0;
/// The voice and the room are judged by so many frames, 40 ms.
const JUDGED: usize = 15;
/// Over a second, the noise of a room is on average less than so many times as loud (as power) as its softest moment.
/// A voice comes and goes.
const STEADY: f32 = 4.0;
/// How loud the room was is remembered every so many frames, and so many times: for a third of a second.
const NOTED: usize = 8;
const NOTES: usize = 16;
/// Next to a voice, only what rises this far above the loudest moment of the voice nearby may be a key: up to the
/// first number nothing is replaced, from the second one on everything. A key that does not rise above the voice is
/// hidden by it.
const RISEN: (f32, f32) = (2.0, 3.0);
/// And what is this much louder than keys are at that moment is no key after all. Only while someone speaks: in
/// silence everything is replaced, however loud.
const NO_KEY: (f32, f32) = (4.0, 8.0);
/// What is so much louder than keys are at that moment, and holds, is a voice.
const SURELY_VOICE: f32 = 5.0;
/// While a key fades, a voice does not fall below this share of its level.
const HOLDS: f32 = 0.5;
/// Keys are as loud as soft ones usually are, or as this share of the hard ones. Later than [`COUNTED`] only the
/// latter counts: a key has little left to say by then, and a voice has more to lose.
const HARD: f32 = 0.25;
/// With so many bands above the noise of the room, someone speaks.
const SPEAKS: usize = 4;
/// Frames between the looks at what comes, about 27 ms.
const AHEAD: usize = 10;
/// While the keyboard is not known: what rises this far above the loudest moment of the voice nearby is the key.
const VISIBLE: f32 = 1.6;
/// Frames that have nothing to do with each other add up to half the level of a steady sound.
const LOOSE: f32 = 2.0;
/// A sound that holds on this long after it began is a voice, not a key.
const HOLD_MS: f32 = 25.0;
/// In a silent room there is time to look so many times, always as long after the last one.
const LOOKS: usize = 8;

/// What made a sound. Each sounds different, and is known from another moment on.
#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    /// A key went down, and the system reported it.
    Press = 0,
    Release = 1,
    /// Only heard.
    Heard = 2,
}
const KINDS: usize = 3;

/// A key: what it is, and the sample from which on it may sound.
#[derive(Clone, Copy)]
pub struct Strike {
    pub kind: Kind,
    pub from: i64,
}

/// Takes the sound of a key out of the microphone signal and puts back what the voice did meanwhile.
///
/// Works like the restoration of an old record: the moment of the key is a gap, with sound on both sides of it.
///
/// * While nobody speaks, all of it is replaced by noise as loud as the room.
/// * While someone does, what is far louder than a key can be, frequency by frequency, is the voice and stays as it
///   is, and so does what is no louder than the voice next to the gap. The rest is replaced by the voice carried on
///   from both sides.
///
/// Neither kind of filling depends on what the microphone heard during the gap. How loud keys are, it learns from
/// this keyboard while nobody speaks: one average for all keys, by frequency and time. Every channel learns for
/// itself, because the microphone may be on one of them only.
pub struct Repair {
    size: usize,
    hop: usize,
    bins: usize,
    fft: Fft,
    window: Vec<f32>,
    edges: [usize; BANDS + 1],
    /// So many bands lie below half the sample rate. The others are empty.
    real: usize,
    beside: usize,
    fit: usize,
    near: usize,
    piece: usize,
    hold: i64,
    rise: f32,
    /// Less than this in a band is digital silence.
    mute: f32,
    /// No room is softer than the first number, and more than the second one is no noise of a room.
    room: (f32, f32),
    /// Frames left of the present second.
    second: u32,
    frames_per_second: u32,
    /// The first sample of each remembered frame.
    starts: [i64; ROWS],
    row: usize,
    place: usize,
    re: Vec<f32>,
    im: Vec<f32>,
    /// What each frequency of the frame counts, compared with a steady sound.
    counts: Vec<f32>,
    left_re: Vec<f32>,
    left_im: Vec<f32>,
    right_re: Vec<f32>,
    right_im: Vec<f32>,
    gap: Range<i64>,
    /// Where the whole gap begins, of which `gap` may be a later piece.
    gap_from: i64,
    /// Whether the sound after the gap can be used.
    both: bool,
    /// How many of the frames that still sound were filled.
    busy: u32,
    sides: Vec<Side>,
}

/// What the microphone hears in one band: the mean power and the level of the loudest frequency.
#[derive(Clone, Copy, Default)]
struct Heard {
    power: f32,
    level: f32,
}

/// One channel.
struct Side {
    /// Levels by frequency of what came out.
    levels: Vec<f32>,
    power: [[f32; BANDS]; ROWS],
    /// What the microphone hears in the frames to come, and where these begin.
    coming: [[Heard; BANDS]; ROWS],
    coming_at: [i64; ROWS],
    /// Up to where someone surely speaks.
    speaks_to: i64,
    /// The noise of the room, and the softest moment and the sum of this second.
    floor: [f32; BANDS],
    lowest: [f32; BANDS],
    sum: [f32; BANDS],
    known: bool,
    /// The noise of the room during the last third of a second.
    notes: [[f32; BANDS]; NOTES],
    note: usize,
    now: [f32; BANDS],
    /// How loud soft keys are and how loud hard ones, and how many were heard.
    usual_key: Vec<[[f32; AGES]; BANDS]>,
    hard_key: Vec<[[f32; AGES]; BANDS]>,
    known_key: [[u32; BANDS]; KINDS],
    /// Usual and highest levels before and after the gap.
    usual: [Vec<f32>; 2],
    peak: [Vec<f32>; 2],
    voiced: [bool; BANDS],
    /// The voice carried on from before the gap, and backwards from after it, and whether each has a melody.
    left: Vec<f32>,
    right: Vec<f32>,
    tone: [bool; 2],
    out: Vec<f32>,
}

impl Repair {
    pub fn new(rate: f32, channels: usize) -> Self {
        // The largest power of two within 12 ms: 512 samples at 48 kHz.
        let size: usize = 1 << ((rate * 0.012) as usize).ilog2();
        let (hop, bins) = (size / 4, size / 2 + 1);
        let mut edges = [0; BANDS + 1];
        let mut hz = 0.0f32;
        for b in 1..BANDS {
            hz += (hz * 0.19).max(280.0);
            edges[b] = ((hz * size as f32 / rate) as usize).clamp(edges[b - 1], bins);
        }
        edges[BANDS] = bins;
        let samples = |ms: f32| (ms * 0.001 * rate) as usize;
        let (beside, piece) = (samples(BESIDE_MS), samples(PIECE_MS));
        let side = || Side {
            levels: vec![0.0; ROWS * bins],
            power: [[0.0; BANDS]; ROWS],
            coming: [[Heard::default(); BANDS]; ROWS],
            coming_at: [i64::MIN; ROWS],
            speaks_to: i64::MIN,
            // Noise of -70 dBFS, until the room is known.
            floor: [1e-7 * size as f32 / 2.0; BANDS],
            known: false,
            notes: [[1e-7 * size as f32 / 2.0; BANDS]; NOTES],
            note: 0,
            lowest: [f32::INFINITY; BANDS],
            sum: [0.0; BANDS],
            now: [0.0; BANDS],
            usual_key: vec![[[0.0; AGES]; BANDS]; KINDS],
            hard_key: vec![[[0.0; AGES]; BANDS]; KINDS],
            known_key: [[0; BANDS]; KINDS],
            usual: [vec![0.0; bins], vec![0.0; bins]],
            peak: [vec![0.0; bins], vec![0.0; bins]],
            voiced: [false; BANDS],
            left: vec![0.0; beside + piece + 2 * size],
            right: vec![0.0; piece + 2 * size + beside],
            tone: [false; 2],
            out: vec![0.0; size],
        };
        Self {
            size,
            hop,
            bins,
            fft: Fft::new(size),
            window: (0..size)
                .map(|i| libm::sinf(PI * (i as f32 + 0.5) / size as f32))
                .collect(),
            real: (0..BANDS).filter(|b| edges[*b] < edges[b + 1]).count(),
            edges,
            beside,
            fit: samples(FIT_MS),
            near: samples(NEAR_MS),
            piece,
            hold: samples(HOLD_MS) as i64,
            // 3 dB per second.
            rise: libm::powf(10.0, 0.3 * hop as f32 / rate),
            // Noise of -110 dBFS.
            mute: 1e-11 * size as f32 / 2.0,
            // Of -85 and of -50 dBFS.
            room: (3e-9 * size as f32 / 2.0, 1e-5 * size as f32 / 2.0),
            second: 0,
            frames_per_second: (rate / hop as f32) as u32,
            starts: [i64::MIN / 2; ROWS],
            row: 0,
            place: hop - 1,
            re: vec![0.0; size],
            im: vec![0.0; size],
            counts: vec![1.0; bins],
            left_re: vec![0.0; size],
            left_im: vec![0.0; size],
            right_re: vec![0.0; size],
            right_im: vec![0.0; size],
            gap: 0..0,
            gap_from: 0,
            both: false,
            busy: 0,
            sides: (0..channels).map(|_| side()).collect(),
        }
    }

    /// Moves on by one sample. True when the next frame is due.
    #[inline]
    pub fn step(&mut self) -> bool {
        self.place = (self.place + 1) % self.hop;
        self.place == 0
    }

    pub fn size(&self) -> i64 {
        self.size as i64
    }

    /// The least sound that has to lie between two gaps, or they are one.
    pub fn free(&self) -> i64 {
        self.size.max(self.fit + 2 * self.near) as i64
    }

    /// Whether anything that comes out now was repaired.
    #[inline]
    pub fn busy(&self) -> bool {
        self.busy > 0
    }

    /// The spectrum of a piece of `line` that begins `ago` samples back.
    fn look(&mut self, line: &Line, ago: usize) {
        for (i, w) in self.window.iter().enumerate() {
            self.re[i] = w * line.read(ago - i);
            self.im[i] = 0.0;
        }
        self.fft.run(&mut self.re, &mut self.im);
    }

    fn level(&self, f: usize) -> f32 {
        libm::sqrtf(self.re[f] * self.re[f] + self.im[f] * self.im[f])
    }

    fn band_power(&self, b: usize) -> f32 {
        let (from, to) = (self.edges[b], self.edges[b + 1]);
        let sum: f32 = (from..to)
            .map(|f| self.re[f] * self.re[f] + self.im[f] * self.im[f])
            .sum();
        sum / (to - from).max(1) as f32
    }

    /// Whether the sound that struck at `at` goes on like a voice instead of dying away.
    pub fn holds(&mut self, channels: &[Channel], now: i64, at: i64) -> bool {
        if at + 2 * self.hold + self.size() > now + 1 {
            return false;
        }
        let (mut risen, mut held) = (0, 0);
        for (c, channel) in channels.iter().enumerate() {
            let mut power = [[0.0f32; BANDS]; 3];
            for (k, power) in power.iter_mut().enumerate() {
                self.look(&channel.all, (now - at - k as i64 * self.hold) as usize);
                (0..BANDS).for_each(|b| power[b] = self.band_power(b));
            }
            let side = &self.sides[c];
            for b in (0..BANDS).filter(|b| power[0][*b] > 4.0 * side.now[*b].max(side.floor[*b])) {
                risen += 1;
                held += u32::from(power[1][b].min(power[2][b]) > 0.3 * power[0][b]);
            }
        }
        2 * held > risen
    }

    /// Whether a sound that began at `at` in a silent room is a voice. That goes on in several bands, or holds one
    /// tone, while a key is loud only for moments: when it is touched, when it hits the bottom, and when it comes up.
    /// The more of what comes is known, the surer the answer. If it is less than a tenth of a second, it counts as a
    /// key.
    pub fn voice_begins(&mut self, channels: &[Channel], now: i64, at: i64) -> bool {
        let known = (now + 1 - at - self.size()) / self.hold;
        let looks = known.clamp(0, LOOKS as i64) as usize;
        if looks < LOOKS / 2 {
            return false;
        }
        let (mut voiced, mut tone) = (0, false);
        for (c, channel) in channels.iter().enumerate() {
            let mut power = [[0.0f32; BANDS]; LOOKS];
            for (k, power) in power[..looks].iter_mut().enumerate() {
                self.look(&channel.all, (now - at - (k as i64 + 1) * self.hold) as usize);
                (0..BANDS).for_each(|b| power[b] = self.band_power(b));
            }
            let most: [f32; BANDS] = core::array::from_fn(|b| power.iter().fold(0.0, |m, p| p[b].max(m)));
            let loudest = most.iter().copied().fold(0.0, f32::max);
            let side = &self.sides[c];
            // The lowest band hums on after a key.
            for b in (1..BANDS).filter(|b| most[*b] > (VOICED * side.floor[*b]).max(1e-3 * loudest)) {
                let loud = power[..looks].iter().filter(|p| p[b] > most[b] / 16.0).count();
                voiced += usize::from(8 * loud >= 5 * looks);
                // It may swell at first.
                tone |= most[b] > 0.1 * loudest && power[2..looks].iter().all(|p| p[b] > most[b] / 4.0);
            }
        }
        tone || voiced >= SPEAKS * channels.len()
    }

    /// Whether a key still sounds at `at`: louder than the room was before it, and not like a voice, which holds in
    /// several bands. While nobody spoke before, anything else is the key: the desk hums on, up and down, long after
    /// the rest is over. Next to a voice, it has to fade.
    pub fn rings(&mut self, channels: &[Channel], now: i64, at: i64) -> bool {
        let (mut fading, mut holding, mut voiced) = (0, 0, 0);
        for (c, channel) in channels.iter().enumerate() {
            let mut power = [[0.0f32; BANDS]; 2];
            for (power, later) in power.iter_mut().zip([0, self.followed()]) {
                self.look(&channel.all, (now - at - later) as usize);
                (0..BANDS).for_each(|b| power[b] = self.band_power(b));
            }
            let [first, second] = power;
            let both: [f32; BANDS] = core::array::from_fn(|b| first[b] + second[b]);
            let loudest = both.iter().copied().fold(0.0, f32::max);
            let side = &self.sides[c];
            for b in 0..BANDS {
                let usual = side.now[b];
                if both[b] < 6.0 * usual.max(side.floor[b]) {
                    continue;
                }
                if second[b] > 0.7 * first[b] {
                    holding += 1;
                    // 30 dB below the loudest band, it may be nothing but what the window lets through of that one.
                    voiced += usize::from(both[b] > 1e-3 * loudest);
                } else if usual < VOICED * side.floor[b] {
                    fading += 1;
                }
            }
        }
        if self.speaking() {
            fading > 3 * holding
        } else {
            fading + holding > 0 && voiced < SPEAKS * channels.len()
        }
    }

    /// How much sound after `at` [`Self::rings`] listens to, less one frame.
    fn followed(&self) -> i64 {
        3 * self.size as i64
    }

    /// Up to where the sound has to be known to say whether a key still rings at `at`.
    pub fn heard_out(&self, at: i64) -> i64 {
        at + self.followed() + self.size as i64
    }

    /// Begins the frame whose first sample is number `start`. `gap` is the stretch around it that belongs to keys,
    /// and where the next one begins. Up to `until` all keys are known.
    pub fn begin(
        &mut self,
        channels: &[Channel],
        now: i64,
        until: i64,
        start: i64,
        gap: Option<(Range<i64>, i64)>,
    ) {
        self.row = (self.row + 1) % ROWS;
        self.starts[self.row] = start;
        self.busy = self.busy.saturating_sub(1);
        self.second = self.second.checked_sub(1).unwrap_or(self.frames_per_second);
        let Some((gap, next)) = gap else {
            self.gap = 0..0;
            return;
        };
        self.busy = (self.size / self.hop) as u32;
        let known = until.min(next) - gap.end;
        let both = known >= self.free();
        let new = self.gap.is_empty()
            || gap.start >= self.gap.end
            || gap.start < self.gap_from
            || start > self.gap.start + self.piece as i64;
        let from = if new { gap.start.max(start) } else { self.gap.start };
        let other = new || gap.end != self.gap.end || both != self.both;
        self.gap = from..gap.end;
        self.gap_from = gap.start;
        self.both = both;
        for (c, channel) in channels.iter().enumerate() {
            if new {
                self.carry_on(c, channel, now, start);
            }
            if other && both {
                self.carry_back(c, channel, now, known as usize);
            }
        }
    }

    /// What the voice before the gap would have gone on to do.
    fn carry_on(&mut self, c: usize, channel: &Channel, now: i64, start: i64) {
        let (beside, fit) = (self.beside, self.fit);
        let side = &mut self.sides[c];
        for (i, left) in side.left[..beside].iter_mut().enumerate() {
            let at = self.gap.start - beside as i64 + i as i64;
            *left = if at < start {
                channel.past.read((start - 1 - at) as usize)
            } else {
                channel.all.read((now - at) as usize)
            };
        }
        let left = &side.left;
        let (lag, tone) = best_lag(self.near..beside - fit, |lag| {
            likeness(
                &left[beside - fit..beside],
                &left[beside - fit - lag..beside - lag],
            )
        });
        side.tone[0] = tone;
        for i in beside..side.left.len() {
            side.left[i] = side.left[i - lag];
        }
        // How loud it was: in all frames that end before the gap.
        let (usual, peak) = (&mut side.usual[0], &mut side.peak[0]);
        usual.fill(0.0);
        peak.fill(0.0);
        let last = self.gap.start - self.size as i64;
        let mut count = 0.0f32;
        for (row, at) in self.starts.iter().enumerate() {
            if *at > last || *at <= last - beside as i64 || row == self.row {
                continue;
            }
            let levels = &side.levels[row * self.bins..][..self.bins];
            for ((level, usual), peak) in levels.iter().zip(usual.iter_mut()).zip(peak.iter_mut()) {
                *usual += level * level;
                *peak = peak.max(*level);
            }
            count += 1.0;
        }
        usual
            .iter_mut()
            .for_each(|u| *u = libm::sqrtf(*u / count.max(1.0)));
    }

    /// What the voice after the gap would have done before. `known` samples of it are there.
    fn carry_back(&mut self, c: usize, channel: &Channel, now: i64, known: usize) {
        let (size, fit) = (self.size, self.fit);
        let (first, rest) = (self.piece + 2 * size, self.beside.min(known));
        let ago = (now - self.gap.end) as usize;
        let side = &mut self.sides[c];
        for i in 0..rest {
            side.right[first + i] = channel.all.read(ago - i);
        }
        let right = &side.right;
        let (lag, tone) = best_lag(self.near..rest - fit, |lag| {
            likeness(&right[first..first + fit], &right[first + lag..first + lag + fit])
        });
        side.tone[1] = tone;
        for i in (0..first).rev() {
            side.right[i] = side.right[i + lag];
        }
        side.usual[1].fill(0.0);
        side.peak[1].fill(0.0);
        let frames = (rest - size) / self.hop + 1;
        for k in 0..frames {
            self.look(&channel.all, ago - k * self.hop);
            for f in 0..self.bins {
                let level = self.level(f);
                let side = &mut self.sides[c];
                side.usual[1][f] += level * level / frames as f32;
                side.peak[1][f] = side.peak[1][f].max(level);
            }
        }
        self.sides[c].usual[1]
            .iter_mut()
            .for_each(|u| *u = libm::sqrtf(*u));
    }

    /// Works on the frame of one channel, `delay` samples behind the microphone.
    pub fn frame(&mut self, c: usize, all: &Line, delay: usize, strikes: &[Strike], rng: &mut Rng) {
        let (size, bins, row) = (self.size, self.bins, self.row);
        let start = self.starts[row];
        let touched = self.gap.start < start + self.size() && start < self.gap.end;
        let speaks = touched && self.speaks(c, all, start, delay, strikes);
        self.look(all, delay);
        self.counts.fill(1.0);
        if touched {
            self.fill(c, start, strikes, speaks, rng);
        }
        for f in 0..bins {
            let level = self.counts[f] * self.level(f);
            self.sides[c].levels[row * bins + f] = level;
        }
        self.listen(c);

        // Back to sound. The upper half mirrors the lower one.
        self.im[0] = 0.0;
        self.im[bins - 1] = 0.0;
        for f in 1..bins - 1 {
            self.re[size - f] = self.re[f];
            self.im[size - f] = -self.im[f];
        }
        self.fft.run(&mut self.im, &mut self.re);
        let out = &mut self.sides[c].out;
        out.copy_within(self.hop.., 0);
        out[size - self.hop..].fill(0.0);
        let scale = 0.5 / size as f32;
        for ((out, w), x) in out.iter_mut().zip(&self.window).zip(&self.re) {
            *out += scale * w * x;
        }
    }

    /// Learns from what comes out how loud the room is, and which bands are louder than that.
    fn listen(&mut self, c: usize) {
        let (bins, row, tick) = (self.bins, self.row, self.second == 0);
        let side = &mut self.sides[c];
        let (mut heard, mut silent) = (false, true);
        for b in (0..BANDS).filter(|b| self.edges[*b] < self.edges[b + 1]) {
            side.power[row][b] = band_mean(&side.levels[row * bins..][..bins], &self.edges, b);
            silent &= side.power[row][b] <= self.mute;
            let (mut sum, mut least) = (0.0, f32::INFINITY);
            for k in 0..JUDGED {
                let power = side.power[(row + ROWS - k) % ROWS][b];
                (sum, least) = (sum + power, least.min(power));
            }
            let usual = sum / JUDGED as f32;
            side.now[b] = usual;
            // Digital silence says nothing about the room.
            if least <= self.mute {
                continue;
            }
            heard = true;
            side.lowest[b] = side.lowest[b].min(usual);
            side.sum[b] += usual;
            let floor = side.floor[b];
            let floor = if !side.known {
                // The first sound may be a voice, which is louder than any room.
                usual.min(self.room.1)
            } else if usual < floor {
                floor + 0.2 * (usual - floor)
            } else {
                floor * self.rise
            };
            side.floor[b] = floor.max(self.room.0);
        }
        if heard && !side.known {
            side.known = true;
            side.notes = [side.floor; NOTES];
        }
        if silent {
            // A noise gate or a switch faded the sound out. What was heard meanwhile was not the room.
            side.floor = side.notes[(side.note + 1) % NOTES];
            side.notes = [side.floor; NOTES];
        } else if row % NOTED == 0 {
            side.note = (side.note + 1) % NOTES;
            side.notes[side.note] = side.floor;
        }
        if tick {
            // Loud in all bands and steady for a second: that is no voice. The room, or the microphone, got louder.
            let steady = STEADY * self.frames_per_second as f32;
            let risen = |b: &usize| {
                let lowest = side.lowest[*b];
                lowest.is_finite() && lowest > VOICED * side.floor[*b] && side.sum[*b] < steady * lowest
            };
            if 4 * (0..BANDS).filter(risen).count() > 3 * self.real {
                for (floor, lowest) in side.floor.iter_mut().zip(side.lowest) {
                    *floor = if lowest.is_finite() { lowest } else { *floor };
                }
            }
            side.lowest = [f32::INFINITY; BANDS];
            side.sum = [0.0; BANDS];
        }
        for b in 0..BANDS {
            side.voiced[b] = side.now[b] > VOICED * side.floor[b];
        }
    }

    /// Whether someone speaks during the frame at `start`, or begins to right after it. Looks three times at the
    /// next tenth of a second: a voice is louder than keys can be in several bands, and holds.
    fn speaks(&mut self, c: usize, all: &Line, start: i64, delay: usize, strikes: &[Strike]) -> bool {
        if 3 * AHEAD * self.hop + self.size > delay {
            return false;
        }
        let mut bands = [true; BANDS];
        for k in 1..=3 {
            let ahead = k * AHEAD * self.hop;
            let (row, at) = ((self.row + k * AHEAD) % ROWS, start + ahead as i64);
            if self.sides[c].coming_at[row] != at {
                self.look(all, delay - ahead);
                let heard = core::array::from_fn(|b| Heard {
                    power: self.band_power(b),
                    level: (self.edges[b]..self.edges[b + 1]).fold(0.0, |m, f| self.level(f).max(m)),
                });
                self.sides[c].coming[row] = heard;
                self.sides[c].coming_at[row] = at;
            }
            let Some(usual) = self.usual_at(c, at, strikes) else {
                return false;
            };
            let side = &self.sides[c];
            let first = &side.coming[(self.row + AHEAD) % ROWS];
            for (b, speaks) in bands.iter_mut().enumerate() {
                let now = side.coming[row][b];
                *speaks &= now.power > VOICED * side.floor[b]
                    && now.level > SURELY_VOICE * usual[b]
                    && now.level > HOLDS * first[b].level;
            }
        }
        let side = &mut self.sides[c];
        if bands.iter().filter(|b| **b).count() >= SPEAKS {
            side.speaks_to = start + (3 * AHEAD * self.hop + self.size) as i64;
        }
        start < side.speaks_to
    }

    /// Which keys may sound in the frame at `start`, and at which age: counted from where the key enters its end.
    fn ages<'a>(&self, start: i64, strikes: &'a [Strike]) -> impl Iterator<Item = (usize, usize)> + 'a {
        let (end, hop) = (start + self.size as i64, self.hop as i64);
        strikes
            .iter()
            .map(move |s| (s.kind as usize, (end - s.from).div_euclid(hop)))
            .filter(|(_, age)| (0..AGES as i64).contains(age))
            .map(|(kind, age)| (kind, age as usize))
    }

    /// How loud keys are, by band, in the frame at `start`, and shortly before and after it: no key is quite on time.
    /// None if too little is known about this keyboard.
    fn usual_at(&self, c: usize, start: i64, strikes: &[Strike]) -> Option<[f32; BANDS]> {
        let side = &self.sides[c];
        let mut usual = [0.0f32; BANDS];
        let mut known = [true; BANDS];
        for (kind, age) in self.ages(start, strikes) {
            let ages = age.saturating_sub(LATE)..(age + LATE + 1).min(AGES);
            for b in 0..BANDS {
                known[b] &= side.known_key[kind][b] >= KNOWN;
                let (soft, hard) = (&side.usual_key[kind][b], &side.hard_key[kind][b]);
                for a in ages.clone() {
                    let soft = if a <= COUNTED { soft[a] } else { 0.0 };
                    usual[b] = usual[b].max(soft).max(HARD * hard[a]);
                }
            }
        }
        if known.iter().filter(|k| **k).count() < self.real / 3 {
            return None;
        }
        // Where the voice never stops, a key may be as loud as anywhere else.
        let most = (0..BANDS)
            .filter(|b| known[*b])
            .map(|b| usual[b])
            .fold(0.0, f32::max);
        (0..BANDS).filter(|b| !known[*b]).for_each(|b| usual[b] = most);
        Some(usual)
    }

    /// Replaces in the frame at `start` whatever may belong to a key.
    fn fill(&mut self, c: usize, start: i64, strikes: &[Strike], speaks: bool, rng: &mut Rng) {
        let (size, first) = (self.size, (self.piece + 2 * self.size) as i64);
        let (from, to) = (self.gap.start, self.gap.end);
        let both = self.both && start >= to - first;
        let side = &self.sides[c];
        for i in 0..size {
            let at = start + i as i64;
            self.left_re[i] = self.window[i] * side.left[(at - from + self.beside as i64) as usize];
            self.right_re[i] = if both {
                self.window[i] * side.right[(at - to + first) as usize]
            } else {
                0.0
            };
        }
        self.left_im.fill(0.0);
        self.right_im.fill(0.0);
        self.fft.run(&mut self.left_re, &mut self.left_im);
        if both {
            self.fft.run(&mut self.right_re, &mut self.right_im);
        }
        // From one side of the gap to the other.
        let way = (start + size as i64 / 2 - from) as f32 / (to - from) as f32;
        let way = if both { way.clamp(0.0, 1.0) } else { 0.0 };
        let mix = |pair: &[Vec<f32>; 2], f: usize| (1.0 - way) * pair[0][f] + way * pair[1][f];

        let mut voiced = [false; BANDS];
        let mut level = [0.0f32; BANDS];
        let mut rise = [0.0f32; BANDS];
        for b in 0..BANDS {
            let mut power = band_mean(&side.usual[0], &self.edges, b);
            if both {
                power = power.max(band_mean(&side.usual[1], &self.edges, b));
            }
            voiced[b] = power > VOICED * side.floor[b];
            for f in self.edges[b]..self.edges[b + 1] {
                let mut peak = around(&side.peak[0], f);
                if both {
                    peak = peak.max(around(&side.peak[1], f));
                }
                level[b] = level[b].max(self.level(f));
                rise[b] = rise[b].max(self.level(f) - VISIBLE * peak);
            }
        }
        let speaking = speaks || voiced.iter().filter(|v| **v).count() >= SPEAKS;
        let known = self.usual_at(c, start, strikes);
        let usual = known.unwrap_or(rise);
        self.learn(c, start, strikes, &level, &voiced, speaking);
        let side = &self.sides[c];
        for b in 0..BANDS {
            for f in self.edges[b]..self.edges[b + 1] {
                let there = self.level(f);
                let share = there / usual[b].max(1e-12);
                let mut part = 1.0;
                // While the keyboard is not known, only what sticks out of a voice can be told from it.
                if speaking && (voiced[b] || known.is_some()) {
                    part -= ramp(share, NO_KEY);
                    if voiced[b] {
                        let mut peak = around(&side.peak[0], f);
                        if both {
                            peak = peak.max(around(&side.peak[1], f));
                        }
                        part *= ramp(there / peak.max(1e-12), RISEN);
                    }
                }
                if part == 0.0 {
                    continue;
                }
                let left = (self.left_re[f], self.left_im[f]);
                let right = (self.right_re[f], self.right_im[f]);
                let size_of = |(re, im): (f32, f32)| libm::sqrtf(re * re + im * im);
                let (near, tone) = if way < 0.5 {
                    (left, side.tone[0])
                } else {
                    (right, side.tone[1])
                };
                let (re, im) = if voiced[b] && tone {
                    let level = (1.0 - way) * size_of(left) + way * size_of(right);
                    let scale = level / size_of(near).max(1e-12);
                    (scale * near.0, scale * near.1)
                } else {
                    let level = LOOSE * mix(&side.usual, f);
                    self.counts[f] = 1.0 - part * (1.0 - 1.0 / LOOSE);
                    (level * rng.normal(), level * rng.normal())
                };
                self.re[f] += part * (re - self.re[f]);
                self.im[f] += part * (im - self.im[f]);
            }
        }
    }

    /// Learns how loud the keys of this keyboard are from `level`, what is there now, where no voice is around.
    ///
    /// A voice that begins just then only adds to a key. So the level that 30 of 100 keys stay below is that of
    /// the keys alone. How loud the hard ones are is learned only while nobody speaks at all.
    fn learn(
        &mut self,
        c: usize,
        start: i64,
        strikes: &[Strike],
        level: &[f32; BANDS],
        voiced: &[bool; BANDS],
        speaking: bool,
    ) {
        for (kind, age) in self.ages(start, strikes) {
            let side = &mut self.sides[c];
            for b in (0..BANDS).filter(|b| !voiced[*b] && self.edges[*b] < self.edges[b + 1]) {
                let count = &mut side.known_key[kind][b];
                let step = (0.6 / (1.0 + 0.25 * *count as f32)).max(0.05);
                let soft = &mut side.usual_key[kind][b][age];
                *soft = if *soft == 0.0 {
                    level[b]
                } else if level[b] > *soft {
                    *soft * (1.0 + step * 30.0 / 70.0)
                } else {
                    *soft * (1.0 - step)
                };
                *soft = soft.max(1e-6);
                if !speaking {
                    // About every eighth key is louder.
                    let hard = &mut side.hard_key[kind][b][age];
                    *hard = if level[b] > *hard {
                        level[b].min((2.0 * *hard).max(2.0 * *soft))
                    } else {
                        0.97 * *hard
                    };
                }
                *count += u32::from(age == COUNTED);
            }
        }
    }

    /// The sound without keys, as late as the signal that comes out.
    #[inline]
    pub fn clean(&self, channel: usize) -> f32 {
        self.sides[channel].out[self.place]
    }

    /// Whether someone speaks, or another sound goes on that is far louder than the room.
    pub fn speaking(&self) -> bool {
        self.sides
            .iter()
            .any(|s| s.voiced.iter().filter(|v| **v).count() >= SPEAKS)
    }

    /// For a stream that begins anew: the room may be another one. The keyboard is the same.
    pub fn forget_room(&mut self) {
        self.sides.iter_mut().for_each(|s| s.known = false);
    }

    pub fn clear(&mut self) {
        self.starts = [i64::MIN / 2; ROWS];
        self.gap = 0..0;
        self.busy = 0;
        for s in &mut self.sides {
            s.levels.fill(0.0);
            s.power = [[0.0; BANDS]; ROWS];
            s.coming_at = [i64::MIN; ROWS];
            s.speaks_to = i64::MIN;
            s.out.fill(0.0);
        }
    }
}

/// The mean power of a band.
fn band_mean(levels: &[f32], edges: &[usize; BANDS + 1], b: usize) -> f32 {
    let part = &levels[edges[b]..edges[b + 1]];
    part.iter().map(|x| x * x).sum::<f32>() / part.len().max(1) as f32
}

/// The highest of three neighbours.
fn around(levels: &[f32], f: usize) -> f32 {
    levels[f]
        .max(levels[f.saturating_sub(1)])
        .max(levels[(f + 1).min(levels.len() - 1)])
}

/// 0 up to the first number, 1 from the second one on.
fn ramp(x: f32, (low, high): (f32, f32)) -> f32 {
    ((x - low) / (high - low)).clamp(0.0, 1.0)
}

/// How alike two pieces are, from -1 to 1. Every fourth sample is enough for a voice.
fn likeness(a: &[f32], b: &[f32]) -> f32 {
    let (mut both, mut first, mut second) = (0.0f32, 1e-9f32, 1e-9f32);
    for (a, b) in a.iter().zip(b).step_by(4) {
        both += a * b;
        first += a * a;
        second += b * b;
    }
    both / libm::sqrtf(first * second)
}

/// The lag at which a sound repeats itself best, and whether it does at all.
fn best_lag(range: Range<usize>, likeness: impl Fn(usize) -> f32) -> (usize, bool) {
    let (mut lag, mut most) = (range.start, -1.0f32);
    let mut try_all = |lags: &mut dyn Iterator<Item = usize>| {
        for l in lags {
            let like = likeness(l);
            if like > most {
                (lag, most) = (l, like);
            }
        }
        lag
    };
    let rough = try_all(&mut range.clone().step_by(4));
    let fine = rough.saturating_sub(3).max(range.start)..(rough + 4).min(range.end);
    lag = try_all(&mut fine.into_iter());
    (lag, most > 0.4)
}

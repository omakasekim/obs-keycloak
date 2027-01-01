use crate::{engine::Channel, fft::Fft, filters::Line, params::LONGEST_DELAY_MS, rng::Rng};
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
/// What is softer than this share of the loudest band may be nothing but what the window lets through of that one.
const LEAKS: f32 = 1e-4;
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
const NO_KEY: (f32, f32) = (16.0, 32.0);
/// The same two limits for whoever would rather lose a little of the voice than let a key through.
const STRICT_RISEN: (f32, f32) = (1.0, 1.5);
const STRICT_NO_KEY: (f32, f32) = (64.0, 128.0);
/// Keys are loud for moments only, a voice holds on: what stays for so many looks in a row, 64 ms, this much louder
/// than even hard keys are in their softest moment meanwhile, is a voice.
const SURELY_VOICE: f32 = 3.0;
const HELD: usize = 12;
/// Frames between two of these looks.
const STRIDE: usize = 2;
/// A voice is so many times as loud as in its softest moment meanwhile.
const SWELLS: f32 = 1.5;
/// In a band where a sound holds on so many times as loud as keys usually do meanwhile, it is a voice.
const OVER_KEYS: f32 = 4.0;
/// Someone still speaks for so many frames, a tenth of a second, after it was sure.
const SPEAKS_ON: usize = 38;
/// A key that nowhere gets this much louder (as power) than the room says nothing about the keyboard.
const AUDIBLE: f32 = 32.0;
/// Keys are as loud as soft ones usually are, or as this share of the hard ones. Later than [`COUNTED`] only the
/// latter counts: a key has little left to say by then, and a voice has more to lose.
const HARD: f32 = 0.25;
/// With so many bands above the noise of the room, someone speaks.
const SPEAKS: usize = 4;
/// Whether someone begins to speak is known so many frames, about 27 ms, before.
const AHEAD: usize = 10;
/// While the keyboard is not known: what rises this far above the loudest moment of the voice nearby is the key.
const VISIBLE: f32 = 1.6;
/// The usual noise of the room is learned in about 200 frames, half a second.
const ROOM: f32 = 0.005;
/// The noise of a room changes by less than this (as power) from one side of a gap to the other.
const UNEVEN: f32 = 4.0;
/// Frames that have nothing to do with each other add up to half the level of a steady sound.
const LOOSE: f32 = 2.0;
/// Where noise takes the place of the room, both sound for some milliseconds, and together they would be up to 1.3 dB
/// too soft. With these levels of the two frames at each end of a gap it is less than 0.3 dB.
const ENDS: [f32; 2] = [1.225, 0.894];
/// A sound that holds on this long after it began is a voice, not a key.
const HOLD_MS: f32 = 25.0;
/// What goes on for so many frames, 43 ms, in so many bands, is a voice if it falls no further meanwhile than to this
/// share of its power, 12 dB. A spring in a key rings on as well, but at a few frequencies only.
const GOES_ON: usize = 16;
const WIDE: usize = 6;
const FADES: f32 = 16.0;
/// So is what gets louder in half as many bands: so many frames before its loudest moment, 21 ms, it is at least at this
/// share of its power, 15 dB.
const RISES: usize = 8;
const SWELLING: f32 = 32.0;
/// And one tone that holds for so many frames, a tenth of a second.
const TONE: usize = 36;
/// What the microphone heard is remembered this much longer than the sound is delayed.
const HISTORY_MS: f32 = 200.0;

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
    /// Whether it says how loud keys are. A report without a sound does not.
    pub counts: bool,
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
    /// See [`STRICT_RISEN`].
    strict: bool,
    /// Less than this in a band is digital silence.
    mute: f32,
    /// No room is softer than the first number, and more than the second one is no noise of a room.
    room: (f32, f32),
    /// Frames left of the present second.
    second: u32,
    frames_per_second: u32,
    /// So many frames of what the microphone hears are remembered, and which one is the latest.
    kept: usize,
    turn: usize,
    /// The least of so many looks, the later ones and the earlier ones.
    later: Vec<f32>,
    earlier: Vec<f32>,
    /// The first sample of each remembered frame, and whether something was put into it.
    starts: [i64; ROWS],
    filled: [bool; ROWS],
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
    /// Whether everything right before it was put there by this filter. That is no sign of a voice.
    hearsay: bool,
    /// How many of the frames that still sound were filled.
    busy: u32,
    sides: Vec<Side>,
}

/// Two numbers for each band. Of what the microphone hears: the mean power, and the level of the loudest frequency.
/// Of the keys: how loud soft ones usually are, and how loud hard ones.
type Pairs = [f32; 2 * BANDS];

/// One channel.
struct Side {
    /// Levels by frequency of what came out.
    levels: Vec<f32>,
    power: [[f32; BANDS]; ROWS],
    /// Levels by frequency of what the microphone hears, and the same by band.
    heard: Vec<f32>,
    heard_bands: Vec<Pairs>,
    /// The level at which a voice holds on among the keys, by frequency, and in which bands it does.
    held: Vec<f32>,
    holds: [bool; BANDS],
    /// Up to where someone surely speaks.
    speaks_to: i64,
    /// The noise of the room: what it is on average, and how loud it is in its softer moments. Then the softest moment
    /// and the sum of this second.
    noise: [f32; BANDS],
    floor: [f32; BANDS],
    lowest: [f32; BANDS],
    sum: [f32; BANDS],
    /// Of so many frames.
    count: u32,
    known: bool,
    /// The noise of the room during the last third of a second.
    notes: [[f32; BANDS]; NOTES],
    note: usize,
    now: [f32; BANDS],
    /// How loud soft keys are and how loud hard ones, and how many were heard.
    usual_key: Vec<[[f32; AGES]; BANDS]>,
    hard_key: Vec<[[f32; AGES]; BANDS]>,
    known_key: [[u32; BANDS]; KINDS],
    /// How loud soft and hard keys are around each age, as no key is quite on time. By kind and age.
    near_key: Vec<Pairs>,
    /// As long as only a few were heard, the next one may be so many times as loud as all of them.
    margin: [[f32; BANDS]; KINDS],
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

impl Side {
    /// The loudest moment of the voice near the gap, and among the keys, at the frequency `f` in the band `b`.
    fn loudest(&self, b: usize, f: usize, both: bool) -> f32 {
        let after = if both { around(&self.peak[1], f) } else { 0.0 };
        let held = if self.holds[b] {
            SWELLS * around(&self.held, f)
        } else {
            0.0
        };
        around(&self.peak[0], f).max(after).max(held)
    }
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
        let kept = samples(LONGEST_DELAY_MS + HISTORY_MS) / hop + 1;
        let side = || Side {
            levels: vec![0.0; ROWS * bins],
            power: [[0.0; BANDS]; ROWS],
            heard: vec![0.0; kept * bins],
            heard_bands: vec![[0.0; 2 * BANDS]; kept],
            held: vec![0.0; bins],
            holds: [false; BANDS],
            speaks_to: i64::MIN,
            // Noise of -70 dBFS, until the room is known.
            noise: [1e-7 * size as f32 / 2.0; BANDS],
            floor: [1e-7 * size as f32 / 2.0; BANDS],
            known: false,
            notes: [[1e-7 * size as f32 / 2.0; BANDS]; NOTES],
            note: 0,
            lowest: [f32::INFINITY; BANDS],
            sum: [0.0; BANDS],
            count: 0,
            now: [0.0; BANDS],
            usual_key: vec![[[0.0; AGES]; BANDS]; KINDS],
            hard_key: vec![[[0.0; AGES]; BANDS]; KINDS],
            known_key: [[0; BANDS]; KINDS],
            near_key: vec![[0.0; 2 * BANDS]; KINDS * AGES],
            margin: [[1.0 + KNOWN as f32; BANDS]; KINDS],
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
            strict: false,
            // Noise of -110 dBFS.
            mute: 1e-11 * size as f32 / 2.0,
            // Of -85 and of -50 dBFS.
            room: (3e-9 * size as f32 / 2.0, 1e-5 * size as f32 / 2.0),
            second: 0,
            frames_per_second: (rate / hop as f32) as u32,
            kept,
            turn: 0,
            later: vec![0.0; HELD * bins],
            earlier: vec![0.0; bins],
            starts: [i64::MIN / 2; ROWS],
            filled: [false; ROWS],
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
            hearsay: false,
            busy: 0,
            sides: (0..channels).map(|_| side()).collect(),
        }
    }

    /// Whether keys are taken out at the cost of a little of the voice.
    pub fn set_strict(&mut self, strict: bool) {
        self.strict = strict;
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

    /// So many frames ago the one was the latest that begins at `at`.
    fn ago(&self, now: i64, at: i64) -> usize {
        ((now + 1 - self.size() - at).max(0) as usize / self.hop).min(self.kept - 1)
    }

    /// How loud the microphone was in the band `b`, so many frames ago.
    fn power_of(&self, side: &Side, ago: usize, b: usize) -> f32 {
        side.heard_bands[(self.turn + self.kept - ago) % self.kept][b]
    }

    /// What the microphone has heard in the band `b` since `from` frames ago: the loudest moment, the most that it did
    /// not fall below for `long` frames in a row, and the least shortly before the loudest moment, if that is more than
    /// there was at first.
    fn course(&self, side: &Side, b: usize, from: usize, long: usize) -> [f32; 3] {
        let power = |ago: usize| self.power_of(side, ago.min(self.kept - 1), b);
        let least = |ages: Range<usize>| ages.map(power).fold(f32::INFINITY, f32::min);
        let (mut top, mut held) = (from, 0.0f32);
        for ago in 0..=from {
            if power(ago) > power(top) {
                top = ago;
            }
            if ago + long <= from + 1 {
                held = held.max(least(ago..ago + long));
            }
        }
        let before = least(top..top + RISES + 1);
        [
            power(top),
            held,
            if before > 4.0 * power(from) { before } else { 0.0 },
        ]
    }

    /// Whether what was heard since `from` frames ago is a voice. That goes on for a while, or swells. A key is loud
    /// only for moments, when it is touched, when it hits the bottom and when it comes up, and each of them begins at
    /// once and dies away.
    fn is_voice(&self, side: &Side, from: usize) -> bool {
        let bands: [[f32; 3]; BANDS] = core::array::from_fn(|b| self.course(side, b, from, GOES_ON));
        let loudest = bands.iter().fold(0.0f32, |m, [most, ..]| m.max(*most));
        let (mut wide, mut swelling) = (0, 0);
        // The lowest band hums on after a key.
        for (b, [most, held, before]) in bands.into_iter().enumerate().skip(1) {
            let voiced = VOICED * side.floor[b];
            wide += usize::from(held > voiced.max(LEAKS * loudest) && held > most / FADES);
            swelling += usize::from(before > voiced && before > most / SWELLING && most > 1e-2 * loudest);
        }
        // A poor microphone does not have all the bands.
        wide >= WIDE.min(self.real / 3) || swelling >= WIDE / 2
    }

    /// Whether a sound that began at `at` in a silent room is a voice, or one tone that holds. The more of what comes
    /// is known, the surer the answer. If it is less than a twentieth of a second, it counts as a key.
    pub fn voice_begins(&self, now: i64, at: i64, used: usize) -> bool {
        let from = self.ago(now, at);
        let tone = |side: &Side| {
            let loudness = |b: usize| self.course(side, b, from, TONE);
            let loudest = (0..BANDS)
                .map(|b| (b, loudness(b)))
                .max_by(|a, b| a.1[0].total_cmp(&b.1[0]));
            loudest.is_some_and(|(b, [most, held, _])| b > 0 && held > most / 4.0)
        };
        self.sides[..used]
            .iter()
            .any(|side| self.is_voice(side, from) || tone(side))
    }

    /// Whether a key still sounds at `at`: louder than the room was before it, and not like a voice, which holds in
    /// several bands. While nobody spoke before, anything else is the key: the desk hums on, up and down, long after
    /// the rest is over. Next to a voice, it has to fade.
    pub fn rings(&mut self, channels: &[Channel], now: i64, at: i64) -> bool {
        let (mut fading, mut holding, mut voice) = (0, 0, false);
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
            let mut voiced = 0;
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
            voice |= voiced >= SPEAKS;
        }
        if self.speaking() {
            fading > 3 * holding
        } else {
            fading + holding > 0 && !voice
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

    /// Whether anything rises above the room from `from` up to a tenth of a second later, where no voice is.
    pub fn audible(&self, now: i64, from: i64, used: usize) -> bool {
        let from = self.ago(now, from);
        let to = from.saturating_sub(SPEAKS_ON);
        self.sides[..used].iter().any(|side| {
            let risen = |b: &usize| {
                let mut heard = (to..=from).map(|ago| self.power_of(side, ago, *b));
                !side.voiced[*b] && heard.any(|power| power > AUDIBLE * side.floor[*b])
            };
            (0..BANDS).filter(risen).count() >= 2
        })
    }

    /// Remembers the latest frame of what the microphone hears.
    fn hear(&mut self, channels: &[Channel]) {
        self.turn = (self.turn + 1) % self.kept;
        let at = self.turn * self.bins;
        for (c, channel) in channels.iter().enumerate() {
            self.look(&channel.all, self.size - 1);
            for f in 0..self.bins {
                self.sides[c].heard[at + f] = self.level(f);
            }
            let side = &mut self.sides[c];
            let levels = &side.heard[at..][..self.bins];
            for b in 0..BANDS {
                let most = levels[self.edges[b]..self.edges[b + 1]]
                    .iter()
                    .fold(0.0f32, |m, l| m.max(*l));
                side.heard_bands[self.turn][b] = band_mean(levels, &self.edges, b);
                side.heard_bands[self.turn][BANDS + b] = most;
            }
        }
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
        self.hear(channels);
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
        // How loud it was: in all frames that end before the gap, and if possible only in those nothing was put into.
        let last = self.gap.start - self.size as i64;
        let near = |row: &usize| {
            let at = self.starts[*row];
            *row != self.row && at <= last && at > last - beside as i64
        };
        let filled = !(0..ROWS).filter(near).any(|row| !self.filled[row]);
        self.hearsay = filled;
        let (usual, peak) = (&mut self.re[..self.bins], &mut self.im[..self.bins]);
        usual.fill(0.0);
        peak.fill(0.0);
        let mut count = 0.0f32;
        for row in (0..ROWS).filter(near).filter(|row| self.filled[*row] == filled) {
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
        for b in 0..BANDS {
            let band = self.edges[b]..self.edges[b + 1];
            let voiced = VOICED * side.floor[b];
            // Noise in the place of noise in the place of noise would grow, fade or begin to sing. So the room stays as
            // loud as it was when the first piece of the gap began.
            let room = filled && (self.mute..voiced).contains(&band_mean(usual, &self.edges, b));
            if !room {
                side.usual[0][band.clone()].copy_from_slice(&usual[band.clone()]);
                side.peak[0][band.clone()].copy_from_slice(&peak[band]);
            } else if band_mean(&side.usual[0], &self.edges, b) > voiced {
                // Then someone still spoke.
                side.usual[0][band.clone()].fill(libm::sqrtf(side.noise[b]));
                side.peak[0][band].fill(LOOSE * libm::sqrtf(side.noise[b]));
            }
        }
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
        self.filled[row] = touched;
        let speaks = touched && self.speaks(c, start, delay, strikes);
        self.look(all, delay);
        self.counts.fill(1.0);
        if touched {
            self.fill(c, start, strikes, speaks, rng);
        }
        for f in 0..bins {
            let level = self.counts[f] * self.level(f);
            self.sides[c].levels[row * bins + f] = level;
        }
        self.listen(c, touched);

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

    /// Learns from what comes out how loud the room is, and which bands are louder than that. From what was put in the
    /// place of a key (`filled`) there is nothing to learn about the room.
    fn listen(&mut self, c: usize, filled: bool) {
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
            // Digital silence says nothing about the room either.
            if filled || least <= self.mute {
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
            let power = side.power[row][b];
            if !side.known {
                side.noise[b] = side.floor[b];
            } else if power < VOICED * side.floor[b] {
                side.noise[b] += ROOM * (power - side.noise[b]);
            }
        }
        side.count += u32::from(heard);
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
            let steady = STEADY * side.count as f32;
            let risen = |b: &usize| {
                let lowest = side.lowest[*b];
                lowest.is_finite() && lowest > VOICED * side.floor[*b] && side.sum[*b] < steady * lowest
            };
            // Whoever types leaves only the moments between the keys.
            let enough = 5 * side.count > self.frames_per_second;
            if enough && 4 * (0..BANDS).filter(risen).count() > 3 * self.real {
                for (floor, lowest) in side.floor.iter_mut().zip(side.lowest) {
                    *floor = if lowest.is_finite() { lowest } else { *floor };
                }
                side.noise = side.floor;
            }
            side.lowest = [f32::INFINITY; BANDS];
            side.sum = [0.0; BANDS];
            side.count = 0;
        }
        for b in 0..BANDS {
            side.voiced[b] = side.now[b] > VOICED * side.floor[b];
        }
    }

    /// Whether someone speaks during the frame at `start`, `delay` samples behind the microphone, or begins to right
    /// after it. Finds out too in which bands a voice holds on among the keys, and how loud it is there.
    fn speaks(&mut self, c: usize, start: i64, delay: usize, strikes: &[Strike]) -> bool {
        let back = (delay + 1 + self.hop / 2).saturating_sub(self.size) / self.hop;
        // A word begins softly.
        let soon = AHEAD.min(back);
        let (heard, keys) = self.hold(c, start, back, soon, strikes);
        let side = &self.sides[c];
        let louder =
            |heard: &Pairs, b: usize, than: f32| heard[b] > VOICED * side.floor[b] && heard[BANDS + b] > than;
        let bands = |heard: &Pairs, than: &dyn Fn(usize) -> f32| {
            (0..BANDS).filter(|b| louder(heard, *b, than(*b))).count()
        };
        let someone = if let Some(hard) = keys {
            bands(&heard, &|b| SURELY_VOICE * hard[BANDS + b]) >= SPEAKS
        } else {
            // Without knowing the keyboard, there has to be more of it. One loud tone of a key is heard in many bands.
            let loudest = heard[..BANDS].iter().fold(0.0f32, |m, power| m.max(*power));
            let clear = (0..BANDS).filter(|b| louder(&heard, *b, 0.0) && heard[*b] > LEAKS * loudest);
            clear.count() >= WIDE && bands(&heard, &|_| 0.0) >= 2 * SPEAKS
        };
        let (heard, keys) = self.hold(c, start, back, 0, strikes);
        let usual = keys.unwrap_or([0.0; 2 * BANDS]);
        let holds = core::array::from_fn(|b| louder(&heard, b, OVER_KEYS * usual[b]));

        let (kept, bins, row) = (self.kept, self.bins, self.turn + self.kept - back);
        let side = &mut self.sides[c];
        side.holds = holds;
        if someone {
            side.speaks_to = start + ((soon + SPEAKS_ON) * self.hop) as i64;
        }
        let (levels, ahead) = (&side.heard, (back / STRIDE).min(HELD - 1));
        let look = |k: isize| &levels[row.wrapping_add_signed(k * STRIDE as isize) % kept * bins..][..bins];
        held(look, ahead, &mut self.later, &mut self.earlier, &mut side.held);
        start < side.speaks_to
    }

    /// What holds on around the frame `soon` frames after the one at `start`, which is `back` frames older than the
    /// latest: of what the microphone hears, and of what is usual for keys there, if that is known.
    fn hold(
        &self,
        c: usize,
        start: i64,
        back: usize,
        soon: usize,
        strikes: &[Strike],
    ) -> (Pairs, Option<Pairs>) {
        let (side, ahead) = (&self.sides[c], ((back - soon) / STRIDE).min(HELD - 1));
        let mut usual = [[0.0; 2 * BANDS]; 2 * HELD - 1];
        let mut known = true;
        for (k, usual) in usual[..HELD + ahead].iter_mut().enumerate() {
            let frames = (soon + k * STRIDE) as i64 - ((HELD - 1) * STRIDE) as i64;
            match self.usual_at(c, start + frames * self.hop as i64, strikes) {
                Some(there) => *usual = there,
                None => known = false,
            }
        }
        let row = self.turn + self.kept - (back - soon);
        let look = |k: isize| &side.heard_bands[row.wrapping_add_signed(k * STRIDE as isize) % self.kept][..];
        let (mut later, mut earlier) = ([0.0; HELD * 2 * BANDS], [0.0; 2 * BANDS]);
        let (mut heard, mut keys) = ([0.0; 2 * BANDS], [0.0; 2 * BANDS]);
        held(look, ahead, &mut later, &mut earlier, &mut heard);
        let look = |k: isize| &usual[(HELD - 1).wrapping_add_signed(k)][..];
        held(look, ahead, &mut later, &mut earlier, &mut keys);
        (heard, known.then_some(keys))
    }

    /// How long ago, in frames, the key entered the end of the frame at `start`. None if it cannot sound there.
    fn age(&self, start: i64, strike: &Strike) -> Option<usize> {
        let age = (start + self.size as i64 - strike.from).div_euclid(self.hop as i64);
        (0..AGES as i64).contains(&age).then_some(age as usize)
    }

    /// How loud keys usually are, by band, around the frame at `start`. Then the same of hard keys. None if too little
    /// is known about this keyboard.
    fn usual_at(&self, c: usize, start: i64, strikes: &[Strike]) -> Option<Pairs> {
        let side = &self.sides[c];
        let mut usual = [0.0f32; 2 * BANDS];
        let mut known = [true; BANDS];
        for (strike, age) in strikes.iter().filter_map(|s| Some((s, self.age(start, s)?))) {
            let kind = strike.kind as usize;
            let (near, margin) = (&side.near_key[kind * AGES + age], &side.margin[kind]);
            for b in 0..BANDS {
                known[b] &= side.known_key[kind][b] >= KNOWN;
                usual[b] = usual[b].max(near[b]);
                usual[BANDS + b] = usual[BANDS + b].max(margin[b] * near[BANDS + b]);
            }
        }
        if known.iter().filter(|k| **k).count() < self.real / 3 {
            return None;
        }
        // Where the voice never stops, a key may be as loud as anywhere else.
        for usual in usual.chunks_exact_mut(BANDS) {
            let bands = || (0..BANDS).filter(|b| known[*b]);
            let most = bands().map(|b| usual[b]).fold(0.0, f32::max);
            (0..BANDS).filter(|b| !known[*b]).for_each(|b| usual[b] = most);
        }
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

        let powers: [[f32; BANDS]; 2] =
            core::array::from_fn(|k| core::array::from_fn(|b| band_mean(&side.usual[k], &self.edges, b)));
        let loud = |k: usize, b: usize| powers[k][b] > VOICED * side.floor[b];
        // A key is covered until it no longer rings. So what is loud right beside the gap is a voice.
        let beside = |b: &usize| !self.hearsay && loud(0, *b) || both && loud(1, *b);
        let surely = (0..BANDS).filter(beside).count() >= SPEAKS;
        let speaking = speaks || surely;
        // If nobody does, what is louder than the room is the keyboard that hums on.
        let mut voiced = core::array::from_fn(|b| speaking && (loud(0, b) || both && loud(1, b)));
        let side = &mut self.sides[c];
        if surely {
            side.speaks_to = side.speaks_to.max(start + (SPEAKS_ON * self.hop) as i64);
        }
        if !speaking {
            side.holds = [false; BANDS];
        }
        let side = &self.sides[c];
        let mut level = [0.0f32; BANDS];
        let mut rise = [0.0f32; BANDS];
        for b in 0..BANDS {
            voiced[b] |= side.holds[b];
            for f in self.edges[b]..self.edges[b + 1] {
                level[b] = level[b].max(self.level(f));
                rise[b] = rise[b].max(self.level(f) - VISIBLE * side.loudest(b, f, both));
            }
        }
        let (risen, no_key) = if self.strict {
            (STRICT_RISEN, STRICT_NO_KEY)
        } else {
            (RISEN, NO_KEY)
        };
        // The first and the last frame of the gap, and those beside them.
        let frames = |samples: i64| ((samples - 1).max(0) as usize / self.hop).min(ENDS.len());
        let (first, last) = (frames(start + size as i64 - self.gap_from), frames(to - start));
        let end = ENDS.get(first.min(last)).filter(|_| !speaking);
        let loose = LOOSE * end.copied().unwrap_or(1.0);
        let known = self.usual_at(c, start, strikes);
        let usual = known.map_or(rise, |usual| core::array::from_fn(|b| usual[b]));
        self.learn(c, start, strikes, &level, &voiced, speaking);
        let side = &self.sides[c];
        for b in 0..BANDS {
            // The room is as loud as on both sides. Only where they differ too much, the next key may have begun on the
            // louder one. To go by the quieter one every time would be a little too soft, and give the key away.
            let quieter = usize::from(both && powers[1][b] < powers[0][b]);
            let uneven = both && powers[1 - quieter][b] > UNEVEN * powers[quieter][b];
            let way_here = if uneven && !speaking { quieter as f32 } else { way };
            let hums = !speaking && powers[quieter][b] > VOICED * side.floor[b];
            let room = hums.then(|| libm::sqrtf(side.noise[b]));
            for f in self.edges[b]..self.edges[b + 1] {
                let there = self.level(f);
                let share = there / usual[b].max(1e-12);
                let mut part = 1.0;
                // While the keyboard is not known, only what sticks out of a voice can be told from it.
                if speaking && (voiced[b] || known.is_some()) {
                    part -= ramp(share, no_key);
                    if voiced[b] {
                        part *= ramp(there / side.loudest(b, f, both).max(1e-12), risen);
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
                let held = if side.holds[b] { side.held[f] } else { 0.0 };
                let (re, im) = if voiced[b] && tone {
                    let level = ((1.0 - way) * size_of(left) + way * size_of(right)).max(held);
                    let scale = level / size_of(near).max(1e-12);
                    (scale * near.0, scale * near.1)
                } else {
                    let [before, after] = [side.usual[0][f], side.usual[1][f]];
                    let usual = room.unwrap_or((1.0 - way_here) * before + way_here * after);
                    let level = loose * usual.max(held);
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
    /// the keys alone. How loud the hard ones are, the level that 90 of 100 stay below, is learned only while nobody
    /// speaks at all.
    fn learn(
        &mut self,
        c: usize,
        start: i64,
        strikes: &[Strike],
        level: &[f32; BANDS],
        voiced: &[bool; BANDS],
        speaking: bool,
    ) {
        // What sounds now is the latest key. The one before has faded.
        let ages = strikes.iter().filter_map(|s| Some((s, self.age(start, s)?)));
        let Some((strike, age)) = ages.min_by_key(|(_, age)| *age).filter(|(s, _)| s.counts) else {
            return;
        };
        let (kind, side) = (strike.kind as usize, &mut self.sides[c]);
        for b in (0..BANDS).filter(|b| !voiced[*b] && self.edges[*b] < self.edges[b + 1]) {
            let count = &mut side.known_key[kind][b];
            let step = (0.6 / (1.0 + 0.25 * *count as f32)).max(0.05);
            let learn = |known: &mut f32, share: f32| {
                *known = if *known == 0.0 {
                    level[b]
                } else if level[b] > *known {
                    *known * (1.0 + step * share)
                } else {
                    *known * (1.0 - step * (1.0 - share))
                }
                .max(1e-6);
            };
            learn(&mut side.usual_key[kind][b][age], 0.3);
            if !speaking {
                learn(&mut side.hard_key[kind][b][age], 0.9);
            }
            *count += u32::from(age == COUNTED);
            side.margin[kind][b] = 1.0 + KNOWN as f32 / (*count).max(1) as f32;
            let around = |age: usize| age.saturating_sub(LATE)..(age + LATE + 1).min(AGES);
            let (soft, hard) = (&side.usual_key[kind][b], &side.hard_key[kind][b]);
            for near in around(age) {
                let (mut usual, mut most) = (0.0f32, 0.0f32);
                for a in around(near) {
                    let soft = if a <= COUNTED { soft[a] } else { 0.0 };
                    usual = usual.max(soft).max(HARD * hard[a]);
                    most = most.max(soft).max(hard[a]);
                }
                let near = &mut side.near_key[kind * AGES + near];
                (near[b], near[BANDS + b]) = (usual, most);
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
        for s in &mut self.sides {
            s.known = false;
            s.heard.fill(0.0);
            s.heard_bands.fill([0.0; 2 * BANDS]);
        }
    }

    pub fn clear(&mut self) {
        self.starts = [i64::MIN / 2; ROWS];
        self.gap = 0..0;
        self.busy = 0;
        for s in &mut self.sides {
            s.levels.fill(0.0);
            s.power = [[0.0; BANDS]; ROWS];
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

/// For each number: the most it did not fall below during [`HELD`] looks in a row, one of which is the present one.
/// `look` gives the numbers so many looks later than now, of which there are `ahead`, or earlier.
fn held<'a>(
    look: impl Fn(isize) -> &'a [f32],
    ahead: usize,
    later: &mut [f32],
    earlier: &mut [f32],
    out: &mut [f32],
) {
    let width = out.len();
    later[..width].copy_from_slice(look(0));
    for k in 1..=ahead {
        let (before, now) = later.split_at_mut(k * width);
        for ((now, least), x) in now
            .iter_mut()
            .zip(&before[(k - 1) * width..])
            .zip(look(k as isize))
        {
            *now = least.min(*x);
        }
    }
    earlier.copy_from_slice(look(0));
    out.fill(0.0);
    for k in 0..HELD {
        for (least, x) in earlier.iter_mut().zip(look(-(k as isize))) {
            *least = least.min(*x);
        }
        let after = HELD - 1 - k;
        if after <= ahead {
            for ((out, a), b) in out.iter_mut().zip(&later[after * width..]).zip(earlier.iter()) {
                *out = out.max(a.min(*b));
            }
        }
    }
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

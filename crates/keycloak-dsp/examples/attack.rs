//! An acoustic attack, to see what each mode leaves of the keys:
//! `cargo run --release -p keycloak-dsp --example attack -- [--keys FOLDER] [--voice speech.wav] [--delay MS] [--mode NAME]
//! [--save FOLDER] [--ear] [--strict]`
//!
//! `--keys` takes real keystrokes: one WAV file per key, each with 25 presses at least 0.3 s apart, such as
//! "MBPWavs" from https://github.com/JBFH-Dev/Keystroke-Datasets. Without it the keys are made up.
//! `--voice` takes a recording instead of babble. `--save` writes everything the attacker hears, for other attacks.
//! `--ear` leaves out the reports from keycloak-hook: the filter finds the keys by ear alone. `--strict` switches on the
//! setting of that name.
//!
//! The attacker knows when each key was pressed. It learns what tells the keys apart (linear discriminant analysis
//! on loudness by time and frequency) from four fifths of the presses and guesses the last fifth, five times over.
//! It learns once from the open sound and once from sound that went through the filter, which is the stronger
//! attack. Then it learns to tell a press from no press.

#[path = "../tests/common/mod.rs"]
mod common;

use common::*;
use keycloak_dsp::{Engine, HybridBase, Mode, Params, TriggerSource};

const TIMES: usize = 25;
const FOLDS: usize = 5;
/// From one press to the next.
const GAP: usize = 28_800;
const MODES: [(Mode, HybridBase, &str); 5] = [
    (Mode::Mute, HybridBase::Uniform, "mute"),
    (Mode::Uniform, HybridBase::Uniform, "uniform"),
    (Mode::Hybrid, HybridBase::Uniform, "hybrid"),
    (Mode::Scramble, HybridBase::Uniform, "scramble"),
    (Mode::Hybrid, HybridBase::Scramble, "hybrid-scramble"),
];

/// One keystroke: which key, its sound, and where in it the key hits the bottom and comes up again.
struct Press {
    key: usize,
    sound: Vec<f32>,
    hit: usize,
    up: usize,
}

type Heard = Vec<Vec<f32>>;

fn read(path: &std::path::Path) -> Vec<f32> {
    let mut wav = hound::WavReader::open(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let spec = wav.spec();
    let x: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => wav.samples::<f32>().map(|s| s.expect("a sample")).collect(),
        hound::SampleFormat::Int => {
            let full = (1i64 << (spec.bits_per_sample - 1)) as f32;
            wav.samples::<i32>()
                .map(|s| s.expect("a sample") as f32 / full)
                .collect()
        }
    };
    let wide = usize::from(spec.channels);
    let mono: Vec<f32> = x
        .chunks_exact(wide)
        .map(|c| c.iter().sum::<f32>() / wide as f32)
        .collect();
    if spec.sample_rate == RATE {
        return mono;
    }
    // Between the samples, by a cubic.
    let step = f64::from(spec.sample_rate) / f64::from(RATE);
    let at = |i: usize| mono[i.min(mono.len() - 1)];
    (0..(mono.len() as f64 / step) as usize)
        .map(|i| {
            let place = i as f64 * step;
            let (k, t) = (place as usize, place.fract() as f32);
            let (a, b, c, d) = (at(k.saturating_sub(1)), at(k), at(k + 1), at(k + 2));
            let c2 = a - 2.5 * b + 2.0 * c - 0.5 * d;
            let c3 = 0.5 * (d - a) + 1.5 * (b - c);
            ((c3 * t + c2) * t + 0.5 * (c - a)) * t + b
        })
        .collect()
}

/// Cuts the presses out of the recordings.
fn recorded(folder: &str) -> Vec<Press> {
    const STEP: usize = 96;
    let files = std::fs::read_dir(folder).unwrap_or_else(|e| panic!("{folder}: {e}"));
    let mut files: Vec<_> = files.map(|f| f.expect("a file").path()).collect();
    files.retain(|f| f.extension().is_some_and(|e| e == "wav"));
    files.sort();
    let mut all = Vec::new();
    for (key, file) in files.iter().enumerate() {
        let x = read(file);
        // Loudness of the highs in steps of 2 ms, compared with the noise of the recording.
        let mut loud: Vec<f32> = x
            .chunks_exact(STEP)
            .map(|c| c.windows(2).map(|w| (w[1] - w[0]).powi(2)).sum())
            .collect();
        let mut sorted = loud.clone();
        sorted.sort_by(f32::total_cmp);
        let noise = sorted[sorted.len() / 2];
        loud.iter_mut().for_each(|l| *l /= noise);
        let mut steps: Vec<usize> = (60..loud.len() - 200).collect();
        steps.sort_by(|a, b| loud[*b].total_cmp(&loud[*a]));
        let mut hits: Vec<usize> = Vec::new();
        for s in steps {
            if hits.len() < TIMES && hits.iter().all(|h| h.abs_diff(s) > 150) {
                hits.push(s);
            }
        }
        assert!(
            hits.len() == TIMES,
            "{}: fewer than {TIMES} presses",
            file.display()
        );
        hits.sort_unstable();
        for hit in hits {
            // From the first sound to the last one, without the noise around them: it would give the file away.
            let first = (hit - 60..=hit).find(|s| loud[*s] > 8.0).unwrap_or(hit) - 2;
            let last = (hit..hit + 170).rev().find(|s| loud[*s] > 8.0).unwrap_or(hit) + 5;
            // On the way up it gets louder once more: more than anywhere else compared with the moment before.
            let mean = |from: usize, to: usize| loud[from..to].iter().sum::<f32>() / (to - from) as f32;
            let rise = |s: usize| mean(s, s + 4) / (mean(s - 7, s - 1) + 4.0);
            let up = (hit + 30..hit + 130).max_by(|a, b| rise(*a).total_cmp(&rise(*b)));
            let mut sound = x[first * STEP..last * STEP].to_vec();
            let long = sound.len();
            for (i, s) in sound.iter_mut().enumerate() {
                *s *= (i.min(long - i) as f32 / 192.0).min(1.0);
            }
            all.push(Press {
                key,
                sound,
                hit: (hit - first) * STEP,
                up: (up.unwrap_or(hit) - first) * STEP,
            });
        }
    }
    all
}

/// Made-up keys: a soft touch, the hit, and the way up, each with resonances of the key's own.
fn invented(dice: &mut Dice) -> Vec<Press> {
    let mut all = Vec::new();
    for key in 0..20 {
        let own = |dice: &mut Dice| {
            let mut peaks = vec![(dice.roll(250.0, 1400.0), dice.roll(0.3, 1.0))];
            peaks.extend((0..4).map(|_| (dice.roll(1600.0, 8000.0), dice.roll(0.2, 1.0))));
            peaks
        };
        let parts = [own(dice), own(dice), own(dice)];
        for _ in 0..TIMES {
            let mut sound = vec![0.0; 14_400];
            let (hit, up) = (1440, 1440 + dice.roll(3800.0, 7000.0) as usize);
            for ((at, gain), peaks) in [(0, 0.15), (hit, 1.0), (up, 0.4)].into_iter().zip(&parts) {
                // No press is quite like another.
                let vary = |(f, g): &(f32, f32)| (f * dice.roll(0.99, 1.01), g * dice.roll(0.7, 1.3));
                let peaks: Vec<_> = peaks.iter().map(vary).collect();
                let fall = dice.roll(6.0, 12.0);
                add(
                    &mut sound,
                    at,
                    &common::key(&peaks, fall),
                    gain * dice.roll(0.5, 1.0),
                );
            }
            all.push(Press { key, sound, hit, up });
        }
    }
    all
}

/// What the attacker hears of every press: the loudness of 36 bands in dB, in seven parts of its time.
fn listen(sound: &[f32], count: usize, delay: usize) -> Heard {
    const PARTS: [isize; 8] = [-1920, -960, 0, 960, 2880, 5760, 8640, 12_480];
    let press = |n: usize| {
        let at = ((n + 1) * GAP + delay) as isize;
        let part = |w: &[isize]| spectrum(&sound[(at + w[0]) as usize..(at + w[1]) as usize]);
        PARTS
            .windows(2)
            .flat_map(part)
            .map(|x| 20.0 * (x + 1e-3).log10())
            .collect()
    };
    (0..count).map(press).collect()
}

/// What the attacker learns from and is tested on: what it heard, and what it was.
type Lesson<'a> = Vec<(&'a Vec<f32>, usize)>;

fn means(lesson: &[(&Vec<f32>, usize)], classes: usize) -> Vec<Vec<f32>> {
    let mut means = vec![vec![0.0; lesson[0].0.len()]; classes];
    for (class, mean) in means.iter_mut().enumerate() {
        let own: Vec<_> = lesson.iter().filter(|(_, c)| *c == class).collect();
        for (x, _) in &own {
            mean.iter_mut()
                .zip(*x)
                .for_each(|(m, x)| *m += x / own.len() as f32);
        }
    }
    means
}

/// Makes the noise within each class the same in all directions, so that only what tells them apart counts.
fn whitener(lesson: &[(&Vec<f32>, usize)], classes: usize) -> impl Fn(&[f32]) -> Vec<f32> {
    let (means, dim) = (means(lesson, classes), lesson[0].0.len());
    let mut m = vec![vec![0.0f64; dim]; dim];
    for (x, class) in lesson {
        let d: Vec<f64> = x
            .iter()
            .zip(&means[*class])
            .map(|(x, m)| f64::from(x - m))
            .collect();
        for i in 0..dim {
            for j in 0..=i {
                m[i][j] += d[i] * d[j] / lesson.len() as f64;
            }
        }
    }
    let ridge = 0.05 * (0..dim).map(|i| m[i][i]).sum::<f64>() / dim as f64 + 1e-9;
    (0..dim).for_each(|i| m[i][i] += ridge);
    // Cholesky, in place.
    for i in 0..dim {
        for j in 0..=i {
            let sum: f64 = (0..j).map(|k| m[i][k] * m[j][k]).sum();
            m[i][j] = if i == j {
                (m[i][i] - sum).sqrt()
            } else {
                (m[i][j] - sum) / m[j][j]
            };
        }
    }
    move |x| {
        let mut y = vec![0.0f64; dim];
        for i in 0..dim {
            let sum: f64 = (0..i).map(|k| m[i][k] * y[k]).sum();
            y[i] = (f64::from(x[i]) - sum) / m[i][i];
        }
        y.iter().map(|y| *y as f32).collect()
    }
}

/// The percentage guessed right.
fn right(learn: &Lesson, test: &Lesson, classes: usize) -> f32 {
    let white = whitener(learn, classes);
    let centres: Vec<Vec<f32>> = means(learn, classes).iter().map(|m| white(m)).collect();
    let far = |a: &[f32], b: &[f32]| a.iter().zip(b).map(|(a, b)| (a - b) * (a - b)).sum::<f32>();
    let hit = |(x, class): &&(&Vec<f32>, usize)| {
        let x = white(x);
        (0..classes).min_by(|a, b| far(&centres[*a], &x).total_cmp(&far(&centres[*b], &x))) == Some(*class)
    };
    100.0 * test.iter().filter(hit).count() as f32 / test.len() as f32
}

/// The percentage guessed right when four fifths of the presses teach and the rest is the test.
fn guessed(learn: &Heard, test: &Heard, class: &[usize], classes: usize) -> f32 {
    let one = |fold: usize| {
        let part = |x: &'_ Heard, own: bool| -> Vec<usize> {
            (0..x.len())
                .filter(|n| (n * FOLDS / x.len() == fold) == own)
                .collect()
        };
        let first: Lesson = part(learn, false)
            .into_iter()
            .map(|n| (&learn[n], class[n]))
            .collect();
        let second: Lesson = part(test, true)
            .into_iter()
            .map(|n| (&test[n], class[n]))
            .collect();
        right(&first, &second, classes)
    };
    (0..FOLDS).map(one).sum::<f32>() / FOLDS as f32
}

struct Room<'a> {
    presses: &'a [Press],
    keys: usize,
    /// The voice and the noise of the room.
    voice: &'a [f32],
    room: &'a [f32],
    delay: f32,
    modes: &'a [(Mode, HybridBase, &'static str)],
    save: Option<&'a str>,
    source: TriggerSource,
    strict: bool,
}

fn scene(r: &Room, name: &str, loud: f32, talking: bool) -> String {
    let still: Vec<f32> = r
        .voice
        .iter()
        .zip(r.room)
        .map(|(v, r)| if talking { v + r } else { *r })
        .collect();
    let mut sound = still.clone();
    let mut dice = Dice(7);
    let mut reports = Vec::new();
    for (n, p) in r.presses.iter().enumerate() {
        let from = (n + 1) * GAP - p.hit;
        add(&mut sound, from, &p.sound, loud);
        // The system tells of the press up to 10 ms after the hit, of the way up around its sound.
        reports.push(((n + 1) * GAP + dice.roll(0.0, 480.0) as usize, true));
        reports.push((from + p.up + dice.roll(0.0, 480.0) as usize - 240, false));
    }
    let count = r.presses.len();
    let class: Vec<usize> = r.presses.iter().map(|p| p.key).collect();
    // For "was there a key at all?": presses and the moments between them take turns.
    let whether = |x: &[f32], delay: usize| {
        let (press, none) = (listen(x, count, delay), listen(x, count, delay + GAP / 2));
        let both: Heard = press.into_iter().zip(none).flat_map(|(a, b)| [a, b]).collect();
        let class: Vec<usize> = (0..2 * count).map(|n| n % 2).collect();
        guessed(&both, &both, &class, 2)
    };
    let save = |title: &str, x: &[f32], delay: usize| {
        let Some(folder) = r.save else { return };
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: RATE,
            bits_per_sample: 32,
            sample_format: hound::SampleFormat::Float,
        };
        let file = format!("{folder}/{name}, {title}.wav");
        let mut wav = hound::WavWriter::create(&file, spec).unwrap_or_else(|e| panic!("{file}: {e}"));
        x[delay..]
            .iter()
            .for_each(|x| wav.write_sample(*x).expect("no space"));
        wav.finalize().expect("no space");
        let lines: String = class
            .iter()
            .enumerate()
            .map(|(n, key)| format!("{} {key}\n", (n + 1) * GAP))
            .collect();
        std::fs::write(format!("{folder}/presses.txt"), lines).expect("no space");
    };
    save("no filter", &sound, 0);
    let open = listen(&sound, count, 0);
    let mut table = format!(
        "{:<17}{name:<20}{:>9.1}%{:>9}{:>11.0}%\n",
        "no filter",
        guessed(&open, &open, &class, r.keys),
        "-",
        whether(&sound, 0)
    );
    let filtered = |x: &[f32], mode, hybrid_base| {
        let p = Params {
            mode,
            hybrid_base,
            source: r.source,
            lookahead_ms: r.delay,
            strict: r.strict,
            ..Params::default()
        };
        let mut engine = Engine::new(RATE, 1, 7);
        // The delay settles before the first key.
        run(&mut engine, p, &vec![0.0; 4800], &[]);
        let out = run_reports(&mut engine, p, x, &reports);
        (out, engine.latency())
    };
    for &(mode, hybrid_base, title) in r.modes {
        let (out, late) = filtered(&sound, mode, hybrid_base);
        save(title, &out, late);
        let hidden = listen(&out, count, late);
        let (a, b) = (
            guessed(&open, &hidden, &class, r.keys),
            guessed(&hidden, &hidden, &class, r.keys),
        );
        let found = whether(&out, late);
        table += &format!("{title:<17}{name:<20}{a:>9.1}%{b:>8.1}%{found:>11.0}%\n");
    }
    if talking {
        // How far the voice is from what was said, with the keys in it and without.
        let (out, late) = filtered(&sound, Mode::Mute, HybridBase::Uniform);
        let at = || (1..count).map(|n| n * GAP);
        let off = |x: &[f32]| (snr_db(&still[..x.len()], x), colour_db(&still, x, at()));
        let (open, hidden) = (off(&sound), off(&out[late..]));
        table += &format!(
            "the voice above everything else: {:.1} dB open, {:.1} dB filtered; its bands are off by {:.1} and {:.1} dB\n",
            open.0, hidden.0, open.1, hidden.1
        );
    }
    table + "\n"
}

fn main() {
    let mut dice = Dice(42);
    let (mut keys, mut voice, mut delay) = (None, None, Params::default().lookahead_ms);
    let (mut only, mut save, mut source) = (None, None, TriggerSource::Both);
    let mut strict = false;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--ear" {
            source = TriggerSource::Audio;
            continue;
        }
        if arg == "--strict" {
            strict = true;
            continue;
        }
        let value = args.next().unwrap_or_else(|| panic!("{arg} needs a value"));
        match arg.as_str() {
            "--keys" => keys = Some(value),
            "--voice" => voice = Some(value),
            "--delay" => delay = value.parse().expect("a number after --delay"),
            "--mode" => only = Some(value),
            "--save" => save = Some(value),
            _ => panic!("usage: attack [--keys FOLDER] [--voice speech.wav] [--delay MS] [--mode NAME] [--save FOLDER] [--ear] [--strict]"),
        }
    }
    let mut presses = keys.map_or_else(|| invented(&mut dice), |folder| recorded(&folder));
    let keys = presses.iter().map(|p| p.key + 1).max().expect("no presses");
    // In random order, and as loud as a keyboard next to the microphone: half of the presses peak above 0.2.
    for i in (1..presses.len()).rev() {
        presses.swap(i, (dice.roll(0.0, (i + 1) as f32) as usize).min(i));
    }
    let peak = |p: &Press| p.sound.iter().fold(0.0f32, |m, x| m.max(x.abs()));
    let mut peaks: Vec<f32> = presses.iter().map(peak).collect();
    peaks.sort_by(f32::total_cmp);
    let usual = 0.2 / peaks[peaks.len() / 2];
    let long = (presses.len() + 2) * GAP;
    let voice = voice.map_or_else(
        || speech(long, 11),
        |path| {
            let x = read(path.as_ref());
            let power = (x.iter().map(|x| x * x).sum::<f32>() / x.len() as f32).sqrt();
            x.iter().cycle().take(long).map(|x| x * 0.07 / power).collect()
        },
    );
    let room: Vec<f32> = (0..long).map(|_| dice.roll(-1e-3, 1e-3)).collect();
    println!(
        "{} presses of {keys} keys. Guessed right by the attacker, where blind guessing gives {:.1} % and 50 %:\n",
        presses.len(),
        100.0 / keys as f32
    );
    println!("{:<37}{:>19}{:>12}", "", "which key, learned", "pressed");
    println!("{:<37}{:>19}{:>12}", "", "from open/filtered", "at all?");
    let scenes = [
        ("silent, loud keys", usual, false),
        ("talking, loud keys", usual, true),
        ("talking, soft keys", 0.2 * usual, true),
    ];
    let modes: Vec<_> = MODES
        .into_iter()
        .filter(|m| only.as_ref().is_none_or(|o| o == m.2))
        .collect();
    let r = &Room {
        modes: &modes,
        save: save.as_deref(),
        source,
        strict,
        presses: &presses,
        keys,
        voice: &voice,
        room: &room,
        delay,
    };
    // Each scene on a core of its own.
    std::thread::scope(|scope| {
        for table in scenes.map(|(name, loud, talking)| scope.spawn(move || scene(r, name, loud, talking))) {
            print!("{}", table.join().expect("a scene failed"));
        }
    });
}

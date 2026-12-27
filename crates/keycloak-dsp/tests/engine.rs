mod common;

use common::*;
use keycloak_dsp::{Engine, HybridBase, Mode, Params, SharedParams, TriggerBus, TriggerSource};
use std::f32::consts::PI;

/// The standard delay of 250 ms.
const LATENCY: usize = 12_000;

fn only(mode: Mode) -> Params {
    Params {
        mode,
        source: TriggerSource::Audio,
        ..Params::default()
    }
}

/// 200 ms of silence, the key, and 200 ms more.
fn pressed(key: &[f32]) -> Vec<f32> {
    let mut x = vec![0.0; 9600 + key.len() + 9600 + LATENCY];
    add(&mut x, 9600, key, 1.0);
    x
}

fn after(out: &[f32]) -> &[f32] {
    &out[9600 + LATENCY - 240..9600 + LATENCY + 3840]
}

fn low_key() -> Vec<f32> {
    key(&[(3200.0, 1.0)], 8.0)
}

fn high_key() -> Vec<f32> {
    key(&[(5800.0, 1.0)], 8.0)
}

#[test]
fn the_delay_is_exact_to_the_sample() {
    for rate in [44_100, 48_000, 96_000] {
        for (ms, block) in [(15.0, 64), (17.5, 333), (20.0, 1024), (250.0, 480), (400.0, 480)] {
            let mut engine = Engine::new(rate, 1, 1);
            let shared = SharedParams::new(Params {
                bypass: true,
                lookahead_ms: ms,
                ..Params::default()
            });
            let bus = TriggerBus::new();
            // The change from the standard delay takes some milliseconds.
            engine.process_block(&mut [&mut vec![0.0; rate as usize]], &shared, &bus, 0);
            let mut x = vec![0.0; rate as usize];
            x[100] = 1.0;
            for b in x.chunks_mut(block) {
                engine.process_block(&mut [b], &shared, &bus, 0);
            }
            let want = (rate as f32 * ms / 1000.0).round() as usize;
            assert_eq!(engine.latency(), want);
            let found: Vec<_> = x.iter().enumerate().filter(|(_, x)| **x != 0.0).collect();
            assert_eq!(found, [(100 + want, &1.0)], "{rate} Hz, {ms} ms");
        }
    }
}

#[test]
fn two_keys_sound_the_same_in_uniform_mode() {
    let (a, b) = (pressed(&low_key()), pressed(&high_key()));
    let before = alike(&spectrum(&a[9600..13_000]), &spectrum(&b[9600..13_000]));
    let hide = |x: &[f32]| run(&mut Engine::new(RATE, 1, 1), only(Mode::Uniform), x, &[]);
    let (a, b) = (hide(&a), hide(&b));
    let now = alike(&spectrum(after(&a)), &spectrum(after(&b)));
    println!("likeness of the two keys: {before:.3} before, {now:.4} after");
    assert!(before < 0.3, "{before}");
    assert!(now > 0.99, "{now}");
}

#[test]
fn the_same_key_never_sounds_the_same_in_scramble_mode() {
    let x = pressed(&low_key());
    let runs: Vec<_> = (0..12)
        .map(|seed| {
            spectrum(after(&run(
                &mut Engine::new(RATE, 1, seed),
                only(Mode::Scramble),
                &x,
                &[],
            )))
        })
        .collect();
    let mut sum = 0.0;
    let mut pairs = 0.0;
    for i in 0..runs.len() {
        for j in 0..i {
            sum += alike(&runs[i], &runs[j]);
            pairs += 1.0;
        }
    }
    let mean = sum / pairs;
    println!("likeness of one key to itself: 1 before, {mean:.3} after");
    assert!(mean < 0.8, "{mean}");
    // And one engine does not repeat itself either.
    let mut twice = x.clone();
    twice.extend(&x);
    let out = run(&mut Engine::new(RATE, 1, 5), only(Mode::Scramble), &twice, &[]);
    let (first, second) = (spectrum(after(&out)), spectrum(after(&out[x.len()..])));
    assert!(alike(&first, &second) < 0.98);
}

#[test]
fn a_voice_without_keystrokes_passes_unchanged() {
    let long = RATE as usize * 3;
    let fade = |i: usize| (i as f32 / 2400.0).min(1.0);
    let sine = |f: f32| -> Vec<f32> {
        (0..long)
            .map(|i| 0.3 * fade(i) * (2.0 * PI * f * i as f32 / RATE as f32).sin())
            .collect()
    };
    for (name, x) in [
        ("300 Hz", sine(300.0)),
        ("800 Hz", sine(800.0)),
        ("1.5 kHz", sine(1500.0)),
        ("voice", voice(long)),
    ] {
        for mode in [Mode::Scramble, Mode::Uniform, Mode::Hybrid, Mode::Mute] {
            let out = run(&mut Engine::new(RATE, 1, 1), only(mode), &x, &[]);
            assert!(
                out[LATENCY..] == x[..long - LATENCY],
                "{name}, {mode:?}: not the same to the last bit"
            );
        }
    }
}

/// The same presses in a voice, once with silent keys and once with loud ones.
#[test]
fn a_voice_stays_clear_while_keys_are_pressed() {
    let voice = speech(RATE as usize * 20, 5);
    let presses: Vec<_> = (1..65).map(|k| k * 14_400 + 300).collect();
    let mut typed = voice.clone();
    presses
        .iter()
        .for_each(|at| add(&mut typed, at - 300, &low_key(), 1.0));
    let p = Params {
        mode: Mode::Mute,
        ..Params::default()
    };
    let run = |x: &[f32]| run(&mut Engine::new(RATE, 1, 1), p, x, &presses)[LATENCY..].to_vec();
    let (quiet, loud) = (run(&voice), run(&typed));
    let voice = &voice[..quiet.len()];
    let (damage, open) = (snr_db(voice, &quiet), snr_db(voice, &typed[..quiet.len()]));
    let left = snr_db(voice, &loud);
    println!("silent keys: {damage:.1} dB; loud keys: {open:.1} dB open, {left:.1} dB filtered");
    // Babble that never says the same thing twice, and a key in every one of its syllables: real speech fares better.
    assert!(damage > 12.0, "{damage} dB");
    assert!(left > open - 1.0, "{left} dB");
}

#[test]
fn a_voice_that_begins_with_a_key_is_back_at_once() {
    let mut x = vec![0.0; 96_000];
    // Typing without a pause, and a loud steady vowel from half a second on.
    let presses: Vec<_> = (1..39).map(|k| k * 2400).collect();
    presses.iter().for_each(|&at| add(&mut x, at, &low_key(), 0.3));
    add(
        &mut x,
        24_000,
        &voice(72_000)
            .iter()
            .enumerate()
            .map(|(i, v)| v * (i as f32 / 240.0).min(1.0))
            .collect::<Vec<_>>(),
        1.0,
    );
    let p = Params {
        mode: Mode::Mute,
        ..Params::default()
    };
    let out = run(&mut Engine::new(RATE, 1, 1), p, &x, &presses);
    let energy = |x: &[f32]| x.iter().map(|x| x * x).sum::<f32>();
    let kept = energy(&out[24_000 + LATENCY + 9600..]) / energy(&x[24_000 + 9600..96_000 - LATENCY]);
    println!("{:.0} % of the voice", kept * 100.0);
    assert!(kept > 0.8, "{kept}");
}

/// A game takes the whole processor, and the program that reports the keys gets its turn too late.
#[test]
fn a_late_report_leaves_nothing_of_a_key_in_a_silent_room() {
    let (mut dice, noise) = (Dice(9), 3e-4);
    let mut x: Vec<f32> = (0..336_000).map(|_| dice.roll(-noise, noise)).collect();
    let presses: Vec<_> = (1..13).map(|k| k * 24_000).collect();
    for at in &presses {
        add(&mut x, at - 1440, &key(&[(700.0, 1.0), (1800.0, 0.5)], 8.0), 0.01);
        add(
            &mut x,
            *at,
            &key(&[(230.0, 1.0), (530.0, 0.6), (900.0, 0.2)], 25.0),
            0.1,
        );
        add(&mut x, at + 4320, &key(&[(600.0, 1.0), (2400.0, 0.3)], 6.0), 0.02);
    }
    let peak = |x: &[f32]| x.iter().fold(0.0f32, |p, x| p.max(x.abs()));
    for late in [0, 30, 60, 100, 150] {
        let late = late * RATE as usize / 1000;
        let keys: Vec<_> = presses
            .iter()
            .flat_map(|at| [(at + late, true), (at + 4320 + late, false)])
            .collect();
        // Without the detector for sharp clicks: most keys have none.
        let p = Params {
            source: TriggerSource::Hook,
            ..only(Mode::Mute)
        };
        let out = run_reports(&mut Engine::new(RATE, 1, 1), p, &x, &keys);
        for at in &presses {
            let left = peak(&out[at + LATENCY - 2880..at + LATENCY + 9600]);
            assert!(left < 5.0 * noise, "{left} at {at}, reports {late} samples late");
        }
    }
}

/// Many keys are more of a thump than of a click, and the finger touches them before they hit the bottom. In a silent
/// room the ear finds these as well, and leaves a word that begins alone.
#[test]
fn the_ear_tells_a_dull_key_in_a_silent_room_from_a_word() {
    let (mut dice, noise) = (Dice(5), 3e-4);
    let quiet: Vec<f32> = (0..240_000).map(|_| dice.roll(-noise, noise)).collect();
    let mut x = quiet.clone();
    let presses: Vec<_> = (1..9).map(|k| k * 24_000).collect();
    for at in &presses {
        let low = dice.roll(150.0, 260.0);
        add(&mut x, at - 1440, &key(&[(700.0, 1.0), (1800.0, 0.5)], 8.0), 0.01);
        add(
            &mut x,
            *at,
            &key(&[(low, 1.0), (2.3 * low, 0.6), (900.0, 0.2)], 25.0),
            0.1,
        );
        add(&mut x, at + 4320, &key(&[(600.0, 1.0), (2400.0, 0.3)], 6.0), 0.02);
    }
    let p = Params {
        source: TriggerSource::Audio,
        ..only(Mode::Mute)
    };
    let peak = |x: &[f32]| x.iter().fold(0.0f32, |p, x| p.max(x.abs()));
    let out = run(&mut Engine::new(RATE, 1, 1), p, &x, &[]);
    for at in &presses {
        let left = peak(&out[at + LATENCY - 2880..at + LATENCY + 9600]);
        assert!(left < 5.0 * noise, "{left} at {at}");
    }

    let mut x = quiet;
    for (k, at) in presses.iter().enumerate() {
        // "aah", each in another pitch.
        let pitch = 100.0 + 12.0 * k as f32;
        let word = (0..14_400).map(|i| {
            let t = i as f32 / RATE as f32;
            let loud = (t / 0.015).min(1.0) * ((0.3 - t) / 0.06).min(1.0);
            let tones = (1..25).map(|h| {
                let hz = h as f32 * pitch;
                let near = |formant: f32| (-((hz - formant) / 180.0).powi(2)).exp();
                (0.03 + near(700.0) + 0.6 * near(1200.0) + 0.3 * near(2500.0)) * (2.0 * PI * hz * t).sin()
            });
            0.05 * loud * tones.sum::<f32>()
        });
        add(&mut x, *at, &word.collect::<Vec<_>>(), 1.0);
    }
    let out = run(&mut Engine::new(RATE, 1, 1), p, &x, &[]);
    for at in &presses {
        let same = out[at + LATENCY - 960..at + LATENCY + 12_000] == x[at - 960..at + 12_000];
        assert!(same, "the word at {at} was taken for a key");
    }
}

#[test]
fn a_key_that_rings_on_is_covered_to_its_end() {
    let tone = |hz: f32, i: usize| (2.0 * PI * hz * i as f32 / 48_000.0).sin();
    let fade = |ms: f32, i: usize| (-(i as f32) / (48.0 * ms)).exp();
    let rings: Vec<f32> = (0..7200).map(|i| 0.2 * tone(3000.0, i) * fade(30.0, i)).collect();
    // The desk hums on for a third of a second. Its low tones are so close to each other that they swell again and
    // again on the way.
    let hums: Vec<f32> = (0..16_800)
        .map(|i| {
            let hit = tone(2500.0, i) * fade(6.0, i);
            let desk =
                tone(95.0, i) + tone(117.0, i) + tone(211.0, i) + 0.5 * tone(320.0, i) + 0.5 * tone(338.0, i);
            (0.2 * hit + 0.1 * desk * fade(70.0, i)) * ((16_800 - i) as f32 / 2400.0).min(1.0)
        })
        .collect();
    for (name, sound, late) in [("rings", rings, 60), ("hums", hums, 250)] {
        let mut dice = Dice(1);
        let mut x: Vec<f32> = (0..96_000).map(|_| dice.roll(-1e-4, 1e-4)).collect();
        let presses = [9600, 38_400, 67_200];
        presses.iter().for_each(|at| add(&mut x, *at, &sound, 1.0));
        let peak = |x: &[f32]| x.iter().fold(0.0f32, |p, x| p.max(x.abs()));
        // Long after the usual 60 ms it still has a tenth of its loudness, or nearly.
        assert!(peak(&x[9600 + 48 * late..9600 + 48 * late + 1920]) > 0.005);
        let out = run(&mut Engine::new(RATE, 1, 1), only(Mode::Mute), &x, &[]);
        for at in presses {
            let left = peak(&out[at + LATENCY - 480..at + LATENCY + 16_800]);
            assert!(left < 0.003, "{name}, at {at}: {left}");
        }
    }
}

#[test]
fn the_release_of_a_key_is_covered_without_a_click() {
    let (shared, bus) = (
        SharedParams::new(Params {
            mode: Mode::Uniform,
            source: TriggerSource::Hook,
            ..Params::default()
        }),
        TriggerBus::new(),
    );
    bus.set_alive(true);
    let mut engine = Engine::new(RATE, 1, 1);
    let mut x = vec![0.0; 24_000];
    engine.process_block(&mut [&mut vec![0.0; 9600]], &shared, &bus, 0);
    add(&mut x, 4800, &low_key(), 0.05);
    bus.push(200_000_000 + 4800 * 1_000_000 / 48, false);
    engine.process_block(&mut [&mut x], &shared, &bus, 200_000_000);
    assert!(x.iter().all(|x| x.abs() < 1e-4));
}

#[test]
fn nothing_of_the_key_gets_out_before_the_cover_closes() {
    let p = only(Mode::Mute);
    for k in [low_key(), high_key(), key(&[(400.0, 1.0), (4000.0, 0.7)], 10.0)] {
        let x = pressed(&k);
        let out = run(&mut Engine::new(RATE, 1, 1), p, &x, &[]);
        let peak = |x: &[f32]| x.iter().fold(0.0f32, |p, x| p.max(x.abs()));
        let leak = 20.0 * (peak(&out) / peak(&x)).log10();
        println!("leak: {leak:.1} dB");
        assert!(leak < -35.0, "{leak} dB");
    }
}

#[test]
fn the_hook_covers_what_is_too_faint_to_hear() {
    let mut x = vec![0.0; 24_000];
    let faint: Vec<_> = low_key().iter().map(|x| x * 0.002).collect();
    add(&mut x, 9600, &faint, 1.0);
    let p = Params {
        click_db: -60.0,
        sensitivity: 0.0,
        source: TriggerSource::Hook,
        ..Params::default()
    };
    let energy = |x: &[f32]| x.iter().map(|x| x * x).sum::<f32>();
    // The system reports the key 10 ms after it sounded.
    let hidden = run(&mut Engine::new(RATE, 1, 1), p, &x, &[9600 + 480]);
    assert!(
        energy(&hidden) < energy(&x) * 1e-3,
        "{} of {}",
        energy(&hidden),
        energy(&x)
    );
    let heard = run(
        &mut Engine::new(RATE, 1, 1),
        Params {
            source: TriggerSource::Audio,
            ..p
        },
        &x,
        &[],
    );
    assert!((energy(&heard) / energy(&x) - 1.0).abs() < 1e-3);
}

/// Where the clicks of a signal begin.
fn clicks(out: &[f32]) -> Vec<usize> {
    let mut found: Vec<usize> = Vec::new();
    for (i, x) in out.iter().enumerate() {
        if x.abs() > 0.004 && found.last().is_none_or(|l| i - l > 2400) {
            found.push(i);
        }
    }
    found
}

#[test]
fn a_key_that_is_heard_and_reported_clicks_once() {
    let mut x = vec![0.0; 96_000];
    let presses: Vec<_> = (1..8).map(|k| k * 9600).collect();
    presses.iter().for_each(|&at| add(&mut x, at, &low_key(), 1.0));
    let late: Vec<_> = presses.iter().map(|p| p + 500).collect();
    let mode = Mode::Uniform;
    for source in [TriggerSource::Audio, TriggerSource::Hook, TriggerSource::Both] {
        let out = run(
            &mut Engine::new(RATE, 1, 1),
            Params {
                mode,
                source,
                ..Params::default()
            },
            &x,
            &late,
        );
        assert_eq!(clicks(&out).len(), 7, "{source:?}");
    }
}

#[test]
fn decoys_come_while_typing_and_only_then() {
    let mut x = vec![0.0; RATE as usize * 20];
    // Ten seconds of typing, then ten of silence.
    let presses: Vec<_> = (1..50).map(|k| k * 9600).collect();
    presses.iter().for_each(|&at| add(&mut x, at, &low_key(), 1.0));
    let p = |decoy_rate, hybrid_base| Params {
        decoy_rate,
        hybrid_base,
        ..only(Mode::Hybrid)
    };
    for base in [HybridBase::Uniform, HybridBase::Scramble] {
        let count = |rate| {
            let out = run(&mut Engine::new(RATE, 1, 3), p(rate, base), &x, &[]);
            let late = clicks(&out[RATE as usize * 12..]).len();
            (clicks(&out).len(), late)
        };
        assert_eq!(count(0.0), (49, 0), "{base:?}");
        let (many, late) = count(1.0);
        println!("{base:?}: {many} clicks for 49 keys");
        assert!(many > 65, "{base:?}: {many}");
        assert_eq!(late, 0, "{base:?}");
    }
}

#[test]
fn the_test_switch_needs_no_keyboard() {
    let p = Params {
        test: true,
        ..only(Mode::Uniform)
    };
    let out = run(
        &mut Engine::new(RATE, 1, 1),
        p,
        &vec![0.0; RATE as usize * 2],
        &[],
    );
    assert_eq!(clicks(&out).len(), 4);
}

#[test]
fn channels_stay_apart_and_strange_input_does_no_harm() {
    let mut engine = Engine::new(RATE, 2, 1);
    let shared = SharedParams::new(only(Mode::Mute));
    let bus = TriggerBus::new();
    let mut left: Vec<f32> = pressed(&low_key());
    // The voice of someone else, on the other channel: it is mended, and never mixed with the left one.
    let mut right = vec![0.0; left.len()];
    let mut third = vec![0.5; left.len()];
    left[50] = f32::NAN;
    left[51] = f32::INFINITY;
    engine.process_block(&mut [&mut left, &mut right, &mut third], &shared, &bus, 0);
    assert!(
        left.iter().all(|x| x.is_finite() && x.abs() < 0.01),
        "the key gets out"
    );
    assert!(
        right.iter().all(|x| x.abs() < 1e-4),
        "one channel is heard in the other"
    );
    assert!(
        third.iter().all(|x| *x == 0.0),
        "a channel without a place gets out uncovered"
    );
    engine.process_block(&mut [], &shared, &bus, 0);
    // The click is the same on both, so that it comes from the middle.
    let shared = SharedParams::new(only(Mode::Uniform));
    let mut engine = Engine::new(RATE, 2, 1);
    let (mut left, mut right) = (pressed(&low_key()), pressed(&low_key()));
    engine.process_block(&mut [&mut left, &mut right], &shared, &bus, 0);
    assert_eq!(clicks(&left).len(), 1);
    assert_eq!(clicks(&left), clicks(&right));
}

/// The filter has to know the room before it can tell a voice from it. Until then, and whenever the room changes, no
/// key may get out. Only a room that suddenly gets far louder is taken for a voice, for up to two seconds.
#[test]
fn keys_are_covered_from_the_first_second_on_and_whatever_the_room_does() {
    let second = RATE as usize;
    let long = 30 * second;
    // The microphone is off from the 6th to the 16th second. From the 22nd on the room is 20 dB louder.
    let on = |i: usize| f32::from(!(6 * second..16 * second).contains(&i));
    let room = |i: usize| if i < 22 * second { 3e-4 } else { 3e-3 };
    let presses: Vec<_> = (1..long / 14_400 - 1).map(|k| k * 14_400).collect();
    // A noise gate opens for a key within 25 ms, waits 200 ms and closes within 150 ms. What is left of the key no
    // longer strikes: the ear does not know it, only the hook does.
    let seldom: Vec<_> = (1..long / 28_800 - 1).map(|k| k * 28_800).collect();
    let gate = |i: usize| {
        let after = (i % 28_800) as f32 / 48.0;
        if i < 28_800 {
            1.0
        } else {
            (after / 25.0).min(1.0) * ((350.0 - after) / 150.0).clamp(0.0, 1.0)
        }
    };
    type Course<'a> = &'a dyn Fn(usize) -> f32;
    let cases: [(&str, &[usize], Course, Course); 2] = [
        ("switched off and on", &presses, &on, &room),
        ("behind a noise gate", &seldom, &gate, &|_| 3e-4),
    ];
    for (name, presses, open, room) in cases {
        let mut dice = Dice(3);
        let mut x: Vec<f32> = (0..long).map(|i| room(i) * dice.roll(-1.0, 1.0)).collect();
        for at in presses {
            let parts = [(dice.roll(400.0, 1500.0), 1.0), (dice.roll(2000.0, 6000.0), 0.7)];
            add(&mut x, *at, &key(&parts, 10.0), 0.5);
        }
        x.iter_mut().enumerate().for_each(|(i, x)| *x *= open(i));
        for (source, reports) in [("by ear", &[][..]), ("with the hook", presses)] {
            if name == "behind a noise gate" && reports.is_empty() {
                continue;
            }
            let p = Params {
                source: TriggerSource::Both,
                ..only(Mode::Mute)
            };
            let out = run(&mut Engine::new(RATE, 1, 1), p, &x, reports);
            let mut worst = (0.0f32, 0.0);
            let louder = 21 * second..24 * second;
            for at in presses
                .iter()
                .filter(|at| **at + 2880 + LATENCY < long && !louder.contains(at))
            {
                let near = &out[at + LATENCY - 480..at + LATENCY + 2880];
                let left = near.iter().fold(0.0f32, |p, x| p.max(x.abs())) / room(at + 2880);
                worst = if left > worst.0 {
                    (left, *at as f32 / RATE as f32)
                } else {
                    worst
                };
            }
            println!(
                "{name}, {source}: at most {:.1} times the noise of the room, at {:.1} s",
                worst.0, worst.1
            );
            assert!(worst.0 < 4.0, "{name}, {source}: {worst:?}");
        }
    }
}

/// Many interfaces bring the microphone on the left channel and nothing on the right one.
#[test]
fn a_microphone_on_one_channel_is_covered_as_well_as_on_two() {
    let mut dice = Dice(9);
    let mut typed: Vec<f32> = (0..RATE as usize * 12).map(|_| dice.roll(-1e-4, 1e-4)).collect();
    let presses: Vec<_> = (1..36).map(|k| k * 14_400).collect();
    for at in &presses {
        let k = key(
            &[(dice.roll(500.0, 1500.0), 1.0), (dice.roll(2000.0, 6000.0), 0.7)],
            10.0,
        );
        add(&mut typed, *at, &k, 1.0);
    }
    let peak = |x: &[f32]| x.iter().fold(0.0f32, |p, x| p.max(x.abs()));
    for (name, right) in [
        ("one channel", vec![0.0; typed.len()]),
        ("two channels", typed.clone()),
    ] {
        let mut engine = Engine::new(RATE, 2, 1);
        let (shared, bus) = (SharedParams::new(only(Mode::Mute)), TriggerBus::new());
        let (mut left, mut other) = (typed.clone(), right.clone());
        engine.process_block(&mut [&mut left, &mut other], &shared, &bus, 0);
        let left_over = peak(&left) / peak(&typed);
        println!("{name}: {left_over:.5} of the keys is left");
        assert!(left_over < 0.005, "{name}: {left_over}");
        if right[presses[0]..] == typed[presses[0]..] {
            assert_eq!(
                left, other,
                "one microphone on two channels is no longer in the middle"
            );
        } else {
            assert!(peak(&other) < 1e-4);
        }
    }
}

#[test]
fn it_is_much_faster_than_real_time() {
    let mut x = voice(RATE as usize * 10);
    (1..45).for_each(|k| add(&mut x, k * 9600, &low_key(), 1.0));
    let p = Params {
        decoy_rate: 1.0,
        hybrid_base: HybridBase::Scramble,
        ..only(Mode::Hybrid)
    };
    let mut engine = Engine::new(RATE, 1, 1);
    let start = std::time::Instant::now();
    run(&mut engine, p, &x, &[]);
    let share = start.elapsed().as_secs_f32() / 10.0;
    println!("{:.2} % of one processor core", share * 100.0);
    assert!(share < 0.5, "{share}");
}

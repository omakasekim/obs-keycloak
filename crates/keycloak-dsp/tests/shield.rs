//! While a password is typed, nothing of the microphone comes out, whatever else the filter is set to.

mod common;

use common::key;
use keycloak_dsp::{Engine, Params, SharedParams, ShieldMode, TriggerBus};
use std::{f32::consts::TAU, ops::Range};

const BLOCK: usize = 480;

/// A loud tone: at its peaks, a cut without a fade would be a step of half the full scale.
fn tone(rate: u32, len: usize) -> Vec<f32> {
    (0..len)
        .map(|i| 0.5 * (TAU * 300.0 * i as f32 / rate as f32).cos())
        .collect()
}

/// What a scene tells the engine: while which samples a password field has the keyboard, what the helper asks for
/// then, and where it reports key presses. `keys: None` is a helper that does not see the keys.
struct Scene<'a> {
    rate: u32,
    channels: usize,
    focus: Range<usize>,
    mode: ShieldMode,
    keys: Option<&'a [usize]>,
}

impl Scene<'_> {
    /// Runs `signal` through on every channel, in blocks of 10 ms, and gives back the first channel.
    fn play(&self, p: Params, signal: &[f32]) -> Vec<f32> {
        let mut engine = Engine::new(self.rate, self.channels, 7);
        let (shared, bus) = (SharedParams::new(p), TriggerBus::new());
        let ns = |sample: usize| 1_000_000_000 + sample as u64 * 1_000_000_000 / u64::from(self.rate);
        bus.set_alive(self.keys.is_some());
        let mut planes = vec![signal.to_vec(); self.channels];
        engine.process_block(&mut [&mut [][..]], &shared, &bus, ns(0));
        for from in (0..signal.len()).step_by(BLOCK) {
            let to = (from + BLOCK).min(signal.len());
            let mode = if self.focus.contains(&from) {
                self.mode
            } else {
                ShieldMode::Normal
            };
            engine.set_helper(true, mode);
            for at in self.keys.unwrap_or(&[]) {
                if (from..to).contains(at) {
                    bus.push(ns(*at), true);
                }
            }
            let mut block: Vec<&mut [f32]> = planes.iter_mut().map(|p| &mut p[from..to]).collect();
            engine.process_block(&mut block, &shared, &bus, ns(from));
        }
        for other in &planes[1..] {
            assert!(planes[0] == *other, "the channels differ");
        }
        planes.swap_remove(0)
    }
}

/// Only delayed, so that everything the shield does is seen.
fn bypassed() -> Params {
    Params {
        bypass: true,
        ..Params::default()
    }
}

fn step(x: &[f32]) -> f32 {
    x.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max)
}

fn power(x: &[f32]) -> f32 {
    x.iter().map(|x| x * x).sum::<f32>() / x.len() as f32
}

/// How much of the tone of 300 Hz is in `x`, as a share of all that a full tone would be.
fn tone_in(x: &[f32], rate: u32) -> f32 {
    let (mut re, mut im) = (0.0f32, 0.0f32);
    for (i, x) in x.iter().enumerate() {
        let turn = TAU * 300.0 * i as f32 / rate as f32;
        (re, im) = (re + x * turn.cos(), im + x * turn.sin());
    }
    2.0 * re.hypot(im) / x.len() as f32
}

#[test]
fn a_password_field_silences_the_microphone_without_a_click_even_in_bypass() {
    for (rate, channels) in [(48_000, 1), (48_000, 2), (44_100, 1), (44_100, 2)] {
        let second = rate as usize;
        // A quarter of a second of delay, and a fade of 5 ms.
        let (delay, fade) = (
            (rate as f32 * 0.25 + 0.5) as usize,
            (rate as f32 * 0.005 + 0.5) as usize,
        );
        let lead = (0.120 * rate as f32) as usize;
        let signal = tone(rate, 6 * second);
        // Whole blocks, so that the end is known to the sample.
        let focus = 200 * BLOCK..300 * BLOCK;
        let scene = Scene {
            rate,
            channels,
            focus: focus.clone(),
            mode: ShieldMode::HardMute,
            keys: None,
        };
        let out = scene.play(bypassed(), &signal);
        let (from, to) = (focus.start - lead + delay, focus.end + delay);
        assert!(out[from..to].iter().all(|x| *x == 0.0), "{rate}: not silent");
        assert!(out[delay..from - fade] == signal[..from - fade - delay]);
        assert!(out[to + fade..] == signal[to + fade - delay..signal.len() - delay]);
        // Without a fade, the tone would break off at one of its peaks.
        let mut cut = out.clone();
        cut[delay..].copy_from_slice(&signal[..signal.len() - delay]);
        cut[from..to].fill(0.0);
        // From where the tone has begun.
        let (smooth, hard) = (step(&out[delay..]), step(&cut[delay..]));
        println!("{rate} Hz, {channels} channels: the largest step is {smooth:.4} with the fade, {hard:.4} without");
        assert!(hard > 0.35 && smooth < 0.03, "{rate}: {smooth} {hard}");
        assert!(
            smooth < 1.2 * step(&signal),
            "{rate}: louder steps than the tone itself"
        );
    }
}

#[test]
fn it_does_nothing_when_it_is_switched_off_or_no_password_is_typed() {
    let signal = tone(48_000, 4 * 48_000);
    let scene = |mode, focus| Scene {
        rate: 48_000,
        channels: 1,
        focus,
        mode,
        keys: None,
    };
    let off = Params {
        shield: false,
        ..bypassed()
    };
    let without = scene(ShieldMode::HardMute, 100 * BLOCK..200 * BLOCK).play(off, &signal);
    assert!(without[12_000..] == signal[..signal.len() - 12_000]);
    let unfocused = scene(ShieldMode::Normal, 100 * BLOCK..200 * BLOCK).play(bypassed(), &signal);
    assert!(unfocused[12_000..] == signal[..signal.len() - 12_000]);
}

#[test]
fn a_helper_that_sees_the_keys_covers_only_the_time_they_move() {
    let (rate, delay) = (48_000, 12_000);
    let signal = tone(rate, 12 * 48_000);
    // The field has the keyboard from second 1 to second 9, and the password is typed from second 3 to second 4.
    let keys: Vec<usize> = (0..6).map(|k| 3 * 48_000 + k * 9600).collect();
    let scene = Scene {
        rate,
        channels: 1,
        focus: 100 * BLOCK..900 * BLOCK,
        mode: ShieldMode::HardMute,
        keys: Some(&keys),
    };
    let out = scene.play(bypassed(), &signal);
    let (first, last) = (keys[0], keys[5]);
    // Untouched while the field only waits.
    let before = first - 5760 - 240 + delay;
    assert!(out[delay..before] == signal[..before - delay]);
    // Silent from 120 ms before the first report until 1.2 s after the last one at least, and 2 s at most.
    assert!(out[first - 5760 + delay..last + 57_600 + delay]
        .iter()
        .all(|x| *x == 0.0));
    let after = last + 96_000 + 240 + delay;
    assert!(out[after..] == signal[after - delay..signal.len() - delay]);
    assert!(power(&out[after..after + 48_000]) > 0.1);
}

#[test]
fn nothing_of_a_key_in_a_password_field_gets_out_whatever_the_filter_is_set_to() {
    let (rate, delay) = (48_000usize, 12_000);
    let sound = key(&[(900.0, 1.0), (3200.0, 0.8), (5400.0, 0.5)], 12.0);
    let hits: Vec<usize> = (0..5).map(|k| 2 * rate + k * 12_000).collect();
    // The system reports a key 30 ms after it began to sound.
    let reports: Vec<usize> = hits.iter().map(|hit| hit + 1440).collect();
    let mut signal = vec![0.0f32; 8 * rate];
    for (i, x) in signal.iter_mut().enumerate() {
        // The room.
        *x = 1e-4 * ((i * 7919 % 1000) as f32 / 500.0 - 1.0);
    }
    for hit in &hits {
        common::add(&mut signal, *hit, &sound, 1.0);
    }
    let scene = Scene {
        rate: rate as u32,
        channels: 1,
        focus: 150 * BLOCK..500 * BLOCK,
        mode: ShieldMode::HardMute,
        keys: Some(&reports),
    };
    for p in [
        Params::default(),
        bypassed(),
        Params {
            mode: keycloak_dsp::Mode::Scramble,
            ..Params::default()
        },
        Params {
            mode: keycloak_dsp::Mode::Hybrid,
            decoy_rate: 1.0,
            ..Params::default()
        },
        Params {
            source: keycloak_dsp::TriggerSource::Audio,
            ..Params::default()
        },
    ] {
        let out = scene.play(p, &signal);
        let covered = hits[0] - 2400 + delay..hits[4] + 48_000 + delay;
        assert!(out[covered].iter().all(|x| *x == 0.0), "{p:?}");
    }
}

#[test]
fn invented_keystrokes_take_the_place_of_the_microphone() {
    let (rate, delay) = (48_000, 12_000);
    let signal = tone(rate, 6 * 48_000);
    let focus = 200 * BLOCK..400 * BLOCK;
    let whole = Params {
        shield_whole: true,
        ..bypassed()
    };
    let asked_by_the_user = Params {
        shield_decoys: true,
        ..whole
    };
    for (mode, p) in [
        (ShieldMode::DecoyFlood, whole),
        (ShieldMode::HardMute, asked_by_the_user),
    ] {
        let scene = Scene {
            rate,
            channels: 2,
            focus: focus.clone(),
            mode,
            keys: Some(&[]),
        };
        let out = scene.play(p, &signal);
        let flood = &out[focus.start + delay..focus.end + delay];
        let loudest = flood.iter().fold(0.0f32, |m, x| m.max(x.abs()));
        // As loud as the click is set to, -30 dB, and nothing of the tone under it.
        assert!((0.02..0.05).contains(&loudest), "{loudest}");
        assert!(power(flood) > 1e-6);
        assert!(tone_in(flood, rate) < 1e-3, "{}", tone_in(flood, rate));
        assert!(tone_in(&out[delay..focus.start], rate) > 0.49);
        // Many keystrokes: some sound in every fifth of a second.
        assert!(flood.chunks(9600).all(|part| power(part) > 1e-7));
    }
}

#[test]
fn with_a_short_delay_the_whole_time_is_covered_even_if_the_helper_sees_keys() {
    let signal = tone(48_000, 4 * 48_000);
    let short = Params {
        lookahead_ms: 20.0,
        ..bypassed()
    };
    let scene = Scene {
        rate: 48_000,
        channels: 1,
        focus: 100 * BLOCK..200 * BLOCK,
        mode: ShieldMode::HardMute,
        keys: Some(&[]),
    };
    let out = scene.play(short, &signal);
    // What was out before the field got the keyboard cannot be taken back: 20 ms of delay, and the fade.
    assert!(out[100 * BLOCK + 960 + 240..200 * BLOCK + 960]
        .iter()
        .all(|x| *x == 0.0));
    assert!(power(&out[210 * BLOCK..]) > 0.1);
}

#[test]
fn a_field_that_keeps_the_keyboard_for_too_long_gives_the_microphone_back() {
    let (rate, delay) = (48_000, 12_000);
    let signal = tone(rate, 45 * 48_000);
    let scene = Scene {
        rate,
        channels: 1,
        focus: 100 * BLOCK..4400 * BLOCK,
        mode: ShieldMode::HardMute,
        keys: None,
    };
    let out = scene.play(bypassed(), &signal);
    let second = 48_000;
    assert!(out[2 * second + delay..30 * second + delay]
        .iter()
        .all(|x| *x == 0.0));
    let back = 32 * second + delay;
    assert!(out[back..] == signal[back - delay..signal.len() - delay]);
}

#[test]
fn digital_silence_ends_on_sound_focus_or_a_report() {
    for (mode, keys) in [
        (ShieldMode::Normal, None),
        (ShieldMode::HardMute, Some(&[96000usize][..])),
        (ShieldMode::DecoyFlood, None),
    ] {
        let scene = Scene {
            rate: 48000,
            channels: 2,
            focus: 96000..144000,
            mode,
            keys,
        };
        let mut input = vec![0.0; 240000];
        input[96000..].fill(0.25);
        let out = scene.play(bypassed(), &input);
        match mode {
            ShieldMode::Normal => assert_eq!(&out[12000..], &input[..228000]),
            ShieldMode::HardMute => assert!(out[108000..110000].iter().all(|&x| x == 0.0)),
            ShieldMode::DecoyFlood => {
                assert!(out[108000..145000].iter().any(|&x| x != 0.0));
                assert!(!out[108000..145000].contains(&0.25));
            }
        }
        assert_eq!(out[228000], 0.25);
    }
}

#[test]
fn a_lost_helper_cancels_the_extra_hold_after_a_key() {
    for mode in [ShieldMode::HardMute, ShieldMode::DecoyFlood] {
        let mut engine = Engine::new(48000, 1, 7);
        let shared = SharedParams::new(bypassed());
        let bus = TriggerBus::new();
        bus.set_alive(true);
        for i in 0..160 {
            let time = i * 10_000_000;
            engine.set_helper(i < 100, if i < 100 { mode } else { ShieldMode::Normal });
            if i == 50 {
                bus.push(time, true);
            }
            let mut audio = [0.25; BLOCK];
            engine.process_block(&mut [&mut audio], &shared, &bus, time);
            if (75..125).contains(&i) {
                assert!(!audio.contains(&0.25));
            }
            if i >= 126 {
                assert_eq!(audio, [0.25; BLOCK]);
            }
        }
    }
}

/// A listener who knows the invented keystrokes must not hear the real ones in them, not even by how loud they are.
#[test]
fn invented_keystrokes_say_nothing_about_the_real_ones() {
    let (rate, delay) = (48_000usize, 12_000);
    let sound = key(&[(900.0, 1.0), (3200.0, 0.8), (5400.0, 0.5)], 12.0);
    // The same three keys before the field has the keyboard, and then another password each time.
    let typed = |password: &[(usize, f32)]| {
        let mut signal: Vec<f32> = (0..9 * rate)
            .map(|i| 1e-4 * ((i * 7919 % 1000) as f32 / 500.0 - 1.0))
            .collect();
        let before = [(rate / 2, 0.3), (rate, 0.3), (3 * rate / 2, 0.3)];
        for (at, loud) in before.iter().chain(password) {
            common::add(&mut signal, *at, &sound, *loud);
        }
        signal
    };
    let focus = 300 * BLOCK..700 * BLOCK;
    for keys in [None, Some(&[][..])] {
        let scene = Scene {
            rate: rate as u32,
            channels: 1,
            focus: focus.clone(),
            mode: ShieldMode::DecoyFlood,
            keys,
        };
        let p = Params {
            shield_whole: true,
            ..Params::default()
        };
        let play = |password: &[(usize, f32)]| scene.play(p, &typed(password));
        let nothing = play(&[]);
        let soft = play(&[(4 * rate, 0.1), (5 * rate, 0.1)]);
        let loud = play(&[(7 * rate / 2, 2.0), (4 * rate, 4.0), (6 * rate, 1.0)]);
        let covered = focus.start + delay..focus.end + delay;
        assert!(power(&nothing[covered.clone()]) > 1e-7);
        for other in [soft, loud] {
            let same = (covered.clone()).filter(|i| nothing[*i] == other[*i]).count();
            assert_eq!(
                same,
                covered.len(),
                "the invented keystrokes follow the real ones"
            );
        }
    }
}

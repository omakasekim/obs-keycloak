//! The audio path must not touch the heap: every allocation and release is counted.

use keycloak_dsp::{Engine, HybridBase, Mode, Params, SharedParams, ShieldMode, TriggerBus, TriggerSource};
use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
};

struct Counting;

thread_local!(static TOUCHED: Cell<u64> = const { Cell::new(0) });

fn count() {
    TOUCHED.with(|t| t.set(t.get() + 1));
}

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count();
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        count();
        unsafe { System.dealloc(ptr, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new: usize) -> *mut u8 {
        count();
        unsafe { System.realloc(ptr, layout, new) }
    }
}

#[global_allocator]
static HEAP: Counting = Counting;

#[test]
fn the_audio_path_never_touches_the_heap() {
    drop(std::hint::black_box(vec![1u8]));
    assert!(TOUCHED.get() >= 2, "the counter works");
    let mut engine = Engine::new(48_000, 2, 1);
    let shared = SharedParams::new(Params::default());
    let bus = TriggerBus::new();
    let (mut left, mut right) = ([0.0f32; 1024], [0.0f32; 1024]);
    let before = TOUCHED.get();
    let mut time = 0u64;
    let mut blocks = 0;
    for mode in [Mode::Scramble, Mode::Uniform, Mode::Hybrid, Mode::Mute] {
        for hybrid_base in [HybridBase::Uniform, HybridBase::Scramble] {
            for source in [TriggerSource::Audio, TriggerSource::Hook, TriggerSource::Both] {
                for (lookahead_ms, bypass) in [(15.0, false), (250.0, false), (17.0, true)] {
                    let p = Params {
                        mode,
                        hybrid_base,
                        source,
                        lookahead_ms,
                        bypass,
                        test: true,
                        decoy_rate: 1.0,
                        shield_decoys: source == TriggerSource::Hook,
                        shield_whole: bypass,
                        ..Params::default()
                    };
                    shared.store(p);
                    for block in 0..60 {
                        for i in 0..1024 {
                            // A burst of noise every few blocks.
                            let x = if block % 6 == 0 && i < 300 {
                                ((i * 7919) % 200) as f32 / 400.0 - 0.25
                            } else {
                                0.0
                            };
                            (left[i], right[i]) = (x, -x);
                        }
                        // More presses at once than the engine has room for.
                        (0..if block % 10 == 0 { 100 } else { 1 })
                            .for_each(|_| bus.push(time, block % 3 != 0));
                        // A password now and then, with a helper that comes and goes.
                        let shield = [ShieldMode::Normal, ShieldMode::HardMute, ShieldMode::DecoyFlood]
                            [block / 15 % 3];
                        engine.set_helper(block % 7 != 0, shield);
                        engine.process_block(&mut [&mut left, &mut right], &shared, &bus, time);
                        time += 1024 * 1_000_000_000 / 48_000;
                        blocks += 1;
                    }
                }
            }
        }
    }
    engine.reset();
    assert_eq!(TOUCHED.get() - before, 0, "in {blocks} blocks");
}

/// Run with --release -- --nocapture on a quiet machine. Scheduling delays are included.
#[test]
#[ignore = "wall clock benchmark"]
fn block_budget() {
    use keycloak_dsp::ProtectionPreset::{Balanced, MaximumPrivacy};
    use ShieldMode::{DecoyFlood, HardMute, Normal};
    for (label, preset, mode) in [
        ("silence", Balanced, Normal),
        ("balanced", Balanced, Normal),
        ("maximum", MaximumPrivacy, Normal),
        ("mute", Balanced, HardMute),
        ("decoy", Balanced, DecoyFlood),
    ] {
        let mut engine = Engine::new(48_000, 2, 1);
        let params = SharedParams::new(preset.apply(Params {
            shield_whole: true,
            sensitivity: preset.values().unwrap().2,
            ..Params::default()
        }));
        let bus = TriggerBus::new();
        bus.set_alive(true);
        let mut times = vec![0u128; 10_000];
        let before = TOUCHED.get();
        for (i, elapsed) in times.iter_mut().enumerate() {
            let time = 1_000_000_000 + i as u64 * 10_000_000;
            let mut left = [0.0; 480];
            if label != "silence" {
                if i % 23 == 0 {
                    bus.push(time, true);
                }
                for (j, x) in left.iter_mut().enumerate() {
                    *x = 0.1 * (std::f32::consts::TAU * j as f32 / 240.0).sin();
                }
                if i % 23 == 0 {
                    left[3] += 0.6;
                }
            }
            let mut right = left;
            // Release focus periodically so the stuck-field timeout never ends a run.
            engine.set_helper(true, if i % 2000 < 1950 { mode } else { Normal });
            let start = std::time::Instant::now();
            engine.process_block(&mut [&mut left, &mut right], &params, &bus, time);
            *elapsed = start.elapsed().as_nanos();
            std::hint::black_box((left, right));
        }
        let touches = TOUCHED.get() - before;
        assert_eq!(touches, 0);
        times.sort_unstable();
        println!(
            "{label}: heap={touches} p50/p99/max (us) {:.2}/{:.2}/{:.2}",
            times[4999] as f64 / 1000.,
            times[9899] as f64 / 1000.,
            times[9999] as f64 / 1000.
        );
    }
}

//! Runs a recording through KeyCloak: `process_wav [options] input.wav output.wav`

use keycloak_dsp::{
    Engine, HybridBase, Mode, Params, SharedParams, ShieldMode, TriggerBus, TriggerSource, LONGEST_DELAY_MS,
    MAX_CHANNELS,
};
use std::{error::Error, hash::BuildHasher, process::ExitCode};

const HELP: &str = "\
Runs a recording through KeyCloak, exactly as the OBS filter would.

usage: process_wav [options] input.wav output.wav

  --mode MODE          mute (default), uniform, hybrid, scramble or hybrid-scramble
  --sensitivity X      0 to 1 (default 0.5)
  --window MS          30 to 100 (default 60)
  --decoys X           0 to 1, for the hybrid modes (default 0.3)
  --click DB           loudness of the artificial click, -60 to -6 (default -30)
  --lookahead MS       15 to 400 (default 250)
  --strict             take more of a key out while someone speaks, at the cost of a little of the voice
  --shield MODE        simulate continuous password focus (mute or decoy, 30 s limit)
  --seed N             the same random numbers every time
  --keep-delay         leave the delay in; otherwise it is cut off, so both files line up

A recording holds no reports from keycloak-sentinel: keystrokes are found by ear alone, so what OBS does with the
hook running is better than this.";

struct Options {
    params: Params,
    shield: ShieldMode,
    seed: u64,
    keep_delay: bool,
    files: Vec<String>,
}

fn options(mut args: impl Iterator<Item = String>) -> Result<Options, Box<dyn Error>> {
    // The recording holds no key presses from the hook, so only the ear is left.
    let params = Params {
        source: TriggerSource::Audio,
        ..Params::default()
    };
    let seed = std::hash::RandomState::new().hash_one(0);
    let mut o = Options {
        params,
        shield: ShieldMode::Normal,
        seed,
        keep_delay: false,
        files: Vec::new(),
    };
    while let Some(arg) = args.next() {
        if !arg.starts_with("--") {
            o.files.push(arg);
            continue;
        }
        if arg == "--keep-delay" {
            o.keep_delay = true;
            continue;
        }
        if arg == "--strict" {
            o.params.strict = true;
            continue;
        }
        let value = args.next().ok_or_else(|| format!("{arg} needs a value"))?;
        let number = |low: f32, high: f32| -> Result<f32, Box<dyn Error>> {
            let x: f32 = value
                .parse()
                .map_err(|_| format!("{arg}: {value} is not a number"))?;
            if (low..=high).contains(&x) {
                Ok(x)
            } else {
                Err(format!("{arg}: {value} is not between {low} and {high}").into())
            }
        };
        match arg.as_str() {
            "--mode" => {
                (o.params.mode, o.params.hybrid_base) = match value.as_str() {
                    "scramble" => (Mode::Scramble, HybridBase::Uniform),
                    "uniform" => (Mode::Uniform, HybridBase::Uniform),
                    "hybrid" => (Mode::Hybrid, HybridBase::Uniform),
                    "mute" => (Mode::Mute, HybridBase::Uniform),
                    "hybrid-scramble" => (Mode::Hybrid, HybridBase::Scramble),
                    _ => return Err(format!("no mode is called {value}").into()),
                }
            }
            "--sensitivity" => o.params.sensitivity = number(0.0, 1.0)?,
            "--window" => o.params.window_ms = number(30.0, 100.0)?,
            "--decoys" => o.params.decoy_rate = number(0.0, 1.0)?,
            "--click" => o.params.click_db = number(-60.0, -6.0)?,
            "--lookahead" => o.params.lookahead_ms = number(15.0, LONGEST_DELAY_MS)?,
            "--shield" => {
                o.params.shield_whole = true;
                o.shield = match value.as_str() {
                    "mute" => ShieldMode::HardMute,
                    "decoy" => ShieldMode::DecoyFlood,
                    _ => return Err("expected mute or decoy".into()),
                };
            }
            "--seed" => {
                o.seed = value
                    .parse()
                    .map_err(|_| format!("--seed: {value} is not a whole number"))?
            }
            _ => return Err(format!("no option is called {arg}").into()),
        }
    }
    if o.files.len() != 2 {
        return Err("name one input file and one output file".into());
    }
    Ok(o)
}

/// One list of samples per channel.
type Planes = Vec<Vec<f32>>;

fn read(path: &str) -> Result<(hound::WavSpec, Planes), Box<dyn Error>> {
    let mut wav = hound::WavReader::open(path).map_err(|e| format!("{path}: {e}"))?;
    let spec = wav.spec();
    let channels = usize::from(spec.channels);
    if channels > MAX_CHANNELS {
        return Err(format!("{path}: {channels} channels, at most {MAX_CHANNELS} are possible").into());
    }
    let samples: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => wav.samples::<f32>().collect::<Result<_, _>>()?,
        hound::SampleFormat::Int => {
            let full = (1i64 << (spec.bits_per_sample - 1)) as f32;
            wav.samples::<i32>()
                .map(|s| s.map(|s| s as f32 / full))
                .collect::<Result<_, _>>()?
        }
    };
    let planes = (0..channels)
        .map(|c| samples.iter().skip(c).step_by(channels).copied().collect())
        .collect();
    Ok((spec, planes))
}

fn work() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!("{HELP}");
        return Ok(());
    }
    let o = options(args.into_iter())?;
    let (input, output) = (&o.files[0], &o.files[1]);
    let (spec, mut planes) = read(input)?;
    let mut engine = Engine::new(spec.sample_rate, planes.len(), o.seed);
    let (shared, bus) = (SharedParams::new(o.params), TriggerBus::new());
    // Settle on the wanted delay before the first sample.
    let mut quiet = vec![vec![0.0f32; spec.sample_rate as usize / 10]; planes.len()];
    let mut block: Vec<&mut [f32]> = quiet.iter_mut().map(Vec::as_mut_slice).collect();
    engine.process_block(&mut block, &shared, &bus, 0);
    let (long, delay) = (planes[0].len(), engine.latency());
    planes.iter_mut().for_each(|p| p.resize(long + delay, 0.0));
    let mut at = 0;
    while at < long + delay {
        let to = (at + 1024).min(long + delay);
        let mut block: Vec<&mut [f32]> = planes.iter_mut().map(|p| &mut p[at..to]).collect();
        engine.set_helper(o.shield != ShieldMode::Normal, o.shield);
        engine.process_block(&mut block, &shared, &bus, 0);
        at = to;
    }
    let mut wav = hound::WavWriter::create(output, spec).map_err(|e| format!("{output}: {e}"))?;
    let from = if o.keep_delay { 0 } else { delay };
    for i in from..from + long {
        for p in &planes {
            match spec.sample_format {
                hound::SampleFormat::Float => wav.write_sample(p[i])?,
                hound::SampleFormat::Int => {
                    let full = (1i64 << (spec.bits_per_sample - 1)) as f32;
                    wav.write_sample((p[i] * full).round().clamp(-full, full - 1.0) as i32)?;
                }
            }
        }
    }
    wav.finalize()?;
    println!(
        "{output}: {:.1} s, {} channels, {} Hz",
        long as f32 / spec.sample_rate as f32,
        planes.len(),
        spec.sample_rate
    );
    Ok(())
}

fn main() -> ExitCode {
    match work() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("process_wav: {e}");
            ExitCode::FAILURE
        }
    }
}

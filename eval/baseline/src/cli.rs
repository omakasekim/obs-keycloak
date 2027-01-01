use crate::processors::{channel_seed, Processor, PROCESSOR_NAMES};
use crate::wav;
use std::path::{Path, PathBuf};

pub const USAGE: &str = "usage: kc-baseline IN.wav OUT.wav --processor NAME [--presses FILE] [--seed N]
  NAME: rnnoise | draft-light | draft-balanced | draft-max | fork-light | fork-balanced | fork-max
        | draft-hardmute | draft-decoy
  --presses FILE  one key-down time per line, as a sample index into IN.wav (read, checked, not used)
  --seed N        seed of the random choices of the fork-* processors (default 1)
stdout: latency_samples=N (the delay that was taken out); everything else goes to stderr";

#[derive(Debug)]
pub enum Failure {
    Help,
    Usage(String),
    Run(String),
}

#[derive(Debug)]
pub struct Options {
    pub input: PathBuf,
    pub output: PathBuf,
    pub processor: Processor,
    pub presses: Option<PathBuf>,
    pub seed: u64,
}

pub fn parse(args: &[String]) -> Result<Options, Failure> {
    let usage = |message: String| Failure::Usage(message);
    let mut paths = Vec::new();
    let mut processor = None;
    let mut presses = None;
    let mut seed = 1u64;
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let mut value = |name: &str| {
            it.next()
                .ok_or_else(|| Failure::Usage(format!("{name} needs a value")))
        };
        match arg.as_str() {
            "--help" | "-h" => return Err(Failure::Help),
            "--processor" => {
                let name = value("--processor")?;
                processor = Some(Processor::from_name(name).ok_or_else(|| {
                    usage(format!(
                        "unknown processor '{name}' (known: {})",
                        PROCESSOR_NAMES.join(", ")
                    ))
                })?);
            }
            "--presses" => presses = Some(PathBuf::from(value("--presses")?)),
            "--seed" => {
                let text = value("--seed")?;
                seed = text
                    .parse()
                    .map_err(|_| usage(format!("--seed needs a whole number from 0, got '{text}'")))?;
            }
            other if other.starts_with("--") => return Err(usage(format!("unknown option '{other}'"))),
            other => paths.push(PathBuf::from(other)),
        }
    }
    let [input, output] = <[PathBuf; 2]>::try_from(paths)
        .map_err(|given| usage(format!("need IN.wav and OUT.wav, got {} path(s)", given.len())))?;
    let processor = processor.ok_or_else(|| usage("--processor NAME is required".into()))?;
    Ok(Options {
        input,
        output,
        processor,
        presses,
        seed,
    })
}

/// Reads the key-down sample indices; any line that is not a whole number is an error.
pub fn read_presses(path: &Path) -> Result<Vec<u64>, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let mut presses = Vec::new();
    for (number, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        presses.push(line.parse::<u64>().map_err(|_| {
            format!(
                "{} line {}: '{line}' is not a sample index",
                path.display(),
                number + 1
            )
        })?);
    }
    Ok(presses)
}

/// Does the whole job and gives back the delay (in samples) that was compensated.
pub fn run(args: &[String]) -> Result<usize, Failure> {
    let options = parse(args)?;
    let audio = wav::read(&options.input).map_err(Failure::Run)?;
    let sample_rate = audio.spec.sample_rate;
    let processor = options.processor;
    processor.check_sample_rate(sample_rate).map_err(Failure::Run)?;
    let frames = audio.channels.first().map_or(0, Vec::len);

    if let Some(path) = &options.presses {
        let presses = read_presses(path).map_err(Failure::Run)?;
        let outside = presses.iter().filter(|&&p| p >= frames as u64).count();
        eprintln!(
            "kc-baseline: --presses: {} key-down times read ({outside} beyond the end of the input); \
             not used: neither RNNoise nor the drafts' processors (HybridChannelProcessor, GainRamp, \
             DecoyPool) have a typing-hint input",
            presses.len()
        );
    }
    if options.seed != 1 && !processor.uses_seed() {
        eprintln!("kc-baseline: --seed has no effect on this processor (only fork-* draw random numbers)");
    }

    let latency = processor.latency_samples(sample_rate);
    let processed: Vec<Vec<f32>> = audio
        .channels
        .iter()
        .enumerate()
        .map(|(index, channel)| {
            processor.run_channel(channel, sample_rate, channel_seed(options.seed, index))
        })
        .collect();
    wav::write(&options.output, audio.spec, &processed).map_err(Failure::Run)?;

    eprintln!(
        "kc-baseline: {:?}: {} Hz, {} channel(s), {}-bit {:?}, {frames} frames, latency {latency} samples -> {}",
        processor,
        sample_rate,
        audio.spec.channels,
        audio.spec.bits_per_sample,
        audio.spec.sample_format,
        options.output.display()
    );
    if processor.neural_path_runs(sample_rate) {
        eprintln!(
            "kc-baseline: note: this processor delays only its denoised part by {latency} samples and mixes \
             the input in undelayed; after alignment that undelayed part is {latency} samples early"
        );
    }
    Ok(latency)
}

#[cfg(test)]
mod tests {
    use super::*;
    use hound::{SampleFormat, WavSpec};
    use std::sync::atomic::{AtomicU32, Ordering};

    static COUNTER: AtomicU32 = AtomicU32::new(0);

    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            let n = COUNTER.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!("kc-baseline-test-{}-{n}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
        fn path(&self, name: &str) -> PathBuf {
            self.0.join(name)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn spec(channels: u16, sample_rate: u32, bits: u16, format: SampleFormat) -> WavSpec {
        WavSpec {
            channels,
            sample_rate,
            bits_per_sample: bits,
            sample_format: format,
        }
    }

    /// Quiet steady tone with one click; nothing in it but the click trips the drafts' detector.
    fn tone_with_click(sample_rate: u32, frames: usize, phase: f32) -> Vec<f32> {
        let mut out: Vec<f32> = (0..frames)
            .map(|i| 0.01 * (core::f32::consts::TAU * 220.0 * i as f32 / sample_rate as f32 + phase).sin())
            .collect();
        out[frames / 2] = 0.8;
        out[frames / 2 + 1] = -0.7;
        out
    }

    fn args(input: &Path, output: &Path, rest: &[&str]) -> Vec<String> {
        let mut all = vec![input.display().to_string(), output.display().to_string()];
        all.extend(rest.iter().map(|s| s.to_string()));
        all
    }

    #[test]
    fn parse_accepts_the_documented_forms_and_rejects_the_rest() {
        let ok = |list: &[&str]| parse(&list.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        let o = ok(&[
            "a.wav",
            "b.wav",
            "--processor",
            "fork-max",
            "--seed",
            "9",
            "--presses",
            "p.txt",
        ])
        .unwrap();
        assert_eq!(o.processor, Processor::from_name("fork-max").unwrap());
        assert_eq!(o.seed, 9);
        assert_eq!(o.presses.as_deref(), Some(Path::new("p.txt")));
        assert_eq!(ok(&["--processor", "rnnoise", "a.wav", "b.wav"]).unwrap().seed, 1);
        assert!(matches!(ok(&["a.wav", "b.wav"]), Err(Failure::Usage(_))));
        assert!(matches!(
            ok(&["a.wav", "--processor", "rnnoise"]),
            Err(Failure::Usage(_))
        ));
        assert!(matches!(
            ok(&["a.wav", "b.wav", "--processor", "nope"]),
            Err(Failure::Usage(_))
        ));
        assert!(matches!(
            ok(&["a.wav", "b.wav", "--processor"]),
            Err(Failure::Usage(_))
        ));
        assert!(matches!(
            ok(&["a.wav", "b.wav", "--processor", "rnnoise", "--seed", "-1"]),
            Err(Failure::Usage(_))
        ));
        assert!(matches!(
            ok(&["a.wav", "b.wav", "--processor", "rnnoise", "--fast"]),
            Err(Failure::Usage(_))
        ));
        assert!(matches!(ok(&["--help"]), Err(Failure::Help)));
    }

    #[test]
    fn every_processor_runs_on_48k_mono_and_stereo_files() {
        let dir = TempDir::new();
        for channels in [1u16, 2] {
            let input = dir.path(&format!("in{channels}.wav"));
            let spec = spec(channels, 48_000, 16, SampleFormat::Int);
            let data: Vec<Vec<f32>> = (0..channels)
                .map(|c| tone_with_click(48_000, 24_000, c as f32))
                .collect();
            wav::write(&input, spec, &data).unwrap();
            for name in PROCESSOR_NAMES {
                let output = dir.path(&format!("out{channels}-{name}.wav"));
                let latency = run(&args(&input, &output, &["--processor", name])).unwrap();
                let processor = Processor::from_name(name).unwrap();
                assert_eq!(latency, processor.latency_samples(48_000));
                let out = wav::read(&output).unwrap();
                assert_eq!(out.spec, spec, "{name}");
                assert_eq!(out.channels.len(), channels as usize);
                assert!(out.channels.iter().all(|c| c.len() == 24_000), "{name}");
            }
        }
    }

    #[test]
    fn at_44k1_draft_and_fork_run_and_rnnoise_is_refused() {
        let dir = TempDir::new();
        let input = dir.path("in.wav");
        let spec = spec(2, 44_100, 16, SampleFormat::Int);
        let data = vec![
            tone_with_click(44_100, 22_050, 0.0),
            tone_with_click(44_100, 22_050, 1.0),
        ];
        wav::write(&input, spec, &data).unwrap();
        for name in PROCESSOR_NAMES {
            let output = dir.path(&format!("out-{name}.wav"));
            let result = run(&args(&input, &output, &["--processor", name]));
            if name == "rnnoise" {
                match result {
                    Err(Failure::Run(message)) => assert!(message.contains("48000 Hz only"), "{message}"),
                    other => panic!("rnnoise at 44.1 kHz: {other:?}"),
                }
                assert!(!output.exists());
                continue;
            }
            assert_eq!(result.unwrap(), 0, "{name}");
            let out = wav::read(&output).unwrap();
            assert_eq!(out.spec, spec);
            assert!(out.channels.iter().all(|c| c.len() == 22_050));
            if name.starts_with("draft-l")
                || name.starts_with("draft-b")
                || name.starts_with("draft-m")
                || name.starts_with("fork-")
            {
                assert!(
                    out.channels[0][11_025].abs() < 0.8,
                    "{name} did not lower the click"
                );
            }
        }
    }

    #[test]
    fn sample_formats_survive_the_round_trip() {
        // draft-light at 44.1 kHz passes anything that is not a transient unchanged, and a tone this quiet
        // never counts as one, so the output must equal the input to within one step of the format.
        let dir = TempDir::new();
        let frames = 4_410;
        let data: Vec<Vec<f32>> = (0..2)
            .map(|c| {
                (0..frames)
                    .map(|i| 0.01 * (core::f32::consts::TAU * 330.0 * i as f32 / 44_100.0 + c as f32).sin())
                    .collect()
            })
            .collect();
        for (bits, format, step) in [
            (16u16, SampleFormat::Int, 1.0 / 32_768.0),
            (24, SampleFormat::Int, 1.0 / 8_388_608.0),
            (32, SampleFormat::Float, 1.0e-7),
        ] {
            let input = dir.path(&format!("in-{bits}.wav"));
            let output = dir.path(&format!("out-{bits}.wav"));
            let spec = spec(2, 44_100, bits, format);
            wav::write(&input, spec, &data).unwrap();
            run(&args(&input, &output, &["--processor", "draft-light"])).unwrap();
            let before = wav::read(&input).unwrap();
            let after = wav::read(&output).unwrap();
            assert_eq!(after.spec, spec);
            for (a, b) in before.channels.iter().zip(&after.channels) {
                assert_eq!(a.len(), b.len());
                let worst = a.iter().zip(b).fold(0.0f32, |m, (x, y)| m.max((x - y).abs()));
                assert!(worst <= step, "{bits}-bit {format:?}: off by {worst}");
            }
        }
    }

    #[test]
    fn rnnoise_file_keeps_an_impulse_at_its_sample_index() {
        let dir = TempDir::new();
        let (input, output) = (dir.path("in.wav"), dir.path("out.wav"));
        let at = 30_011;
        let mut data = vec![0.0f32; 72_000];
        data[at] = 0.5;
        wav::write(&input, spec(1, 48_000, 32, SampleFormat::Float), &[data]).unwrap();
        assert_eq!(
            run(&args(&input, &output, &["--processor", "rnnoise"])).unwrap(),
            480
        );
        let out = wav::read(&output).unwrap();
        assert_eq!(out.channels[0].len(), 72_000);
        let peak_at = (0..72_000)
            .max_by(|&a, &b| out.channels[0][a].abs().total_cmp(&out.channels[0][b].abs()))
            .unwrap();
        assert!(out.channels[0][peak_at].abs() > 0.0);
        assert_eq!(peak_at, at);
    }

    #[test]
    fn presses_file_is_checked_and_changes_nothing() {
        let dir = TempDir::new();
        let input = dir.path("in.wav");
        wav::write(
            &input,
            spec(1, 48_000, 16, SampleFormat::Int),
            &[tone_with_click(48_000, 9_600, 0.0)],
        )
        .unwrap();
        let good = dir.path("presses.txt");
        std::fs::write(&good, "4800\n\n9000\n999999\n").unwrap();
        assert_eq!(read_presses(&good).unwrap(), vec![4_800, 9_000, 999_999]);
        let bad = dir.path("bad.txt");
        std::fs::write(&bad, "4800\n1.5\n").unwrap();
        assert!(read_presses(&bad).unwrap_err().contains("line 2"));

        let (plain, hinted) = (dir.path("plain.wav"), dir.path("hinted.wav"));
        for name in ["draft-balanced", "fork-balanced"] {
            run(&args(&input, &plain, &["--processor", name])).unwrap();
            run(&args(
                &input,
                &hinted,
                &["--processor", name, "--presses", good.to_str().unwrap()],
            ))
            .unwrap();
            assert_eq!(std::fs::read(&plain).unwrap(), std::fs::read(&hinted).unwrap());
            let missing = dir.path("none.txt");
            let result = run(&args(
                &input,
                &hinted,
                &["--processor", name, "--presses", missing.to_str().unwrap()],
            ));
            assert!(matches!(result, Err(Failure::Run(_))));
            let result = run(&args(
                &input,
                &hinted,
                &["--processor", name, "--presses", bad.to_str().unwrap()],
            ));
            assert!(matches!(result, Err(Failure::Run(_))));
        }
    }

    #[test]
    fn seed_changes_fork_output_and_stereo_channels_get_different_seeds() {
        let dir = TempDir::new();
        let input = dir.path("in.wav");
        let one = tone_with_click(48_000, 9_600, 0.0);
        wav::write(
            &input,
            spec(2, 48_000, 32, SampleFormat::Float),
            &[one.clone(), one],
        )
        .unwrap();
        let out = |seed: &str| {
            let path = dir.path(&format!("out-{seed}.wav"));
            run(&args(
                &input,
                &path,
                &["--processor", "fork-light", "--seed", seed],
            ))
            .unwrap();
            wav::read(&path).unwrap().channels
        };
        let (a, a_again, b) = (out("1"), out("1"), out("2"));
        assert_eq!(a, a_again);
        assert_ne!(a, b);
        assert_ne!(a[0], a[1]);
    }
}

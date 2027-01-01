# Audio measurements

These tests measure output levels and timing. A quiet result alone cannot establish whether a recording is safe to share. For passwords, verify field detection separately and mute every microphone before entering sensitive information.

## Reproduce locally

Run from the repository root with Python 3.10+, NumPy, FFmpeg and a current stable Rust toolchain. The comparison workspace has its own lockfile and is excluded from the shipped plugin. The 0.2.0 comparison requires a local checkout of commit `a018ae3`.

```sh
python3 -m venv .venv
. .venv/bin/activate
python3 -m pip install -r eval/requirements.txt
cargo build --locked --release -p keycloak-dsp --example process_wav
cargo build --locked --release --manifest-path eval/baseline/Cargo.toml
cargo test --locked --workspace --manifest-path eval/baseline/Cargo.toml
cargo test --locked --release -p keycloak-dsp --test no_alloc -- --include-ignored --nocapture --test-threads=1
python3 eval/hf_benchmark.py --self-test --json-out eval/results/self.json
```

Add `--voice` with a separate spoken WAV and `--previous` with the 0.2.0 process_wav binary to include speech metrics and the previous version. Replace `--self-test` with `--local-wav-dir` and a recording folder or `--hf-zip` and a local ZIP containing mono PCM16 WAVs. Use a different output filename for each run. No dataset or model is downloaded. Use recordings you have permission to process.

## Reading the JSON

- **peak_reduction_db** compares the maximum magnitude of a keyboard-only batch before and after filtering. Larger means a quieter peak. An output below one PCM16 count is reported at the 82.35 dB measurement ceiling. Decoy clicks count as output.
- **speech_only_rms_pct** compares output and input RMS on speech alone. In decoy mode, any synthetic output contributes to this number.
- **speech_projection_pct** measures the aligned speech component when keyboard audio is added, using 100 × dot(output, reference) / dot(reference, reference). Values can fall outside 0–100. Delay, unrelated noise and synthesized clicks can change this measure. It cannot measure intelligibility or listening comfort.
- The script reports the median across batches. It normalizes each keyboard batch to 0.40 peak and the voice to 0.45, with 48 kHz mono processing. There are 250 ms of zeros after each clip. Input is split into runs of at most 25 seconds to stay below the whole-field timeout. The keyboard-only and mixed portions share a run for short inputs. Long recordings are split at the intervening silence.
- The plugin engine runs by ear without keyboard reports. Mute and decoy simulate a recognized field throughout. These runs omit OS detection and OBS routing. The main engine has no RNN, so an RNN skip percentage does not apply.
- `rnnoise` uses nnnoiseless 0.5.2. It is a separate Rust baseline, not an OBS process. The draft DSP comes from the supplied prototype. The fork is a **reconstruction** from its description because its source archive was missing. Both mix a delayed denoised path with an undelayed signal. The tool aligns the denoised path, leaving the direct signal 20 ms early. This particularly affects projection.

## Inputs for this run

- [Synthetic](results/self.json) uses 12 generated damped transients with seed 12.
- [Archive](results/archive.json) uses 500 shuffled clips from the local copy of `training_data.zip` (seed 17, SHA-256 `7691e75e59002a7ef544a5de5054fdb5be55a988798ace93d50e30e09e9fe5b3`). Dataset provenance beyond that local copy was not independently verified.
- [Phone](results/phone.json) uses up to 20 seconds per recording from the 36 WAVs in [Keystroke-Datasets](https://github.com/JBFH-Dev/Keystroke-Datasets), MBPWavs directory.
- The speech reference is synthesized Korean and English (macOS Yuna followed by Samantha), resampled to mono 48 kHz. Clips shorter than the reference use its beginning. Supply a natural voice recording to assess your own setup. No speech or keyboard recordings ship here.

## Processing time

The ignored timing test measures 10,000 stereo calls of 480 samples per condition at 48 kHz. Each active run uses a tone plus periodic impulses and key reports. Shield runs briefly release focus every 20 seconds. The heap counter includes allocations, reallocations and frees on the test thread. The clock covers the DSP call, excluding OBS, IPC setup and input generation. Scheduler interruptions are included.

| Condition | P50 µs | P99 µs | Max µs | Heap events |
|---|---:|---:|---:|---:|
| Digital silence | 0.46 | 0.58 | 625.96 | 0 |
| Balanced | 210.88 | 346.71 | 562.75 | 0 |
| Maximum privacy | 211.21 | 355.42 | 2,151.71 | 0 |
| Hard mute | 212.00 | 420.92 | 6,054.92 | 0 |
| Decoys | 213.29 | 356.25 | 547.79 | 0 |

One Apple silicon Mac, release build. The silence shortcut requires at least 800 ms of exact zeros and no active cover, report, test, delay change or shield. Room noise keeps normal processing active. Processing time is separate from the configured 250–300 ms audio delay.

## Preset decision

![Median peak reduction across two sets of recordings](levels.svg)

The default stays at **Balanced, 60 ms window, 250 ms delay and 0.50 sensitivity**. Maximum covered a longer interval and reduced the archive peak slightly more. Light did best among the presets on the phone recordings. The default is a middle setting for a listening test, not a universal optimum.

Compared with 0.2.0, Balanced gained 0.96 dB on the archive and lost 0.92 dB on the phone set. Both retain the same core repair method. The exact-zero shortcut can change where the detector samples the first sound after a long pause. The two baselines also diverge substantially. RNNoise gave the lowest phone peaks, while the reconstructed fork and draft reduced the archive peaks more at the expense of lower aligned speech levels. A speech-only RMS close to 100% does not rule out audible distortion. Regenerate the chart from the two checked-in result files with `python3 eval/chart.py`.

"""Compare output levels on unlabeled WAVs. All data stays local."""
import argparse
import io
import json
import subprocess
import tempfile
import wave
import zipfile
from pathlib import Path

import numpy as np

RATE = 48000
ROOT = Path(__file__).resolve().parents[1]
CURRENT = ROOT / "target/release/examples/process_wav"
BASE = ROOT / "eval/baseline/target/release/kc-baseline"


def decode(path):
    raw = subprocess.check_output([
        "ffmpeg", "-v", "error", "-i", str(path), "-t", "20",
        "-ac", "1", "-ar", str(RATE), "-f", "f32le", "-"
    ])
    return np.frombuffer(raw, "<f4").astype(float)


def archive(path, limit):
    with zipfile.ZipFile(path) as z:
        names = [n for n in z.namelist() if n.lower().endswith(".wav")]
        np.random.default_rng(17).shuffle(names)
        for name in names[:limit]:
            with wave.open(io.BytesIO(z.read(name))) as f:
                if f.getnchannels() != 1 or f.getsampwidth() != 2:
                    raise ValueError("ZIP input requires mono PCM16")
                x = np.frombuffer(f.readframes(f.getnframes()), "<i2") / 32768
                yield np.interp(np.arange(0, len(x), f.getframerate() / RATE), np.arange(len(x)), x)


def synthetic():
    rng = np.random.default_rng(12)
    t = np.arange(RATE // 5) / RATE
    for hz in np.linspace(1200, 4600, 12):
        yield (np.sin(2*np.pi*hz*t) + rng.normal(size=len(t))) * np.exp(-t*110)


def processors(old):
    if old:
        yield "0.2.0", [old, "--seed", "1"]
    for name in ("rnnoise", "draft-light", "draft-balanced", "draft-max",
                 "fork-light", "fork-balanced", "fork-max", "draft-hardmute", "draft-decoy"):
        yield name, [BASE, "--processor", name]
    for name, window, delay, sensitivity in [
        ("light", "45", "250", ".35"), ("balanced", "60", "250", ".5"),
        ("maximum", "90", "300", ".7")
    ]:
        yield name, [CURRENT, "--window", window, "--lookahead", delay,
                     "--sensitivity", sensitivity, "--seed", "1"]
    for mode in ("mute", "decoy"):
        yield mode, [CURRENT, "--shield", mode, "--seed", "1"]


def render(tmp, command, x):
    source, dest = tmp / "in.wav", tmp / "out.wav"
    with wave.open(str(source), "wb") as f:
        f.setparams((1, 2, RATE, 0, "NONE", ""))
        f.writeframes(np.round(x * 32767).astype("<i2").tobytes())
    subprocess.run([*command, source, dest], check=True, stdout=subprocess.DEVNULL)
    with wave.open(str(dest)) as f:
        if f.getnframes() != len(x):
            raise ValueError("unexpected output length")
        return np.frombuffer(f.readframes(len(x)), "<i2") / 32767


def batches(records):
    group = []
    for clip in records:
        if not len(clip) or not np.isfinite(clip).all():
            raise ValueError("empty or non-finite input")
        group.append(np.pad(clip, (0, RATE // 4)))
        if sum(map(len, group)) >= 5 * RATE:
            yield np.concatenate(group)
            group = []
    if group:
        yield np.concatenate(group)


def main():
    p = argparse.ArgumentParser(description=__doc__)
    src = p.add_mutually_exclusive_group(required=True)
    src.add_argument("--self-test", action="store_true")
    src.add_argument("--hf-zip", type=Path, help="local copy of a WAV dataset")
    src.add_argument("--local-wav-dir", type=Path)
    p.add_argument("--max-items", type=int, default=500)
    p.add_argument("--voice", type=Path, help="separate speech reference")
    p.add_argument("--previous", type=Path, help="0.2.0 process_wav binary")
    p.add_argument("--json-out", type=Path, required=True)
    args = p.parse_args()
    if args.max_items < 1:
        p.error("max-items must be positive")
    if args.hf_zip:
        clips = archive(args.hf_zip, args.max_items)
    elif args.local_wav_dir:
        clips = map(decode, sorted(args.local_wav_dir.rglob("*.wav"))[:args.max_items])
    else:
        clips = synthetic()
    voice = decode(args.voice) if args.voice else None
    if voice is not None:
        if not np.isfinite(voice).all() or not np.any(voice):
            p.error("invalid voice reference")
        voice *= 0.45 / np.max(np.abs(voice))
    commands = dict(processors(args.previous))
    voice_rms = {}
    results = {name: [] for name in commands}
    with tempfile.TemporaryDirectory() as folder:
        for keys in batches(clips):
            if not np.any(keys):
                raise ValueError("silent input")
            keys *= 0.4 / np.max(np.abs(keys))
            # Separate keyboard-only and mixed scenes with a full second of silence.
            pad = np.zeros(RATE)
            x = np.concatenate((pad, keys, pad))
            if voice is not None:
                speech = np.resize(voice, len(keys))
                x = np.concatenate((x, speech + keys, pad))
            for name, command in commands.items():
                # Keep simulated focus below the 30 s timeout even for long WAVs.
                y = np.concatenate([render(Path(folder), command, part)
                                    for part in np.array_split(x, (len(x)+25*RATE-1)//(25*RATE))])
                peak = np.max(np.abs(y[RATE:RATE+len(keys)]))
                row = {"peak_reduction_db": 20*np.log10(.4/max(peak, 1/32767))}
                if voice is not None:
                    if name not in voice_rms:
                        ref = render(Path(folder), command, np.concatenate((pad, voice, pad)))
                        voice_rms[name] = 100 * np.linalg.norm(ref[RATE:-RATE]) / np.linalg.norm(voice)
                    row["speech_only_rms_pct"] = voice_rms[name]
                    mix = y[-RATE-len(keys):-RATE]
                    row["speech_projection_pct"] = 100*np.sum(mix*speech)/np.sum(speech**2)
                results[name].append(row)
    if not results["balanced"]:
        p.error("no WAV files found")
    summary = {name: {k: round(float(np.median([r[k] for r in rows])), 2)
                      for k in rows[0]} for name, rows in results.items()}
    print(json.dumps(summary, indent=2))
    args.json_out.parent.mkdir(parents=True, exist_ok=True)
    args.json_out.write_text(json.dumps({"batches": len(results["balanced"]), "median": summary},
                                         indent=2, allow_nan=False) + "\n")


if __name__ == "__main__":
    main()

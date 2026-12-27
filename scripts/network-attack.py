#!/usr/bin/env python3
"""A neural network that tries to tell from the sound which key was pressed, with and without KeyCloak.

    cargo run --release -p keycloak-dsp --example attack -- --keys FOLDER --save SOUNDS
    python3 scripts/network-attack.py SOUNDS [--folds N] [--runs N] [--only TEXT]

It learns from four fifths of the presses, made with the very filter it is up against, and guesses the last fifth. It
is told when each key was pressed. That is more than a real attacker has: a listener would have to know what was typed
in hundreds of examples from the same keyboard and microphone.

Needs numpy and mlx (pip install numpy mlx), and so a Mac with Apple silicon.
"""

import argparse
import pathlib
import struct
import time

import mlx.core as mx
import mlx.nn as nn
import mlx.optimizers as optim
import numpy as np

RATE, FRAME, HOP = 48_000, 1024, 240
BANDS, STEPS = 64, 80  # 80 frames of 5 ms, from 70 ms before the press on
BEFORE = 3360
EPOCHS, BATCH = 35, 48


def read(path):
    """The samples of a WAV file as the attack example writes it: one channel of 32-bit floats."""
    data, at = path.read_bytes(), 12
    while data[at : at + 4] != b"data":
        length = struct.unpack("<I", data[at + 4 : at + 8])[0]
        at += 8 + length + length % 2
    length = struct.unpack("<I", data[at + 4 : at + 8])[0]
    return np.frombuffer(data[at + 8 : at + 8 + length // 4 * 4], "<f4")


def mel_bank():
    hertz = 700 * (10 ** (np.linspace(*(2595 * np.log10(1 + f / 700) for f in (80, 16_000)), BANDS + 2) / 2595) - 1)
    f = np.arange(FRAME // 2 + 1) * RATE / FRAME
    slopes = (np.minimum((f - a) / (b - a), (c - f) / (c - b)) for a, b, c in zip(hertz, hertz[1:], hertz[2:]))
    return np.array([np.clip(s, 0, None) for s in slopes])


def pictures(sound, presses):
    """A mel spectrogram around every press."""
    window, bank = np.hanning(FRAME), mel_bank()
    out = np.zeros((len(presses), STEPS, BANDS), np.float32)
    for n, press in enumerate(presses):
        first = press - BEFORE - FRAME // 2
        frames = np.stack([sound[first + t * HOP :][:FRAME] for t in range(STEPS)]) * window
        out[n] = np.log(np.abs(np.fft.rfft(frames)) ** 2 @ bank.T + 1e-6)
    return out


class Network(nn.Module):
    def __init__(self, keys):
        super().__init__()
        sizes = [1, 32, 64, 128]
        self.convolutions = [nn.Conv2d(a, b, 3, padding=1) for a, b in zip(sizes, sizes[1:])]
        self.norms = [nn.BatchNorm(b) for b in sizes[1:]]
        wide = sizes[-1] * (BANDS // 8) * 2
        self.norm, self.drop, self.out = nn.LayerNorm(wide), nn.Dropout(0.3), nn.Linear(wide, keys)

    def __call__(self, x):
        for convolution, norm in zip(self.convolutions, self.norms):
            x = nn.MaxPool2d(2, 2)(nn.relu(norm(convolution(x))))
        x = mx.concatenate([x.mean(1), x.max(1)], -1).reshape(x.shape[0], -1)
        return self.out(self.drop(self.norm(x)))


def vary(x, dice):
    """Moves a picture a little, adds noise and hides a strip of it, so that the network cannot learn it by heart."""
    x = np.roll(x, dice.integers(-2, 3), 0) + dice.normal(0, 0.15)
    t, b = dice.integers(0, STEPS - 10), dice.integers(0, BANDS - 8)
    x[t : t + dice.integers(0, 10)] = 0
    x[:, b : b + dice.integers(0, 8)] = 0
    return x


def attack(x, keys, fold, run):
    """The share of right guesses, and how often the right key is among the five best ones, in percent."""
    dice = np.random.default_rng(run)
    mx.random.seed(run)
    asked = np.arange(len(x)) * 5 // len(x) == fold
    lesson, exam = np.where(~asked)[0], np.where(asked)[0]
    x = (x - x[lesson].mean((0, 1))) / (x[lesson].std((0, 1)) + 1e-3)
    network = Network(keys.max() + 1)
    mx.eval(network.parameters())
    steps = EPOCHS * (len(lesson) // BATCH)
    rate = optim.join_schedules([optim.linear_schedule(1e-5, 1.5e-3, 40), optim.cosine_decay(1.5e-3, steps - 40)], [40])
    optimizer = optim.AdamW(learning_rate=rate, weight_decay=0.02)

    def loss(network, x, y):
        return nn.losses.cross_entropy(network(x), y, label_smoothing=0.1, reduction="mean")

    step = nn.value_and_grad(network, loss)
    network.train()
    for _ in range(EPOCHS):
        order = dice.permutation(lesson)
        for first in range(0, len(order) - BATCH + 1, BATCH):
            some = order[first : first + BATCH]
            seen = np.stack([vary(x[i], dice) for i in some])[..., None]
            _, gradients = step(network, mx.array(seen), mx.array(keys[some]))
            optimizer.update(network, gradients)
            mx.eval(network.parameters(), optimizer.state, network.state)
    network.eval()
    moved = (mx.array(np.roll(x[exam], s, 1)[..., None]) for s in (-1, 0, 1))
    guesses = np.argsort(-np.array(sum(nn.softmax(network(m), -1) for m in moved)), 1)
    hits = guesses == keys[exam][:, None]
    return hits[:, 0].mean() * 100, hits[:, :5].any(1).mean() * 100


def main():
    args = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    args.add_argument("sounds", type=pathlib.Path)
    args.add_argument("--folds", type=int, default=1, choices=range(1, 6), help="how many fifths to guess (1)")
    args.add_argument("--runs", type=int, default=1, help="how often to do it all again with other random numbers (1)")
    args.add_argument("--only", default="", help="only sounds with this in their name")
    args = args.parse_args()
    presses, keys = np.loadtxt(args.sounds / "presses.txt", dtype=int).T
    blind = 100 / (keys.max() + 1)
    print(f"{len(keys)} presses of {keys.max() + 1} keys. Blind guessing: {blind:.1f} %, among five: {5 * blind:.1f} %\n")
    print(f"{'':<42}{'right':>8}{'among five':>13}")
    for path in sorted(args.sounds.glob(f"*{args.only}*.wav")):
        start, x = time.time(), pictures(read(path), presses)
        runs = [np.mean([attack(x, keys, f, run) for f in range(args.folds)], 0) for run in range(args.runs)]
        first, five = np.mean(runs, 0)
        each = " / ".join(f"{run[0]:.1f}" for run in runs) + ", " if args.runs > 1 else ""
        print(f"{path.stem:<42}{first:>7.1f}%{five:>12.1f}%   ({each}{time.time() - start:.0f} s)", flush=True)


if __name__ == "__main__":
    main()

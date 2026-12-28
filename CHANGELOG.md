# Changes

## 0.2.0 (2026-12-28)

- **A package for Windows on ARM**, for the ARM version of OBS Studio (31.1 and later). For Intel and AMD there is the same one
  as before.
- Before it is published, each package for Windows is now tried in the whole of OBS, on a computer with its own kind of
  processor: OBS records with it, and the keys have to be gone from the recording. What goes into the stream is tested on
  Windows as well.

## 0.1.0 (2026-12-28)

The first release.

- An audio filter for OBS Studio 30 and later, on 64-bit Windows and on macOS (Apple silicon and Intel), that keeps
  listeners from telling by ear which keys you press. Four ways to do it: mute, uniform click, hybrid with decoys,
  spectral scramble.
- `keycloak-hook`, a small helper that tells the filter when a key moves, and never which one.
- `process_wav`, which runs a recording through the same engine, and two attackers that try to tell the keys apart before
  and after: `attack`, a simple one, and `scripts/network-attack.py`, a neural network.

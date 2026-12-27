# Changes

## 0.1.0 (2026-12-28)

The first release.

- An audio filter for OBS Studio 30 and later, on 64-bit Windows and on macOS (Apple silicon and Intel), that keeps
  listeners from telling by ear which keys you press. Four ways to do it: mute, uniform click, hybrid with decoys,
  spectral scramble.
- `keycloak-hook`, a small helper that tells the filter when a key moves, and never which one.
- `process_wav`, which runs a recording through the same engine, and two attackers that try to tell the keys apart before
  and after: `attack`, a simple one, and `scripts/network-attack.py`, a neural network.

# Changes

## 1.0.1 (2027-01-02)

- Linux: the password shield now covers a GTK 4 window that opens with the keyboard in its password field, a field that had the keyboard before the helper started, and a program that is too busy to answer at first.
- Linux: when a program ends or hangs while its password field has the keyboard, the shield goes off after one to two seconds. Before, it could stay on until another program reported a field, and the microphone cut out while you typed.
- Linux: `keycloak-sentinel --status` says when accessibility is switched off on the desktop. Qt programs then report no password fields. The manuals explain how to switch it on.
- A helper that runs but sees no keys no longer makes the filter miss keys that it hears. This happens when you type on another computer beside the microphone. During speech it left more of such keys than having no helper at all.
- The synthesized clicks of the password shield keep one loudness while they cover a field. Before, they followed the loudness of the keys being pressed.
- Windows: the helper now says ten times a second that it is there. Before, the steps of the Windows clock could make it skip every other turn.
- macOS: on a busy computer, the helper could report a key up to a tenth of a second too early. Now its time no longer depends on how long the helper takes to look.
- The manuals explain how to give Discord, Zoom and other apps the filtered sound.
- Added **Hide keys better while I talk**, off at first. It takes more of each key out of speech and costs some clarity of the voice. All other settings sound as before.
- The changes to password fields are for Linux only. All of this was run on Linux with OBS 30. On macOS and Windows it was run only by the automatic checks of this release, not by hand.

## 1.0.0 (2027-01-01)

- Added Linux packages for x86_64 and aarch64, Windows setup and portable installation, and a universal macOS package. The macOS and Linux install script checks downloaded archives against the release checksums.
- Added Light, Balanced, Maximum privacy and Custom presets. Existing filter settings can carry over as Custom. The settings window shows helper status and a five-second password shield test.
- OBS starts `keycloak-sentinel` when needed. It replaces the standalone helper and shares key timing and field status locally. On Wayland, the filter uses sound detection for keys.
- The password shield can mute the filtered microphone or replace it with synthesized clicks. It depends on the application and OS reporting the field. Compare mode keeps the shield enabled. The full filter bypass disables it.
- Shield transitions use a 5 ms fade. If the helper heartbeat expires, the filter drops the extra hold after a key and finishes covering audio already buffered. Sustained digital silence skips processing once the delay and fades have drained.
- Detect Low Latency Audio Buffering on OBS 30 and 31.0. This mode can leave audio behind the video.
- Added illustrated [English](https://github.com/omakasekim/obs-keycloak/blob/v1.0.0/README.md) and [Korean](https://github.com/omakasekim/obs-keycloak/blob/v1.0.0/README.ko.md) manuals, a block timing test and [offline audio comparisons](https://github.com/omakasekim/obs-keycloak/blob/v1.0.0/eval/README.md).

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

English | [한국어](README.ko.md)

# KeyCloak for OBS Studio

Reduce keyboard noise on your microphone and automatically cover typing in recognized password fields. For OBS Studio 30+ on Windows, macOS and Linux. No virtual microphone or GPU required.

**Before you go live**, record a short test. A missed field, a stopped helper or a second microphone can let typing through. Mute every live microphone in OBS before entering a real secret.

## Quick start

1. Close OBS. Get the package for your system from [Releases](https://github.com/omakasekim/obs-keycloak/releases). These instructions cover 1.0.1. Check the version and compare the download with its entry in `SHA256SUMS.txt`.
2. Install using the table below. Start OBS and open **Audio Mixer → Mic/Aux → ⋮ → Filters → Audio Filters → + → KeyCloak (hide keystrokes)**. Choose the source actually carrying your microphone.
3. Leave **Balanced (recommended)** and **Mute automatically** on. Reopen Filters after a few seconds. Check the status above the preset. If it says **by ear alone**, you have no confirmation of password detection.

| System | Installation | Removal with OBS closed |
|---|---|---|
| Windows | Run the setup EXE. It selects the architecture of OBS. For portable OBS, unpack the matching x64 or arm64 ZIP and drag the OBS folder onto `install.cmd`. | Use Installed apps for setup. For portable OBS drag the same folder onto `uninstall.cmd`. |
| macOS 11+ | Open the universal PKG or unpack the universal ZIP and run `./install.sh` in that folder. | Run `./install.sh --uninstall` from the unpacked ZIP. |
| Linux | Extract the x86_64 or aarch64 tarball. In that folder run `./install.sh` as your desktop user. Flatpak installation grants OBS shared-memory access. | Run `./install.sh --uninstall`. |

To update, close OBS and repeat the same route. Keep the helper beside the plugin. These builds have no verified publisher signature. If SmartScreen or Gatekeeper warns and you cannot verify the source, cancel.

![OBS 30 on Linux with KeyCloak selected, helper connected, sensitivity 0.50 and automatic mute checked](docs/img/en-US.png)

## Listen before streaming

1. **Check your voice.** Wear headphones. Set the mic to **Monitor and Output** temporarily in Advanced Audio Properties or play back a local recording. Read a sentence while typing harmless text. Toggle **Switch off for a moment** to compare, then clear it. This preserves the delay and the shield. The eye icon disables the entire filter, including the shield.
2. **Check the shield.** Open **Show advanced settings → Try the password shield for 5 seconds**. Expect silence or invented clicks. Then use a blank password field with autofill off, type dummy text and play back the recording. The button tests the sound only. The field tests detection. Restore monitoring to **Monitor Off** and check every output track for duplicates.

| Keyboard | Start with | Window / delay / sensitivity |
|---|---|---|
| Quiet red, electrocapacitive | Light | 45 ms / 250 ms / 0.35 |
| Brown, red, yellow | Balanced | 60 ms / 250 ms / 0.50 |
| Loud clicky blue | Maximum privacy | 90 ms / 300 ms / 0.70 |

If consonants disappear, lower sensitivity or try Light. If isolated clicks get through, raise sensitivity gradually. Maximum privacy covers a longer interval and can affect more speech. No preset guarantees a particular reduction. Start with **Noise Suppression → KeyCloak → Noise Gate → Compressor → Limiter**. Check sync after changing delay. OBS normally compensates in recordings. Monitoring is delayed. With Low Latency Audio Buffering enabled, turn it off or delay the camera to match.

## What the controls do

- **Custom** exposes the individual settings. **Helper and ear** combines key timing with sound detection. Ear only is less reliable during speech. Window controls how long the filter treats a sound as a key. Look ahead reserves audio for voice repair. Below 150 ms the shield covers the entire recognized focus period subject to its timeout.
- **Hide keys better while I talk** takes out more of each key during speech, at the cost of some clarity. It is off at first. In the attack example with made-up keys, a listener who studied the recordings named 54% of loud keys right without it and 13% with it. Blind guessing gives 5%. With a synthesized voice reading English it was 53% and 28%. It works best while the helper reports the keys.
- **Mute** replaces the affected stretch with reconstructed background or voice. Uniform adds a standard click. Hybrid can add extra clicks at the chosen rate. Scramble changes the sound and can leave recognizable detail. Click loudness controls synthetic sounds.
- **While a password is typed** chooses silence or invented keys. With typing-only scope, the helper reports key activity in a recognized field. Coverage extends roughly 1.2–2 seconds after a reported key. Whole-field scope also covers pauses. It stops covering focus alone after 30 seconds. When key timing is unavailable the same focus limit applies.
- **Test** simulates regular typing. Turn it off before going live. Neither test option verifies the application where you sign in.

## Streaming and troubleshooting

- **CHZZK** — Set OBS audio to 48 kHz and check the mic on the stream track. **Twitch** — Route the same filtered source to both live and VOD tracks. **SOOP** — Use OBS for RTMP output. Standalone FreecShot cannot load this OBS filter. Desktop audio remains separate.
- **Discord, Zoom and other apps** — They take the microphone directly, with every key in it. To give them the filtered sound, play it into a virtual cable such as VB-CABLE on Windows or BlackHole on macOS. Choose the cable as the monitoring device in OBS under **Settings → Audio → Advanced**, set the microphone to **Monitor and Output** in **Advanced Audio Properties**, and choose the same cable as the microphone in the other app.
- **Missing filter** — Restart OBS, check the package architecture and review the current OBS log for `obs-keycloak`. Avoid installing two copies. If upgrading from 0.2.0, stop the old standalone helper and review any Custom settings.
- **Helper missing** — Reopen the dialog. OBS starts keycloak-sentinel on demand. It normally exits around ten seconds after the last filter stops listening. The helper shares timing and shield state locally, without sending typed characters, window titles or passwords to the filter. A stale heartbeat after 500 ms returns the filter to ordinary processing. Allow for buffered audio and the fade.
- **Windows** — An elevated program may be invisible to a normal helper. Test both applications at normal privileges. Custom controls may omit the password flag.
- **macOS** — Secure Input can stay active in a terminal or password manager. Leave that field or quit the app and retest. To inspect quarantine, run `xattr -l "$HOME/Library/Application Support/obs-studio/plugins/obs-keycloak.plugin"`. The ZIP installer clears quarantine on that bundle. Verify the download first.
- **Linux** — X11 needs libXi and libX11. Wayland falls back to sound detection. Field recognition needs AT-SPI and application support. GTK programs report fields by themselves. Qt programs report them only with desktop accessibility on: run `gsettings set org.gnome.desktop.interface toolkit-accessibility true` and restart them. `keycloak-sentinel --status` tells whether it is off. A GTK 4 field that only hides its text, without being a real password field, is not recognized. For a Flatpak shared-memory warning, run `flatpak override --user --device=shm com.obsproject.Studio` and restart OBS. The optional `./install.sh --service` starts the helper at login.

## Developers

Use Rust 1.86 or later. Run `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings` and `scripts/check.sh`. Set `KEYCLOAK_OBS` to the libobs library and `KEYCLOAK_OBS_HEADERS` to its headers for integration and ABI checks. Use an isolated desktop for synthetic key tests. Build with `packaging/linux/build-tar.sh`, `packaging/macos/build-pkg.sh` or `packaging/windows/build.ps1`.

[Measurements](https://github.com/omakasekim/obs-keycloak/blob/v1.0.1/eval/README.md) · [Changes](https://github.com/omakasekim/obs-keycloak/blob/v1.0.1/CHANGELOG.md) · [MITNC-1.0 license](LICENSE) · [Third-party notices](THIRD-PARTY-NOTICES.txt)

Independent of the OBS Project and the Keycloak identity server.

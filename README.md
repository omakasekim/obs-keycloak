# KeyCloak

**An audio filter for OBS Studio that keeps listeners from hearing which keys you press.** For Windows (x64 and ARM) and
macOS (Apple silicon and Intel).

![Two spectrograms of the same four seconds, one above the other. Above, without the filter: seven keystrokes, each a bright burst. Below, with it: only the even noise of the room.](docs/typing.png)

*Seven keystrokes, from 120 Hz at the bottom to 12 kHz at the top. Above without the filter, below with it.*

[Why](#why) · [How well it works](#how-well-it-works) · [Install](#install) · [Use](#use) · [Settings](#settings) ·
[How it works](#how-it-works) · [What the helper sees](#what-the-helper-sees-and-sends) · [Limits](#limits) ·
[Build and check it yourself](#build-and-check-it-yourself) · [License](#license)

## Why

Every key of a keyboard sounds a little different. Whoever hears you type, in a stream, a recording or a call, can train
a program on that difference and read along: passwords, messages, names. In a
[study from 2023](https://arxiv.org/abs/2308.01074) a neural network named 95 of 100 keys right from the recording of a
phone beside the laptop, and 93 of 100 over Zoom.

A noise gate does not help, because it opens when you speak. Noise suppression makes keys quieter for the comfort of your
listeners, and nobody made it to keep a secret. KeyCloak is made for this one job. It takes the whole stretch in which a
key sounds out of the microphone signal, and puts back what your voice, or the silent room, did meanwhile.

## How well it works

900 real keystrokes, 36 keys with 25 presses each, recorded by a phone beside a laptop. The attacker is a neural network
that is told when each key was pressed and has learned from 720 of these presses *with the filter on*. That is far more
than a real listener has. It then guesses the rest, until it has guessed all of them, and does all of it three times.
Whoever guesses blindly is right in 2.8 % of all cases.

| How often the attacker names the right key | Without the filter | With the filter |
|---|---:|---:|
| You type and say nothing | **87.1 %** | **2.6 %** |
| You type loudly while you talk | 10.6 % | 3.2 % |
| You type softly while you talk | 3.6 % | 3.6 % |

*In its default mode, Mute. One percent up or down is chance: soft keys are hidden by your voice alone. The
[other modes](#the-four-modes) let a little more through.*

Was a key pressed at all? In the silent room, a simpler attacker answers that right in 100 % of all cases without the
filter, and in 56 % with it, where a coin gets 50 %. While you talk it is right in 56 to 66 %, so it may show *that* you type.

And your voice: where you type softly while you talk, it is as far above everything else as without the filter, 21 dB.
Where you type loudly it comes out *cleaner* than it went in, 9.7 dB above the rest instead of 6.7 dB, because the noise
of the keys is gone. While there is no key, your sound passes through bit by bit as it came.

![Two spectrograms of the same four seconds of talking and typing. The lines of the voice are the same in both; the bursts of the keys are only in the upper one.](docs/talking.png)

*The same while talking (a synthetic voice). The keys, bright spots at the bottom edge, go. The lines of the voice stay.*

You can repeat all of this: [Build and check it yourself](#build-and-check-it-yourself).

## Install

You need OBS Studio 30 or newer. Get the package for your system from the
[latest release](https://github.com/omakasekim/obs-keycloak/releases/latest). It holds two things: the filter, which OBS
loads, and `keycloak-hook`, a small helper that tells the filter when a key moves.

### Windows (Intel, AMD and ARM, 64-bit)

1. Unpack the package that fits **your OBS**:
   - `obs-keycloak-…-windows-x64.zip` for the usual OBS, the one with an installer. If you use that one on a computer with an
     ARM processor, this is still the right package.
   - `obs-keycloak-…-windows-arm64.zip` for the ARM version of OBS, `OBS-Studio-…-Windows-arm64.zip`, which exists since OBS 31.1.

   OBS cannot load a filter made for the other kind. If *KeyCloak* is missing from the list of filters, it was the wrong one.
2. Copy the folder `obs-keycloak` into `C:\ProgramData\obs-studio\plugins`. Windows hides `ProgramData`: paste the path
   into the address bar of the Explorer, and create `plugins` if it is not there.
3. Restart OBS.
4. Start `keycloak-hook.exe` and leave its window open while you stream or record.

Windows warns about programs it does not know: *More info*, then *Run anyway*. A virus scanner may ask about the helper
as well, because it listens for key presses. [What it does with them](#what-the-helper-sees-and-sends) is one byte.

To start it together with Windows, press `Win+R`, enter `shell:startup`, and put a shortcut to `keycloak-hook.exe` there.

### macOS (Apple silicon and Intel)

1. Unpack `obs-keycloak-…-macos-universal.zip` in *Downloads*.
2. Open the Terminal and put the filter where OBS looks for it:

   ```sh
   cd ~/Downloads/obs-keycloak-*-macos-universal
   xattr -dr com.apple.quarantine .
   mkdir -p ~/Library/Application\ Support/obs-studio/plugins
   cp -R obs-keycloak.plugin ~/Library/Application\ Support/obs-studio/plugins/
   ```

   The second line tells macOS that you trust these files. Otherwise it refuses them, as it does with everything Apple was
   not paid to check.
3. Restart OBS.
4. Start the helper, and leave it running while you stream or record:

   ```sh
   ./keycloak-hook
   ```

   The first time, macOS has to allow it: *System Settings*, *Privacy & Security*, *Input Monitoring*, and there switch
   on the Terminal. Then quit the Terminal, open it again and start the helper once more.

To remove KeyCloak, delete the folder or the `.plugin` you copied, and the helper. It leaves nothing else behind.

## Use

1. In OBS, right-click your microphone in the *Audio Mixer*, or click the dots beside it, and choose *Filters*.
2. Click *+* and choose **KeyCloak (hide keystrokes)**.
3. Drag it to the **top of the list**, before a noise gate, noise suppression or a compressor. These change how a key
   sounds and how loud the room is, and then the filter knows both less well. Behind a noise gate the ear misses keys.
4. The first line of its settings says whether the helper is running. Open the settings again after you have started it.
5. Tick *Test* and talk: the filter now acts as if you pressed a key twice a second, and you hear in a recording what it
   does to your voice.

**Every microphone that can hear your keyboard needs the filter**, also the one in the webcam.

**The filter works in OBS only.** When you talk on Discord or Zoom while you stream, these programs take the sound from the
microphone directly, with every key in it. To give them the protected sound, let OBS play it into a virtual cable
([VB-CABLE](https://vb-audio.com/Cable/) on Windows, [BlackHole](https://github.com/ExistentialAudio/BlackHole) on macOS):
choose the cable as *Monitoring Device* in the audio settings, switch on *Audio Monitoring* for the microphone in the
*Advanced Audio Properties*, and choose the same cable as the microphone in the other program.

### The delay

The filter holds the sound back for a quarter of a second. To restore your voice it has to hear how it goes on after a key,
and to tell a key from a word that begins it has to hear a little more of either. OBS knows about this and moves the picture
along, so **recordings and streams stay in sync**. You notice it only if you listen to yourself through OBS (*Monitor*).

A shorter delay is possible. With the helper, 120 ms hid the keys as well as 250 ms, and the voice sounded as good. By ear
alone, 39 of the 900 keys got through in the silent room, instead of one. With 20 ms the filter has to guess how your voice
goes on, which you hear, and by ear alone the beginning of most keys gets out.

One setting of OBS does not go with this, *Low Latency Audio Buffering Mode* in its audio settings, which is off unless you
switched it on. With it, OBS cannot move the picture along, and your voice comes a quarter of a second after the picture. The
filter says so in its settings. **In OBS 30 and 31.0** it cannot know, and your microphone falls silent: switch that mode off.

## Settings

| Setting | Default | What it does |
|---|---|---|
| **Mode** | Mute | What happens to a key, see below |
| **Find keystrokes by** | Helper and ear | The helper reports every key press it may see. The *ear*, a detector for sudden sounds, finds the others, but reliably only while nobody speaks. |
| **Sensitivity of the ear** | 0.5 | Higher finds fainter keys, and takes more other sounds for keys |
| **Window** | 60 ms | How long a key sounds. It is covered for two and a half times as long, and longer while it still rings. For a loud mechanical keyboard, try 80. |
| **Look ahead (delay)** | 250 ms | From about 200 ms on, the sound after a key helps to restore your voice |
| **Decoy rate** | 0.3 | For *Hybrid*: invented keystrokes while you type. 1 is about eight per second. |
| **Hybrid: real keys become** | Uniform click | What *Hybrid* does to the real keys |
| **Loudness of the click** | -30 dB | For *Uniform* and *Hybrid* |
| **Test** | off | Acts as if a key were pressed twice a second |
| **Bypass** | off | Only delays the sound: to compare, without a jump |

### The four modes

| Mode | What your listeners hear of a key | Which key? | A key at all? |
|---|---|---:|---:|
| **Mute** | Nothing. What is not there cannot be compared. In doubt, take this. | 2.9 % | 56 % |
| **Uniform click** | The same artificial click every time, for those who want to be heard typing | 2.9 % | 100 % |
| **Hybrid with decoys** | The same, with invented keys in between, so that their number and rhythm say less | 3.7 % | 96 % |
| **Spectral scramble** | Each key at a random pitch and phase. It sounds most like typing, and hides least: use it only if you have to. | 8.9 % | 100 % |
| *Without the filter* | *Every key as it is* | *56.6 %* | *100 %* |

*How often the simple attacker is right in the silent room, with the better of two ways to learn: from the sound without the
filter, or with it. Blind guessing gives 2.8 % and 50 %.*

## How it works

```
 keyboard ──> keycloak-hook ── one byte: "a key moved" ──┐
                                                         v
 microphone ──> [ delay line, 250 ms ] ──> [ gap: replace what belongs to the key ] ──> OBS
                      └──> [ ear: a sudden sound? ] ─────^
```

1. **When.** The helper reports each press and release. In addition the ear listens for sounds that rise within two
   milliseconds and do not swell on, which is what a struck key does and an "s" or "t" mostly does not. Because the signal
   is delayed, both are in time, even though a key begins to sound some 30 ms before the system reports it. In a silent room
   the ear covers **every** sound that begins, reported or not, unless the next quarter of a second shows that it is a voice:
   a key is loud for moments, a voice swells and goes on.
2. **The gap.** From 50 ms before a press until it no longer rings, the signal counts as a gap, as in the restoration of an
   old record. While nobody speaks, **everything** in the gap is replaced by noise as loud as the room is beside it.
3. **While you speak**, the filter looks at each of 257 frequencies on its own. What is far louder than your keys ever are, or
   holds on for longer than they do, is your voice, and stays. What is no louder than your voice was right beside the gap
   stays as well: there the voice hides the key. The rest is replaced by your voice, carried on from both sides of the gap in
   its own pitch.
4. **It learns your keyboard**, that is, how loud its soft and its hard keys are at each frequency and moment, from the
   fourth press on. This is the same for all keys, it is kept in memory only, and it is forgotten when OBS ends.

What is put into the gap never depends on what the microphone heard *in* the gap. That is why there is nothing left to
analyse where a key was replaced, however clever the attacker.

The engine (`crates/keycloak-dsp`) reserves all its memory at the start. After that it never allocates, locks or waits in
the audio thread, and takes about 1 % of one fast processor core for each channel.

## What the helper sees and sends

A program that listens to the keyboard deserves suspicion, so here is all of it.

- It sends packets of **one byte** to your own computer (UDP, `127.0.0.1:47821`): `1` a key went down, `2` a key came up, `0`
  I am still here, `3` the system hides keys from me at present. No packet ever says which key it was.
- It writes no file and connects to nothing else.
- On macOS it does not ask which key it was at all. Of Shift, Command and the like it counts how many are down.
- On Windows it remembers which keys are held down, because Windows reports a held key again and again, and forgets it when
  the key comes up.

Whoever holds that port on your computer receives the bytes. Normally that is OBS. While OBS is closed, another program on
your computer could take it and learn when you press a key, but not which. If you would rather not have that, stop the helper
together with OBS.

It is about 500 lines in [`crates/keycloak-hook/src`](crates/keycloak-hook/src). `keycloak-hook --check` says whether the system lets
it work, `keycloak-hook --test 10` sends ten key presses that nobody made.

**Without the helper** the filter goes by ear. In the silent room it found 899 of the 900 keystrokes of the test, and the
attacker was down to blind guessing as well. While you talk it misses many, and now and then takes a "t" or "k" for a key. So
use the helper whenever you can.

## Limits

Please read this before you rely on it.

- **It hides which key it was, not that you type.** While you talk, an attacker can still often tell that there was a key,
  and rhythm alone says a little about words. *Mute* in a silent room and *Hybrid* hide most of that.
- **While you talk, your voice has to hide a part of each key**: what is no louder than your voice stays. For the recorded
  keys above that was enough. The test can also invent keys, each of which rings at pitches of its own, far more different
  from each other than those of a real keyboard. Typed loudly during a talk, the simple attacker still names 48 to 55 % of
  them, and 99 % without the filter. So if your keys squeak or ring, each in its own way, be silent while you type what matters.
- **It was measured with one keyboard**, a laptop's, recorded by a phone, and with computer voices. Your keyboard, room and
  microphone are different. Loud mechanical keyboards need a longer *Window*. Try it on yourself: see below.
- **Sometimes the system hides keys from the helper.** On macOS that is the case in password fields, on Windows in windows of
  programs that run as administrator, unless the helper does as well. The helper notices within a twentieth of a second, and
  the filter goes by ear. So **do not talk while you type a password**: in silence the ear is as good as the helper, next to a
  voice it is not.
- **The helper knows the keyboard of its own computer only.** If you type on one computer and stream from another, the
  keys are found by ear. That is enough in a silent room, and not while you talk.
- **The sound has to arrive in time.** Some microphones, above all over Bluetooth, and some virtual ones bring it more than a
  tenth of a second late. Then the reports no longer fit the sound, and while you talk keys get through. So do some while a
  game keeps the computer so busy that the reports come late.
- **By ear, other sudden sounds count as keys too.** In a silent room a mouse click or a cup on the table vanishes as well.
- **When the room suddenly gets much louder**, a fan for example, the filter takes that for a voice for up to two
  seconds. During this time it hides keys as it does while you speak.
- **It can cost you the beginning of a word** if you begin to speak at the very moment you press a loud key: then the two
  cannot be told apart, and the filter decides against the key.
- **Any program on your computer can send bytes to that port.** All it can achieve is that your microphone is covered in places
  where no key was.
- **It does not help against a camera** that sees your hands, against a listener in the room, or against microphones without
  the filter.
- XSplit and other programs cannot load OBS plugins. On Linux it builds and passes its tests, but there is no package and
  no helper; the ear works.

## Build and check it yourself

You need [Rust](https://rustup.rs) 1.86 or newer and what it needs itself: the Xcode Command Line Tools on macOS, the Visual
Studio Build Tools on Windows. The sources of OBS are not needed.

```sh
scripts/package-macos.sh --install        # macOS
.\scripts\package-windows.ps1 -Install    # Windows, in PowerShell
cargo test --workspace                    # with OBS installed on a Mac, this also runs the plugin inside the real libobs
```

On Windows the script builds for the processor of your computer. `-Arch x64` or `-Arch arm64` asks for the other one.

Hear what it does to a recording of your own, without OBS. There is no helper in a recording, so this is by ear alone, and
OBS with the helper does better:

```sh
cargo run --release -p keycloak-dsp --example process_wav -- input.wav output.wav
```

Attack it. The first line plays the simple attacker, with invented keys and a synthetic voice, and says how often it guesses
right in every mode. Give it real keys, as the numbers above used them, and let the neural network (on a Mac with Apple
silicon) try as well:

```sh
cargo run --release -p keycloak-dsp --example attack
git clone --depth 1 https://github.com/JBFH-Dev/Keystroke-Datasets
cargo run --release -p keycloak-dsp --example attack -- --keys Keystroke-Datasets/MBPWavs --save sounds
python3 scripts/network-attack.py sounds --folds 5 --runs 3
```

| Folder | |
|---|---|
| `crates/keycloak-dsp` | The sound engine: no OBS, no operating system, no unsafe code |
| `crates/keycloak-obs` | The plugin: what OBS calls, and the receiver for the helper's bytes |
| `crates/keycloak-hook` | The helper |

The tests hold the engine to what this page claims: no memory is reserved while sound passes, the delay is exact to the
sample, two different keys become the same sound, one key never sounds the same twice when scrambled, the place of a key is
as loud as the room, nothing of a key gets out before its gap closes, a voice without keys comes out untouched, and it is
not lost while someone types without a pause. Inside the real OBS library they check that the sound in the stream is complete
and in step with the picture. On Windows and macOS they press a key and see that the helper reports it once, however long it is
held. Every release is built by GitHub, and the very files you download were loaded into the library of OBS before they were
published, on each kind of processor. On Windows, x64 and ARM, the whole of OBS has made a recording with them: the keys are in
it without the filter, and gone with it.

Something does not work, or you can tell keys apart after all? Please
[open an issue](https://github.com/omakasekim/obs-keycloak/issues). If others should not read it yet, for example because it
puts people at risk, [report it privately](https://github.com/omakasekim/obs-keycloak/security/advisories/new).

## License

[MITNC-1.0](LICENSE), "MIT + No Claude". You may use, copy, change and sell KeyCloak, as with the MIT license, on one more
condition: its source code must not be given to Claude, Anthropic's AI, and must not be used to train it. Because of that
condition it is not "open source" as the Open Source Initiative defines it.

What it contains of others is listed in [THIRD-PARTY-NOTICES.txt](THIRD-PARTY-NOTICES.txt). The recorded keystrokes behind the numbers are from
[Keystroke-Datasets](https://github.com/JBFH-Dev/Keystroke-Datasets) by the authors of the study above (MIT license) and are
not part of this repository.

KeyCloak has nothing to do with Keycloak, the login server, and it is not a product of the OBS Project.

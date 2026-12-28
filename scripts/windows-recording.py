"""Records with the whole of OBS Studio on Windows, once with the filter on and once with it only delaying the sound,
and listens to both recordings: the keys have to be in the one and gone from the other.

usage: windows-recording.py OBS_FOLDER PLUGIN_FOLDER

It installs the plugin where the README says and writes settings for OBS. So it is for the throwaway computers of
GitHub, and refuses to run where OBS has settings already.
"""

import array
import json
import math
import os
import pathlib
import random
import shutil
import subprocess
import sys
import tempfile
import time
import wave

RATE = 48_000
# One round of the sound: a tone that says where it begins, and then six keys.
TONE_END, KEYS, LONG = 1.4, [2.4, 2.9, 3.4, 3.9, 4.4, 4.9], 6.0
SECONDS = 15


def test_sound(path):
    """A faint noise, a tone that comes and goes slowly, and the hits of keys: two resonances that die away."""
    dice = random.Random(1)
    sound = [dice.uniform(-1e-4, 1e-4) for _ in range(int(LONG * RATE))]
    for i in range(int(0.2 * RATE), int(TONE_END * RATE)):
        t = i / RATE
        fade = min(1.0, (t - 0.2) / 0.2, (TONE_END - t) / 0.2)
        sound[i] += 0.25 * fade * math.sin(2 * math.pi * 440 * t)
    for key in KEYS:
        for i in range(int(0.1 * RATE)):
            t = i / RATE
            hit = math.sin(2 * math.pi * 3200 * t) + 0.6 * math.sin(2 * math.pi * 900 * t)
            sound[int(key * RATE) + i] += 0.3 * hit * math.exp(-t * 100)
    samples = array.array("h")
    for x in sound:
        samples.extend([round(x * 32767)] * 2)
    with wave.open(str(path), "wb") as out:
        out.setparams((2, 2, RATE, 0, "NONE", ""))
        out.writeframes(samples.tobytes())


def settings(home, sound, recordings, bypass):
    """What OBS would write itself after it has been set up by hand."""
    profile, scenes = home / "basic/profiles/Test", home / "basic/scenes"
    for folder in (profile, scenes, recordings):
        folder.mkdir(parents=True, exist_ok=True)
    (home / "user.ini").write_text(
        "[General]\nFirstRun=true\nConfirmOnExit=false\n\n"
        "[Basic]\nProfile=Test\nProfileDir=Test\nSceneCollection=Test\nSceneCollectionFile=Test.json\n"
        "ConfigOnNewProfile=false\n"
    )
    (home / "global.ini").write_text("[General]\nEnableAutoUpdates=false\nInfoIncrement=-1\nLastVersion=553648128\n")
    # A recording of the sound alone, as it leaves the mixer: 16 bits, nothing compressed.
    (profile / "basic.ini").write_text(
        "[General]\nName=Test\n\n[Output]\nMode=Advanced\nFilenameFormatting=recording\n\n"
        "[AdvOut]\nRecType=FFmpeg\nFFOutputToFile=true\n"
        f"FFFilePath={recordings.as_posix()}\nFFExtension=wav\nFFFormat=wav\nFFFormatMimeType=audio/x-wav\n"
        "FFVEncoderId=0\nFFVEncoder=\nFFAEncoderId=65536\nFFAEncoder=pcm_s16le\nFFABitrate=160\nFFAudioMixes=1\n\n"
        "[Video]\nBaseCX=320\nBaseCY=180\nOutputCX=320\nOutputCY=180\nFPSCommon=30\n\n"
        "[Audio]\nSampleRate=48000\nChannelSetup=Stereo\n"
    )
    player = {
        "id": "ffmpeg_source",
        "versioned_id": "ffmpeg_source",
        "name": "Microphone",
        "enabled": True,
        "mixers": 255,
        "volume": 1.0,
        "settings": {"is_local_file": True, "local_file": sound.as_posix(), "looping": True},
        "filters": [
            {
                "id": "keycloak_filter",
                "versioned_id": "keycloak_filter",
                "name": "KeyCloak",
                "enabled": True,
                "settings": {"bypass": bypass},
            }
        ],
    }
    item = {"name": "Microphone", "id": 1, "visible": True, "scale": {"x": 1.0, "y": 1.0}}
    scene = {"id": "scene", "versioned_id": "scene", "name": "Scene", "enabled": True}
    scene["settings"] = {"id_counter": 1, "custom_size": False, "items": [item]}
    collection = {"name": "Test", "current_scene": "Scene", "current_program_scene": "Scene"}
    collection |= {"scene_order": [{"name": "Scene"}], "sources": [player, scene]}
    (scenes / "Test.json").write_text(json.dumps(collection, indent=4))


def samples_of(path):
    """The left channel. OBS is ended in the middle of the recording, so the lengths in the file are not yet right."""
    raw = path.read_bytes()
    start = raw.index(b"data") + 8
    both = array.array("h")
    both.frombytes(raw[start : start + (len(raw) - start) // 4 * 4])
    return both[::2]


def record(obs, home, recordings):
    """Starts OBS as a person does, lets it record and ends it."""
    program = obs / "bin/64bit/obs64.exe"
    command = [str(program), "--startrecording", "--minimize-to-tray", "--disable-updater", "--verbose"]
    running = subprocess.Popen(command + ["--disable-missing-files-check"], cwd=program.parent)
    enough, file, start = SECONDS * RATE * 4, None, time.monotonic()
    try:
        while time.monotonic() - start < 120 and running.poll() is None:
            file = next(iter(recordings.glob("*.wav")), None)
            if file and file.stat().st_size > enough:
                break
            time.sleep(0.5)
        else:
            picture_of_the_screen()
    finally:
        running.kill()
        running.wait()
    log = max((home / "logs").glob("*.txt"), key=lambda p: p.stat().st_mtime).read_text(errors="replace")
    words = ("keycloak", "OBS 3", "CPU Name", "Loading up D3D11", "D3D11 loaded", "Recording", "error", "failed")
    for line in log.splitlines():
        if any(word.lower() in line.lower() for word in words):
            print("   ", line[:200])
    if not file or file.stat().st_size <= enough:
        sys.exit(f"OBS has not recorded {SECONDS} seconds (it ended with {running.returncode}):\n{log[-6000:]}")
    return samples_of(file), log


def picture_of_the_screen():
    """For whoever has to find out why OBS did not record."""
    place = os.environ.get("RUNNER_TEMP", tempfile.gettempdir()) + "\\screen.png"
    take = (
        "Add-Type -AssemblyName System.Windows.Forms,System.Drawing;"
        "$s=[System.Windows.Forms.SystemInformation]::VirtualScreen;"
        "$b=New-Object System.Drawing.Bitmap $s.Width,$s.Height;"
        "[System.Drawing.Graphics]::FromImage($b).CopyFromScreen($s.Left,$s.Top,0,0,$b.Size);"
        f"$b.Save('{place}')"
    )
    subprocess.run(["powershell", "-NoProfile", "-Command", take], check=False)


def keys_in(sound):
    """How loud the six keys of each whole round are, found by the end of the tone."""
    step = RATE // 100
    loud = [
        math.sqrt(sum(x * x for x in sound[i : i + step]) / step) / 32768 for i in range(0, len(sound) - step, step)
    ]
    rounds, tone = [], 0
    for at, x in enumerate(loud):
        if x > 0.12:
            tone += 1
            continue
        # The tone has faded to half its loudness 0.1 seconds before its end.
        if tone > 80:
            zero = (at - 1) * step + int((0.1 - TONE_END) * RATE)
            peaks = []
            for key in KEYS:
                from_, to = zero + int((key - 0.03) * RATE), zero + int((key + 0.2) * RATE)
                if to > len(sound):
                    break
                peaks.append(max(abs(x) for x in sound[from_:to]) / 32768)
            if len(peaks) == len(KEYS):
                rounds.append(peaks)
        tone = 0
    return rounds


def main():
    obs, plugin = (pathlib.Path(a).resolve() for a in sys.argv[1:3])
    home = pathlib.Path(os.environ["APPDATA"]) / "obs-studio"
    if home.exists():
        sys.exit(f"{home} exists: this is not a throwaway computer")
    place = pathlib.Path(os.environ["ProgramData"]) / "obs-studio/plugins/obs-keycloak"
    shutil.copytree(plugin, place, dirs_exist_ok=True)
    work = pathlib.Path(tempfile.mkdtemp())
    test_sound(work / "sound.wav")
    result = {}
    for bypass in (True, False):
        print("only delayed" if bypass else "with the filter on")
        recordings = work / f"bypass-{bypass}"
        settings(home, work / "sound.wav", recordings, bypass)
        sound, log = record(obs, home, recordings)
        if "[obs-keycloak] version" not in log:
            sys.exit("OBS has not loaded the plugin")
        result[bypass] = keys_in(sound)
        for peaks in result[bypass]:
            print("    six keys, how loud: " + "  ".join(f"{p:.5f}" for p in peaks))
        # OBS was not asked to end, and would ask about it at the next start.
        shutil.rmtree(home)
    if not result[True] or not result[False]:
        sys.exit("no whole round is in the recording")
    open_, covered = min(map(min, result[True])), max(map(max, result[False]))
    print(f"the faintest key without the filter: {open_:.5f}, the loudest with it: {covered:.5f}")
    if open_ < 0.2 or covered > open_ / 100:
        sys.exit("the keys can be heard")
    print("the recording of OBS has the sound, and no keys")


main()

//! The plugin inside the real libobs, without a window: loaded, used and unloaded the way OBS does it. First with a
//! helper that this test plays itself, so that every word of it is known, and then with the real one, which the plugin
//! starts by itself.
//!
//! Needs an installed OBS Studio. Where there is none, the test says so and checks nothing. Five variables change
//! that: `KEYCLOAK_OBS` names the library of OBS, which then has to be there, `KEYCLOAK_PLUGIN` a finished plugin
//! with its folder of texts, separated by a "|", to be tested instead of a fresh build, with `KEYCLOAK_MIX=1`
//! what goes into the stream has to be tested too, for which OBS needs something to draw with, with
//! `KEYCLOAK_NO_PICTURE=1` OBS is not even asked to draw (on Wine, the asking alone ends the program), and with
//! `KEYCLOAK_PRESS_KEYS=1` a key is pressed for real, for whoever sits at this computer.

#[allow(dead_code)]
#[path = "../src/ffi.rs"]
mod ffi;
#[path = "../../keycloak-sentinel/tests/support/press.rs"]
mod press;

use ffi::{AudioData, AudioInfo, Module, Properties, Property, Settings, Source, SourceInfo};
use keycloak_dsp::ProtectionPreset;
use keycloak_ipc::{audio_clock_ns, current_time_ms, ShieldMode, ShmPulseWriter, ShmReader, ShmWriter};
use libloading::Library;
use std::{
    env,
    ffi::{c_char, c_int, c_long, c_longlong, c_void, CStr, CString},
    path::{Path, PathBuf},
    process::Command,
    ptr::{null, null_mut},
    sync::{
        atomic::{AtomicBool, Ordering::Relaxed},
        Arc, Mutex,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

const RATE: usize = 48_000;
/// 250 ms.
const DELAY: usize = 12_000;
const BLOCK: usize = 480;
const CHILD: &str = "KEYCLOAK_TEST_INSIDE";
/// With this variable the plugin starts another helper than the one beside it, or none at all if it is empty.
const HELPER: &str = "KEYCLOAK_SENTINEL";

fn library() -> Option<PathBuf> {
    if let Some(path) = env::var_os("KEYCLOAK_OBS") {
        let path = PathBuf::from(path);
        assert!(path.exists(), "KEYCLOAK_OBS: {} is not there", path.display());
        return Some(path);
    }
    let usual = if cfg!(target_os = "macos") {
        "/Applications/OBS.app/Contents/Frameworks/libobs.framework/Versions/A/libobs"
    } else if cfg!(windows) {
        r"C:\Program Files\obs-studio\bin\64bit\obs.dll"
    } else {
        "/usr/lib/x86_64-linux-gnu/libobs.so.0"
    };
    Some(PathBuf::from(usual)).filter(|p| p.exists())
}

/// The plugin and its folder of texts.
fn plugin() -> (PathBuf, PathBuf) {
    if let Ok(given) = env::var("KEYCLOAK_PLUGIN") {
        let (plugin, data) = given.split_once('|').expect("KEYCLOAK_PLUGIN is PLUGIN|FOLDER");
        for path in [plugin, data] {
            assert!(Path::new(path).exists(), "KEYCLOAK_PLUGIN: {path} is not there");
        }
        return (plugin.into(), data.into());
    }
    // Tests do not get a library that only C programs can use: it is built here, and the helper beside it, where
    // the plugin looks for it.
    let here = Path::new(env!("CARGO_MANIFEST_DIR"));
    let target = Path::new(env!("CARGO_TARGET_TMPDIR")).join("plugin");
    let packages = ["--package", "keycloak-obs", "--package", "keycloak-sentinel"];
    let built = Command::new(env!("CARGO"))
        .args(["build", "--quiet", "--target-dir"])
        .arg(&target)
        .args(packages)
        .current_dir(here)
        .status()
        .unwrap();
    assert!(built.success());
    let name = format!(
        "{}obs_keycloak{}",
        env::consts::DLL_PREFIX,
        env::consts::DLL_SUFFIX
    );
    (target.join("debug").join(name), here.join("../../data"))
}

/// The helper that lies beside the plugin.
fn helper(plugin: &str) -> PathBuf {
    Path::new(plugin).with_file_name(format!("keycloak-sentinel{}", env::consts::EXE_SUFFIX))
}

/// OBS finds its other libraries next to its program, so this test needs their place from outside: it runs itself
/// once more, with that place in the environment.
#[test]
fn the_plugin_works_in_obs() {
    let Some(library) = library() else {
        eprintln!("SKIPPED: no OBS Studio found, nothing was checked. KEYCLOAK_OBS can name its library.");
        return;
    };
    if env::var_os(CHILD).is_some() {
        return inside(&library);
    }
    let (plugin, data) = plugin();
    let mut child = Command::new(env::current_exe().unwrap());
    child
        .args(["--exact", "the_plugin_works_in_obs", "--nocapture"])
        .env(CHILD, "1")
        // A memory of its own: a helper that really runs on this computer is neither disturbed nor listened to.
        .env(
            keycloak_ipc::NAME_VARIABLE,
            format!("kc_obs_{}", std::process::id() % 1_000_000),
        )
        // No helper is started until the test wants the real one.
        .env(HELPER, "")
        .env(
            "KEYCLOAK_PLUGIN",
            format!("{}|{}", plugin.display(), data.display()),
        );
    if cfg!(target_os = "macos") {
        let place = library
            .ancestors()
            .find(|p| p.ends_with("Frameworks"))
            .expect("OBS.app");
        child.env("DYLD_LIBRARY_PATH", place);
    }
    if cfg!(windows) {
        // OBS looks for its own files from there.
        child.current_dir(library.parent().unwrap());
    }
    let output = child.output().unwrap();
    let said = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    println!("{said}");
    assert!(output.status.success(), "{}", output.status);
    assert!(said.contains("all checks inside OBS passed"));
    assert!(!said.contains("a mistake in the filter"));
    // Once when the test wanted the real helper, and once more after that one was stopped.
    let starts = said.matches("started the helper").count();
    assert!(starts >= 2, "the plugin started the helper {starts} times");
}

/// `struct obs_source_audio`.
#[repr(C)]
struct SourceAudio {
    data: [*const f32; ffi::MAX_PLANES],
    frames: u32,
    speakers: c_int,
    format: c_int,
    rate: u32,
    timestamp: u64,
}

/// The two ways in which OBS can wait for sound that comes late: up to a second, or almost not.
fn buffering(low_latency: bool) -> AudioInfo {
    AudioInfo {
        rate: RATE as u32,
        speakers: STEREO,
        longest_wait_ms: if low_latency { 20 } else { 960 },
        fixed: low_latency,
    }
}

/// `struct obs_video_info`.
#[repr(C)]
struct VideoInfo {
    graphics: *const c_char,
    frames: [u32; 2],
    base: [u32; 2],
    output: [u32; 2],
    format: c_int,
    adapter: u32,
    convert: bool,
    colors: c_int,
    range: c_int,
    scale: c_int,
}

const SMALL_PICTURE: VideoInfo = VideoInfo {
    // Its path is added below.
    graphics: null(),
    frames: [30, 1],
    base: [320, 180],
    output: [320, 180],
    // NV12, BT.709, limited range.
    format: 2,
    adapter: 0,
    convert: true,
    colors: 2,
    range: 1,
    scale: 0,
};

const STEREO: c_int = 2;
const FLOAT_PLANAR: c_int = 8;

macro_rules! functions {
    ($($name:ident: fn($($arg:ty),*) $(-> $out:ty)?;)*) => {
        #[allow(dead_code)]
        #[derive(Clone, Copy)]
        struct Obs { $($name: unsafe extern "C" fn($($arg),*) $(-> $out)?,)* }
        impl Obs {
            fn load(library: &Library) -> Self {
                Self { $($name: *unsafe { library.get(stringify!($name).as_bytes()) }.unwrap(),)* }
            }
        }
    };
}
functions! {
    obs_startup: fn(*const c_char, *const c_char, *mut c_void) -> bool;
    obs_shutdown: fn();
    obs_get_version: fn() -> u32;
    obs_reset_audio2: fn(*const AudioInfo) -> bool;
    obs_reset_video: fn(*mut VideoInfo) -> c_int;
    obs_get_audio: fn() -> *mut ffi::Output;
    obs_set_output_source: fn(u32, *mut Source);
    audio_output_connect: fn(*mut ffi::Output, usize, *const c_void, Mixed, *mut c_void) -> bool;
    audio_output_disconnect: fn(*mut ffi::Output, usize, Mixed, *mut c_void);
    obs_open_module: fn(*mut *mut Module, *const c_char, *const c_char) -> c_int;
    obs_init_module: fn(*mut Module) -> bool;
    obs_register_source_s: fn(*const SourceInfo, usize);
    obs_source_get_display_name: fn(*const c_char) -> *const c_char;
    obs_source_create_private: fn(*const c_char, *const c_char, *mut Settings) -> *mut Source;
    obs_source_release: fn(*mut Source);
    obs_source_filter_add: fn(*mut Source, *mut Source);
    obs_source_filter_remove: fn(*mut Source, *mut Source);
    obs_source_output_audio: fn(*mut Source, *const SourceAudio);
    obs_source_add_audio_capture_callback: fn(*mut Source, Heard, *mut c_void);
    obs_source_properties: fn(*const Source) -> *mut Properties;
    obs_get_source_properties: fn(*const c_char) -> *mut Properties;
    obs_source_get_settings: fn(*const Source) -> *mut Settings;
    obs_source_update: fn(*mut Source, *mut Settings);
    obs_data_create: fn() -> *mut Settings;
    obs_data_release: fn(*mut Settings);
    obs_data_set_int: fn(*mut Settings, *const c_char, c_longlong);
    obs_data_set_double: fn(*mut Settings, *const c_char, f64);
    obs_data_set_bool: fn(*mut Settings, *const c_char, bool);
    obs_data_get_int: fn(*mut Settings, *const c_char) -> c_longlong;
    obs_data_get_double: fn(*mut Settings, *const c_char) -> f64;
    obs_data_get_bool: fn(*mut Settings, *const c_char) -> bool;
    obs_properties_first: fn(*mut Properties) -> *mut Property;
    obs_properties_destroy: fn(*mut Properties);
    obs_property_next: fn(*mut *mut Property) -> bool;
    obs_property_name: fn(*mut Property) -> *const c_char;
    obs_property_description: fn(*mut Property) -> *const c_char;
    obs_property_long_description: fn(*mut Property) -> *const c_char;
    obs_property_visible: fn(*mut Property) -> bool;
    obs_property_button_clicked: fn(*mut Property, *mut c_void) -> bool;
    obs_property_list_item_count: fn(*mut Property) -> usize;
    obs_property_list_item_name: fn(*mut Property, usize) -> *const c_char;
    os_gettime_ns: fn() -> u64;
    bnum_allocs: fn() -> c_long;
}

type Heard = unsafe extern "C" fn(*mut c_void, *mut Source, *const AudioData, bool);
type Mixed = unsafe extern "C" fn(*mut c_void, usize, *const AudioData);

/// What comes out of the source: time and sound of each block, left and right.
type Blocks = Mutex<Vec<(u64, Vec<f32>, Vec<f32>)>>;

unsafe extern "C" fn heard(to: *mut c_void, _: *mut Source, audio: *const AudioData, _: bool) {
    let (to, audio) = unsafe { (&*to.cast::<Blocks>(), &*audio) };
    let plane =
        |c: usize| unsafe { std::slice::from_raw_parts(audio.data[c], audio.frames as usize) }.to_vec();
    to.lock().unwrap().push((audio.timestamp, plane(0), plane(1)));
}

unsafe extern "C" fn mixed(to: *mut c_void, _: usize, audio: *const AudioData) {
    unsafe { heard(to, null_mut(), audio, false) };
}

unsafe extern "C" fn nameless(_: *mut c_void) -> *const c_char {
    c"microphone".as_ptr()
}

unsafe extern "C" fn made(_: *mut Settings, source: *mut Source) -> *mut c_void {
    source.cast()
}

unsafe extern "C" fn unmade(_: *mut c_void) {}

fn said(text: *const c_char) -> String {
    if text.is_null() {
        return String::new();
    }
    unsafe { CStr::from_ptr(text) }.to_str().unwrap().into()
}

/// A helper that says what this test wants it to say. It is there before the first filter, so the plugin finds a
/// helper and starts none.
struct Pretended {
    memory: Arc<ShmWriter>,
    keys: ShmPulseWriter,
    /// What it says, and whether it still says anything: a helper that hangs does not.
    saying: Arc<Mutex<(ShieldMode, bool)>>,
    ended: Arc<AtomicBool>,
    words: Option<JoinHandle<()>>,
}

impl Pretended {
    fn new() -> Self {
        let mut memory = ShmWriter::create().expect("memory to share with the plugin");
        memory.remove_on_drop(true);
        let memory = Arc::new(memory);
        let keys = ShmPulseWriter::try_open().expect("the memory that was made just now");
        let saying = Arc::new(Mutex::new((ShieldMode::Normal, true)));
        let ended = Arc::new(AtomicBool::new(false));
        let words = thread::spawn({
            let (memory, saying, ended) = (memory.clone(), saying.clone(), ended.clone());
            move || {
                while !ended.load(Relaxed) {
                    {
                        let saying = saying.lock().unwrap();
                        if saying.1 {
                            memory.write_state(saying.0);
                        }
                    }
                    thread::sleep(Duration::from_millis(25));
                }
            }
        });
        Self {
            memory,
            keys,
            saying,
            ended,
            words: Some(words),
        }
    }

    /// From this moment on.
    fn say(&self, mode: ShieldMode) {
        let mut saying = self.saying.lock().unwrap();
        saying.0 = mode;
        if saying.1 {
            self.memory.write_state(mode);
        }
    }

    /// Whether it goes on saying that it is there.
    fn speak(&self, speaks: bool) {
        let mut saying = self.saying.lock().unwrap();
        saying.1 = speaks;
        if speaks {
            self.memory.write_state(saying.0);
        }
    }

    /// Whether a filter listens to it.
    fn listened_to(&self) -> bool {
        let shield = &self.memory.segment().shield;
        shield.is_client_recent(current_time_ms(), 700)
    }

    /// It ends as a helper does, and takes its memory away.
    fn end(mut self) {
        self.ended.store(true, Relaxed);
        self.words.take().unwrap().join().unwrap();
    }
}

/// Waits until `there` says yes, for ten seconds at most.
fn wait_for(what: &str, mut there: impl FnMut() -> bool) {
    let start = Instant::now();
    while !there() {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "waited in vain for {what}"
        );
        thread::sleep(Duration::from_millis(20));
    }
}

/// The real helper, asked to do one thing: what it said, and whether it was content.
fn ask(helper: &Path, what: &str) -> (String, bool) {
    let output = Command::new(helper).arg(what).output().unwrap();
    let said = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    (said, output.status.success())
}

/// The memory of a helper that is alive, if there is one.
fn alive() -> Option<ShmReader> {
    ShmReader::try_open().filter(|reader| reader.segment().shield.is_alive(current_time_ms()))
}

/// Whether a helper is alive and a filter listens to it.
fn listened_to() -> bool {
    alive().is_some_and(|helper| {
        let shield = &helper.segment().shield;
        shield.is_client_recent(current_time_ms(), 700)
    })
}

struct Bench {
    obs: Obs,
    microphone: *mut Source,
    out: Box<Blocks>,
    dice: u32,
    /// The time of the first sample that was played, and how late a block was at most.
    first: u64,
    latest: Duration,
}

impl Bench {
    /// Plays blocks of 10 ms into the microphone as fast as time goes by. `sound` gives the sample number `i`, on
    /// top of the noise of the room, and `each` is called before each block, with its number and its time. Returns
    /// what went in.
    fn play(
        &mut self,
        blocks: usize,
        sound: impl Fn(usize) -> f32,
        mut each: impl FnMut(usize, u64),
    ) -> Vec<f32> {
        let start = Instant::now();
        self.first = unsafe { (self.obs.os_gettime_ns)() };
        self.latest = Duration::ZERO;
        let mut all = Vec::new();
        for b in 0..blocks {
            let timestamp = self.first + b as u64 * 10_000_000;
            each(b, timestamp);
            let block: Vec<f32> = (0..BLOCK)
                .map(|i| {
                    self.dice = self.dice.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    sound(b * BLOCK + i) + 1e-4 * (self.dice as f32 / u32::MAX as f32 - 0.5)
                })
                .collect();
            let mut data = [null(); ffi::MAX_PLANES];
            data[..2].fill(block.as_ptr());
            let audio = SourceAudio {
                data,
                frames: BLOCK as u32,
                speakers: STEREO,
                format: FLOAT_PLANAR,
                rate: RATE as u32,
                timestamp,
            };
            let due = Duration::from_millis(10 * b as u64);
            self.latest = self.latest.max(start.elapsed().saturating_sub(due));
            unsafe { (self.obs.obs_source_output_audio)(self.microphone, &audio) };
            all.extend(block);
            let next = due + Duration::from_millis(10);
            thread::sleep(next.saturating_sub(start.elapsed()));
        }
        all
    }

    fn take(&self) -> Vec<(u64, Vec<f32>, Vec<f32>)> {
        std::mem::take(&mut self.out.lock().unwrap())
    }

    /// What came out of the last play: how loud each block was, by the milliseconds from the beginning of the play
    /// to when its first sample was recorded.
    fn levels(&self) -> Levels {
        let blocks = self.take();
        let since = |time: u64| (time as i64 - self.first as i64) / 1_000_000;
        Levels(
            blocks
                .iter()
                .map(|(time, sound, _)| (since(*time), peak(sound)))
                .collect(),
        )
    }
}

struct Levels(Vec<(i64, f32)>);

impl Levels {
    /// The blocks that were recorded from `from` to `to`, which have to be there, all of them.
    fn of(&self, from: i64, to: i64) -> Vec<f32> {
        let of: Vec<f32> = (self.0.iter())
            .filter(|(ms, _)| (from..=to).contains(ms))
            .map(|(_, peak)| *peak)
            .collect();
        assert_eq!(
            of.len() as i64,
            (to - from) / 10 + 1,
            "blocks are missing from {from} to {to} ms"
        );
        of
    }

    /// Whether nothing at all came out from `from` to `to`.
    fn silent(&self, from: i64, to: i64) -> bool {
        self.of(from, to).iter().all(|peak| *peak < 1e-6)
    }

    /// Whether the tone came out whole from `from` to `to`.
    fn sounds(&self, from: i64, to: i64) -> bool {
        self.of(from, to).iter().all(|peak| (0.099..0.102).contains(peak))
    }

    /// From when to when nothing came out, to tell what went wrong.
    fn silence(&self) -> String {
        let silent: Vec<i64> = (self.0.iter())
            .filter(|(ms, peak)| *ms >= 0 && *peak < 1e-6)
            .map(|(ms, _)| *ms)
            .collect();
        match (silent.first(), silent.last()) {
            (Some(first), Some(last)) => {
                format!("{} silent blocks from {first} to {last} ms", silent.len())
            }
            _ => "no silent block".into(),
        }
    }
}

/// How much later than it was played each of the sounds comes, in milliseconds. The first one was played a quarter of a
/// second after `first`, and then there was one every half second.
fn late(blocks: &[(u64, Vec<f32>, Vec<f32>)], first: u64) -> Vec<i64> {
    let hits = blocks.iter().flat_map(|(time, sound, _)| {
        let loud = sound.iter().enumerate().filter(|(_, x)| **x > 0.4);
        loud.map(|(i, _)| *time as i64 + i as i64 * 1_000_000_000 / RATE as i64)
    });
    let after = |time: i64| time - first as i64 - 250_000_000;
    hits.map(|time| ((after(time) + 100_000_000).rem_euclid(500_000_000) - 100_000_000) / 1_000_000)
        .collect()
}

/// The hit of a key: two resonances that die away.
fn key(i: usize) -> f32 {
    let t = i as f32 / RATE as f32;
    let tone = |f: f32| (std::f32::consts::TAU * f * t).sin();
    if t > 0.1 {
        0.0
    } else {
        0.3 * (tone(3200.0) + 0.6 * tone(900.0)) * (-t * 100.0).exp()
    }
}

/// A voice that never pauses, as far as the shield is concerned: 400 Hz, which fits into every block four times.
fn tone(i: usize) -> f32 {
    0.1 * (std::f32::consts::TAU * (i % 120) as f32 / 120.0).sin()
}

/// The tone comes in softly, over half a second of the second it is played for: what begins at once might be a key.
fn tone_begins(i: usize) -> f32 {
    tone(i) * (i as f32 / 24_000.0).min(1.0)
}

/// And goes away as softly.
fn tone_ends(i: usize) -> f32 {
    tone(i) * (1.0 - i as f32 / 24_000.0).max(0.0)
}

fn peak(x: &[f32]) -> f32 {
    x.iter().fold(0.0, |p, x| p.max(x.abs()))
}

/// Seven keys, too faint for the ear at its least sensitive: the first after a second, then one every half second.
fn faint_keys() -> ([usize; 7], impl Fn(usize) -> f32) {
    let hits: [usize; 7] = std::array::from_fn(|k| (100 + k * 50) * BLOCK);
    let sound = move |i: usize| {
        hits.iter()
            .filter(|hit| i >= **hit)
            .map(|hit| 0.002 * key(i - hit))
            .sum()
    };
    (hits, sound)
}

/// How much is left of each of the faint keys in what came out.
fn left_of(hits: [usize; 7], out: &[f32]) -> [f32; 7] {
    hits.map(|hit| peak(&out[hit + DELAY..hit + DELAY + 480]))
}

fn inside(library_path: &Path) {
    #[cfg(unix)]
    let library: Library = {
        use libloading::os::unix;
        // As in OBS, where the plugin finds these functions in the program itself.
        unsafe { unix::Library::open(Some(library_path), unix::RTLD_NOW | unix::RTLD_GLOBAL) }
            .unwrap()
            .into()
    };
    #[cfg(windows)]
    let library: Library = {
        use libloading::os::windows;
        unsafe { windows::Library::load_with_flags(library_path, windows::LOAD_WITH_ALTERED_SEARCH_PATH) }
            .unwrap()
            .into()
    };
    let obs = Obs::load(&library);
    let home = env::temp_dir().join(format!("keycloak-test-{}", std::process::id()));
    let c = |text: &str| CString::new(text).unwrap();
    let pretended = Pretended::new();
    let paths = env::var("KEYCLOAK_PLUGIN").unwrap();
    let (plugin, data) = paths.split_once('|').unwrap();
    let real_helper = helper(plugin);
    assert!(
        real_helper.is_file(),
        "{} is not beside the plugin",
        real_helper.display()
    );
    unsafe {
        assert!((obs.obs_startup)(
            c"en-US".as_ptr(),
            c(home.to_str().unwrap()).as_ptr(),
            null_mut()
        ));
        assert!((obs.obs_reset_audio2)(&buffering(false)));
        // Without a picture, OBS mixes no sound.
        let graphics = match env::consts::OS {
            _ if env::var("KEYCLOAK_NO_PICTURE").as_deref() == Ok("1") => None,
            "macos" => Some("libobs-opengl.dylib".into()),
            // Windows looks for it beside this test, and OBS beside itself.
            "windows" => library_path
                .with_file_name("libobs-d3d11.dll")
                .to_str()
                .map(String::from),
            // Beside the library of OBS, under a name that has the number of its version. It needs a screen, which
            // may be one that nobody sees.
            _ => library_path.parent().and_then(|folder| {
                let mut found: Vec<String> = std::fs::read_dir(folder)
                    .ok()?
                    .filter_map(|entry| entry.ok()?.path().to_str().map(String::from))
                    .filter(|path| path.contains("/libobs-opengl.so"))
                    .collect();
                found.sort();
                found.into_iter().next()
            }),
        };
        let mixes = graphics.is_some_and(|graphics| {
            let graphics = c(&graphics);
            let mut picture = VideoInfo {
                graphics: graphics.as_ptr(),
                ..SMALL_PICTURE
            };
            let answer = (obs.obs_reset_video)(&mut picture);
            println!(
                "OBS draws: {}",
                if answer == 0 {
                    "yes".into()
                } else {
                    format!("no ({answer})")
                }
            );
            answer == 0
        });
        assert!(
            mixes || env::var("KEYCLOAK_MIX").as_deref() != Ok("1"),
            "OBS mixes no sound here"
        );
        let version = (obs.obs_get_version)();
        println!(
            "OBS {}.{}.{}",
            version >> 24,
            version >> 16 & 255,
            version & 0xffff
        );

        // Loaded and registered, with its texts.
        let mut module = null_mut();
        assert_eq!(
            (obs.obs_open_module)(&mut module, c(plugin).as_ptr(), c(data).as_ptr()),
            0
        );
        assert!((obs.obs_init_module)(module));
        let id = c"keycloak_filter".as_ptr();
        assert_eq!(
            said((obs.obs_source_get_display_name)(id)),
            "KeyCloak (hide keystrokes)"
        );

        // A microphone, with the filter on it.
        let mut info: SourceInfo = std::mem::zeroed();
        info.id = c"test_microphone".as_ptr();
        info.output_flags = ffi::OUTPUT_AUDIO;
        info.get_name = Some(nameless);
        info.create = Some(made);
        info.destroy = Some(unmade);
        (obs.obs_register_source_s)(&info, size_of::<SourceInfo>());
        let microphone = (obs.obs_source_create_private)(info.id, c"microphone".as_ptr(), null_mut());
        let filter = (obs.obs_source_create_private)(id, c"filter".as_ptr(), null_mut());
        assert!(!microphone.is_null() && !filter.is_null());
        (obs.obs_source_filter_add)(microphone, filter);
        let out: Box<Blocks> = Box::default();
        (obs.obs_source_add_audio_capture_callback)(microphone, heard, (&raw const *out).cast_mut().cast());
        // The plugin finds the helper by itself, within a quarter of a second or two.
        wait_for("the plugin to listen to the helper", || pretended.listened_to());

        // What the user can change: everything has a text and an explanation, and the standard is the safe one.
        let settings = (obs.obs_source_get_settings)(filter);
        let int = move |name: &CStr| (obs.obs_data_get_int)(settings, name.as_ptr());
        let float = move |name: &CStr| (obs.obs_data_get_double)(settings, name.as_ptr());
        let flag = move |name: &CStr| (obs.obs_data_get_bool)(settings, name.as_ptr());
        let set = move |name: &CStr, value: i64| {
            (obs.obs_data_set_int)(settings, name.as_ptr(), value);
            (obs.obs_source_update)(filter, settings);
        };
        let set_float = move |name: &CStr, value: f64| {
            (obs.obs_data_set_double)(settings, name.as_ptr(), value);
            (obs.obs_source_update)(filter, settings);
        };
        let set_flag = move |name: &CStr, value: bool| {
            (obs.obs_data_set_bool)(settings, name.as_ptr(), value);
            (obs.obs_source_update)(filter, settings);
        };
        assert_eq!(
            [
                int(c"preset"),
                int(c"mode"),
                int(c"trigger_source"),
                int(c"window_ms"),
                int(c"lookahead_ms")
            ],
            [1, 3, 2, 60, 250]
        );
        assert_eq!((float(c"sensitivity"), float(c"decoy_rate")), (0.5, 0.3));
        assert_eq!(
            [flag(c"shield"), flag(c"bypass"), flag(c"advanced")],
            [true, false, false]
        );
        // The window with the settings, as OBS makes it: the names of what it has, and whether each is shown. The
        // first one says how the helper is.
        let window = move |texts: bool| {
            let properties = (obs.obs_source_properties)(filter);
            let mut property = (obs.obs_properties_first)(properties);
            let (mut names, mut state) = (Vec::new(), String::new());
            while !property.is_null() {
                let name = said((obs.obs_property_name)(property));
                let text = said((obs.obs_property_description)(property));
                if name == "state" {
                    state = text.clone();
                }
                if texts {
                    assert!(
                        text.contains(' ') || !text.contains('.') && text.len() > 3,
                        "{name} has no text: {text}"
                    );
                    if name != "state" {
                        let help = said((obs.obs_property_long_description)(property));
                        assert!(help.contains(' '), "{name} has no explanation: {help}");
                    }
                    for i in 0..(obs.obs_property_list_item_count)(property) {
                        let choice = said((obs.obs_property_list_item_name)(property, i));
                        assert!(!choice.contains('.'), "{name}: {choice} has no text");
                    }
                }
                names.push((name, (obs.obs_property_visible)(property)));
                if !(obs.obs_property_next)(&mut property) {
                    break;
                }
            }
            (obs.obs_properties_destroy)(properties);
            (names, state)
        };
        let shown = || window(false).0.iter().filter(|(_, shown)| *shown).count();
        let (names, state) = window(true);
        let list = |shown: bool| -> Vec<&str> {
            let of = names.iter().filter(|(_, s)| *s == shown);
            of.map(|(name, _)| name.as_str()).collect()
        };
        println!(
            "settings: {}\nfor those who ask: {}",
            list(true).join(", "),
            list(false).join(", ")
        );
        assert_eq!(
            list(true),
            [
                "state",
                "preset",
                "sensitivity",
                "strict",
                "shield",
                "bypass",
                "advanced"
            ]
        );
        assert_eq!(list(false).len(), 11);
        // The helper of this test is there, and sees no keys.
        assert!(state.contains("hides the keys from the helper"), "{state}");
        pretended.keys.set_keys_seen(true);
        let state = window(false).1;
        assert!(state.contains("the moment you press them"), "{state}");
        pretended.keys.set_keys_seen(false);

        // A preset says what every single setting is, and how sensitive the ear. Whoever asks sees them all.
        let most = ProtectionPreset::MaximumPrivacy;
        let (window_ms, lookahead_ms, sensitivity) = most.values().unwrap();
        set(c"preset", most as i64);
        assert_eq!(
            [
                int(c"preset"),
                int(c"mode"),
                int(c"window_ms"),
                int(c"lookahead_ms")
            ],
            [2, 3, window_ms as i64, lookahead_ms as i64]
        );
        assert!((float(c"sensitivity") - f64::from(sensitivity)).abs() < 1e-6);
        assert_eq!(shown(), 7);
        set_flag(c"advanced", true);
        assert_eq!(shown(), 18);
        set_flag(c"advanced", false);
        // The ear is the user's to set, whatever the preset.
        set_float(c"sensitivity", 0.4);
        assert_eq!((int(c"preset"), shown()), (2, 7));
        set_flag(c"strict", true);
        assert_eq!((int(c"preset"), shown()), (2, 7));
        // A single setting that is changed makes the settings the user's own, and they are all shown.
        set(c"window_ms", 70);
        assert_eq!((int(c"preset"), int(c"window_ms"), shown()), (3, 70, 18));
        assert_eq!(float(c"sensitivity"), 0.4);
        // And back to what everybody begins with.
        set(c"preset", 1);
        assert_eq!(
            [int(c"preset"), int(c"window_ms"), int(c"lookahead_ms")],
            [1, 60, 250]
        );
        assert_eq!((float(c"sensitivity"), shown()), (0.5, 7));

        // Settings that were kept from the version before, which had no presets: what was changed there stays, as the
        // user's own. What was not is the preset that everybody begins with.
        for (name, value, preset) in [(c"mode", 1, 3), (c"lookahead_ms", 40, 3), (c"window_ms", 60, 1)] {
            let kept = (obs.obs_data_create)();
            (obs.obs_data_set_int)(kept, name.as_ptr(), value);
            (obs.obs_data_set_double)(kept, c"sensitivity".as_ptr(), 0.8);
            let older = (obs.obs_source_create_private)(id, c"older".as_ptr(), kept);
            let now = (obs.obs_source_get_settings)(older);
            let (is, still) = (
                (obs.obs_data_get_int)(now, c"preset".as_ptr()),
                (obs.obs_data_get_int)(now, name.as_ptr()),
            );
            let ear = (obs.obs_data_get_double)(now, c"sensitivity".as_ptr());
            assert_eq!((is, still, ear), (preset, value, 0.8), "{name:?}");
            (obs.obs_data_release)(now);
            (obs.obs_source_release)(older);
            (obs.obs_data_release)(kept);
        }

        // By ear: a key after a second. What is not covered comes out unchanged, 250 ms later, with the time of when
        // it was recorded.
        let mut bench = Bench {
            obs,
            microphone,
            out,
            dice: 1,
            first: 0,
            latest: Duration::ZERO,
        };
        let hit = 100 * BLOCK;
        let put_in = bench.play(200, |i| if i >= hit { key(i - hit) } else { 0.0 }, |_, _| {});
        let blocks = bench.take();
        assert_eq!(blocks.len(), 200);
        let apart = |k: usize| blocks[k].0 as i64 - blocks[0].0 as i64 - 10_000_000 * k as i64;
        assert!(
            (0..200).all(|k| apart(k).abs() < 1000),
            "the blocks do not follow each other"
        );
        let left: Vec<f32> = blocks.iter().flat_map(|b| b.1.clone()).collect();
        let right: Vec<f32> = blocks.iter().flat_map(|b| b.2.clone()).collect();
        assert_eq!(left, right);
        assert!(peak(&left[..DELAY]) == 0.0);
        assert!(
            left[DELAY..hit + DELAY - 2400] == put_in[..hit - 2400],
            "the sound before the key was changed"
        );
        assert!(left[hit + DELAY + 24_000..] == put_in[hit + 24_000..put_in.len() - DELAY]);
        let (open, filtered) = (peak(&put_in), peak(&left));
        println!("a key at {open:.3} by ear: {filtered:.5} is left");
        assert!(open > 0.3 && filtered < open / 300.0);

        // The helper tells the time of a key by the clock by which OBS tells the time of the sound.
        let clocks = audio_clock_ns().abs_diff((bench.obs.os_gettime_ns)());
        assert!(clocks < 50_000_000, "the clocks are {clocks} ns apart");

        // By the helper: keys too faint for the ear, which it reports through the memory that both share.
        let (hits, faint) = faint_keys();
        set_float(c"sensitivity", 0.0);
        bench.play(500, &faint, |_, _| {});
        let unseen: Vec<f32> = bench.take().iter().flat_map(|b| b.1.clone()).collect();
        pretended.keys.set_keys_seen(true);
        bench.play(500, &faint, |block, time| {
            // Down with the sound, and up 80 ms later.
            if hits.contains(&(block * BLOCK)) {
                pretended.keys.write_key(time, true);
            } else if block >= 8 && hits.contains(&((block - 8) * BLOCK)) {
                pretended.keys.write_key(time, false);
            }
        });
        pretended.keys.set_keys_seen(false);
        let seen: Vec<f32> = bench.take().iter().flat_map(|b| b.1.clone()).collect();
        let (without, with) = (left_of(hits, &unseen), left_of(hits, &seen));
        println!("faint keys: {without:.5?} is left by ear, {with:.5?} with the helper");
        assert!(without.iter().all(|left| *left > 0.0005));
        assert!(with
            .iter()
            .zip(without)
            .all(|(with, without)| *with < without / 4.0));

        // The shield for passwords, with a tone for a voice that never pauses.
        set_float(c"sensitivity", 0.5);
        bench.play(100, tone_begins, |_, _| {});
        // A password field has the keyboard from 0.6 to 1.6 s, and nobody sees the keys: nothing comes out from just
        // before it got the keyboard until it lost it. That is so even while the filter is switched off.
        for bypass in [false, true] {
            set_flag(c"bypass", bypass);
            bench.play(250, tone, |block, _| match block {
                60 => pretended.say(ShieldMode::HardMute),
                160 => pretended.say(ShieldMode::Normal),
                _ => {}
            });
            let levels = bench.levels();
            println!("a password field, switched off {bypass}: {}", levels.silence());
            assert!(levels.sounds(0, 460) && levels.silent(490, 1590) && levels.sounds(1610, 2240));
        }
        set_flag(c"bypass", false);
        // The helper sees the keys: only the time around them is covered, from before the key to more than a second
        // after it. The rest of the time the voice goes on, although the field has the keyboard.
        pretended.keys.set_keys_seen(true);
        bench.play(380, tone, |block, time| match block {
            30 => pretended.say(ShieldMode::HardMute),
            100 => pretended.keys.write_key(time, true),
            108 => pretended.keys.write_key(time, false),
            _ => {}
        });
        pretended.say(ShieldMode::Normal);
        pretended.keys.set_keys_seen(false);
        let levels = bench.levels();
        println!("a key in a password field after 1 s: {}", levels.silence());
        assert!(levels.sounds(0, 860) && levels.silent(890, 2270) && levels.sounds(3100, 3540));
        // The helper hangs while a password field has the keyboard: half a second later the microphone is back.
        let mut checked = false;
        for _ in 0..3 {
            // How old its last word was when it hung: on a busy computer it may have missed some before.
            let mut age = 0;
            bench.play(200, tone, |block, _| match block {
                30 => pretended.say(ShieldMode::HardMute),
                60 => {
                    pretended.speak(false);
                    age = pretended
                        .memory
                        .segment()
                        .shield
                        .heartbeat_age_ms(current_time_ms());
                }
                _ => {}
            });
            pretended.say(ShieldMode::Normal);
            pretended.speak(true);
            wait_for("the plugin to listen to the helper again", || {
                pretended.listened_to()
            });
            let levels = bench.levels();
            println!("a helper that hangs after 0.6 s: {}", levels.silence());
            // The half second begins with the last word and is told by the clock, and the sound of this test by its
            // number, which falls behind the clock on a busy computer: the silence then ends earlier by as much.
            let behind = bench.latest.as_millis() as i64;
            println!("its last word was {age} ms old, and the sound was up to {behind} ms late");
            let until = (1060 - age as i64 - behind).min(1040);
            if until >= 800 {
                assert!(levels.sounds(0, 160) && levels.silent(190, until) && levels.sounds(1160, 1740));
                checked = true;
                break;
            }
            println!("this computer is too busy");
            bench.play(30, tone, |_, _| {});
            bench.take();
        }
        if !checked {
            println!("NOT CHECKED: whether the microphone comes back when the helper hangs");
        }
        bench.play(100, tone_ends, |_, _| {});
        bench.take();
        set_float(c"sensitivity", 0.0);

        // Another delay while the sound goes on: a short silence, then in step again. Every sound keeps its time, and
        // nothing is heard twice.
        set(c"mode", 1);
        assert_eq!(int(c"preset"), 3);
        for (from, to, missing) in [(250, 20, 1), (20, 250, 33)] {
            let change = |block: usize, _| {
                if block == 30 {
                    set(c"lookahead_ms", to);
                }
            };
            let put_in = bench.play(100, |_| 0.0, change);
            let blocks = bench.take();
            println!(
                "{} of 100 blocks when the delay changes from {from} to {to} ms",
                blocks.len()
            );
            assert!((99 - missing..=101 - missing).contains(&blocks.len()));
            let first = blocks[0].0 + from * 1_000_000;
            let (mut end, mut fades_in) = (blocks[0].0, 0);
            for (time, sound, _) in &blocks {
                assert!(time + 1000 >= end, "heard twice");
                fades_in = if *time > end + 1000 { 3 } else { fades_in - 1 };
                end = time + 10_000_000;
                if let Some(after) = (time + 1000).checked_sub(first).filter(|_| fades_in <= 0) {
                    let at = (after / 10_000_000) as usize * BLOCK;
                    assert!(sound[..] == put_in[at..at + BLOCK], "out of step");
                }
            }
        }

        // The switch for a test, without any key: two clicks a second.
        set_flag(c"test_trigger", true);
        bench.play(200, |_| 0.0, |_, _| {});
        let left: Vec<f32> = bench.take().iter().flat_map(|b| b.1.clone()).collect();
        let clicks = left.chunks(4800).filter(|x| peak(x) > 0.01).count();
        println!("{clicks} clicks in two seconds");
        assert!((3..=5).contains(&clicks));

        // The button that tries the shield: as if a password field had the keyboard, for five seconds.
        set_flag(c"test_trigger", false);
        set(c"preset", 1);
        bench.play(100, tone_begins, |_, _| {});
        let obs = bench.obs;
        // Whoever only asks which settings such a filter has, without a filter, gets the same ones. Their button
        // has nothing to try, and silences nobody.
        let properties = (obs.obs_get_source_properties)(c"keycloak_filter".as_ptr());
        assert!(!properties.is_null(), "no settings without a filter");
        let mut button = (obs.obs_properties_first)(properties);
        while said((obs.obs_property_name)(button)) != "try_shield" {
            assert!(
                (obs.obs_property_next)(&mut button),
                "no button to try the shield"
            );
        }
        bench.play(100, tone, |block, _| {
            if block == 20 {
                (obs.obs_property_button_clicked)(button, null_mut());
            }
        });
        (obs.obs_properties_destroy)(properties);
        let levels = bench.levels();
        println!("a button without a filter: {}", levels.silence());
        assert!(levels.sounds(0, 740));
        let properties = (obs.obs_source_properties)(filter);
        let mut button = (obs.obs_properties_first)(properties);
        while said((obs.obs_property_name)(button)) != "try_shield" {
            assert!(
                (obs.obs_property_next)(&mut button),
                "no button to try the shield"
            );
        }
        let mut tried = Instant::now();
        bench.play(150, tone, |block, _| {
            if block == 50 {
                (obs.obs_property_button_clicked)(button, filter.cast());
                tried = Instant::now();
            }
        });
        (obs.obs_properties_destroy)(properties);
        let levels = bench.levels();
        println!("the shield, tried after 0.5 s: {}", levels.silence());
        assert!(levels.sounds(0, 360) && levels.silent(390, 1240));

        // The helper of this test ends. Now there is none, and the plugin starts the one that lies beside it. (It is
        // safe to change the variable at this moment: the plugin only reads it when it finds no helper.)
        env::remove_var(HELPER);
        pretended.end();
        wait_for("the plugin to start the helper", listened_to);
        let (status, runs) = ask(&real_helper, "--status");
        println!("the helper that the plugin started:\n{status}");
        assert!(runs && status.contains("state: running") && status.contains("filter in OBS: listens"));
        // It tells of the keys of this computer in a memory of its own.
        bench.play(50, |_| 0.0, |_, _| {});
        assert!(bench.take().len() >= 49);
        if press::allowed() {
            // A real key with each of the faint sounds: the system tells the helper, the helper the filter.
            thread::sleep(Duration::from_millis(5300).saturating_sub(tried.elapsed()));
            let helper = alive().expect("the helper");
            assert!(
                helper.segment().keys.alive(),
                "the helper sees no keys here:\n{status}"
            );
            set_float(c"sensitivity", 0.0);
            let mut judged = 0;
            for again in 0..5 {
                bench.play(50, |_| 0.0, |_, _| {});
                bench.take();
                let mut cursor = helper.segment().keys.end();
                let start = Instant::now();
                // Between which two moments each key went down, on the clock of the sound.
                let keys = thread::spawn(move || {
                    // The first call takes longest: here it lets go of a key that is not down.
                    assert!(press::key(false), "no key could be moved");
                    let mut pressed = [(0u64, 0u64); 7];
                    for (hit, pressed) in hits.iter().zip(&mut pressed) {
                        let ms = (hit / BLOCK * 10) as u64;
                        for (ms, down) in [(ms, true), (ms + 80, false)] {
                            // In short steps: macOS lets a long sleep take up to a tenth of a second longer.
                            let due = Duration::from_millis(ms);
                            while let Some(left) = due.checked_sub(start.elapsed()).filter(|d| !d.is_zero()) {
                                thread::sleep(left.min(Duration::from_millis(5)));
                            }
                            let before = audio_clock_ns();
                            assert!(press::key(down), "no key could be pressed");
                            if down {
                                *pressed = (before, audio_clock_ns());
                            }
                        }
                    }
                    pressed
                });
                bench.play(500, &faint, |_, _| {});
                let pressed = keys.join().unwrap();
                let heard: Vec<f32> = bench.take().iter().flat_map(|b| b.1.clone()).collect();
                let reports: Vec<(u64, bool)> =
                    std::iter::from_fn(|| helper.segment().keys.next(&mut cursor)).collect();
                let with = left_of(hits, &heard);
                let sounded = hits.map(|hit| bench.first + (hit / BLOCK) as u64 * 10_000_000);
                let apart = |a: u64, b: u64| (a as i64 - b as i64) / 1_000_000;
                let late: [(i64, i64); 7] = std::array::from_fn(|k| {
                    (apart(pressed[k].0, sounded[k]), apart(pressed[k].1, sounded[k]))
                });
                let downs: Vec<u64> = reports.iter().filter(|r| r.1).map(|r| r.0).collect();
                let told: Vec<i64> = downs.iter().zip(sounded).map(|(a, b)| apart(*a, b)).collect();
                println!("faint keys with real ones: {with:.5?} is left. Each went down between these times after its sound,");
                println!("in ms: {late:?}, and the helper reported them as {told:?} ms after it");
                assert!(downs.len() >= 7, "keys were not reported: {reports:?}");
                // The cover begins 50 ms before the key. A busy computer may press it later than that after its sound, and
                // then there is nothing to cover. Every key that came in time has to be covered.
                for (k, late) in late
                    .iter()
                    .enumerate()
                    .filter(|(_, (from, to))| *from >= -30 && *to <= 35)
                {
                    assert!(
                        with[k] < without[k] / 4.0,
                        "key {k} went down {late:?} ms after its sound and was not covered"
                    );
                    judged += 1;
                }
                if judged >= 5 {
                    break;
                }
                assert!(again < 4, "this computer is too busy: {judged} keys came in time");
            }
        } else {
            eprintln!("SKIPPED: no real key was pressed. KEYCLOAK_PRESS_KEYS=1 allows it.");
        }
        // The helper ends, as when it fails: the plugin starts it anew.
        let (stopped, content) = ask(&real_helper, "--stop");
        assert!(content && stopped.contains("has ended"), "{stopped}");
        wait_for("the plugin to start the helper anew", listened_to);

        // Taken away while the sound goes on, and put away. When no filter listens any more, the helper is left alone:
        // it would end by itself after ten seconds, and here it is told to.
        let helper = alive().expect("the helper");
        (bench.obs.obs_source_filter_remove)(microphone, filter);
        bench.play(3, |_| 0.0, |_, _| {});
        (bench.obs.obs_data_release)(settings);
        (bench.obs.obs_source_release)(filter);
        wait_for("the plugin to let go of the helper", || {
            !helper.segment().shield.is_client_recent(current_time_ms(), 700)
        });
        drop(helper);
        // No filter, so the plugin does not read the variable at this moment either. From here on no helper is started.
        env::set_var(HELPER, "");
        let (stopped, content) = ask(&real_helper, "--stop");
        assert!(content, "{stopped}");
        let (status, runs) = ask(&real_helper, "--status");
        assert!(!runs && status.contains("state: not running"), "{status}");

        // What goes into the stream, with a sound every half second that is only delayed: it is there, and in step with
        // the picture. With "low latency audio buffering" OBS throws away what says that it is old. There it must not
        // say so, and comes later than the picture.
        let told = library.get::<*const c_void>(b"obs_get_audio_info2").is_ok();
        for (low_latency, tries) in [(false, 0..3), (true, 0..3)] {
            let usual = if low_latency && told { 250 } else { 0 };
            for _ in tries {
                (bench.obs.obs_set_output_source)(1, null_mut());
                assert!((bench.obs.obs_reset_audio2)(&buffering(low_latency)));
                let settings = (bench.obs.obs_data_create)();
                (bench.obs.obs_data_set_bool)(settings, c"bypass".as_ptr(), true);
                let filter = (bench.obs.obs_source_create_private)(id, c"filter".as_ptr(), settings);
                (bench.obs.obs_source_filter_add)(microphone, filter);
                (bench.obs.obs_set_output_source)(1, microphone);
                let mix: Box<Blocks> = Box::default();
                let (output, to) = ((bench.obs.obs_get_audio)(), (&raw const *mix).cast_mut().cast());
                assert!((bench.obs.audio_output_connect)(output, 0, null(), mixed, to));
                bench.take();
                bench.play(500, |i| if i % 24_000 == 12_000 { 0.5 } else { 0.0 }, |_, _| {});
                (bench.obs.audio_output_disconnect)(output, 0, mixed, to);
                (bench.obs.obs_source_filter_remove)(microphone, filter);
                (bench.obs.obs_source_release)(filter);
                (bench.obs.obs_data_release)(settings);

                let left = late(&bench.take(), bench.first);
                let stream = late(&std::mem::take(&mut *mix.lock().unwrap()), bench.first);
                println!(
                    "low latency {low_latency}: ten sounds, late by {left:?} ms, in the stream by {stream:?}"
                );
                assert!(left.len() >= 9 && left.iter().all(|ms| (ms - usual).abs() <= 1));
                if !mixes || low_latency && !told {
                    break;
                }
                // What this test brings late, because the computer is busy, comes late in the stream as well.
                if bench.latest < Duration::from_millis(50) {
                    assert!(stream.len() >= 5, "the stream has no sound");
                    assert!(stream.iter().all(|ms| (ms - usual).abs() <= 100), "out of step");
                    break;
                }
                println!("this computer is too busy: {:?} late", bench.latest);
            }
        }
        (bench.obs.obs_set_output_source)(1, null_mut());
        (bench.obs.obs_source_release)(microphone);
        (bench.obs.obs_shutdown)();
        // OBS counts what it gave out and did not get back.
        assert_eq!((bench.obs.bnum_allocs)(), 0, "memory of OBS was not given back");
    }
    // Nothing of this test stays behind.
    assert!(alive().is_none(), "a helper still runs");
    let _ = std::fs::remove_dir_all(home);
    println!("all checks inside OBS passed");
}

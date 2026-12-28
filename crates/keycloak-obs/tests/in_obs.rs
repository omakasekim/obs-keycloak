//! The plugin inside the real libobs, without a window: loaded, used and unloaded the way OBS does it.
//!
//! Needs an installed OBS Studio. Where there is none, the test says so and checks nothing. Three variables change
//! that: `KEYCLOAK_OBS` names the library of OBS, which then has to be there, `KEYCLOAK_PLUGIN` a finished plugin
//! with its folder of texts, separated by a "|", to be tested instead of a fresh build, and with `KEYCLOAK_MIX=1`
//! what goes into the stream has to be tested too, for which OBS needs something to draw with.

#[allow(dead_code)]
#[path = "../src/ffi.rs"]
mod ffi;

use ffi::{AudioData, AudioInfo, Module, Properties, Property, Settings, Source, SourceInfo};
use libloading::Library;
use std::{
    env,
    ffi::{c_char, c_int, c_long, c_longlong, c_void, CStr, CString},
    net::UdpSocket,
    path::{Path, PathBuf},
    process::Command,
    ptr::{null, null_mut},
    sync::Mutex,
    time::{Duration, Instant},
};

const RATE: usize = 48_000;
/// 250 ms.
const DELAY: usize = 12_000;
const BLOCK: usize = 480;
const CHILD: &str = "KEYCLOAK_TEST_INSIDE";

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
    // Tests do not get a library that only C programs can use: it is built here.
    let here = Path::new(env!("CARGO_MANIFEST_DIR"));
    let target = Path::new(env!("CARGO_TARGET_TMPDIR")).join("plugin");
    let built = Command::new(env!("CARGO"))
        .args(["build", "--quiet", "--package", "keycloak-obs", "--target-dir"])
        .arg(&target)
        .current_dir(here)
        .status()
        .unwrap();
    assert!(built.success());
    let name = format!(
        "{}obs_keycloak{}",
        env::consts::DLL_PREFIX,
        env::consts::DLL_SUFFIX
    );
    (target.join("debug").join(name), here.join("data"))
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
    obs_source_get_settings: fn(*const Source) -> *mut Settings;
    obs_source_update: fn(*mut Source, *mut Settings);
    obs_data_create: fn() -> *mut Settings;
    obs_data_release: fn(*mut Settings);
    obs_data_set_int: fn(*mut Settings, *const c_char, c_longlong);
    obs_data_set_double: fn(*mut Settings, *const c_char, f64);
    obs_data_set_bool: fn(*mut Settings, *const c_char, bool);
    obs_data_get_int: fn(*mut Settings, *const c_char) -> c_longlong;
    obs_data_get_double: fn(*mut Settings, *const c_char) -> f64;
    obs_properties_first: fn(*mut Properties) -> *mut Property;
    obs_properties_destroy: fn(*mut Properties);
    obs_property_next: fn(*mut *mut Property) -> bool;
    obs_property_name: fn(*mut Property) -> *const c_char;
    obs_property_description: fn(*mut Property) -> *const c_char;
    obs_property_long_description: fn(*mut Property) -> *const c_char;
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
    /// top of the noise of the room, and `each` is called before each block. Returns what went in.
    fn play(&mut self, blocks: usize, sound: impl Fn(usize) -> f32, mut each: impl FnMut(usize)) -> Vec<f32> {
        let start = Instant::now();
        self.first = unsafe { (self.obs.os_gettime_ns)() };
        self.latest = Duration::ZERO;
        let mut all = Vec::new();
        for b in 0..blocks {
            each(b);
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
                timestamp: self.first + b as u64 * 10_000_000,
            };
            let due = Duration::from_millis(10 * b as u64);
            self.latest = self.latest.max(start.elapsed().saturating_sub(due));
            unsafe { (self.obs.obs_source_output_audio)(self.microphone, &audio) };
            all.extend(block);
            let next = due + Duration::from_millis(10);
            std::thread::sleep(next.saturating_sub(start.elapsed()));
        }
        all
    }

    fn take(&self) -> Vec<(u64, Vec<f32>, Vec<f32>)> {
        std::mem::take(&mut self.out.lock().unwrap())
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

fn peak(x: &[f32]) -> f32 {
    x.iter().fold(0.0, |p, x| p.max(x.abs()))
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
    unsafe {
        assert!((obs.obs_startup)(
            c"en-US".as_ptr(),
            c(home.to_str().unwrap()).as_ptr(),
            null_mut()
        ));
        assert!((obs.obs_reset_audio2)(&buffering(false)));
        // Without a picture, OBS mixes no sound. On Linux it needs more than this test can give it.
        let graphics = match env::consts::OS {
            "macos" => Some("libobs-opengl.dylib".into()),
            // Windows looks for it beside this test, and OBS beside itself.
            "windows" => library_path
                .with_file_name("libobs-d3d11.dll")
                .to_str()
                .map(String::from),
            _ => None,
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
        let paths = env::var("KEYCLOAK_PLUGIN").unwrap();
        let (plugin, data) = paths.split_once('|').unwrap();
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

        // What the user can change: everything has a text and an explanation, and the standard is the safe one.
        let settings = (obs.obs_source_get_settings)(filter);
        let int = |name: &CStr| (obs.obs_data_get_int)(settings, name.as_ptr());
        assert_eq!(
            [
                int(c"mode"),
                int(c"trigger_source"),
                int(c"window_ms"),
                int(c"lookahead_ms")
            ],
            [3, 2, 60, 250]
        );
        assert_eq!((obs.obs_data_get_double)(settings, c"decoy_rate".as_ptr()), 0.3);
        let properties = (obs.obs_source_properties)(filter);
        let mut property = (obs.obs_properties_first)(properties);
        let mut names = Vec::new();
        while !property.is_null() {
            let name = said((obs.obs_property_name)(property));
            let text = said((obs.obs_property_description)(property));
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
            names.push(name);
            if !(obs.obs_property_next)(&mut property) {
                break;
            }
        }
        (obs.obs_properties_destroy)(properties);
        println!("settings: {}", names.join(", "));
        assert_eq!(names.len(), 11);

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
        let put_in = bench.play(200, |i| if i >= hit { key(i - hit) } else { 0.0 }, |_| {});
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

        // By the hook: keys too faint for the ear, reported over the network of this computer.
        let hook = UdpSocket::bind("127.0.0.1:0").unwrap();
        // Neither of these is from the hook.
        hook.send_to(b"hello", "127.0.0.1:47821").unwrap();
        hook.send_to(&[77], "127.0.0.1:47821").unwrap();
        let hits: [usize; 7] = std::array::from_fn(|k| hit + k * 50 * BLOCK);
        let faint = |i: usize| {
            hits.iter()
                .filter(|hit| i >= **hit)
                .map(|hit| 0.002 * key(i - hit))
                .sum()
        };
        (bench.obs.obs_data_set_double)(settings, c"sensitivity".as_ptr(), 0.0);
        (bench.obs.obs_source_update)(filter, settings);
        bench.play(500, faint, |_| {});
        let unseen: Vec<f32> = bench.take().iter().flat_map(|b| b.1.clone()).collect();
        // By the clock, as real keys are: a computer that is too busy to bring the sound on time does not matter.
        let start = Instant::now();
        let reports = std::thread::spawn(move || {
            let presses = hits.map(|hit| (hit / BLOCK * 10) as u64);
            for (ms, byte) in presses
                .iter()
                .flat_map(|ms| [(ms - 400, 0u8), (*ms, 1), (ms + 80, 2)])
            {
                std::thread::sleep(Duration::from_millis(ms).saturating_sub(start.elapsed()));
                assert_eq!(hook.send_to(&[byte], "127.0.0.1:47821").unwrap(), 1);
            }
        });
        bench.play(500, faint, |_| {});
        reports.join().unwrap();
        let seen: Vec<f32> = bench.take().iter().flat_map(|b| b.1.clone()).collect();
        let left = |out: &[f32]| hits.map(|hit| peak(&out[hit + DELAY..hit + DELAY + 480]));
        let (without, with) = (left(&unseen), left(&seen));
        println!("faint keys: {without:.5?} is left by ear, {with:.5?} with the hook");
        assert!(without.iter().all(|left| *left > 0.0005));
        // Without the reports none of them is. A report counts from the moment it arrives, and if this computer is very
        // busy, some come too late.
        let covered = with
            .iter()
            .zip(without)
            .filter(|(with, without)| **with < without / 4.0);
        assert!(covered.count() >= 2);

        // Another delay while the sound goes on: a short silence, then in step again. Every sound keeps its time, and
        // nothing is heard twice.
        let (set, update) = (bench.obs.obs_data_set_int, bench.obs.obs_source_update);
        set(settings, c"mode".as_ptr(), 1);
        for (from, to, missing) in [(250, 20, 1), (20, 250, 33)] {
            let change = |block: usize| {
                if block == 30 {
                    set(settings, c"lookahead_ms".as_ptr(), to);
                    update(filter, settings);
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
        (bench.obs.obs_data_set_bool)(settings, c"test_trigger".as_ptr(), true);
        (bench.obs.obs_source_update)(filter, settings);
        bench.play(200, |_| 0.0, |_| {});
        let left: Vec<f32> = bench.take().iter().flat_map(|b| b.1.clone()).collect();
        let clicks = left.chunks(4800).filter(|x| peak(x) > 0.01).count();
        println!("{clicks} clicks in two seconds");
        assert!((3..=5).contains(&clicks));

        // Taken away while the sound goes on, and put away.
        (bench.obs.obs_source_filter_remove)(microphone, filter);
        bench.play(3, |_| 0.0, |_| {});
        (bench.obs.obs_data_release)(settings);
        (bench.obs.obs_source_release)(filter);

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
                bench.play(500, |i| if i % 24_000 == 12_000 { 0.5 } else { 0.0 }, |_| {});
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
    let _ = std::fs::remove_dir_all(home);
    println!("all checks inside OBS passed");
}

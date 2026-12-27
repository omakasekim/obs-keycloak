//! The plugin inside the real libobs, without a window: loaded, used and unloaded the way OBS does it.
//!
//! Needs an installed OBS Studio. Where there is none, the test says so and checks nothing. Two variables change
//! that: `KEYCLOAK_OBS` names the library of OBS, which then has to be there, and `KEYCLOAK_PLUGIN` a finished
//! plugin with its folder of texts, separated by a "|", to be tested instead of a fresh build.

#[allow(dead_code)]
#[path = "../src/ffi.rs"]
mod ffi;

use ffi::{AudioData, Module, Properties, Property, Settings, Source, SourceInfo};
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

#[repr(C)]
struct AudioInfo {
    rate: u32,
    speakers: c_int,
}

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
    obs_reset_audio: fn(*const AudioInfo) -> bool;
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

/// What comes out of the source: time and sound of each block, left and right.
type Blocks = Mutex<Vec<(u64, Vec<f32>, Vec<f32>)>>;

unsafe extern "C" fn heard(to: *mut c_void, _: *mut Source, audio: *const AudioData, _: bool) {
    let (to, audio) = unsafe { (&*to.cast::<Blocks>(), &*audio) };
    let plane =
        |c: usize| unsafe { std::slice::from_raw_parts(audio.data[c], audio.frames as usize) }.to_vec();
    to.lock().unwrap().push((audio.timestamp, plane(0), plane(1)));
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
}

impl Bench {
    /// Plays blocks of 10 ms into the microphone as fast as time goes by. `sound` gives the sample number `i`, on
    /// top of the noise of the room, and `each` is called before each block. Returns what went in.
    fn play(&mut self, blocks: usize, sound: impl Fn(usize) -> f32, mut each: impl FnMut(usize)) -> Vec<f32> {
        let (start, first) = (Instant::now(), unsafe { (self.obs.os_gettime_ns)() });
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
                timestamp: first + b as u64 * 10_000_000,
            };
            unsafe { (self.obs.obs_source_output_audio)(self.microphone, &audio) };
            all.extend(block);
            let next = Duration::from_millis(10 * (b as u64 + 1));
            std::thread::sleep(next.saturating_sub(start.elapsed()));
        }
        all
    }

    fn take(&self) -> Vec<(u64, Vec<f32>, Vec<f32>)> {
        std::mem::take(&mut self.out.lock().unwrap())
    }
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

fn inside(library: &Path) {
    #[cfg(unix)]
    let library: Library = {
        use libloading::os::unix;
        // As in OBS, where the plugin finds these functions in the program itself.
        unsafe { unix::Library::open(Some(library), unix::RTLD_NOW | unix::RTLD_GLOBAL) }
            .unwrap()
            .into()
    };
    #[cfg(windows)]
    let library: Library = {
        use libloading::os::windows;
        unsafe { windows::Library::load_with_flags(library, windows::LOAD_WITH_ALTERED_SEARCH_PATH) }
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
        assert!((obs.obs_reset_audio)(&AudioInfo {
            rate: RATE as u32,
            speakers: STEREO
        }));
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

        // By the hook: a key too faint for the ear, reported over the network of this computer.
        let hook = UdpSocket::bind("127.0.0.1:0").unwrap();
        // Neither of these is from the hook.
        hook.send_to(b"hello", "127.0.0.1:47821").unwrap();
        hook.send_to(&[77], "127.0.0.1:47821").unwrap();
        let faint = |i: usize| if i >= hit { 0.002 * key(i - hit) } else { 0.0 };
        (bench.obs.obs_data_set_double)(settings, c"sensitivity".as_ptr(), 0.0);
        (bench.obs.obs_source_update)(filter, settings);
        bench.play(200, faint, |_| {});
        let unseen: Vec<f32> = bench.take().iter().flat_map(|b| b.1.clone()).collect();
        // By the clock, as real keys are: a computer that is too busy to bring the sound on time does not matter.
        let start = Instant::now();
        let reports = std::thread::spawn(move || {
            for (ms, byte) in [(0u64, 0u8), (500, 0), (1000, 1), (1080, 2), (1500, 0)] {
                std::thread::sleep(Duration::from_millis(ms).saturating_sub(start.elapsed()));
                assert_eq!(hook.send_to(&[byte], "127.0.0.1:47821").unwrap(), 1);
            }
        });
        let put_in = bench.play(200, faint, |_| {});
        reports.join().unwrap();
        let seen: Vec<f32> = bench.take().iter().flat_map(|b| b.1.clone()).collect();
        let at = hit + DELAY..hit + DELAY + 480;
        let (without, with) = (peak(&unseen[at.clone()]), peak(&seen[at]));
        println!(
            "a key at {:.5}: {without:.5} is left by ear, {with:.5} with the hook",
            peak(&put_in)
        );
        assert!(without > 0.0005 && with < without / 4.0);

        // Another delay while the sound goes on: a short silence, then in step again.
        (bench.obs.obs_data_set_int)(settings, c"lookahead_ms".as_ptr(), 20);
        (bench.obs.obs_data_set_int)(settings, c"mode".as_ptr(), 1);
        (bench.obs.obs_source_update)(filter, settings);
        let put_in = bench.play(100, |_| 0.0, |_| {});
        let blocks = bench.take();
        println!("{} of 100 blocks after a change of the delay", blocks.len());
        assert!((85..95).contains(&blocks.len()));
        let left: Vec<f32> = blocks.iter().flat_map(|b| b.1.clone()).collect();
        assert!(left[left.len() - 960..] == put_in[put_in.len() - 960 - 960..put_in.len() - 960]);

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
        (bench.obs.obs_source_release)(microphone);
        (bench.obs.obs_shutdown)();
        // OBS counts what it gave out and did not get back.
        assert_eq!((bench.obs.bnum_allocs)(), 0, "memory of OBS was not given back");
    }
    let _ = std::fs::remove_dir_all(home);
    println!("all checks inside OBS passed");
}

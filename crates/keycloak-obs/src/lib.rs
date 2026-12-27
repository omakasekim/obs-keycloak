//! KeyCloak as an audio filter for OBS Studio. This crate only connects the two: the sound is worked on in
//! `keycloak-dsp`, and key presses come in through `reports`.

mod ffi;
mod reports;

use ffi::{AudioData, Properties, Property, Settings, Source};
use keycloak_dsp::{Engine, HybridBase, Mode, Params, SharedParams, TriggerSource, LONGEST_DELAY_MS};
use std::{
    cell::UnsafeCell,
    ffi::{c_char, c_int, c_void, CStr, CString},
    hash::BuildHasher,
    panic::{catch_unwind, AssertUnwindSafe},
    ptr::{null, null_mut},
    sync::atomic::{
        AtomicPtr,
        Ordering::{AcqRel, Acquire, Release},
    },
};

/// After a change of the delay, this much sound is left out: OBS only takes over a new time after a pause.
const PAUSE_NS: u64 = 100_000_000;
/// Blocks this close to each other follow each other: clocks count in whole nanoseconds.
const CLOSE_NS: u64 = 1000;
/// A jump of the clock by more than this means that the stream begins anew.
const JUMP_NS: u64 = 1_000_000_000;

fn log(level: c_int, text: &str) {
    if let Ok(text) = CString::new(format!("[obs-keycloak] {text}")) {
        unsafe { ffi::blog(level, c"%s".as_ptr(), text.as_ptr()) };
    }
}

/// Whether OBS waits for sound that comes late, which it does unless it was set to "low latency audio buffering". Then
/// it throws such sound away. OBS before 31.1 does not say.
fn waits() -> bool {
    let mut info = ffi::AudioInfo::default();
    ffi::get_audio_info().is_none_or(|get| unsafe { !get(&mut info) } || !info.fixed)
}

struct Filter {
    shared: SharedParams,
    sound: UnsafeCell<Sound>,
}

/// Belongs to the thread that brings the sound: OBS never calls `filter_audio` twice at a time.
struct Sound {
    engine: Engine,
    /// When the next block should begin.
    next: u64,
    /// Up to where the sound has been passed on, and from where on it may go on after a change of the delay.
    passed: u64,
    resume: u64,
    latency: usize,
    /// Whether the sound says when it was recorded, so that OBS moves the picture along. Otherwise it says that it is new.
    waits: bool,
    rate: u32,
    channels: usize,
    broken: bool,
}

impl Sound {
    /// False if this block must not be passed on.
    fn run(&mut self, shared: &SharedParams, audio: &mut AudioData) -> bool {
        let time = audio.timestamp;
        if time.abs_diff(self.next) > JUMP_NS {
            self.engine.reset();
            (self.passed, self.resume) = (0, 0);
        }
        self.next = time + u64::from(audio.frames) * 1_000_000_000 / u64::from(self.rate);
        let mut planes: [&mut [f32]; ffi::MAX_PLANES] = std::array::from_fn(|_| Default::default());
        let mut used = 0;
        for data in audio.data.iter().take(self.channels).filter(|d| !d.is_null()) {
            // OBS gives a filter 32-bit floats, one plane of `frames` for each channel.
            planes[used] = unsafe { std::slice::from_raw_parts_mut(*data, audio.frames as usize) };
            used += 1;
        }
        self.engine
            .process_block(&mut planes[..used], shared, &reports::BUS, time);
        let changed = self.engine.latency() != self.latency;
        if changed {
            // With a longer delay, sound that was heard already would come once more.
            self.latency = self.engine.latency();
            self.resume = self.passed + PAUSE_NS;
        }
        let recorded = time.saturating_sub(self.engine.latency_ns());
        if changed || recorded + CLOSE_NS < self.resume {
            return false;
        }
        self.passed = recorded + self.next - time;
        if self.waits {
            audio.timestamp = recorded;
        }
        true
    }
}

macro_rules! names {
    ($($name:ident = $text:literal;)*) => { $(const $name: &CStr = $text;)* };
}
names! {
    MODE = c"mode";
    HYBRID_BASE = c"hybrid_base";
    SOURCE = c"trigger_source";
    SENSITIVITY = c"sensitivity";
    WINDOW = c"window_ms";
    DECOYS = c"decoy_rate";
    LOOKAHEAD = c"lookahead_ms";
    CLICK = c"click_db";
    BYPASS = c"bypass";
    TEST = c"test_trigger";
}

fn read(settings: *mut Settings) -> Params {
    let int = |name: &CStr| unsafe { ffi::obs_data_get_int(settings, name.as_ptr()) };
    let float = |name: &CStr| unsafe { ffi::obs_data_get_double(settings, name.as_ptr()) } as f32;
    let flag = |name: &CStr| unsafe { ffi::obs_data_get_bool(settings, name.as_ptr()) };
    Params {
        mode: match int(MODE) {
            0 => Mode::Scramble,
            1 => Mode::Uniform,
            2 => Mode::Hybrid,
            _ => Mode::Mute,
        },
        hybrid_base: if int(HYBRID_BASE) == 1 {
            HybridBase::Scramble
        } else {
            HybridBase::Uniform
        },
        source: match int(SOURCE) {
            0 => TriggerSource::Audio,
            1 => TriggerSource::Hook,
            _ => TriggerSource::Both,
        },
        sensitivity: float(SENSITIVITY),
        window_ms: int(WINDOW) as f32,
        decoy_rate: float(DECOYS),
        lookahead_ms: int(LOOKAHEAD) as f32,
        click_db: float(CLICK),
        bypass: flag(BYPASS),
        test: flag(TEST),
    }
}

unsafe extern "C" fn get_name(_: *mut c_void) -> *const c_char {
    text(c"KeyCloak")
}

unsafe extern "C" fn get_defaults(settings: *mut Settings) {
    let p = Params::default();
    let int = |name: &CStr, x: i64| unsafe { ffi::obs_data_set_default_int(settings, name.as_ptr(), x) };
    let float = |name: &CStr, x: f32| unsafe {
        // Without the digits that the change to 64 bits would add.
        ffi::obs_data_set_default_double(settings, name.as_ptr(), (f64::from(x) * 1e4).round() / 1e4);
    };
    let flag = |name: &CStr, x| unsafe { ffi::obs_data_set_default_bool(settings, name.as_ptr(), x) };
    int(MODE, p.mode as i64);
    int(HYBRID_BASE, p.hybrid_base as i64);
    int(SOURCE, p.source as i64);
    int(WINDOW, p.window_ms as i64);
    int(LOOKAHEAD, p.lookahead_ms as i64);
    float(SENSITIVITY, p.sensitivity);
    float(DECOYS, p.decoy_rate);
    float(CLICK, p.click_db);
    flag(BYPASS, p.bypass);
    flag(TEST, p.test);
}

unsafe extern "C" fn create(settings: *mut Settings, _: *mut Source) -> *mut c_void {
    let made = catch_unwind(|| {
        let audio = unsafe { ffi::obs_get_audio() };
        let (rate, channels) = if audio.is_null() {
            (0, 0)
        } else {
            unsafe {
                (
                    ffi::audio_output_get_sample_rate(audio),
                    ffi::audio_output_get_channels(audio),
                )
            }
        };
        if rate == 0 || channels == 0 {
            log(ffi::LOG_ERROR, "OBS has no sound to filter");
            return null_mut();
        }
        let seed = std::hash::RandomState::new().hash_one(settings as usize);
        let engine = Engine::new(rate, channels, seed);
        reports::start();
        let waits = waits();
        if !waits {
            log(
                ffi::LOG_WARNING,
                "with low latency audio buffering, the sound comes later than the picture",
            );
        }
        Box::into_raw(Box::new(Filter {
            shared: SharedParams::new(read(settings)),
            sound: UnsafeCell::new(Sound {
                latency: engine.latency(),
                engine,
                next: 0,
                passed: 0,
                resume: 0,
                waits,
                rate,
                channels,
                broken: false,
            }),
        }))
    });
    made.map_or(null_mut(), |filter| filter.cast())
}

unsafe extern "C" fn destroy(data: *mut c_void) {
    drop(unsafe { Box::from_raw(data.cast::<Filter>()) });
}

/// Called by the window with the settings, while the sound goes on.
unsafe extern "C" fn update(data: *mut c_void, settings: *mut Settings) {
    unsafe { &(*data.cast::<Filter>()).shared }.store(read(settings));
}

unsafe extern "C" fn filter_audio(data: *mut c_void, audio: *mut AudioData) -> *mut AudioData {
    let filter = unsafe { &*data.cast::<Filter>() };
    // No other thread has a reference to it, see `Sound`.
    let sound = unsafe { &mut *filter.sound.get() };
    let passed = !sound.broken
        && catch_unwind(AssertUnwindSafe(|| {
            sound.run(&filter.shared, unsafe { &mut *audio })
        }))
        .unwrap_or_else(|_| {
            // No sound at all is better than sound with the keys in it.
            sound.broken = true;
            log(
                ffi::LOG_ERROR,
                "a mistake in the filter: this source stays silent until the filter is added anew",
            );
            false
        });
    if passed {
        audio
    } else {
        null_mut()
    }
}

unsafe extern "C" fn get_properties(_: *mut c_void) -> *mut Properties {
    let p = unsafe { ffi::obs_properties_create() };
    let list = |name: &CStr, title: &CStr, help: &CStr, choices: &[(&CStr, i64)]| unsafe {
        let list =
            ffi::obs_properties_add_list(p, name.as_ptr(), text(title), ffi::LIST_DROPDOWN, ffi::FORMAT_INT);
        for (choice, value) in choices {
            ffi::obs_property_list_add_int(list, text(choice), *value);
        }
        explain(list, help);
    };
    let int = |name: &CStr, title: &CStr, help: &CStr, (min, max): (c_int, c_int)| unsafe {
        let slider = ffi::obs_properties_add_int_slider(p, name.as_ptr(), text(title), min, max, 1);
        ffi::obs_property_int_set_suffix(slider, c" ms".as_ptr());
        explain(slider, help);
    };
    let float = |name: &CStr, title: &CStr, help: &CStr, (min, max, step): (f64, f64, f64), unit: &CStr| unsafe {
        let slider = ffi::obs_properties_add_float_slider(p, name.as_ptr(), text(title), min, max, step);
        ffi::obs_property_float_set_suffix(slider, unit.as_ptr());
        explain(slider, help);
    };
    let flag = |name: &CStr, title: &CStr, help: &CStr| unsafe {
        explain(ffi::obs_properties_add_bool(p, name.as_ptr(), text(title)), help);
    };
    let state = if reports::BUS.alive() {
        c"HookRuns"
    } else {
        c"HookMissing"
    };
    unsafe { ffi::obs_properties_add_text(p, c"state".as_ptr(), text(state), ffi::TEXT_INFO) };
    let modes = [
        (c"Mode.Mute", Mode::Mute as i64),
        (c"Mode.Uniform", Mode::Uniform as i64),
        (c"Mode.Hybrid", Mode::Hybrid as i64),
        (c"Mode.Scramble", Mode::Scramble as i64),
    ];
    list(MODE, c"Mode", c"Mode.Help", &modes);
    let sources = [
        (c"Source.Both", TriggerSource::Both as i64),
        (c"Source.Audio", TriggerSource::Audio as i64),
        (c"Source.Hook", TriggerSource::Hook as i64),
    ];
    list(SOURCE, c"Source", c"Source.Help", &sources);
    float(
        SENSITIVITY,
        c"Sensitivity",
        c"Sensitivity.Help",
        (0.0, 1.0, 0.01),
        c"",
    );
    int(WINDOW, c"Window", c"Window.Help", (30, 100));
    int(
        LOOKAHEAD,
        c"Lookahead",
        c"Lookahead.Help",
        (15, LONGEST_DELAY_MS as c_int),
    );
    if !waits() {
        unsafe { ffi::obs_properties_add_text(p, c"late".as_ptr(), text(c"LowLatency"), ffi::TEXT_INFO) };
    }
    float(DECOYS, c"Decoys", c"Decoys.Help", (0.0, 1.0, 0.01), c"");
    let bases = [
        (c"Mode.Uniform", HybridBase::Uniform as i64),
        (c"Mode.Scramble", HybridBase::Scramble as i64),
    ];
    list(HYBRID_BASE, c"HybridBase", c"HybridBase.Help", &bases);
    float(CLICK, c"Click", c"Click.Help", (-60.0, -6.0, 0.5), c" dB");
    flag(TEST, c"Test", c"Test.Help");
    flag(BYPASS, c"Bypass", c"Bypass.Help");
    p
}

fn explain(property: *mut Property, help: &CStr) {
    unsafe { ffi::obs_property_set_long_description(property, text(help)) };
}

static MODULE: AtomicPtr<ffi::Module> = AtomicPtr::new(null_mut());
static LOOKUP: AtomicPtr<ffi::Lookup> = AtomicPtr::new(null_mut());

/// The text for `key` in the language of OBS, or the key itself.
fn text(key: &CStr) -> *const c_char {
    let mut out = key.as_ptr();
    let lookup = LOOKUP.load(Acquire);
    if !lookup.is_null() {
        unsafe { ffi::text_lookup_getstr(lookup, key.as_ptr(), &mut out) };
    }
    out
}

#[no_mangle]
pub extern "C" fn obs_module_set_pointer(module: *mut ffi::Module) {
    MODULE.store(module, Release);
}

#[no_mangle]
pub extern "C" fn obs_module_ver() -> u32 {
    ffi::OLDEST_OBS
}

/// # Safety
/// `locale` is a string that ends with a zero, as OBS gives it.
#[no_mangle]
pub unsafe extern "C" fn obs_module_set_locale(locale: *const c_char) {
    obs_module_free_locale();
    let lookup = unsafe { ffi::obs_module_load_locale(MODULE.load(Acquire), c"en-US".as_ptr(), locale) };
    LOOKUP.store(lookup, Release);
}

#[no_mangle]
pub extern "C" fn obs_module_free_locale() {
    let old = LOOKUP.swap(null_mut(), AcqRel);
    if !old.is_null() {
        unsafe { ffi::text_lookup_destroy(old) };
    }
}

#[no_mangle]
pub extern "C" fn obs_module_name() -> *const c_char {
    c"KeyCloak".as_ptr()
}

#[no_mangle]
pub extern "C" fn obs_module_description() -> *const c_char {
    c"Hides from listeners which keys you press".as_ptr()
}

#[no_mangle]
pub extern "C" fn obs_module_author() -> *const c_char {
    c"omakasekim".as_ptr()
}

#[no_mangle]
pub extern "C" fn obs_module_load() -> bool {
    let info = ffi::SourceInfo {
        id: c"keycloak_filter".as_ptr(),
        kind: ffi::TYPE_FILTER,
        output_flags: ffi::OUTPUT_AUDIO,
        get_name: Some(get_name),
        create: Some(create),
        destroy: Some(destroy),
        get_width: None,
        get_height: None,
        get_defaults: Some(get_defaults),
        get_properties: Some(get_properties),
        update: Some(update),
        activate: None,
        deactivate: None,
        show: None,
        hide: None,
        video_tick: None,
        video_render: None,
        filter_video: None,
        filter_audio: Some(filter_audio),
        unused: [null(); 18],
        icon_type: 0,
        media: [null(); 9],
        version: 0,
        unversioned_id: null(),
    };
    // OBS copies it.
    unsafe { ffi::obs_register_source_s(&info, size_of::<ffi::SourceInfo>()) };
    log(ffi::LOG_INFO, concat!("version ", env!("CARGO_PKG_VERSION")));
    true
}

#[no_mangle]
pub extern "C" fn obs_module_unload() {
    reports::stop();
}

//! KeyCloak as an audio filter for OBS Studio. This crate only connects the two: the sound is worked on in
//! `keycloak-dsp`, and what the helper knows of keys and passwords comes in through `helper`.
//!
//! `filter_audio` runs in the thread that brings the sound. It never allocates, locks, asks the system for anything,
//! writes to the log or looks up a text: it reads settings and the helper's memory, which are plain atomics.

mod ffi;
mod helper;

use ffi::{AudioData, Properties, Property, Settings, Source};
use helper::{Reading, State};
use keycloak_dsp::{
    Engine, HybridBase, Mode, Params, ProtectionPreset, SharedParams, ShieldMode, TriggerSource,
    LONGEST_DELAY_MS,
};
use keycloak_ipc::current_time_ms;
use std::{
    cell::UnsafeCell,
    ffi::{c_char, c_int, c_void, CStr, CString},
    hash::BuildHasher,
    panic::{catch_unwind, AssertUnwindSafe},
    ptr::{null, null_mut},
    sync::{
        atomic::{
            AtomicI64, AtomicPtr, AtomicU64,
            Ordering::{AcqRel, Acquire, Relaxed, Release},
        },
        Arc,
    },
};

/// After a change of the delay, this much sound is left out: OBS only takes over a new time after a pause.
const PAUSE_NS: u64 = 100_000_000;
/// Blocks this close to each other follow each other: clocks count in whole nanoseconds.
const CLOSE_NS: u64 = 1000;
/// A jump of the clock by more than this means that the stream begins anew.
const JUMP_NS: u64 = 1_000_000_000;
/// For so long the shield for passwords is tried out after a click on its button.
const TRY_MS: u64 = 5000;

fn log(level: c_int, text: &str) {
    if let Ok(text) = CString::new(format!("[obs-keycloak] {text}")) {
        unsafe { ffi::blog(level, c"%s".as_ptr(), text.as_ptr()) };
    }
}

/// Whether OBS waits for sound that comes late, which it does unless it was set to "low latency audio buffering". Then
/// it throws such sound away. OBS before 31.1 does not say, so there its settings are read: a change of that one
/// only counts when OBS starts, which is also when the settings are what OBS goes by.
fn waits() -> bool {
    let mut info = ffi::AudioInfo::default();
    match ffi::get_audio_info() {
        Some(get) => !unsafe { get(&mut info) } || !info.fixed,
        None => ffi::low_latency_setting() != Some(true),
    }
}

struct Filter {
    shared: SharedParams,
    /// Until when the shield for passwords is tried out, on the clock of `current_time_ms`. The windows with the
    /// settings of this filter have it as well: their button writes it.
    trying_until: Arc<AtomicU64>,
    sound: UnsafeCell<Sound>,
}

/// What a window with the settings keeps for as long as it is there.
struct Window {
    /// Which preset it shows, see `changed`. None yet: -1.
    drawn: AtomicI64,
    /// See `Filter`. A window can outlive its filter, so it has this for itself.
    trying_until: Arc<AtomicU64>,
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
    /// Which memory of the helper was read last, see `Reading::memory`.
    memory: usize,
}

impl Sound {
    /// False if this block must not be passed on.
    fn run(&mut self, filter: &Filter, audio: &mut AudioData) -> bool {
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
        {
            // What the helper says, read from memory that is there already. Without a helper, or with one that has
            // said nothing for half a second, nobody reports keys and no password is typed.
            let reading = Reading::begin();
            if reading.memory() != self.memory {
                self.memory = reading.memory();
                self.engine.forget_reports();
            }
            let now = current_time_ms();
            let (there, shield) = reading.segment().map_or((false, ShieldMode::Normal), |segment| {
                (segment.shield.is_alive(now), segment.shield.read_active_mode(now))
            });
            if now < filter.trying_until.load(Relaxed) {
                // As if a password field had the keyboard and nobody saw the keys: everything is covered.
                self.engine.set_helper(false, ShieldMode::HardMute);
            } else {
                self.engine.set_helper(there, shield);
            }
            self.engine
                .process_block(&mut planes[..used], &filter.shared, reading.keys(), time);
        }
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
    PRESET = c"preset";
    PRESET_SEEN = c"preset_seen";
    SENSITIVITY = c"sensitivity";
    STRICT = c"strict";
    SHIELD = c"shield";
    BYPASS = c"bypass";
    ADVANCED = c"advanced";
    MODE = c"mode";
    HYBRID_BASE = c"hybrid_base";
    SOURCE = c"trigger_source";
    WINDOW = c"window_ms";
    DECOYS = c"decoy_rate";
    LOOKAHEAD = c"lookahead_ms";
    CLICK = c"click_db";
    SHIELD_ACTION = c"shield_action";
    SHIELD_SCOPE = c"shield_scope";
    TEST = c"test_trigger";
    TRY = c"try_shield";
}
/// What is only shown to whoever asks for every single setting.
const SINGLE: [&CStr; 11] = [
    MODE,
    SOURCE,
    WINDOW,
    LOOKAHEAD,
    DECOYS,
    HYBRID_BASE,
    CLICK,
    SHIELD_ACTION,
    SHIELD_SCOPE,
    TEST,
    TRY,
];
const SILENCE: i64 = 0;
const INVENTED_KEYS: i64 = 1;
const WHILE_TYPING: i64 = 0;
const WHOLE_TIME: i64 = 1;

/// The settings of one filter, as OBS keeps them.
#[derive(Clone, Copy)]
struct Data(*mut Settings);

impl Data {
    fn int(self, name: &CStr) -> i64 {
        unsafe { ffi::obs_data_get_int(self.0, name.as_ptr()) }
    }

    fn float(self, name: &CStr) -> f32 {
        unsafe { ffi::obs_data_get_double(self.0, name.as_ptr()) as f32 }
    }

    fn flag(self, name: &CStr) -> bool {
        unsafe { ffi::obs_data_get_bool(self.0, name.as_ptr()) }
    }

    fn set_int(self, name: &CStr, value: i64) {
        unsafe { ffi::obs_data_set_int(self.0, name.as_ptr(), value) };
    }

    fn set_float(self, name: &CStr, value: f32) {
        unsafe { ffi::obs_data_set_double(self.0, name.as_ptr(), round(value)) };
    }

    /// Whether the user, or an earlier version for them, has ever set this.
    fn has(self, name: &CStr) -> bool {
        unsafe { ffi::obs_data_has_user_value(self.0, name.as_ptr()) }
    }

    /// What every single setting says, whatever the preset is.
    fn single(self) -> Params {
        Params {
            mode: match self.int(MODE) {
                0 => Mode::Scramble,
                1 => Mode::Uniform,
                2 => Mode::Hybrid,
                _ => Mode::Mute,
            },
            hybrid_base: if self.int(HYBRID_BASE) == 1 {
                HybridBase::Scramble
            } else {
                HybridBase::Uniform
            },
            source: match self.int(SOURCE) {
                0 => TriggerSource::Audio,
                1 => TriggerSource::Hook,
                _ => TriggerSource::Both,
            },
            sensitivity: self.float(SENSITIVITY),
            window_ms: self.int(WINDOW) as f32,
            decoy_rate: self.float(DECOYS),
            lookahead_ms: self.int(LOOKAHEAD) as f32,
            click_db: self.float(CLICK),
            strict: self.flag(STRICT),
            bypass: self.flag(BYPASS),
            test: self.flag(TEST),
            shield: self.flag(SHIELD),
            shield_decoys: self.int(SHIELD_ACTION) == INVENTED_KEYS,
            shield_whole: self.int(SHIELD_SCOPE) == WHOLE_TIME,
        }
        .limited()
    }

    fn preset(self) -> ProtectionPreset {
        ProtectionPreset::from_raw(self.int(PRESET))
    }

    /// Writes what `preset` decides into the single settings, so that they show what is done. With `ear`, also how
    /// sensitive the ear is: the preset says so when it is chosen, and the user may say otherwise afterwards.
    fn write(self, preset: ProtectionPreset, ear: bool) {
        let Some((window, lookahead, sensitivity)) = preset.values() else {
            return;
        };
        let single = self.single();
        let chosen = preset.apply(single);
        if chosen != single {
            self.set_int(MODE, chosen.mode as i64);
            self.set_int(HYBRID_BASE, chosen.hybrid_base as i64);
            self.set_int(SOURCE, chosen.source as i64);
            self.set_int(WINDOW, window as i64);
            self.set_int(LOOKAHEAD, lookahead as i64);
            self.set_float(DECOYS, chosen.decoy_rate);
            self.set_float(CLICK, chosen.click_db);
        }
        if ear && single.sensitivity != sensitivity {
            self.set_float(SENSITIVITY, sensitivity);
        }
    }

    /// For settings that were kept from an earlier time. Those of a version that had no presets stay what they were:
    /// if they say something else than the preset that everybody begins with, they are the user's own. And a preset
    /// does what this version says it does, whatever it did when the settings were kept.
    fn keep_older(self) {
        let (single, custom) = (self.single(), ProtectionPreset::Custom as i64);
        if !self.has(PRESET) && ProtectionPreset::Balanced.apply(single) != single {
            self.set_int(PRESET, custom);
            self.set_int(PRESET_SEEN, custom);
        }
        let preset = self.preset();
        if self.int(PRESET_SEEN) == preset as i64 {
            self.write(preset, false);
        }
    }

    /// Makes the settings say what is done. A preset that was chosen just now is written into the single settings. A
    /// single setting that was changed since turns the preset into "Custom". True if anything had to be written.
    fn settle(self) -> bool {
        let mut preset = self.preset();
        if self.int(PRESET) != preset as i64 {
            // A number that is no preset: the list could not show it.
            self.set_int(PRESET, preset as i64);
        }
        if self.int(PRESET_SEEN) == preset as i64 {
            let single = self.single();
            if preset.apply(single) == single {
                return false;
            }
            preset = ProtectionPreset::Custom;
            self.set_int(PRESET, preset as i64);
        } else {
            self.write(preset, true);
        }
        self.set_int(PRESET_SEEN, preset as i64);
        true
    }

    /// Whether the window with the settings shows every single one.
    fn all_settings(self) -> bool {
        self.flag(ADVANCED) || self.preset() == ProtectionPreset::Custom
    }
}

/// Without the digits that the change to 64 bits would add.
fn round(x: f32) -> f64 {
    (f64::from(x) * 1e4).round() / 1e4
}

unsafe extern "C" fn get_name(_: *mut c_void) -> *const c_char {
    text(c"KeyCloak")
}

unsafe extern "C" fn get_defaults(settings: *mut Settings) {
    let p = Params::default();
    let int = |name: &CStr, x: i64| unsafe { ffi::obs_data_set_default_int(settings, name.as_ptr(), x) };
    let float =
        |name: &CStr, x: f32| unsafe { ffi::obs_data_set_default_double(settings, name.as_ptr(), round(x)) };
    let flag = |name: &CStr, x| unsafe { ffi::obs_data_set_default_bool(settings, name.as_ptr(), x) };
    int(PRESET, ProtectionPreset::Balanced as i64);
    int(PRESET_SEEN, ProtectionPreset::Balanced as i64);
    float(SENSITIVITY, p.sensitivity);
    flag(STRICT, p.strict);
    flag(SHIELD, p.shield);
    flag(BYPASS, p.bypass);
    flag(ADVANCED, false);
    int(MODE, p.mode as i64);
    int(HYBRID_BASE, p.hybrid_base as i64);
    int(SOURCE, p.source as i64);
    int(WINDOW, p.window_ms as i64);
    int(LOOKAHEAD, p.lookahead_ms as i64);
    float(DECOYS, p.decoy_rate);
    float(CLICK, p.click_db);
    int(SHIELD_ACTION, SILENCE);
    int(SHIELD_SCOPE, WHILE_TYPING);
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
        let waits = waits();
        if !waits {
            log(
                ffi::LOG_WARNING,
                "with low latency audio buffering, the sound comes later than the picture",
            );
        }
        let data = Data(settings);
        data.keep_older();
        data.settle();
        let filter = Box::into_raw(Box::new(Filter {
            shared: SharedParams::new(data.single()),
            trying_until: Arc::new(AtomicU64::new(0)),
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
                memory: 0,
            }),
        }));
        helper::filter_made();
        filter
    });
    made.map_or(null_mut(), |filter| filter.cast())
}

unsafe extern "C" fn destroy(data: *mut c_void) {
    helper::filter_gone();
    drop(unsafe { Box::from_raw(data.cast::<Filter>()) });
}

/// Called by the window with the settings, while the sound goes on.
unsafe extern "C" fn update(data: *mut c_void, settings: *mut Settings) {
    let (filter, data) = (unsafe { &*data.cast::<Filter>() }, Data(settings));
    data.settle();
    filter.shared.store(data.single());
}

unsafe extern "C" fn filter_audio(data: *mut c_void, audio: *mut AudioData) -> *mut AudioData {
    let filter = unsafe { &*data.cast::<Filter>() };
    // No other thread has a reference to it, see `Sound`.
    let sound = unsafe { &mut *filter.sound.get() };
    let passed = !sound.broken
        && catch_unwind(AssertUnwindSafe(|| sound.run(filter, unsafe { &mut *audio }))).unwrap_or_else(
            |_| {
                // No sound at all is better than sound with the keys in it.
                sound.broken = true;
                log(
                    ffi::LOG_ERROR,
                    "a mistake in the filter: this source stays silent until the filter is added anew",
                );
                false
            },
        );
    if passed {
        audio
    } else {
        null_mut()
    }
}

/// Called when the user has changed the preset or one of the single settings, and once for each of them when the
/// window with the settings opens. True if the window has to be drawn anew because other settings say or show
/// something else now. (While a slider is only moved, it must not be: the hand would lose it.)
unsafe extern "C" fn changed(properties: *mut Properties, _: *mut Property, settings: *mut Settings) -> bool {
    let data = Data(settings);
    // OBS tells the filter of a change before it asks here, so usually there is nothing left to write. Whether the
    // window still shows another preset than the settings name is what it remembers itself.
    let written = data.settle();
    let preset = data.preset() as i64;
    let window = unsafe {
        ffi::obs_properties_get_param(properties)
            .cast::<Window>()
            .as_ref()
    };
    let other = window.is_some_and(|window| window.drawn.swap(preset, Relaxed) != preset);
    let shown = show(properties, data.all_settings());
    written || other || shown
}

/// Puts away what a window with the settings kept.
unsafe extern "C" fn forget(window: *mut c_void) {
    drop(unsafe { Box::from_raw(window.cast::<Window>()) });
}

/// Shows every single setting or none of them. True if that was not so before.
fn show(properties: *mut Properties, all: bool) -> bool {
    let mut different = false;
    for name in SINGLE {
        let property = unsafe { ffi::obs_properties_get(properties, name.as_ptr()) };
        if !property.is_null() && unsafe { ffi::obs_property_visible(property) } != all {
            unsafe { ffi::obs_property_set_visible(property, all) };
            different = true;
        }
    }
    different
}

/// Called when the user has clicked the button that tries the shield for passwords, with the window it is in.
unsafe extern "C" fn try_shield(_: *mut Properties, _: *mut Property, window: *mut c_void) -> bool {
    if let Some(window) = unsafe { window.cast::<Window>().as_ref() } {
        window.trying_until.store(current_time_ms() + TRY_MS, Relaxed);
    }
    false
}

/// Called with the filter whose settings a window is to show, or with nothing by whoever only asks which settings
/// such a filter has.
unsafe extern "C" fn get_properties(data: *mut c_void) -> *mut Properties {
    let p = unsafe { ffi::obs_properties_create() };
    let filter = unsafe { data.cast::<Filter>().as_ref() };
    let window = Box::into_raw(Box::new(Window {
        drawn: AtomicI64::new(-1),
        trying_until: filter.map_or_else(Arc::default, |filter| filter.trying_until.clone()),
    }));
    // The window has it until it closes: then OBS calls `forget`.
    unsafe { ffi::obs_properties_set_param(p, window.cast(), Some(forget)) };
    let list = |name: &CStr, title: &CStr, help: &CStr, choices: &[(&CStr, i64)]| unsafe {
        let list =
            ffi::obs_properties_add_list(p, name.as_ptr(), text(title), ffi::LIST_DROPDOWN, ffi::FORMAT_INT);
        for (choice, value) in choices {
            ffi::obs_property_list_add_int(list, text(choice), *value);
        }
        explain(list, help)
    };
    let int = |name: &CStr, title: &CStr, help: &CStr, (min, max): (c_int, c_int)| unsafe {
        let slider = ffi::obs_properties_add_int_slider(p, name.as_ptr(), text(title), min, max, 1);
        ffi::obs_property_int_set_suffix(slider, c" ms".as_ptr());
        explain(slider, help)
    };
    let float = |name: &CStr, title: &CStr, help: &CStr, (min, max, step): (f64, f64, f64), unit: &CStr| unsafe {
        let slider = ffi::obs_properties_add_float_slider(p, name.as_ptr(), text(title), min, max, step);
        ffi::obs_property_float_set_suffix(slider, unit.as_ptr());
        explain(slider, help)
    };
    let flag = |name: &CStr, title: &CStr, help: &CStr| unsafe {
        explain(ffi::obs_properties_add_bool(p, name.as_ptr(), text(title)), help)
    };
    let note = |name: &CStr, said: &CStr| unsafe {
        ffi::obs_properties_add_text(p, name.as_ptr(), text(said), ffi::TEXT_INFO);
    };

    // What nobody has to understand to be protected.
    note(
        c"state",
        match helper::state() {
            State::Full => c"Status.Full",
            State::Hidden => c"Status.Hidden",
            State::Missing => c"Status.Ear",
            State::Shut => c"Status.Box",
        },
    );
    let presets = [
        (c"Preset.Balanced", ProtectionPreset::Balanced as i64),
        (c"Preset.Maximum", ProtectionPreset::MaximumPrivacy as i64),
        (c"Preset.Light", ProtectionPreset::Light as i64),
        (c"Preset.Custom", ProtectionPreset::Custom as i64),
    ];
    let preset = list(PRESET, c"Preset", c"Preset.Help", &presets);
    float(
        SENSITIVITY,
        c"Sensitivity",
        c"Sensitivity.Help",
        (0.0, 1.0, 0.01),
        c"",
    );
    flag(STRICT, c"Strict", c"Strict.Help");
    flag(SHIELD, c"Shield", c"Shield.Help");
    flag(BYPASS, c"Bypass", c"Bypass.Help");
    let advanced = flag(ADVANCED, c"Advanced", c"Advanced.Help");
    if !waits() {
        note(c"late", c"LowLatency");
    }

    // Every single setting.
    let modes = [
        (c"Mode.Mute", Mode::Mute as i64),
        (c"Mode.Uniform", Mode::Uniform as i64),
        (c"Mode.Hybrid", Mode::Hybrid as i64),
        (c"Mode.Scramble", Mode::Scramble as i64),
    ];
    let sources = [
        (c"Source.Both", TriggerSource::Both as i64),
        (c"Source.Audio", TriggerSource::Audio as i64),
        (c"Source.Hook", TriggerSource::Hook as i64),
    ];
    let bases = [
        (c"Mode.Uniform", HybridBase::Uniform as i64),
        (c"Mode.Scramble", HybridBase::Scramble as i64),
    ];
    let longest = LONGEST_DELAY_MS as c_int;
    let single = [
        list(MODE, c"Mode", c"Mode.Help", &modes),
        list(SOURCE, c"Source", c"Source.Help", &sources),
        int(WINDOW, c"Window", c"Window.Help", (30, 100)),
        int(LOOKAHEAD, c"Lookahead", c"Lookahead.Help", (15, longest)),
        float(DECOYS, c"Decoys", c"Decoys.Help", (0.0, 1.0, 0.01), c""),
        list(HYBRID_BASE, c"HybridBase", c"HybridBase.Help", &bases),
        float(CLICK, c"Click", c"Click.Help", (-60.0, -6.0, 0.5), c" dB"),
    ];
    let actions = [(c"Action.Mute", SILENCE), (c"Action.Decoys", INVENTED_KEYS)];
    list(SHIELD_ACTION, c"Action", c"Action.Help", &actions);
    let scopes = [(c"Scope.Typing", WHILE_TYPING), (c"Scope.Whole", WHOLE_TIME)];
    list(SHIELD_SCOPE, c"Scope", c"Scope.Help", &scopes);
    flag(TEST, c"Test", c"Test.Help");
    unsafe {
        let button =
            ffi::obs_properties_add_button2(p, TRY.as_ptr(), text(c"Try"), try_shield, window.cast());
        explain(button, c"Try.Help");
        for property in single.into_iter().chain([preset, advanced]) {
            ffi::obs_property_set_modified_callback(property, changed);
        }
    }
    // OBS calls `changed` for each of them before it shows the window: that hides what is not to be seen.
    p
}

fn explain(property: *mut Property, help: &CStr) -> *mut Property {
    unsafe { ffi::obs_property_set_long_description(property, text(help)) };
    property
}

pub(crate) static MODULE: AtomicPtr<ffi::Module> = AtomicPtr::new(null_mut());
static LOOKUP: AtomicPtr<ffi::Lookup> = AtomicPtr::new(null_mut());

/// The text for `key` in the language of OBS, or the key itself. Only for the thread of the windows.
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
    c"Hides from listeners which keys you press, and mutes the microphone while you type a password".as_ptr()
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
    helper::stop();
}

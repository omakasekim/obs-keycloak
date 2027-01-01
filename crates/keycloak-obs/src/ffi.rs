//! The few parts of OBS that this plugin needs, written by hand after the headers of libobs. They have been the
//! same from OBS 30 to 33.

use std::{
    ffi::{c_char, c_int, c_longlong, c_void, CStr},
    mem::transmute,
};

/// A module made for a newer OBS than the one that loads it is turned away: this is the oldest one it works with.
pub const OLDEST_OBS: u32 = 30 << 24;

pub const TYPE_FILTER: c_int = 1;
pub const OUTPUT_AUDIO: u32 = 1 << 1;
pub const MAX_PLANES: usize = 8;
pub const LIST_DROPDOWN: c_int = 2;
pub const FORMAT_INT: c_int = 1;
pub const TEXT_INFO: c_int = 3;
pub const LOG_ERROR: c_int = 100;
pub const LOG_WARNING: c_int = 200;
pub const LOG_INFO: c_int = 300;

macro_rules! opaque {
    ($($name:ident)*) => { $(#[repr(C)] pub struct $name { _nothing: [u8; 0] })* };
}
opaque!(Module Settings Source Properties Property Output Lookup Config);

/// `struct obs_audio_data`: one plane of 32-bit floats per channel.
#[repr(C)]
pub struct AudioData {
    pub data: [*mut f32; MAX_PLANES],
    pub frames: u32,
    pub timestamp: u64,
}

/// `struct obs_audio_info2`.
#[repr(C)]
#[derive(Default)]
pub struct AudioInfo {
    pub rate: u32,
    pub speakers: c_int,
    pub longest_wait_ms: u32,
    pub fixed: bool,
}

/// `struct obs_source_info` up to `version`, which OBS reads in any case, and the field after it. The rest was added
/// to OBS later. OBS is told how long this one is.
#[repr(C)]
pub struct SourceInfo {
    pub id: *const c_char,
    pub kind: c_int,
    pub output_flags: u32,
    pub get_name: Option<unsafe extern "C" fn(*mut c_void) -> *const c_char>,
    pub create: Option<unsafe extern "C" fn(*mut Settings, *mut Source) -> *mut c_void>,
    pub destroy: Option<unsafe extern "C" fn(*mut c_void)>,
    pub get_width: Option<unsafe extern "C" fn(*mut c_void) -> u32>,
    pub get_height: Option<unsafe extern "C" fn(*mut c_void) -> u32>,
    pub get_defaults: Option<unsafe extern "C" fn(*mut Settings)>,
    pub get_properties: Option<unsafe extern "C" fn(*mut c_void) -> *mut Properties>,
    pub update: Option<unsafe extern "C" fn(*mut c_void, *mut Settings)>,
    pub activate: Option<unsafe extern "C" fn(*mut c_void)>,
    pub deactivate: Option<unsafe extern "C" fn(*mut c_void)>,
    pub show: Option<unsafe extern "C" fn(*mut c_void)>,
    pub hide: Option<unsafe extern "C" fn(*mut c_void)>,
    pub video_tick: Option<unsafe extern "C" fn(*mut c_void, f32)>,
    pub video_render: Option<unsafe extern "C" fn(*mut c_void, *mut c_void)>,
    pub filter_video: Option<unsafe extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void>,
    pub filter_audio: Option<unsafe extern "C" fn(*mut c_void, *mut AudioData) -> *mut AudioData>,
    /// From `enum_active_sources` to `audio_mix`.
    pub unused: [*const c_void; 18],
    pub icon_type: c_int,
    pub media: [*const c_void; 9],
    pub version: u32,
    pub unversioned_id: *const c_char,
}

#[cfg_attr(windows, link(name = "obs", kind = "raw-dylib"))]
unsafe extern "C" {
    pub fn obs_register_source_s(info: *const SourceInfo, size: usize);
    pub fn obs_get_audio() -> *mut Output;
    pub fn audio_output_get_sample_rate(audio: *const Output) -> u32;
    pub fn audio_output_get_channels(audio: *const Output) -> usize;
    pub fn blog(level: c_int, format: *const c_char, ...);
    pub fn obs_get_module_binary_path(module: *mut Module) -> *const c_char;

    pub fn obs_module_load_locale(
        module: *mut Module,
        default: *const c_char,
        locale: *const c_char,
    ) -> *mut Lookup;
    pub fn text_lookup_getstr(lookup: *mut Lookup, key: *const c_char, out: *mut *const c_char) -> bool;
    pub fn text_lookup_destroy(lookup: *mut Lookup);
    pub fn config_get_bool(config: *mut Config, section: *const c_char, name: *const c_char) -> bool;

    pub fn obs_data_get_int(settings: *mut Settings, name: *const c_char) -> c_longlong;
    pub fn obs_data_get_double(settings: *mut Settings, name: *const c_char) -> f64;
    pub fn obs_data_get_bool(settings: *mut Settings, name: *const c_char) -> bool;
    pub fn obs_data_set_default_int(settings: *mut Settings, name: *const c_char, value: c_longlong);
    pub fn obs_data_set_default_double(settings: *mut Settings, name: *const c_char, value: f64);
    pub fn obs_data_set_default_bool(settings: *mut Settings, name: *const c_char, value: bool);
    pub fn obs_data_set_int(settings: *mut Settings, name: *const c_char, value: c_longlong);
    pub fn obs_data_set_double(settings: *mut Settings, name: *const c_char, value: f64);
    pub fn obs_data_has_user_value(settings: *mut Settings, name: *const c_char) -> bool;

    pub fn obs_properties_create() -> *mut Properties;
    pub fn obs_properties_set_param(
        p: *mut Properties,
        param: *mut c_void,
        destroy: Option<unsafe extern "C" fn(*mut c_void)>,
    );
    pub fn obs_properties_get_param(p: *mut Properties) -> *mut c_void;
    pub fn obs_properties_add_bool(
        p: *mut Properties,
        name: *const c_char,
        text: *const c_char,
    ) -> *mut Property;
    pub fn obs_properties_add_int_slider(
        p: *mut Properties,
        name: *const c_char,
        text: *const c_char,
        min: c_int,
        max: c_int,
        step: c_int,
    ) -> *mut Property;
    pub fn obs_properties_add_float_slider(
        p: *mut Properties,
        name: *const c_char,
        text: *const c_char,
        min: f64,
        max: f64,
        step: f64,
    ) -> *mut Property;
    pub fn obs_properties_add_text(
        p: *mut Properties,
        name: *const c_char,
        text: *const c_char,
        kind: c_int,
    ) -> *mut Property;
    pub fn obs_properties_add_list(
        p: *mut Properties,
        name: *const c_char,
        text: *const c_char,
        kind: c_int,
        format: c_int,
    ) -> *mut Property;
    pub fn obs_property_list_add_int(p: *mut Property, name: *const c_char, value: c_longlong) -> usize;
    pub fn obs_property_int_set_suffix(p: *mut Property, suffix: *const c_char);
    pub fn obs_property_float_set_suffix(p: *mut Property, suffix: *const c_char);
    pub fn obs_property_set_long_description(p: *mut Property, text: *const c_char);
    pub fn obs_properties_add_button2(
        p: *mut Properties,
        name: *const c_char,
        text: *const c_char,
        clicked: Clicked,
        told: *mut c_void,
    ) -> *mut Property;
    pub fn obs_properties_get(p: *mut Properties, name: *const c_char) -> *mut Property;
    pub fn obs_property_visible(p: *mut Property) -> bool;
    pub fn obs_property_set_visible(p: *mut Property, visible: bool);
    pub fn obs_property_set_modified_callback(p: *mut Property, modified: Modified);
}

/// Called when the user has changed a setting. True if the window with the settings is to be drawn anew.
pub type Modified = unsafe extern "C" fn(*mut Properties, *mut Property, *mut Settings) -> bool;
/// Called when the user has clicked a button, with what the button was given to tell.
pub type Clicked = unsafe extern "C" fn(*mut Properties, *mut Property, *mut c_void) -> bool;

/// `obs_get_audio_info2`, which came with OBS 31.1.
pub fn get_audio_info() -> Option<unsafe extern "C" fn(*mut AudioInfo) -> bool> {
    unsafe { transmute(find(c"obs.dll", c"obs_get_audio_info2")) }
}

/// Whether the program OBS Studio is set to "Low Latency Audio Buffering Mode", which is in its settings under
/// "Audio". None where libobs runs without that program, or before it has read its settings.
///
/// OBS 31 keeps them in `obs_frontend_get_user_config`. OBS 30 has no such function and keeps them in
/// `obs_frontend_get_global_config`, which OBS 31 still has, for other things.
pub fn low_latency_setting() -> Option<bool> {
    type Get = unsafe extern "C" fn() -> *mut Config;
    let api = c"obs-frontend-api.dll";
    let newer: Option<Get> = unsafe { transmute(find(api, c"obs_frontend_get_user_config")) };
    let older: Option<Get> = unsafe { transmute(find(api, c"obs_frontend_get_global_config")) };
    let settings = unsafe { newer.or(older)?() };
    if settings.is_null() {
        return None;
    }
    let (part, name) = (c"Audio", c"LowLatencyAudioBuffering");
    Some(unsafe { config_get_bool(settings, part.as_ptr(), name.as_ptr()) })
}

/// A function of OBS that not every version has. Null if this one does not. `library` is where Windows looks for it;
/// the other systems look in everything that is loaded.
#[cfg(unix)]
fn find(_library: &CStr, name: &CStr) -> *mut c_void {
    unsafe extern "C" {
        fn dlsym(library: *mut c_void, name: *const c_char) -> *mut c_void;
    }
    // `RTLD_DEFAULT`: look everywhere.
    let everywhere = if cfg!(target_os = "macos") {
        usize::MAX - 1
    } else {
        0
    };
    unsafe { dlsym(std::ptr::without_provenance_mut(everywhere), name.as_ptr()) }
}

#[cfg(windows)]
fn find(library: &CStr, name: &CStr) -> *mut c_void {
    let library = unsafe { GetModuleHandleA(library.as_ptr()) };
    if library.is_null() {
        return library;
    }
    unsafe { GetProcAddress(library, name.as_ptr()) }
}

#[cfg(windows)]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetModuleHandleA(name: *const c_char) -> *mut c_void;
    fn GetProcAddress(module: *mut c_void, name: *const c_char) -> *mut c_void;
}

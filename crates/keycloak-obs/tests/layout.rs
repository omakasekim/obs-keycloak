//! The structures, numbers and functions shared with OBS are what the headers of libobs say.
//!
//! This plugin has its own description of the few parts of OBS it uses (`src/ffi.rs`), written by hand. Here that
//! description is held against the real thing: with `KEYCLOAK_OBS_HEADERS` naming the folder that has `obs-module.h`
//! (`/usr/include/obs` where `libobs-dev` is installed, or `libobs` in the sources of OBS Studio), the C compiler
//! says how it lays the structures out and what the numbers are, and refuses if a function takes or gives something
//! else than written here. Without it, the layout is compared with what the headers of OBS 30.0.0 and 33.0.3 gave.
//! `CC` names another compiler than `cc`, and `CFLAGS` gives it more to do, such as where else headers are.
#![cfg(target_pointer_width = "64")]

#[allow(dead_code)]
#[path = "../src/ffi.rs"]
mod ffi;

use ffi::{AudioData, AudioInfo, SourceInfo};
use std::{
    env,
    ffi::c_int,
    mem::{offset_of, size_of},
    path::PathBuf,
    process::Command,
};

/// What `src/ffi.rs` says, in the order in which `PROBE` prints what the headers say.
fn written() -> Vec<usize> {
    let source = [
        offset_of!(SourceInfo, id),
        offset_of!(SourceInfo, kind),
        offset_of!(SourceInfo, output_flags),
        offset_of!(SourceInfo, get_name),
        offset_of!(SourceInfo, create),
        offset_of!(SourceInfo, destroy),
        offset_of!(SourceInfo, get_width),
        offset_of!(SourceInfo, get_height),
        offset_of!(SourceInfo, get_defaults),
        offset_of!(SourceInfo, get_properties),
        offset_of!(SourceInfo, update),
        offset_of!(SourceInfo, activate),
        offset_of!(SourceInfo, deactivate),
        offset_of!(SourceInfo, show),
        offset_of!(SourceInfo, hide),
        offset_of!(SourceInfo, video_tick),
        offset_of!(SourceInfo, video_render),
        offset_of!(SourceInfo, filter_video),
        offset_of!(SourceInfo, filter_audio),
        offset_of!(SourceInfo, unused),
        offset_of!(SourceInfo, icon_type),
        offset_of!(SourceInfo, media),
        offset_of!(SourceInfo, version),
        offset_of!(SourceInfo, unversioned_id),
        size_of::<SourceInfo>(),
    ];
    let audio = [
        offset_of!(AudioData, data),
        offset_of!(AudioData, frames),
        offset_of!(AudioData, timestamp),
        size_of::<AudioData>(),
    ];
    let info = [
        offset_of!(AudioInfo, rate),
        offset_of!(AudioInfo, speakers),
        offset_of!(AudioInfo, longest_wait_ms),
        offset_of!(AudioInfo, fixed),
        size_of::<AudioInfo>(),
    ];
    let numbers: [i64; 10] = [
        ffi::TYPE_FILTER.into(),
        ffi::OUTPUT_AUDIO.into(),
        ffi::MAX_PLANES as i64,
        ffi::LIST_DROPDOWN.into(),
        ffi::FORMAT_INT.into(),
        ffi::TEXT_INFO.into(),
        ffi::LOG_ERROR.into(),
        ffi::LOG_WARNING.into(),
        ffi::LOG_INFO.into(),
        size_of::<c_int>() as i64,
    ];
    let numbers = numbers.map(|number| number as usize);
    [&source[..], &audio[..], &info[..], &numbers[..]].concat()
}

/// What the headers of OBS 30.0.0 and of OBS 33.0.3 gave, which is the same.
const KNOWN: [usize; 44] = [
    0, 8, 12, 16, 24, 32, 40, 48, 56, 64, 72, 80, 88, 96, 104, 112, 120, 128, 136, 144, 288, 296, 368, 376,
    384, //
    0, 64, 72, 80, //
    0, 4, 8, 12, 16, //
    1, 2, 8, 2, 1, 3, 100, 200, 300, 4,
];

/// Prints what the headers say, in the order of `written`.
const PROBE: &str = r#"
#include <stddef.h>
#include <stdio.h>
#include <obs-module.h>

#define AT(field) printf("%zu\n", offsetof(struct obs_source_info, field))

int main(void)
{
	AT(id); AT(type); AT(output_flags); AT(get_name); AT(create); AT(destroy); AT(get_width); AT(get_height);
	AT(get_defaults); AT(get_properties); AT(update); AT(activate); AT(deactivate); AT(show); AT(hide);
	AT(video_tick); AT(video_render); AT(filter_video); AT(filter_audio);
	/* The first of those that this plugin leaves empty, up to icon_type. */
	AT(enum_active_sources); AT(icon_type);
	/* The first of those for media, up to version. */
	AT(media_play_pause); AT(version); AT(unversioned_id);
	/* The plugin tells OBS that its structure ends here. */
	printf("%zu\n", offsetof(struct obs_source_info, unversioned_id) + sizeof(const char *));

	printf("%zu\n", offsetof(struct obs_audio_data, data));
	printf("%zu\n", offsetof(struct obs_audio_data, frames));
	printf("%zu\n", offsetof(struct obs_audio_data, timestamp));
	printf("%zu\n", sizeof(struct obs_audio_data));

	printf("%zu\n", offsetof(struct obs_audio_info2, samples_per_sec));
	printf("%zu\n", offsetof(struct obs_audio_info2, speakers));
	printf("%zu\n", offsetof(struct obs_audio_info2, max_buffering_ms));
	printf("%zu\n", offsetof(struct obs_audio_info2, fixed_buffering));
	printf("%zu\n", sizeof(struct obs_audio_info2));

	printf("%d\n", (int)OBS_SOURCE_TYPE_FILTER);
	printf("%d\n", (int)OBS_SOURCE_AUDIO);
	printf("%d\n", (int)MAX_AV_PLANES);
	printf("%d\n", (int)OBS_COMBO_TYPE_LIST);
	printf("%d\n", (int)OBS_COMBO_FORMAT_INT);
	printf("%d\n", (int)OBS_TEXT_INFO);
	printf("%d\n", (int)LOG_ERROR);
	printf("%d\n", (int)LOG_WARNING);
	printf("%d\n", (int)LOG_INFO);
	printf("%zu\n", sizeof(enum obs_source_type));
	return 0;
}
"#;

/// Every function of OBS that the plugin calls, as `src/ffi.rs` declares it, in the words of C. The compiler
/// refuses this file if the headers declare one of them otherwise, or not at all.
const FUNCTIONS: &str = r#"
#include <obs-module.h>
#include <util/config-file.h>

/* Between each part of the source structure that the plugin fills in and the next one lies nothing else. */
_Static_assert(sizeof(((struct obs_source_info *)0)->get_name) == sizeof(void *), "a pointer to a function");
_Static_assert(offsetof(struct obs_source_info, icon_type) - offsetof(struct obs_source_info, enum_active_sources) ==
		       18 * sizeof(void *), "18 pointers that the plugin leaves empty");
_Static_assert(offsetof(struct obs_source_info, version) - offsetof(struct obs_source_info, media_play_pause) ==
		       9 * sizeof(void *), "9 pointers for media");
_Static_assert(sizeof(float) == 4 && sizeof(long long) == 8 && sizeof(bool) == 1, "the numbers of Rust");
_Static_assert(sizeof(((struct obs_audio_data *)0)->data[0]) == sizeof(void *), "planes");
_Static_assert(OBS_SOURCE_TYPE_FILTER == 1, "a filter");

void (*const a01)(const struct obs_source_info *, size_t) = obs_register_source_s;
audio_t *(*const a02)(void) = obs_get_audio;
uint32_t (*const a03)(const audio_t *) = audio_output_get_sample_rate;
size_t (*const a04)(const audio_t *) = audio_output_get_channels;
void (*const a05)(int, const char *, ...) = blog;
const char *(*const a06)(obs_module_t *) = obs_get_module_binary_path;
lookup_t *(*const a07)(obs_module_t *, const char *, const char *) = obs_module_load_locale;
bool (*const a08)(lookup_t *, const char *, const char **) = text_lookup_getstr;
void (*const a09)(lookup_t *) = text_lookup_destroy;
bool (*const a37)(config_t *, const char *, const char *) = config_get_bool;
long long (*const a10)(obs_data_t *, const char *) = obs_data_get_int;
double (*const a11)(obs_data_t *, const char *) = obs_data_get_double;
bool (*const a12)(obs_data_t *, const char *) = obs_data_get_bool;
void (*const a13)(obs_data_t *, const char *, long long) = obs_data_set_default_int;
void (*const a14)(obs_data_t *, const char *, double) = obs_data_set_default_double;
void (*const a15)(obs_data_t *, const char *, bool) = obs_data_set_default_bool;
void (*const a16)(obs_data_t *, const char *, long long) = obs_data_set_int;
void (*const a17)(obs_data_t *, const char *, double) = obs_data_set_double;
bool (*const a18)(obs_data_t *, const char *) = obs_data_has_user_value;
obs_properties_t *(*const a19)(void) = obs_properties_create;
void (*const a20)(obs_properties_t *, void *, void (*)(void *)) = obs_properties_set_param;
void *(*const a21)(obs_properties_t *) = obs_properties_get_param;
obs_property_t *(*const a22)(obs_properties_t *, const char *, const char *) = obs_properties_add_bool;
obs_property_t *(*const a23)(obs_properties_t *, const char *, const char *, int, int, int) =
	obs_properties_add_int_slider;
obs_property_t *(*const a24)(obs_properties_t *, const char *, const char *, double, double, double) =
	obs_properties_add_float_slider;
obs_property_t *(*const a25)(obs_properties_t *, const char *, const char *, enum obs_text_type) =
	obs_properties_add_text;
obs_property_t *(*const a26)(obs_properties_t *, const char *, const char *, enum obs_combo_type,
			     enum obs_combo_format) = obs_properties_add_list;
size_t (*const a27)(obs_property_t *, const char *, long long) = obs_property_list_add_int;
void (*const a28)(obs_property_t *, const char *) = obs_property_int_set_suffix;
void (*const a29)(obs_property_t *, const char *) = obs_property_float_set_suffix;
void (*const a30)(obs_property_t *, const char *) = obs_property_set_long_description;
obs_property_t *(*const a31)(obs_properties_t *, const char *, const char *,
			     bool (*)(obs_properties_t *, obs_property_t *, void *), void *) = obs_properties_add_button2;
obs_property_t *(*const a32)(obs_properties_t *, const char *) = obs_properties_get;
bool (*const a33)(obs_property_t *) = obs_property_visible;
void (*const a34)(obs_property_t *, bool) = obs_property_set_visible;
void (*const a35)(obs_property_t *, bool (*)(obs_properties_t *, obs_property_t *, obs_data_t *)) =
	obs_property_set_modified_callback;
/* Looked for when the plugin runs: OBS has it from 31.1 on. */
#if LIBOBS_API_VER >= MAKE_SEMANTIC_VERSION(31, 1, 0)
bool (*const a36)(struct obs_audio_info2 *) = obs_get_audio_info2;
#endif

/* What OBS calls in the plugin, as the plugin declares it. */
void called_by_obs(const struct obs_source_info *info)
{
	const char *(*b01)(void *) = info->get_name;
	void *(*b02)(obs_data_t *, obs_source_t *) = info->create;
	void (*b03)(void *) = info->destroy;
	void (*b04)(obs_data_t *) = info->get_defaults;
	obs_properties_t *(*b05)(void *) = info->get_properties;
	void (*b06)(void *, obs_data_t *) = info->update;
	struct obs_audio_data *(*b07)(void *, struct obs_audio_data *) = info->filter_audio;
}
"#;

/// Runs the C compiler on `source`. With `run`, the program is built and run and what it printed is returned.
fn compile(headers: &str, source: &str, name: &str, run: bool) -> String {
    let folder = PathBuf::from(env!("CARGO_TARGET_TMPDIR"));
    let (file, program) = (folder.join(format!("{name}.c")), folder.join(name));
    std::fs::write(&file, source).unwrap();
    let compiler = env::var("CC").unwrap_or_else(|_| "cc".into());
    let mut command = Command::new(&compiler);
    // Whatever the compiler has to say about the headers of OBS is not an error of this plugin. A function that
    // is declared otherwise than here is.
    command.args(["-std=c11", "-w", "-Werror=incompatible-pointer-types"]);
    command.args(["-Werror=implicit-function-declaration", "-Werror=int-conversion"]);
    command.arg(format!("-I{headers}"));
    command.args(env::var("CFLAGS").unwrap_or_default().split_whitespace());
    if run {
        command.arg("-o").arg(&program).arg(&file);
    } else {
        command.arg("-fsyntax-only").arg(&file);
    }
    let output = command.output().unwrap_or_else(|e| {
        panic!("KEYCLOAK_OBS_HEADERS needs a C compiler, and {compiler} does not start: {e}")
    });
    assert!(
        output.status.success(),
        "{name}.c does not fit the headers in {headers}:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    if !run {
        return String::new();
    }
    let output = Command::new(&program).output().unwrap();
    assert!(output.status.success(), "{name} failed");
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn structures_numbers_and_functions_match_the_headers_of_obs() {
    let written = written();
    assert_eq!(
        written, KNOWN,
        "src/ffi.rs against the headers of OBS 30.0.0 and 33.0.3"
    );
    let Some(headers) = env::var("KEYCLOAK_OBS_HEADERS").ok().filter(|h| !h.is_empty()) else {
        eprintln!("NOT CHECKED against headers on this computer: KEYCLOAK_OBS_HEADERS names no folder");
        return;
    };
    assert!(
        PathBuf::from(&headers).join("obs-module.h").is_file(),
        "KEYCLOAK_OBS_HEADERS: no obs-module.h in {headers}"
    );
    let printed = compile(&headers, PROBE, "keycloak-layout", true);
    let header: Vec<usize> = printed.lines().map(|number| number.parse().unwrap()).collect();
    assert_eq!(written, header, "src/ffi.rs against the headers in {headers}");
    compile(&headers, FUNCTIONS, "keycloak-functions", false);
    println!(
        "the headers in {headers} agree: {} places and numbers, every function of OBS that is called, and 7 of the plugin",
        header.len()
    );
}

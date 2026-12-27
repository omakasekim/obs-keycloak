//! The structures shared with OBS are laid out as the C compiler does it with the headers of libobs 33.0.3.
#![cfg(target_pointer_width = "64")]

#[allow(dead_code)]
#[path = "../src/ffi.rs"]
mod ffi;

use ffi::{AudioData, SourceInfo};
use std::mem::{offset_of, size_of};

#[test]
fn structures_match_the_headers_of_obs() {
    let source = [
        offset_of!(SourceInfo, id),
        offset_of!(SourceInfo, kind),
        offset_of!(SourceInfo, output_flags),
        offset_of!(SourceInfo, get_name),
        offset_of!(SourceInfo, create),
        offset_of!(SourceInfo, destroy),
        offset_of!(SourceInfo, get_width),
        offset_of!(SourceInfo, get_defaults),
        offset_of!(SourceInfo, get_properties),
        offset_of!(SourceInfo, update),
        offset_of!(SourceInfo, activate),
        offset_of!(SourceInfo, video_tick),
        offset_of!(SourceInfo, filter_video),
        offset_of!(SourceInfo, filter_audio),
        offset_of!(SourceInfo, unused),
        offset_of!(SourceInfo, icon_type),
        offset_of!(SourceInfo, media),
        offset_of!(SourceInfo, version),
        offset_of!(SourceInfo, unversioned_id),
        size_of::<SourceInfo>(),
    ];
    let header = [
        0, 8, 12, 16, 24, 32, 40, 56, 64, 72, 80, 112, 128, 136, 144, 288, 296, 368, 376, 384,
    ];
    assert_eq!(source, header);
    let audio = [
        offset_of!(AudioData, frames),
        offset_of!(AudioData, timestamp),
        size_of::<AudioData>(),
    ];
    assert_eq!(audio, [64, 72, 80]);
}

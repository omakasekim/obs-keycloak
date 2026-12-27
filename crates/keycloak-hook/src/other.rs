//! OBS runs on more systems than this program: there the ear of the filter works alone.

const MISSING: &str =
    "this program is made for Windows and macOS; on other systems let the filter use the ear only";

pub fn check() -> Result<String, String> {
    Err(MISSING.into())
}

pub fn run(_: crate::Sender) -> Result<(), String> {
    Err(MISSING.into())
}

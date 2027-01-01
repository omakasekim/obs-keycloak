//! Notices that a key of this computer moved, and when. Never which one.
//!
//! What goes out is a time and "down" or "up", through a [`ShmPulseWriter`](keycloak_ipc::ShmPulseWriter), which can
//! write nothing else. Nothing is stored, logged or sent, and no system is asked for more than it takes to count keys.
//!
//! Every system has a `Watcher` of its own, with the same functions:
//!
//! * `new(out)` begins to watch. It cannot fail: a watcher that sees nothing says so, and the filter goes by ear.
//! * `turn()` does what is due and says how long it can wait for the next call at most.
//! * `sees_keys()` says whether the keys are seen at present. The filter is told the same.
//! * `how()` names the way keys are noticed here, for whoever asks how the helper is.

#[cfg_attr(target_os = "macos", path = "macos.rs")]
#[cfg_attr(windows, path = "windows.rs")]
#[cfg_attr(target_os = "linux", path = "linux.rs")]
#[cfg_attr(
    not(any(windows, target_os = "macos", target_os = "linux")),
    path = "other.rs"
)]
mod os;

pub use os::Watcher;

/// Loads a library of the system when the program runs, so that it also runs where there is none.
#[cfg(target_os = "linux")]
pub use os::Library;

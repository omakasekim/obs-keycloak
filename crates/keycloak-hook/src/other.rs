//! OBS runs on more systems than this program knows: there the ear of the filter works alone.

use keycloak_ipc::ShmPulseWriter;
use std::time::Duration;

pub struct Watcher;

impl Watcher {
    pub fn new(out: ShmPulseWriter) -> Self {
        out.set_keys_seen(false);
        Self
    }

    pub fn turn(&mut self) -> Duration {
        Duration::from_secs(1)
    }

    pub fn sees_keys(&self) -> bool {
        false
    }

    pub fn how(&self) -> &'static str {
        "not on this system: the filter finds them by ear"
    }
}

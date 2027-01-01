//! What the helper (`keycloak-sentinel`) tells the filter in OBS, through a small piece of memory that both can see.
//!
//! Everything in it is an atomic number, so nobody ever waits for anybody. The filter reads it in the audio thread:
//! reading must not lock, allocate or ask the system for anything, and it does not.
//!
//! * [`SharedShieldState`], 64 bytes: whether a password is being typed, and whether the helper is still there.
//! * [`TriggerBus`]: the times at which a key went down or came up. Never which key.
//!
//! If the helper ends, crashes or hangs, its last word grows old, and after half a second the filter goes on as if
//! there had never been a helper: nobody stays silent because a program died.

#[cfg_attr(unix, path = "unix.rs")]
#[cfg_attr(windows, path = "windows.rs")]
mod os;

pub use keycloak_dsp::{ShieldMode, TriggerBus};
pub use os::{audio_clock_ns, current_time_ms};
use std::{
    io,
    sync::atomic::{
        AtomicU32, AtomicU64,
        Ordering::{Acquire, Relaxed, Release},
    },
};

/// "KCLK".
pub const SHM_MAGIC: u32 = 0x4B43_4C4B;
pub const SHM_VERSION: u32 = 1;
/// The helper says ten times a second that it is there. After this long without a word it counts as gone.
pub const HEARTBEAT_TIMEOUT_MS: u64 = 500;
/// A word from further in the future than this comes from a clock that has nothing to do with ours.
pub const CLOCK_SKEW_TOLERANCE_MS: u64 = 5_000;
/// The name of the memory on Linux and macOS: at most 30 bytes, or macOS refuses it.
pub const SHM_NAME_POSIX: &[u8] = b"/obs_keycloak_shm_v1\0";
/// And on Windows, where it belongs to the session of the user who is logged in.
pub const SHM_NAME_WINDOWS: &str = "Local\\obs_keycloak_shm_v1";
/// With this variable, tests use a memory of their own instead of the one of a helper that really runs.
pub const NAME_VARIABLE: &str = "KEYCLOAK_SHM_NAME";

/// The state of the shield for passwords, in one line of the processor's cache.
#[repr(C, align(64))]
pub struct SharedShieldState {
    magic: AtomicU32,
    version: AtomicU32,
    mode: AtomicU32,
    /// Another number for every helper that takes the memory over.
    instance_epoch: AtomicU32,
    last_heartbeat_ms: AtomicU64,
    /// When a key last moved.
    typing_pulse_ms: AtomicU64,
    /// When a filter last said that it listens. A helper that was started by OBS ends when nobody does any more.
    client_pulse_ms: AtomicU64,
    reserved: [u64; 3],
}

impl SharedShieldState {
    pub const fn new_zeroed() -> Self {
        Self {
            magic: AtomicU32::new(0),
            version: AtomicU32::new(0),
            mode: AtomicU32::new(ShieldMode::Normal as u32),
            instance_epoch: AtomicU32::new(0),
            last_heartbeat_ms: AtomicU64::new(0),
            typing_pulse_ms: AtomicU64::new(0),
            client_pulse_ms: AtomicU64::new(0),
            reserved: [0; 3],
        }
    }

    /// Makes the memory valid. The magic number comes last: whoever sees it sees everything else as well.
    pub fn initialize(&self, now_ms: u64, epoch: u32) {
        self.version.store(SHM_VERSION, Relaxed);
        self.mode.store(ShieldMode::Normal as u32, Relaxed);
        self.instance_epoch.store(epoch.max(1), Relaxed);
        self.typing_pulse_ms.store(0, Relaxed);
        self.client_pulse_ms.store(0, Relaxed);
        self.last_heartbeat_ms.store(now_ms, Relaxed);
        self.magic.store(SHM_MAGIC, Release);
    }

    /// Whether this is the memory of a helper, in the layout this program knows.
    pub fn is_valid(&self) -> bool {
        self.magic.load(Acquire) == SHM_MAGIC && self.version.load(Relaxed) == SHM_VERSION
    }

    /// Whether the last word is at most `within_ms` old, and not from a future that cannot be.
    fn fresh(&self, now_ms: u64, within_ms: u64) -> bool {
        let beat = self.last_heartbeat_ms.load(Acquire);
        if beat > now_ms {
            beat - now_ms <= CLOCK_SKEW_TOLERANCE_MS
        } else {
            now_ms - beat <= within_ms
        }
    }

    /// Whether the helper is there: it said so within the last half second.
    pub fn is_alive(&self, now_ms: u64) -> bool {
        self.is_valid() && self.fresh(now_ms, HEARTBEAT_TIMEOUT_MS)
    }

    /// What the shield is to do now. `Normal` unless a helper that is alive says otherwise.
    pub fn read_active_mode(&self, now_ms: u64) -> ShieldMode {
        if self.is_alive(now_ms) {
            ShieldMode::from_raw(self.mode.load(Acquire))
        } else {
            ShieldMode::Normal
        }
    }

    /// Whether a key moved within the last `window_ms`.
    pub fn is_typing_recent(&self, now_ms: u64, window_ms: u64) -> bool {
        let pulse = self.typing_pulse_ms.load(Relaxed);
        self.is_valid() && pulse != 0 && now_ms.abs_diff(pulse) <= window_ms
    }

    /// Whether the helper has said nothing for `stale_threshold_ms`: time to look for another one.
    pub fn is_stale(&self, now_ms: u64, stale_threshold_ms: u64) -> bool {
        !self.is_valid() || !self.fresh(now_ms, stale_threshold_ms)
    }

    /// For the helper, ten times a second: what the shield is to do, and that the helper is there.
    pub fn write_state(&self, mode: ShieldMode, now_ms: u64) {
        self.mode.store(mode as u32, Release);
        self.last_heartbeat_ms.store(now_ms, Release);
    }

    /// For the helper when it ends: nothing is to be covered, and nobody is there any more, from this moment on.
    pub fn write_gone(&self) {
        self.mode.store(ShieldMode::Normal as u32, Release);
        self.last_heartbeat_ms.store(0, Release);
    }

    pub fn write_typing_pulse(&self, now_ms: u64) {
        self.typing_pulse_ms.store(now_ms.max(1), Relaxed);
    }

    /// For a filter: somebody listens.
    pub fn write_client_pulse(&self, now_ms: u64) {
        self.client_pulse_ms.store(now_ms.max(1), Relaxed);
    }

    /// Whether a filter listened within the last `window_ms`.
    pub fn is_client_recent(&self, now_ms: u64, window_ms: u64) -> bool {
        let pulse = self.client_pulse_ms.load(Relaxed);
        pulse != 0 && now_ms.abs_diff(pulse) <= window_ms
    }

    pub fn epoch(&self) -> u32 {
        self.instance_epoch.load(Relaxed)
    }

    /// What was written last, whether the helper is alive or not.
    pub fn raw_mode(&self) -> ShieldMode {
        ShieldMode::from_raw(self.mode.load(Relaxed))
    }

    /// How long ago the helper last said that it is there.
    pub fn heartbeat_age_ms(&self, now_ms: u64) -> u64 {
        now_ms.saturating_sub(self.last_heartbeat_ms.load(Relaxed))
    }
}

/// All of the shared memory.
#[repr(C, align(64))]
pub struct Segment {
    pub shield: SharedShieldState,
    pub keys: TriggerBus,
}

impl Segment {
    pub const fn new() -> Self {
        Self {
            shield: SharedShieldState::new_zeroed(),
            keys: TriggerBus::new(),
        }
    }

    /// Whether the helper is alive and sees the keys of this computer. If it does not, they are found by ear.
    pub fn sees_keys(&self, now_ms: u64) -> bool {
        self.shield.is_alive(now_ms) && self.keys.alive()
    }
}

impl Default for Segment {
    fn default() -> Self {
        Self::new()
    }
}

/// The name under which the memory is known to the system, without what each system puts in front of it. Whatever
/// else belongs to one helper, such as the lock that keeps a second one from running, is best named after it.
pub fn segment_name() -> String {
    let default = &SHM_NAME_POSIX[1..SHM_NAME_POSIX.len() - 1];
    // With the number of the user behind it, a longer one would be too long for macOS.
    let fits = |name: &String| {
        (1..=19).contains(&name.len()) && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
    };
    std::env::var(NAME_VARIABLE)
        .ok()
        .filter(fits)
        .unwrap_or_else(|| String::from_utf8_lossy(default).into_owned())
}

/// OBS from Flatpak runs in a box of its own, and the helper outside of it, where it can see the whole desktop. What
/// the box is allowed says the file `/.flatpak-info` in it, whose text this reads.
pub struct FlatpakBox<'a>(pub &'a str);

impl<'a> FlatpakBox<'a> {
    /// What stands behind `key=` in the part of the file that is called `[section]`.
    fn value(&self, section: &str, key: &str) -> Option<&'a str> {
        let mut inside = false;
        self.0.lines().map(str::trim).find_map(|line| {
            if let Some(name) = line.strip_prefix('[') {
                inside = name.strip_suffix(']') == Some(section);
                return None;
            }
            let (name, value) = line.split_once('=')?;
            (inside && name.trim_end() == key).then_some(value.trim_start())
        })
    }

    /// Whether programs in the box see the memory that programs outside of it share. Not unless the box was told:
    /// `flatpak override --user --device=shm NAME`.
    pub fn shares_memory(&self) -> bool {
        self.value("Context", "devices")
            .is_some_and(|devices| devices.split(';').any(|device| device == "shm"))
    }

    /// The name under which Flatpak knows the program, such as `com.obsproject.Studio`.
    pub fn name(&self) -> Option<&'a str> {
        let safe = |name: &&str| {
            !name.is_empty()
                && name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        };
        self.value("Application", "name").filter(safe)
    }
}

/// The helper's end: it makes the memory and says what the shield is to do.
pub struct ShmWriter {
    map: os::Mapping,
    name: String,
    remove: bool,
}

impl ShmWriter {
    /// Makes the memory, or takes over what a helper before this one left behind. There must be only one at a time:
    /// if another helper said within the last half second that it is there, this fails with `AlreadyExists`.
    pub fn create() -> io::Result<Self> {
        let name = segment_name();
        let (map, new) = os::create(&name)?;
        let segment = map.segment();
        let before = if new || !segment.shield.is_valid() {
            0
        } else if segment.shield.is_alive(current_time_ms()) {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "another helper writes to this memory",
            ));
        } else {
            segment.shield.epoch()
        };
        segment.keys.set_alive(false);
        segment
            .shield
            .initialize(current_time_ms(), before.wrapping_add(1));
        Ok(Self {
            map,
            name,
            remove: false,
        })
    }

    /// Whether the memory goes away with this writer. Otherwise the next helper takes it over.
    pub fn remove_on_drop(&mut self, remove: bool) {
        self.remove = remove;
    }

    pub fn segment(&self) -> &Segment {
        self.map.segment()
    }

    /// What the shield is to do, and that the helper is there: to be called ten times a second.
    pub fn write_state(&self, mode: ShieldMode) {
        self.segment().shield.write_state(mode, current_time_ms());
    }
}

impl Drop for ShmWriter {
    fn drop(&mut self) {
        // Whoever still reads must not go on covering for a helper that is gone.
        self.segment().keys.set_alive(false);
        self.segment().shield.write_gone();
        if self.remove {
            os::remove(&self.name);
        }
    }
}

/// For the part of the helper that knows that keys move and nothing else. It can say so, and that is all: what the
/// shield does and whose memory this is stay as they are.
pub struct ShmPulseWriter {
    map: os::Mapping,
}

impl ShmPulseWriter {
    /// None while no helper has made the memory.
    pub fn try_open() -> Option<Self> {
        let map = os::open(&segment_name())?;
        map.segment().shield.is_valid().then_some(Self { map })
    }

    /// A key went down or came up at `time_ns` on [`audio_clock_ns`]. For one thread only.
    pub fn write_key(&self, time_ns: u64, pressed: bool) {
        let segment = self.map.segment();
        segment.keys.push(time_ns, pressed);
        segment.shield.write_typing_pulse(current_time_ms());
    }

    /// Some key moved just now, without saying when exactly.
    pub fn write_typing_pulse(&self) {
        self.map.segment().shield.write_typing_pulse(current_time_ms());
    }

    /// Whether the keys of this computer are seen at present. While they are not, the filter finds them by ear.
    pub fn set_keys_seen(&self, seen: bool) {
        self.map.segment().keys.set_alive(seen);
    }

    /// Whether the helper that made this memory has been gone for `threshold_ms`.
    pub fn is_stale(&self, threshold_ms: u64) -> bool {
        self.map
            .segment()
            .shield
            .is_stale(current_time_ms(), threshold_ms)
    }
}

/// The filter's end.
pub struct ShmReader {
    map: os::Mapping,
}

impl ShmReader {
    /// None while no helper has made the memory. Asks the system, so not for the audio thread: everything else is.
    pub fn try_open() -> Option<Self> {
        let map = os::open(&segment_name())?;
        map.segment().shield.is_valid().then_some(Self { map })
    }

    pub fn segment(&self) -> &Segment {
        self.map.segment()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        mem::{align_of, offset_of, size_of},
        sync::{Mutex, MutexGuard},
    };

    #[test]
    fn the_state_is_one_line_of_the_cache_and_laid_out_as_written() {
        assert_eq!(size_of::<SharedShieldState>(), 64);
        assert_eq!(align_of::<SharedShieldState>(), 64);
        let places = [
            offset_of!(SharedShieldState, magic),
            offset_of!(SharedShieldState, version),
            offset_of!(SharedShieldState, mode),
            offset_of!(SharedShieldState, instance_epoch),
            offset_of!(SharedShieldState, last_heartbeat_ms),
            offset_of!(SharedShieldState, typing_pulse_ms),
            offset_of!(SharedShieldState, client_pulse_ms),
            offset_of!(SharedShieldState, reserved),
        ];
        assert_eq!(places, [0, 4, 8, 12, 16, 24, 32, 40]);
        assert_eq!(offset_of!(Segment, keys), 64);
        assert_eq!(size_of::<Segment>(), 640);
        assert_eq!(align_of::<Segment>(), 64);
        assert_eq!(SHM_MAGIC.to_be_bytes(), *b"KCLK");
        assert!(SHM_NAME_POSIX.len() <= 31 && SHM_NAME_POSIX.ends_with(b"\0"));
    }

    #[test]
    fn what_the_helper_writes_is_read_and_a_silent_helper_counts_as_gone() {
        let state = SharedShieldState::new_zeroed();
        assert_eq!(state.read_active_mode(1000), ShieldMode::Normal);
        assert!(state.is_stale(1000, 2000));
        state.initialize(10_000, 0);
        assert!(state.is_valid() && state.is_alive(10_000));
        assert_eq!(
            (state.epoch(), state.read_active_mode(10_000)),
            (1, ShieldMode::Normal)
        );
        for mode in [ShieldMode::HardMute, ShieldMode::DecoyFlood] {
            state.write_state(mode, 10_100);
            assert_eq!(state.read_active_mode(10_100), mode);
            assert_eq!(state.read_active_mode(10_100 + HEARTBEAT_TIMEOUT_MS), mode);
            // Half a second without a word: the microphone is open again.
            assert_eq!(
                state.read_active_mode(10_101 + HEARTBEAT_TIMEOUT_MS),
                ShieldMode::Normal
            );
            assert_eq!(state.raw_mode(), mode);
        }
        assert!(!state.is_stale(10_100 + 2000, 2000));
        assert!(state.is_stale(10_101 + 2000, 2000));
        assert_eq!(state.heartbeat_age_ms(10_350), 250);
    }

    #[test]
    fn a_word_from_the_future_counts_only_if_the_clocks_can_be_that_far_apart() {
        let state = SharedShieldState::new_zeroed();
        state.initialize(50_000, 7);
        state.write_state(ShieldMode::HardMute, 50_000);
        assert_eq!(state.read_active_mode(49_990), ShieldMode::HardMute);
        assert_eq!(
            state.read_active_mode(50_000 - CLOCK_SKEW_TOLERANCE_MS),
            ShieldMode::HardMute
        );
        assert_eq!(
            state.read_active_mode(49_999 - CLOCK_SKEW_TOLERANCE_MS),
            ShieldMode::Normal
        );
        assert!(state.is_stale(49_999 - CLOCK_SKEW_TOLERANCE_MS, 60_000));
    }

    #[test]
    fn pulses_change_nothing_else() {
        let state = SharedShieldState::new_zeroed();
        state.initialize(1000, 41);
        state.write_state(ShieldMode::DecoyFlood, 1000);
        assert!(!state.is_typing_recent(1000, 100) && !state.is_client_recent(1000, 100));
        state.write_typing_pulse(1200);
        state.write_client_pulse(1300);
        assert_eq!(
            (state.epoch(), state.raw_mode(), state.heartbeat_age_ms(1000)),
            (41, ShieldMode::DecoyFlood, 0)
        );
        assert!(state.is_typing_recent(1250, 100) && !state.is_typing_recent(1301, 100));
        assert!(state.is_client_recent(1400, 100) && !state.is_client_recent(1401, 100));
    }

    #[test]
    fn memory_of_something_else_is_not_believed() {
        let state = SharedShieldState::new_zeroed();
        state.initialize(1000, 1);
        state.write_state(ShieldMode::HardMute, 1000);
        state.version.store(SHM_VERSION + 1, Relaxed);
        assert!(!state.is_valid() && state.is_stale(1000, 1000));
        assert_eq!(state.read_active_mode(1000), ShieldMode::Normal);
        state.version.store(SHM_VERSION, Relaxed);
        assert_eq!(state.read_active_mode(1000), ShieldMode::HardMute);
        state.magic.store(0x4B43_4C4A, Relaxed);
        assert_eq!(state.read_active_mode(1000), ShieldMode::Normal);
        assert!(!state.is_typing_recent(1000, 1000));
        // A number that is no mode is no reason to cover anything.
        state.magic.store(SHM_MAGIC, Relaxed);
        state.mode.store(77, Relaxed);
        assert_eq!(state.read_active_mode(1000), ShieldMode::Normal);
    }

    /// One test at a time uses the real memory of the system, under a name of its own.
    fn own_memory(test: &str) -> MutexGuard<'static, ()> {
        static ONE: Mutex<()> = Mutex::new(());
        let guard = ONE.lock().unwrap_or_else(|e| e.into_inner());
        std::env::set_var(
            NAME_VARIABLE,
            format!("kc_{test}_{}", std::process::id() % 100_000),
        );
        guard
    }

    #[test]
    fn writer_pulse_writer_and_reader_meet_in_the_memory_of_the_system() {
        let _guard = own_memory("meet");
        assert!(ShmReader::try_open().is_none() && ShmPulseWriter::try_open().is_none());
        let mut writer = ShmWriter::create().unwrap();
        writer.remove_on_drop(true);
        let (reader, pulse) = (
            ShmReader::try_open().unwrap(),
            ShmPulseWriter::try_open().unwrap(),
        );
        let now = current_time_ms();
        let seen = reader.segment();
        assert_eq!(seen.shield.read_active_mode(now), ShieldMode::Normal);
        assert!(!seen.sees_keys(now) && !pulse.is_stale(2000));

        writer.write_state(ShieldMode::HardMute);
        assert_eq!(
            seen.shield.read_active_mode(current_time_ms()),
            ShieldMode::HardMute
        );
        let mut cursor = seen.keys.end();
        let time = audio_clock_ns();
        pulse.set_keys_seen(true);
        pulse.write_key(time, true);
        pulse.write_key(time + 80_000_000, false);
        assert!(seen.sees_keys(current_time_ms()));
        assert!(seen.shield.is_typing_recent(current_time_ms(), 1000));
        assert_eq!(seen.keys.next(&mut cursor), Some((time, true)));
        assert_eq!(seen.keys.next(&mut cursor), Some((time + 80_000_000, false)));
        assert_eq!(seen.keys.next(&mut cursor), None);
        // The pulses left the shield alone.
        assert_eq!(
            (seen.shield.epoch(), seen.shield.raw_mode()),
            (1, ShieldMode::HardMute)
        );

        // The filter listens, and the helper knows.
        seen.shield.write_client_pulse(current_time_ms());
        assert!(writer.segment().shield.is_client_recent(current_time_ms(), 1000));

        // The helper ends: nothing is covered any more, it counts as gone at once, and the keys as unseen.
        writer.write_state(ShieldMode::DecoyFlood);
        drop(writer);
        assert_eq!(seen.shield.raw_mode(), ShieldMode::Normal);
        assert!(!seen.shield.is_alive(current_time_ms()) && seen.shield.is_valid());
        assert!(!seen.sees_keys(current_time_ms()));
        assert!(ShmReader::try_open().is_none() || cfg!(windows));
    }

    #[test]
    fn a_helper_that_starts_again_takes_the_memory_over_under_another_number() {
        let _guard = own_memory("again");
        let first = ShmWriter::create().unwrap();
        first.write_state(ShieldMode::DecoyFlood);
        let reader = ShmReader::try_open().unwrap();
        reader.segment().keys.push(5, true);
        let epoch = reader.segment().shield.epoch();
        // Two at a time would write into each other's words.
        assert_eq!(
            ShmWriter::create().map(|_| ()).map_err(|e| e.kind()),
            Err(io::ErrorKind::AlreadyExists)
        );
        assert_eq!(reader.segment().shield.epoch(), epoch);
        // It ends without taking the memory away.
        drop(first);
        let mut second = ShmWriter::create().unwrap();
        second.remove_on_drop(true);
        // The reader did nothing, and sees the new helper in the memory it had all along.
        let seen = reader.segment();
        assert_eq!(seen.shield.epoch(), epoch + 1);
        assert_eq!(
            seen.shield.read_active_mode(current_time_ms()),
            ShieldMode::Normal
        );
        assert!(!seen.keys.alive());
        second.write_state(ShieldMode::HardMute);
        assert_eq!(
            seen.shield.read_active_mode(current_time_ms()),
            ShieldMode::HardMute
        );
        // The presses of before are not reported once more.
        assert_eq!(seen.keys.end(), 1);
    }

    #[test]
    fn the_clocks_go_on_and_never_back() {
        let (ms, ns) = (current_time_ms(), audio_clock_ns());
        std::thread::sleep(std::time::Duration::from_millis(30));
        let (later_ms, later_ns) = (current_time_ms(), audio_clock_ns());
        assert!((25..2000).contains(&(later_ms - ms)), "{}", later_ms - ms);
        assert!((25_000_000..2_000_000_000).contains(&(later_ns - ns)));
    }

    #[test]
    fn a_box_of_flatpak_says_whether_it_sees_the_memory_outside() {
        // As Flatpak 1.14 writes it for OBS Studio, shortened.
        let closed =
            "[Application]\nname=com.obsproject.Studio\nruntime=runtime/org.kde.Platform/x86_64/6.8\n\n\
            [Instance]\ninstance-id=1234\nsession-bus-proxy=true\n\n\
            [Context]\nshared=network;ipc;\nsockets=x11;wayland;pulseaudio;fallback-x11;\ndevices=all;\n\
            filesystems=host;xdg-run/pipewire-0;\n\n[Session Bus Policy]\norg.freedesktop.Flatpak=talk\n";
        let open = closed.replace("devices=all;", "devices=all;shm;");
        assert!(!FlatpakBox(closed).shares_memory());
        assert!(FlatpakBox(&open).shares_memory());
        assert!(FlatpakBox("[Context]\ndevices=shm;\n").shares_memory());
        assert_eq!(FlatpakBox(closed).name(), Some("com.obsproject.Studio"));
        // Only in the part where Flatpak writes it, and only as a whole word.
        assert!(!FlatpakBox("[Instance]\ndevices=shm;\n[Context]\nshared=ipc;\n").shares_memory());
        assert!(!FlatpakBox("[Context]\ndevices=dri;shmem;\n").shares_memory());
        assert!(!FlatpakBox("").shares_memory());
        assert_eq!(FlatpakBox("").name(), None);
        // A name goes into a command that the user is asked to run.
        assert_eq!(FlatpakBox("[Application]\nname=a; rm -rf ~\n").name(), None);
    }

    #[test]
    fn a_name_that_the_system_might_refuse_is_not_taken() {
        let _guard = own_memory("name");
        for wrong in ["", "a/b", "../x", "with space", &"x".repeat(20)] {
            std::env::set_var(NAME_VARIABLE, wrong);
            assert_eq!(segment_name(), "obs_keycloak_shm_v1", "{wrong}");
        }
        std::env::set_var(NAME_VARIABLE, "kc_test_1");
        assert_eq!(segment_name(), "kc_test_1");
    }
}

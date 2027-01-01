//! The connection to keycloak-sentinel, the helper that says when a password is typed and when a key moves.
//!
//! The helper writes into a small piece of memory that the system shares between the two programs. The thread that
//! brings the sound only ever reads memory that is already there. Looking for that memory, starting the helper and
//! letting go of what a helper left behind is the work of a thread of its own, four times a second.
//!
//! If the helper ends, crashes or hangs, its last word grows old, and within half a second the sound goes on without
//! it: the keys are found by ear, and nothing stays silent.

use crate::{ffi, log, MODULE};
use keycloak_ipc::{current_time_ms, FlatpakBox, Segment, ShmReader, TriggerBus};
use std::{
    ffi::CStr,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    ptr::null_mut,
    sync::{
        atomic::{
            AtomicBool, AtomicPtr, AtomicU32, AtomicU64,
            Ordering::{Acquire, Relaxed, SeqCst},
        },
        Mutex, OnceLock, PoisonError,
    },
    thread::{self, JoinHandle},
    time::Duration,
};

/// So often is looked whether the helper is there, and said that a filter listens.
const TURN: Duration = Duration::from_millis(250);
/// A helper that does not come up is started again after this long, and then after twice as long each time.
const AGAIN_MS: (u64, u64) = (5_000, 60_000);
/// With this variable another helper is started than the one beside the plugin, or none at all if it is empty.
const PROGRAM: &str = "KEYCLOAK_SENTINEL";

/// Read while there is no helper: nobody reports a key.
static NOBODY: TriggerBus = TriggerBus::new();
static READER: AtomicPtr<ShmReader> = AtomicPtr::new(null_mut());
/// How many threads read what `READER` pointed to when they looked.
static READING: AtomicU64 = AtomicU64::new(0);
static FILTERS: AtomicU32 = AtomicU32::new(0);
static STOP: AtomicBool = AtomicBool::new(false);
static THREAD: Mutex<Option<JoinHandle<()>>> = Mutex::new(None);

/// The memory of the helper, for as long as this lives. Made for the thread that brings the sound: taking it and
/// giving it back are two additions, and nobody waits.
pub struct Reading(*const ShmReader);

impl Reading {
    pub fn begin() -> Self {
        // In this order. Whoever takes a memory away waits until nobody reads who could still have seen it.
        READING.fetch_add(1, SeqCst);
        Self(READER.load(SeqCst))
    }

    /// None while no helper has been found.
    pub fn segment(&self) -> Option<&Segment> {
        // It stays where it is until this is dropped, see `work`.
        unsafe { self.0.as_ref() }.map(ShmReader::segment)
    }

    /// Where keys are reported. Without a helper, a place where nobody ever reports one.
    pub fn keys(&self) -> &TriggerBus {
        self.segment().map_or(&NOBODY, |segment| &segment.keys)
    }

    /// Another number for another memory, and 0 for none.
    pub fn memory(&self) -> usize {
        self.0 as usize
    }
}

impl Drop for Reading {
    fn drop(&mut self) {
        READING.fetch_sub(1, SeqCst);
    }
}

/// What the helper does at this moment, for the window with the settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// It sees the keys and watches for passwords.
    Full,
    /// It is there, but the system hides the keys from it at present.
    Hidden,
    /// It is not there.
    Missing,
    /// It could not be heard if it were there: OBS runs in a box of Flatpak that does not let its memory in.
    Shut,
}

pub fn state() -> State {
    let reading = Reading::begin();
    match reading.segment() {
        Some(segment) if segment.shield.is_alive(current_time_ms()) => {
            if segment.keys.alive() {
                State::Full
            } else {
                State::Hidden
            }
        }
        _ if shut().is_some() => State::Shut,
        _ => State::Missing,
    }
}

/// OBS from Flatpak lives in a box of its own. The helper has to see the whole desktop, so it runs outside, and OBS
/// only sees the memory it shares if the box was told to let it in. If it was not: what has to be run once so that
/// it is. The box stays what it is for as long as OBS runs.
fn shut() -> Option<&'static str> {
    static SHUT: OnceLock<Option<String>> = OnceLock::new();
    let find = || {
        if !cfg!(target_os = "linux") {
            return None;
        }
        let info = std::fs::read_to_string("/.flatpak-info").ok()?;
        let this = FlatpakBox(&info);
        let name = this.name().unwrap_or("com.obsproject.Studio");
        (!this.shares_memory()).then(|| format!("flatpak override --user --device=shm {name}"))
    };
    SHUT.get_or_init(find).as_deref()
}

/// With the first filter, the thread begins that looks after the helper.
pub fn filter_made() {
    FILTERS.fetch_add(1, Relaxed);
    let mut thread = THREAD.lock().unwrap_or_else(PoisonError::into_inner);
    if thread.is_none() {
        STOP.store(false, Relaxed);
        match thread::Builder::new().name("keycloak".into()).spawn(work) {
            Ok(handle) => *thread = Some(handle),
            Err(e) => log(
                ffi::LOG_ERROR,
                &format!("no thread to look after the helper: {e}"),
            ),
        }
    }
}

pub fn filter_gone() {
    FILTERS.fetch_sub(1, Relaxed);
}

/// When OBS puts the plugin away.
pub fn stop() {
    STOP.store(true, Relaxed);
    let thread = THREAD.lock().unwrap_or_else(PoisonError::into_inner).take();
    if thread.is_some_and(|thread| thread.join().is_err()) {
        log(
            ffi::LOG_ERROR,
            "the thread that looks after the helper had failed",
        );
    }
}

/// The helper lies beside the plugin.
fn program() -> Option<PathBuf> {
    if let Some(other) = std::env::var_os(PROGRAM) {
        return Some(PathBuf::from(other)).filter(|other| !other.as_os_str().is_empty());
    }
    let plugin = unsafe { ffi::obs_get_module_binary_path(MODULE.load(Acquire)) };
    if plugin.is_null() {
        return None;
    }
    let plugin = PathBuf::from(unsafe { CStr::from_ptr(plugin) }.to_string_lossy().into_owned());
    let name = if cfg!(windows) {
        "keycloak-sentinel.exe"
    } else {
        "keycloak-sentinel"
    };
    Some(plugin.with_file_name(name)).filter(|helper| helper.is_file())
}

fn command(helper: &Path) -> Command {
    // Out of the box of Flatpak, see `shut`. The folders of the user are the same inside and outside.
    let mut command = if cfg!(target_os = "linux") && Path::new("/.flatpak-info").exists() {
        let mut outside = Command::new("flatpak-spawn");
        outside.arg("--host").arg(helper);
        outside
    } else {
        Command::new(helper)
    };
    command
        .arg("--with-obs")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // What is typed into the terminal that OBS was started from is not meant for the helper.
        command.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // No window, not even for a moment: CREATE_NO_WINDOW.
        command.creation_flags(0x0800_0000);
    }
    command
}

/// The helper as this plugin started it. It ends by itself, ten seconds after the last filter is gone.
#[derive(Default)]
struct Started {
    child: Option<Child>,
    next_ms: u64,
    wait_ms: u64,
    told: bool,
}

impl Started {
    fn start(&mut self, now: u64) {
        if now < self.next_ms {
            return;
        }
        self.wait_ms = (self.wait_ms * 2).clamp(AGAIN_MS.0, AGAIN_MS.1);
        self.next_ms = now + self.wait_ms;
        self.look();
        if self.child.is_some() {
            // It runs, and says nothing yet.
            return;
        }
        let problem = match (shut(), program()) {
            // A helper that nobody can hear is not worth starting.
            (Some(open), _) => format!(
                "OBS from Flatpak does not see the memory of the helper. Run this once, and start OBS again: {open}"
            ),
            (None, Some(helper)) => match command(&helper).spawn() {
                Ok(child) => {
                    self.child = Some(child);
                    return log(ffi::LOG_INFO, "started the helper (keycloak-sentinel)");
                }
                Err(e) => format!("the helper does not start: {e}"),
            },
            (None, None) => "the helper (keycloak-sentinel) is not beside the plugin".into(),
        };
        if !self.told {
            self.told = true;
            let more = "keys are found by ear, and passwords are not noticed";
            log(ffi::LOG_WARNING, &format!("{problem}: {more}"));
        }
    }

    /// Whether it has ended: the system keeps what is left of a program until its parent has looked.
    fn look(&mut self) {
        if let Some(child) = &mut self.child {
            if !matches!(child.try_wait(), Ok(None)) {
                self.child = None;
            }
        }
    }
}

fn free(old: &mut Vec<*mut ShmReader>) {
    for reader in old.drain(..) {
        // Made by `Box::into_raw` below, and nobody has it any more.
        drop(unsafe { Box::from_raw(reader) });
    }
}

fn work() {
    // What `READER` pointed to before, until no thread can still be reading it.
    let mut old: Vec<*mut ShmReader> = Vec::new();
    let mut started = Started::default();
    let mut connected = false;
    while !STOP.load(Relaxed) {
        let now = current_time_ms();
        let listening = FILTERS.load(Relaxed) > 0;
        // Only this thread changes `READER` and frees what it pointed to.
        let current = unsafe { READER.load(SeqCst).as_ref() };
        let mut alive = current.is_some_and(|reader| reader.segment().shield.is_alive(now));
        if listening && !alive {
            // Its memory may be another one than before: a helper that starts again makes a new one.
            match ShmReader::try_open().filter(|reader| reader.segment().shield.is_alive(now)) {
                Some(reader) => {
                    let before = READER.swap(Box::into_raw(Box::new(reader)), SeqCst);
                    if !before.is_null() {
                        old.push(before);
                    }
                    alive = true;
                }
                None => started.start(now),
            }
        }
        if alive {
            (started.wait_ms, started.next_ms) = (0, 0);
        }
        if alive != connected {
            connected = alive;
            log(
                ffi::LOG_INFO,
                if alive {
                    "the helper is there: it reports keys and password fields"
                } else {
                    "the helper is gone: keys are found by ear"
                },
            );
        }
        if listening && alive {
            // The helper that OBS started ends when nobody says this any more.
            if let Some(reader) = unsafe { READER.load(SeqCst).as_ref() } {
                reader.segment().shield.write_client_pulse(now);
            }
        }
        // Nobody reads at this moment, and whoever begins now sees the new memory.
        if !old.is_empty() && READING.load(SeqCst) == 0 {
            free(&mut old);
        }
        started.look();
        thread::sleep(TURN);
    }
    let last = READER.swap(null_mut(), SeqCst);
    if !last.is_null() {
        old.push(last);
    }
    // The filters are gone by now, and with them whoever read.
    for _ in 0..1000 {
        if READING.load(SeqCst) == 0 {
            return free(&mut old);
        }
        thread::sleep(Duration::from_millis(1));
    }
}

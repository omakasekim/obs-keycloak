//! Linux and macOS: only one at a time, stopped by a signal, and asleep in between.

use crate::focus::Focus;
use keycloak_hook::Watcher;
use keycloak_ipc::{segment_name, SHM_NAME_POSIX};
use std::{
    fs::{DirBuilder, File, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    os::{
        fd::{AsRawFd, RawFd},
        unix::fs::{DirBuilderExt, OpenOptionsExt},
    },
    path::PathBuf,
    sync::atomic::{AtomicI32, Ordering::Relaxed},
    time::{Duration, Instant},
};

/// Where the number of the process that runs is written down, for `--stop`.
fn pid_file() -> PathBuf {
    let name = segment_name();
    let usual = name.as_bytes() == &SHM_NAME_POSIX[1..SHM_NAME_POSIX.len() - 1];
    let home = std::env::var_os("HOME").filter(|home| !home.is_empty());
    let run = std::env::var_os("XDG_RUNTIME_DIR").filter(|run| !run.is_empty());
    let folder = if !usual {
        // A helper that is only being tried out leaves nothing where the real one lives.
        None
    } else if cfg!(target_os = "macos") {
        home.map(|home| PathBuf::from(home).join("Library/Application Support/obs-keycloak"))
    } else {
        run.map(|run| PathBuf::from(run).join("obs-keycloak"))
    };
    let user = unsafe { libc::geteuid() };
    let folder = folder.unwrap_or_else(|| std::env::temp_dir().join(format!("obs-keycloak-{user}")));
    folder.join(if usual {
        "sentinel.pid".into()
    } else {
        format!("sentinel-{name}.pid")
    })
}

/// The file, which nobody else may read, and never what a link in its place points to.
fn open(create: bool) -> io::Result<File> {
    let path = pid_file();
    if create {
        if let Some(folder) = path.parent() {
            DirBuilder::new().recursive(true).mode(0o700).create(folder)?;
        }
    }
    OpenOptions::new()
        .read(true)
        .write(true)
        .create(create)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(path)
}

/// True if nobody else holds the file. Then this program does, until the file is closed.
fn lock(file: &File) -> bool {
    unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) == 0 }
}

/// Held by the one that runs. The system lets go of the file when the program ends, however it ends.
pub struct Single {
    _held: File,
}

impl Single {
    /// None if another one runs already.
    pub fn take() -> Result<Option<Self>, String> {
        let wrong = |e: io::Error| format!("{}: {e}", pid_file().display());
        let mut file = open(true).map_err(wrong)?;
        if !lock(&file) {
            return Ok(None);
        }
        file.set_len(0).map_err(wrong)?;
        write!(file, "{}", std::process::id()).map_err(wrong)?;
        Ok(Some(Self { _held: file }))
    }
}

impl Drop for Single {
    fn drop(&mut self) {
        // While the file is still held: whoever comes next makes one of its own.
        let _ = std::fs::remove_file(pid_file());
    }
}

/// Ends the one that runs. False if none did.
pub fn stop_running() -> Result<bool, String> {
    let Ok(mut file) = open(false) else {
        return Ok(false);
    };
    if lock(&file) {
        // Nobody holds it: what is written there is the number of a process that is gone, or of another one by now.
        let _ = std::fs::remove_file(pid_file());
        return Ok(false);
    }
    let start = Instant::now();
    let mut asked = false;
    while start.elapsed() < Duration::from_secs(5) {
        if !asked {
            // A moment after it took the file, the process has written its number.
            let mut text = String::new();
            let read = file
                .seek(SeekFrom::Start(0))
                .and_then(|_| file.read_to_string(&mut text));
            if let (Ok(_), Ok(pid)) = (read, text.trim().parse::<libc::pid_t>()) {
                if pid > 1 {
                    unsafe { libc::kill(pid, libc::SIGTERM) };
                    asked = true;
                }
            }
        }
        std::thread::sleep(Duration::from_millis(20));
        if lock(&file) {
            return Ok(true);
        }
    }
    Err("the keycloak-sentinel that runs does not end".into())
}

/// Where a signal leaves a byte, so that the sleeper wakes at once.
static WAKE: AtomicI32 = AtomicI32::new(-1);

extern "C" fn on_signal(_: libc::c_int) {
    let wake = WAKE.load(Relaxed);
    if wake >= 0 {
        // Only what a signal may do: one byte into a pipe that never blocks.
        unsafe { libc::write(wake, c"x".as_ptr().cast(), 1) };
    }
}

/// Knows when the program is to end: after SIGTERM, SIGINT or SIGHUP.
pub struct Stop {
    read: RawFd,
    write: RawFd,
}

impl Stop {
    pub fn new() -> Result<Self, String> {
        let wrong = |what: &str| format!("{what}: {}", io::Error::last_os_error());
        let mut ends = [-1; 2];
        if unsafe { libc::pipe(ends.as_mut_ptr()) } != 0 {
            return Err(wrong("no pipe"));
        }
        let stop = Self {
            read: ends[0],
            write: ends[1],
        };
        for end in ends {
            unsafe {
                let flags = libc::fcntl(end, libc::F_GETFL);
                libc::fcntl(end, libc::F_SETFL, flags | libc::O_NONBLOCK);
                libc::fcntl(end, libc::F_SETFD, libc::FD_CLOEXEC);
            }
        }
        WAKE.store(stop.write, Relaxed);
        for signal in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
            let mut action: libc::sigaction = unsafe { std::mem::zeroed() };
            action.sa_sigaction = on_signal as extern "C" fn(libc::c_int) as libc::sighandler_t;
            action.sa_flags = libc::SA_RESTART;
            let set = unsafe {
                libc::sigemptyset(&mut action.sa_mask);
                libc::sigaction(signal, &action, std::ptr::null_mut())
            };
            if set != 0 {
                return Err(wrong("no way to be stopped"));
            }
        }
        Ok(stop)
    }
}

impl Drop for Stop {
    fn drop(&mut self) {
        WAKE.store(-1, Relaxed);
        unsafe {
            libc::close(self.read);
            libc::close(self.write);
        }
    }
}

/// Sleeps for `most` at most, and less if a key moves that the watcher is told of, or if another field gets the
/// keyboard and the desktop says so. True if the program is to end.
pub fn wait(stop: &Stop, most: Duration, watcher: &Watcher, focus: &Focus) -> bool {
    #[cfg(target_os = "linux")]
    let (keys, field) = (watcher.wake(), focus.wake());
    #[cfg(not(target_os = "linux"))]
    let (keys, field) = {
        let _ = (watcher, focus);
        (None::<RawFd>, None::<RawFd>)
    };
    // Nothing happens to a file that has no number.
    let wait_for = |fd: Option<RawFd>| libc::pollfd {
        fd: fd.unwrap_or(-1),
        events: libc::POLLIN,
        revents: 0,
    };
    let mut waiting = [wait_for(Some(stop.read)), wait_for(keys), wait_for(field)];
    // Whole milliseconds, and rather one more than none at all.
    let ms = most.as_micros().div_ceil(1000).clamp(1, 60_000) as libc::c_int;
    unsafe { libc::poll(waiting.as_mut_ptr(), waiting.len() as libc::nfds_t, ms) };
    if let (Some(field), true) = (field, waiting[2].revents != 0) {
        // What was left there has done its work. The pipe never blocks.
        let mut bytes = [0u8; 64];
        unsafe { libc::read(field, bytes.as_mut_ptr().cast(), bytes.len()) };
    }
    waiting[0].revents != 0
}

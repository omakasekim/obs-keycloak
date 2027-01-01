//! The real program, started, asked, stopped and killed, and what the filter sees of it in the shared memory.
//!
//! Every test has a memory of its own, so a helper that really runs on this computer is neither disturbed nor listened
//! to. With `KEYCLOAK_PRESS_KEYS=1` a key is pressed for real, for whoever sits at this computer; where that is not
//! wanted, the tests that need it say so.

#[path = "support/press.rs"]
mod press;

use keycloak_ipc::{audio_clock_ns, current_time_ms, ShieldMode, ShmReader, NAME_VARIABLE};
use std::{
    env,
    process::{Child, Command, Output, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering::Relaxed},
        Arc, Mutex, MutexGuard,
    },
    thread,
    time::{Duration, Instant},
};

const HELPER: &str = env!("CARGO_BIN_EXE_keycloak-sentinel");
const VERSION: &str = env!("CARGO_PKG_VERSION");

/// One test at a time: the name of its memory is in the environment, which all of them share.
fn alone(test: &str) -> MutexGuard<'static, ()> {
    static ONE: Mutex<()> = Mutex::new(());
    let guard = ONE.lock().unwrap_or_else(|e| e.into_inner());
    env::set_var(
        NAME_VARIABLE,
        format!("kc_{test}_{}", std::process::id() % 100_000),
    );
    guard
}

/// The helper, asked to do one thing: what it said, and whether it was content.
fn ask(args: &[&str]) -> (String, bool) {
    let Output {
        status,
        stdout,
        stderr,
    } = Command::new(HELPER).args(args).output().unwrap();
    let said = format!(
        "{}{}",
        String::from_utf8_lossy(&stdout),
        String::from_utf8_lossy(&stderr)
    );
    (said, status.success())
}

/// A helper that runs until it is stopped, and is killed if a test gives up before that.
struct Running(Option<Child>);

impl Running {
    fn start(args: &[&str]) -> Self {
        let child = Command::new(HELPER)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        Self(Some(child))
    }

    fn child(&mut self) -> &mut Child {
        self.0.as_mut().unwrap()
    }

    fn id(&mut self) -> u32 {
        self.child().id()
    }

    /// As when it crashes: nothing is said, and nothing put away.
    fn kill(&mut self) {
        self.child().kill().unwrap();
        self.child().wait().unwrap();
    }

    /// Whether it has ended by itself, and was content.
    fn ended(&mut self) -> Option<bool> {
        self.child().try_wait().unwrap().map(|status| status.success())
    }

    /// Waits for it to end, which it was told to. What it said, and whether it was content.
    fn said(mut self) -> (String, bool) {
        let output = self.0.take().unwrap().wait_with_output().unwrap();
        (
            String::from_utf8_lossy(&output.stdout).into_owned(),
            output.status.success(),
        )
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        if let Some(child) = &mut self.0 {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// Waits until `there` says yes, for ten seconds at most.
fn wait_for(what: &str, mut there: impl FnMut() -> bool) {
    let start = Instant::now();
    while !there() {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "waited in vain for {what}"
        );
        thread::sleep(Duration::from_millis(5));
    }
}

/// The memory of the helper that was started just now, once it says that it is there.
fn memory() -> ShmReader {
    let mut found = None;
    wait_for("the helper to say that it is there", || {
        found = ShmReader::try_open().filter(|reader| reader.segment().shield.is_alive(current_time_ms()));
        found.is_some()
    });
    found.unwrap()
}

fn stop() {
    let (said, content) = ask(&["--stop"]);
    assert!(content && said.contains("has ended"), "{said}");
}

/// What the helper may say with `--verbose`: that it runs and how, when the shield goes on and off, and that it
/// ends. Never a key, and never the name of a window.
fn says_nothing_else(said: &str) {
    for line in said.lines() {
        let known = [
            "keycloak-sentinel ",
            "  keys: ",
            "  passwords: ",
            "shield off",
            "shield on, silence (hard-mute)",
            "shield on, invented keystrokes (decoy-flood)",
        ];
        assert!(
            known.iter().any(|known| line.starts_with(known)),
            "the helper said: {line}"
        );
    }
}

#[test]
fn it_says_what_it_is_and_what_it_can_be_asked() {
    let _alone = alone("cli");
    assert_eq!(
        ask(&["--version"]),
        (format!("keycloak-sentinel {VERSION}\n"), true)
    );
    assert_eq!(ask(&["-V"]), ask(&["--version"]));
    let (help, content) = ask(&["--help"]);
    assert!(
        content && help.contains("--action") && help.contains("--stop") && help.contains("Never which key")
    );
    for wrong in [&["--nonsense"][..], &["--action", "loud"], &["--action"]] {
        let (said, content) = ask(wrong);
        assert!(
            !content && said.starts_with("keycloak-sentinel: "),
            "{wrong:?}: {said}"
        );
    }
    // Nothing runs under the name of this test.
    let (status, runs) = ask(&["--status"]);
    assert!(!runs && status.contains("state: not running"), "{status}");
    assert_eq!(
        ask(&["--stop"]),
        ("keycloak-sentinel was not running\n".into(), true)
    );
}

#[test]
fn one_runs_at_a_time_and_is_found_and_stopped() {
    let _alone = alone("run");
    let helper = Running::start(&["--verbose"]);
    let memory = memory();
    let shield = &memory.segment().shield;
    assert_eq!(
        (shield.epoch(), shield.read_active_mode(current_time_ms())),
        (1, ShieldMode::Normal)
    );
    let (status, runs) = ask(&["--status"]);
    println!("{status}");
    assert!(runs && status.contains("state: running (number 1)"), "{status}");
    assert!(status.contains("shield for passwords: off") && status.contains("filter in OBS: none listens"));

    // A second one sees the first, says so if asked, and is content.
    assert_eq!(
        ask(&["--verbose"]),
        ("keycloak-sentinel runs already: one is enough\n".into(), true)
    );
    assert_eq!(ask(&[]), (String::new(), true));
    // The first one went on all the while: it says ten times a second that it is there.
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(1500) {
        let age = shield.heartbeat_age_ms(current_time_ms());
        assert!(age <= 300, "no word for {age} ms");
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(shield.epoch(), 1);

    // A filter says that it listens, and the helper knows.
    shield.write_client_pulse(current_time_ms());
    let (status, _) = ask(&["--status"]);
    assert!(status.contains("filter in OBS: listens"), "{status}");

    stop();
    // At once, and not half a second later: it said that it goes.
    assert!(!shield.is_alive(current_time_ms()));
    let (said, content) = helper.said();
    assert!(content, "{said}");
    println!("{said}");
    says_nothing_else(&said);
    assert!(said.starts_with(&format!("keycloak-sentinel {VERSION} runs.\n  keys: ")));
    assert!(said.contains("\n  passwords: ") && said.ends_with("keycloak-sentinel ends\n"));
    // Its memory is gone with it, once nobody looks at it any more.
    drop(memory);
    assert!(ShmReader::try_open().is_none());
    assert_eq!(
        ask(&["--stop"]),
        ("keycloak-sentinel was not running\n".into(), true)
    );
    #[cfg(unix)]
    {
        let folder = env::temp_dir().join(format!("obs-keycloak-{}", unsafe { libc::geteuid() }));
        let file = folder.join(format!("sentinel-{}.pid", keycloak_ipc::segment_name()));
        assert!(!file.exists(), "{} was left behind", file.display());
    }
}

#[test]
fn a_helper_that_is_killed_counts_as_gone_within_half_a_second() {
    let _alone = alone("kill");
    let mut helper = Running::start(&[]);
    let memory = memory();
    let shield = &memory.segment().shield;
    // Not at the moment it has said that it is there: at any moment.
    thread::sleep(Duration::from_millis(250 + u64::from(std::process::id() % 100)));
    helper.kill();
    let killed = Instant::now();
    assert!(shield.is_alive(current_time_ms()), "its last word was fresh");
    wait_for("the filter to give the helper up", || {
        !shield.is_alive(current_time_ms())
    });
    let gone = killed.elapsed().as_millis();
    println!("killed: the filter goes on without the helper after {gone} ms");
    // Its last word was at most 100 ms old when it was killed, and counts for 500 ms. Windows sleeps and counts in steps of
    // 16 ms.
    assert!((350..=600).contains(&gone), "{gone} ms");
    assert_eq!(shield.read_active_mode(current_time_ms()), ShieldMode::Normal);
    let (status, runs) = ask(&["--status"]);
    assert!(!runs && status.contains("state: not running"), "{status}");

    // The next one takes over the memory that was left behind, which the filter still has, under another number.
    let next = Running::start(&[]);
    wait_for("the next helper", || shield.is_alive(current_time_ms()));
    assert_eq!(shield.epoch(), 2);
    stop();
    assert!(next.said().1);
}

#[test]
fn started_by_obs_it_ends_when_no_filter_listens_any_more() {
    let _alone = alone("obs");
    let mut helper = Running::start(&["--with-obs", "--verbose"]);
    let memory = memory();
    let shield = &memory.segment().shield;
    // A filter listens for 12 seconds, which is longer than the helper waits for one.
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(12) {
        shield.write_client_pulse(current_time_ms());
        assert_eq!(helper.ended(), None, "ended while a filter listened");
        thread::sleep(Duration::from_millis(250));
    }
    // Ten seconds after the last word of the filter, the helper ends by itself.
    let last = Instant::now();
    wait_for("the helper to end by itself", || {
        last.elapsed() > Duration::from_secs(9) && helper.ended().is_some()
    });
    let after = last.elapsed().as_secs_f32();
    println!("the helper ended {after:.1} s after the last filter");
    assert!((9.5..12.0).contains(&after), "{after} s");
    assert!(!shield.is_alive(current_time_ms()));
    let (said, content) = helper.said();
    assert!(content && said.ends_with("keycloak-sentinel ends\n"), "{said}");
    drop(memory);
    assert!(ShmReader::try_open().is_none());
}

/// What the system knows of a program that runs: the memory it has in use, in megabytes, and the time it has had
/// on a processor so far, in milliseconds. Also how much of the memory is its own: the rest are libraries of the
/// system, which every program shares and which would be in memory without it.
#[cfg(target_os = "macos")]
fn counts(pid: u32) -> (f64, Option<f64>, f64) {
    unsafe extern "C" {
        fn proc_pid_rusage(pid: i32, flavor: i32, buffer: *mut u64) -> i32;
        fn mach_timebase_info(info: *mut [u32; 2]) -> i32;
    }
    // `struct rusage_info_v2`: 16 bytes of a number for the program, then 64-bit counts. The first two are
    // `ri_user_time` and `ri_system_time`, in ticks of the clock of the system, the seventh is `ri_resident_size`
    // and the eighth `ri_phys_footprint`.
    let (mut info, mut tick) = ([0u64; 32], [1u32; 2]);
    assert_eq!(unsafe { proc_pid_rusage(pid as i32, 2, info.as_mut_ptr()) }, 0);
    unsafe { mach_timebase_info(&mut tick) };
    let ms = (info[2] + info[3]) as f64 * f64::from(tick[0]) / f64::from(tick[1]) * 1e-6;
    (info[8] as f64 / 1048576.0, Some(info[9] as f64 / 1048576.0), ms)
}

#[cfg(all(unix, not(target_os = "macos")))]
fn counts(pid: u32) -> (f64, Option<f64>, f64) {
    let read = |file: &str| std::fs::read_to_string(format!("/proc/{pid}/{file}")).ok();
    let status = read("status").expect("what the system knows of it");
    let kb_of = |name: &str| {
        let line = status.lines().find_map(|line| line.strip_prefix(name));
        line.and_then(|rest| rest.split_whitespace().next()?.parse::<f64>().ok())
    };
    let kb = kb_of("VmRSS:").expect("VmRSS in kB");
    // What is in no file: the rest is the program itself and the libraries, as they lie on the disk.
    let own = kb_of("RssAnon:").map(|kb| kb / 1024.0);
    // To the nanosecond where the system counts that way, else in ticks of a hundredth of a second.
    let exact = read("schedstat").and_then(|all| all.split_whitespace().next()?.parse::<f64>().ok());
    let ms = exact.filter(|ns| *ns > 0.0).map_or_else(
        || {
            let stat = read("stat").expect("what the system counted for it");
            // After the name, which may hold spaces: the 12th and 13th number are the ticks as user and as system.
            let after = stat.rsplit_once(')').expect("a name in brackets").1;
            let ticks: f64 = (after.split_whitespace().skip(11).take(2))
                .map(|ticks| ticks.parse::<f64>().expect("a number of ticks"))
                .sum();
            ticks * 1e3 / unsafe { libc::sysconf(libc::_SC_CLK_TCK) } as f64
        },
        |ns| ns * 1e-6,
    );
    (kb / 1024.0, own, ms)
}

#[cfg(windows)]
fn counts(pid: u32) -> (f64, Option<f64>, f64) {
    use windows_sys::Win32::{
        Foundation::{CloseHandle, FILETIME},
        System::{
            ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS},
            Threading::{GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION},
        },
    };
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    assert!(!handle.is_null(), "the helper is gone");
    let mut memory: PROCESS_MEMORY_COUNTERS = unsafe { std::mem::zeroed() };
    let size = size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
    assert!(unsafe { K32GetProcessMemoryInfo(handle, &mut memory, size) } != 0);
    let none = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    let (mut made, mut ended, mut kernel, mut user) = (none, none, none, none);
    assert!(unsafe { GetProcessTimes(handle, &mut made, &mut ended, &mut kernel, &mut user) } != 0);
    unsafe { CloseHandle(handle) };
    // In steps of 100 ns.
    let ms =
        |time: FILETIME| (u64::from(time.dwHighDateTime) << 32 | u64::from(time.dwLowDateTime)) as f64 * 1e-4;
    // What Windows calls the working set, and of that what no other program shares.
    (
        memory.WorkingSetSize as f64 / 1048576.0,
        Some(memory.PagefileUsage as f64 / 1048576.0),
        ms(kernel) + ms(user),
    )
}

/// A filter that listens, as during a stream: it says so four times a second, for as long as this lives.
struct Listener {
    ended: Arc<AtomicBool>,
    words: Option<thread::JoinHandle<()>>,
}

impl Listener {
    fn new() -> Self {
        let ended = Arc::new(AtomicBool::new(false));
        let words = thread::spawn({
            let (ended, memory) = (ended.clone(), memory());
            move || {
                while !ended.load(Relaxed) {
                    memory.segment().shield.write_client_pulse(current_time_ms());
                    thread::sleep(Duration::from_millis(250));
                }
            }
        });
        // The helper looks more often from the moment it has heard of the filter.
        thread::sleep(Duration::from_millis(300));
        Self {
            ended,
            words: Some(words),
        }
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        self.ended.store(true, Relaxed);
        let _ = self.words.take().map(thread::JoinHandle::join);
    }
}

#[test]
fn it_takes_next_to_nothing_of_the_computer() {
    let _alone = alone("idle");
    // For so long it is watched: `KEYCLOAK_MEASURE_SECONDS` says otherwise, for whoever wants to know more exactly.
    let seconds = env::var("KEYCLOAK_MEASURE_SECONDS")
        .ok()
        .and_then(|s| s.parse().ok());
    // Windows counts what a program takes in steps of 16 ms, so it has to be long enough for one busy moment not to matter.
    let watched = Duration::from_secs(seconds.unwrap_or(15));
    // First with nobody listening, as when OBS is closed, then with a filter that listens, as during a stream. Nobody
    // types, or so this test hopes: it cannot keep anybody from it.
    for listened in [false, true] {
        let mut helper = Running::start(&[]);
        let pid = helper.id();
        let listener = listened.then(Listener::new);
        // What it takes to start does not count.
        thread::sleep(Duration::from_millis(1500));
        let (start, before) = (Instant::now(), counts(pid).2);
        thread::sleep(watched);
        let (resident, own, after) = counts(pid);
        let took = (after - before) / (start.elapsed().as_secs_f64() * 1e3) * 100.0;
        drop(listener);
        stop();
        assert!(helper.said().1);
        let of_its_own = own.map_or(String::new(), |mb| format!(" ({mb:.2} MB of its own)"));
        println!(
            "helper, a filter listens {listened}: {resident:.2} MB in memory{of_its_own}, {took:.3} % of one processor over {} s",
            watched.as_secs()
        );
        // Far from what it takes, and near enough to notice when something goes wrong.
        // What it shares with other programs depends on the system more than on the helper.
        assert!(resident < 40.0 && took < 1.0);
        assert!(own.is_none_or(|mb| mb < 8.0));
    }
}

/// A password field that gets and loses the keyboard when this test says so.
#[cfg(target_os = "macos")]
mod password {
    #[link(name = "Carbon", kind = "framework")]
    unsafe extern "C" {
        fn EnableSecureEventInput() -> i32;
        fn DisableSecureEventInput() -> i32;
        fn IsSecureEventInputEnabled() -> u8;
    }

    /// What `--status` adds while one has the keyboard.
    pub const SAYS: &str = "a password is being typed, says macOS";
    /// The system tells the helper within one look of it.
    pub const ON_MS: u128 = 150;

    /// Where password fields can be. On macOS this test is one itself: it does what such a field does.
    pub struct Desk;

    /// A password field, for as long as it has the keyboard.
    pub struct Field<'a>(#[allow(dead_code)] &'a mut Desk);

    impl Desk {
        /// None if nothing can be checked here. Says why.
        pub fn open() -> Option<Self> {
            if typed() {
                eprintln!("NOT CHECKED: somebody types a password on this computer at this moment.");
                return None;
            }
            Some(Self)
        }

        /// None if that could not be done.
        pub fn focus(&mut self) -> Option<Field<'_>> {
            (unsafe { EnableSecureEventInput() } == 0 && typed()).then_some(Field(self))
        }
    }

    impl Drop for Field<'_> {
        fn drop(&mut self) {
            unsafe { DisableSecureEventInput() };
        }
    }

    /// Whether macOS says that a password is being typed.
    fn typed() -> bool {
        unsafe { IsSecureEventInputEnabled() != 0 }
    }
}

/// A password field that gets and loses the keyboard when this test says so: a real one, in a window of its own.
#[cfg(target_os = "linux")]
mod password {
    use std::{
        io::{BufRead, BufReader, Write},
        process::{Child, ChildStdin, Command, Stdio},
        sync::mpsc::{channel, Receiver},
        thread,
        time::Duration,
    };

    pub const SAYS: &str = "shield for passwords: on";
    /// The program with the field tells the desktop, the desktop tells the helper, and the helper looks 33 times a
    /// second. All of it is over long before the sound of the first key leaves the filter.
    pub const ON_MS: u128 = 250;

    /// A window with a password field and a field for anything else, made by a small program of its own.
    pub struct Desk {
        window: Child,
        to: ChildStdin,
        from: Receiver<String>,
    }

    pub struct Field<'a>(&'a mut Desk);

    impl Desk {
        /// None if nothing can be checked here. Says why.
        pub fn open() -> Option<Self> {
            if std::env::var("KEYCLOAK_PASSWORD_FIELD").as_deref() != Ok("1") {
                eprintln!("SKIPPED: this test opens a window with a password field. KEYCLOAK_PASSWORD_FIELD=1 allows it.");
                return None;
            }
            let mut desk = Self::run("password_field.py");
            desk.hears("ready");
            Some(desk)
        }

        /// A window of GTK 4 that opens with the keyboard in its password field. None if there is no GTK 4 here.
        pub fn open_gtk4() -> Option<Self> {
            if std::env::var("KEYCLOAK_PASSWORD_FIELD").as_deref() != Ok("1") {
                eprintln!("SKIPPED: this test opens a window with a password field. KEYCLOAK_PASSWORD_FIELD=1 allows it.");
                return None;
            }
            let desk = Self::run("login_gtk4.py");
            match desk.from.recv_timeout(Duration::from_secs(30)).as_deref() {
                Ok("login") => Some(desk),
                Ok("missing") => {
                    eprintln!("NOT CHECKED: there is no GTK 4 for Python here.");
                    None
                }
                said => panic!("the window of GTK 4: {said:?}"),
            }
        }

        fn run(program: &str) -> Self {
            let support = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/support");
            let mut window = Command::new("python3")
                .arg(std::path::Path::new(support).join(program))
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .expect("the program with the password field");
            let (to, said) = (window.stdin.take().unwrap(), window.stdout.take().unwrap());
            let (lines, from) = channel();
            thread::spawn(move || {
                for line in BufReader::new(said).lines().map_while(Result::ok) {
                    if lines.send(line).is_err() {
                        break;
                    }
                }
            });
            Self { window, to, from }
        }

        fn hears(&mut self, word: &str) {
            let said = self.from.recv_timeout(Duration::from_secs(30));
            assert_eq!(said.as_deref(), Ok(word), "the window with the password field");
        }

        /// Gives the keyboard to one of the two fields, and comes back when it has it.
        fn give(&mut self, field: &str) {
            writeln!(self.to, "{field}").unwrap();
            self.to.flush().unwrap();
            self.hears(field);
        }

        pub fn focus(&mut self) -> Option<Field<'_>> {
            self.give("password");
            Some(Field(self))
        }

        /// Another window opens, and its password field has the keyboard from the start.
        pub fn log_in(&mut self) {
            self.give("login");
        }

        pub fn logged_in(&mut self) {
            self.give("done");
        }

        /// The program ends without a word to anybody.
        pub fn kill(mut self) {
            self.window.kill().unwrap();
        }
    }

    impl Drop for Field<'_> {
        fn drop(&mut self) {
            self.0.give("plain");
        }
    }

    impl Drop for Desk {
        fn drop(&mut self) {
            let _ = self.window.kill();
            let _ = self.window.wait();
        }
    }
}

/// The system says when a password field has the keyboard, and this test can make it say so: on macOS by doing what
/// such a field does, on Linux and Windows with a real one.
#[cfg(windows)]
mod password {
    use std::{
        ptr::{null, null_mut},
        sync::mpsc::{channel, Receiver, Sender, TryRecvError},
        thread::{self, JoinHandle},
        time::Duration,
    };
    use windows_sys::Win32::{
        Foundation::{HWND, POINT, RECT},
        System::Threading::{AttachThreadInput, GetCurrentThreadId},
        UI::{
            Input::KeyboardAndMouse::{
                keybd_event, mouse_event, GetFocus, SetFocus, KEYEVENTF_KEYUP, MOUSEEVENTF_LEFTDOWN,
                MOUSEEVENTF_LEFTUP, VK_ESCAPE, VK_MENU,
            },
            WindowsAndMessaging::{
                BringWindowToTop, CreateWindowExW, DestroyWindow, DispatchMessageW, GetClassNameW,
                GetCursorPos, GetForegroundWindow, GetWindowRect, GetWindowTextW, GetWindowThreadProcessId,
                MsgWaitForMultipleObjectsEx, PeekMessageW, SetCursorPos, SetForegroundWindow,
                TranslateMessage, ES_AUTOHSCROLL, ES_PASSWORD, MSG, MWMO_INPUTAVAILABLE, PM_REMOVE,
                QS_ALLINPUT, WS_CHILD, WS_EX_CLIENTEDGE, WS_EX_TOPMOST, WS_OVERLAPPEDWINDOW, WS_TABSTOP,
                WS_VISIBLE,
            },
        },
    };

    pub const SAYS: &str = "shield for passwords: on";
    /// Windows tells the helper that another field has the keyboard, and the helper asks that field what it is. All
    /// of it is over long before the sound of the first key leaves the filter.
    pub const ON_MS: u128 = 250;

    /// A window with a password field and a field for anything else. It lives in a thread of its own: a window
    /// belongs to the thread that made it, which has to go on answering what Windows asks about it.
    pub struct Desk {
        /// Which field is to have the keyboard: the one for a password, or the other. Once this is gone, the window
        /// closes.
        to: Option<Sender<bool>>,
        /// Whether the field has got it.
        from: Receiver<bool>,
        thread: Option<JoinHandle<()>>,
    }

    pub struct Field<'a>(&'a mut Desk);

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain([0]).collect()
    }

    /// Does what Windows has asked of the windows of this thread.
    fn answer_windows() {
        let mut message: MSG = unsafe { std::mem::zeroed() };
        while unsafe { PeekMessageW(&mut message, null_mut(), 0, 0, PM_REMOVE) } != 0 {
            unsafe {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    }

    /// Windows gives the keyboard to the window of a program only if the program that has it agrees, or if a key was
    /// pressed just now. So Escape and the Alt key are pressed and let go, which do nothing by themselves. Where that is
    /// not enough, this thread shares its input with the one whose window has the keyboard, and then it may hand it on.
    fn to_front(window: HWND) -> bool {
        unsafe {
            if GetForegroundWindow() != window {
                // While the Start menu is open, no window gets the keyboard.
                keybd_event(VK_ESCAPE as u8, 0, 0, 0);
                keybd_event(VK_ESCAPE as u8, 0, KEYEVENTF_KEYUP, 0);
                keybd_event(VK_MENU as u8, 0, 0, 0);
                SetForegroundWindow(window);
                keybd_event(VK_MENU as u8, 0, KEYEVENTF_KEYUP, 0);
            }
            let other = GetForegroundWindow();
            if !other.is_null() && other != window {
                let (here, there) = (GetCurrentThreadId(), GetWindowThreadProcessId(other, null_mut()));
                if there != 0 && there != here && AttachThreadInput(here, there, 1) != 0 {
                    BringWindowToTop(window);
                    SetForegroundWindow(window);
                    AttachThreadInput(here, there, 0);
                }
            }
            // What a person does in the end: a click on the title of the window, which is above all others.
            if GetForegroundWindow() != window {
                let (mut place, mut mouse) = (std::mem::zeroed::<RECT>(), std::mem::zeroed::<POINT>());
                if GetWindowRect(window, &mut place) != 0 && GetCursorPos(&mut mouse) != 0 {
                    SetCursorPos((place.left + place.right) / 2, place.top + 15);
                    mouse_event(MOUSEEVENTF_LEFTDOWN, 0, 0, 0, 0);
                    mouse_event(MOUSEEVENTF_LEFTUP, 0, 0, 0, 0);
                    thread::sleep(Duration::from_millis(20));
                    answer_windows();
                    SetCursorPos(mouse.x, mouse.y);
                }
            }
        }
        answer_windows();
        unsafe { GetForegroundWindow() == window }
    }

    /// Which window has the keyboard, to tell what went wrong.
    fn in_front() -> String {
        let window = unsafe { GetForegroundWindow() };
        if window.is_null() {
            return "no window has the keyboard".into();
        }
        let (mut title, mut class) = ([0u16; 128], [0u16; 128]);
        let (title_long, class_long) = unsafe {
            (
                GetWindowTextW(window, title.as_mut_ptr(), title.len() as i32),
                GetClassNameW(window, class.as_mut_ptr(), class.len() as i32),
            )
        };
        let text = |name: &[u16], long: i32| String::from_utf16_lossy(&name[..long.max(0) as usize]);
        format!(
            "the window {:?} of the class {:?} has the keyboard",
            text(&title, title_long),
            text(&class, class_long)
        )
    }

    fn show(orders: Receiver<bool>, answers: Sender<bool>) {
        // The kind of window that Windows makes for a dialog: it needs nothing of this program to be one.
        let window = unsafe {
            CreateWindowExW(
                WS_EX_TOPMOST,
                wide("#32770").as_ptr(),
                wide("KeyCloak test").as_ptr(),
                WS_OVERLAPPEDWINDOW | WS_VISIBLE,
                100,
                100,
                480,
                160,
                null_mut(),
                null_mut(),
                null_mut(),
                null(),
            )
        };
        let field = |top: i32, more: u32| unsafe {
            CreateWindowExW(
                WS_EX_CLIENTEDGE,
                wide("EDIT").as_ptr(),
                null(),
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | ES_AUTOHSCROLL as u32 | more,
                10,
                top,
                440,
                24,
                window,
                null_mut(),
                null_mut(),
                null(),
            )
        };
        let (plain, secret) = (field(10, 0), field(50, ES_PASSWORD as u32));
        let mut ready = !window.is_null() && !plain.is_null() && !secret.is_null();
        if ready {
            // The window has the keyboard once Windows has given it: only then can a field have it.
            // Something of Windows itself may have it for some seconds after the start.
            ready = (0..250).any(|_| {
                thread::sleep(Duration::from_millis(20));
                to_front(window)
            });
        }
        if !ready {
            println!("{}", in_front());
        }
        let _ = answers.send(ready);
        loop {
            answer_windows();
            match orders.try_recv() {
                Ok(password) => {
                    let wanted = if password { secret } else { plain };
                    let front = (0..50).any(|_| {
                        to_front(window) || {
                            thread::sleep(Duration::from_millis(20));
                            false
                        }
                    });
                    unsafe { SetFocus(wanted) };
                    answer_windows();
                    let _ = answers.send(front && unsafe { GetFocus() } == wanted);
                }
                Err(TryRecvError::Empty) => unsafe {
                    MsgWaitForMultipleObjectsEx(0, null(), 10, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
                },
                Err(TryRecvError::Disconnected) => break,
            }
        }
        if !window.is_null() {
            unsafe { DestroyWindow(window) };
        }
    }

    impl Desk {
        /// None if nothing can be checked here. Says why.
        pub fn open() -> Option<Self> {
            if std::env::var("KEYCLOAK_PASSWORD_FIELD").as_deref() != Ok("1") {
                eprintln!("SKIPPED: this test opens a window with a password field. KEYCLOAK_PASSWORD_FIELD=1 allows it.");
                return None;
            }
            let ((to, orders), (answers, from)) = (channel(), channel());
            let thread = thread::spawn(move || show(orders, answers));
            let mut desk = Self {
                to: Some(to),
                from,
                thread: Some(thread),
            };
            desk.hears("the window with the password field does not get the keyboard");
            Some(desk)
        }

        fn hears(&mut self, or: &str) {
            assert_eq!(self.from.recv_timeout(Duration::from_secs(30)), Ok(true), "{or}");
        }

        /// Gives the keyboard to one of the two fields, and comes back when it has it.
        fn give(&mut self, password: bool) {
            let to = self
                .to
                .as_ref()
                .expect("the window is open for as long as this lives");
            to.send(password).expect("the thread of the window");
            self.hears("the field does not get the keyboard");
        }

        pub fn focus(&mut self) -> Option<Field<'_>> {
            self.give(true);
            Some(Field(self))
        }
    }

    impl Drop for Field<'_> {
        fn drop(&mut self) {
            self.0.give(false);
        }
    }

    impl Drop for Desk {
        fn drop(&mut self) {
            drop(self.to.take());
            let _ = self.thread.take().map(JoinHandle::join);
        }
    }
}

#[cfg(any(target_os = "macos", target_os = "linux", windows))]
#[test]
fn a_password_field_turns_the_shield_on_and_a_quarter_of_a_second_after_it_off() {
    let _alone = alone("pass");
    let Some(mut desk) = password::Desk::open() else {
        return;
    };
    for (action, mode) in [
        ("hard-mute", ShieldMode::HardMute),
        ("decoy-flood", ShieldMode::DecoyFlood),
    ] {
        let mut helper = Running::start(&["--verbose", "--action", action]);
        let memory = memory();
        let shield = &memory.segment().shield;
        let now = || shield.read_active_mode(current_time_ms());
        // The memory stays the same when the helper is killed and another one takes over, and so does who listens.
        let _listener = Listener::new();
        // Where the desktop has to be asked, the helper has done so by now.
        thread::sleep(Duration::from_millis(500));
        let (status, _) = ask(&["--status"]);
        println!("{status}");
        assert_eq!(now(), ShieldMode::Normal);
        // A busy computer may keep the helper waiting for a moment: one of three times it has to be in time.
        for again in 0..3 {
            let focused = Instant::now();
            let Some(field) = desk.focus() else {
                eprintln!("NOT CHECKED: the system does not let this test act as a password field.");
                return;
            };
            wait_for("the shield", || now() == mode);
            let on = focused.elapsed().as_millis();
            let (status, _) = ask(&["--status"]);
            assert!(status.contains(password::SAYS), "{status}");
            assert!(status.contains("shield for passwords: on"), "{status}");
            thread::sleep(Duration::from_millis(300));
            assert_eq!(now(), mode);

            // The field loses the keyboard: the Return key is still to be heard, so the shield stays for a moment.
            let left = Instant::now();
            drop(field);
            wait_for("the shield to go", || now() == ShieldMode::Normal);
            let off = left.elapsed().as_millis();
            println!("{action}: the shield was on {on} ms after the field got the keyboard, and off {off} ms after it lost it");
            assert!(off >= 245, "{off} ms");
            if on <= password::ON_MS && off <= 500 {
                break;
            }
            assert!(again < 2, "on after {on} ms, off after {off} ms");
        }

        // Killed while a password is typed: the microphone is back within half a second, not silent for ever.
        let field = desk.focus().expect("as before");
        wait_for("the shield", || now() == mode);
        helper.kill();
        let killed = Instant::now();
        wait_for("the microphone", || now() == ShieldMode::Normal);
        let back = killed.elapsed().as_millis();
        println!("{action}: killed while a password was typed, the microphone was back after {back} ms");
        assert!((350..=600).contains(&back), "{back} ms");
        drop(field);

        // What it said while all this happened.
        let mut helper = Running::start(&["--verbose", "--action", action]);
        wait_for("the next helper", || shield.is_alive(current_time_ms()));
        thread::sleep(Duration::from_millis(500));
        {
            let _field = desk.focus().expect("as before");
            wait_for("the shield", || now() == mode);
        }
        wait_for("the shield to go", || now() == ShieldMode::Normal);
        let _ = helper.id();
        stop();
        let (said, content) = helper.said();
        assert!(content, "{said}");
        says_nothing_else(&said);
        let on = if mode == ShieldMode::HardMute {
            "shield on, silence (hard-mute)\nshield off\n"
        } else {
            "shield on, invented keystrokes (decoy-flood)\nshield off\n"
        };
        assert!(said.contains(on), "{said}");
    }
}

/// What programs do besides giving the keyboard from one of their fields to another.
#[cfg(target_os = "linux")]
#[test]
fn a_password_field_is_noticed_however_it_gets_the_keyboard_and_never_outlives_its_program() {
    let _alone = alone("pass");
    let Some(mut desk) = password::Desk::open() else {
        return;
    };
    let mut helper = Running::start(&["--verbose"]);
    let memory = memory();
    let shield = &memory.segment().shield;
    let now = || shield.read_active_mode(current_time_ms());
    let _listener = Listener::new();
    thread::sleep(Duration::from_millis(500));
    assert_eq!(now(), ShieldMode::Normal);

    desk.log_in();
    wait_for("the shield in a window that opens", || {
        now() == ShieldMode::HardMute
    });
    desk.logged_in();
    wait_for("the microphone after that window", || now() == ShieldMode::Normal);

    // The helper comes when the keyboard is there already.
    helper.kill();
    let field = desk.focus().expect("as before");
    let mut helper = Running::start(&["--verbose"]);
    wait_for("the shield of a helper that comes late", || {
        now() == ShieldMode::HardMute
    });
    // It stays for as long as the field has the keyboard, however often the program is asked.
    for _ in 0..30 {
        thread::sleep(Duration::from_millis(50));
        assert_eq!(now(), ShieldMode::HardMute);
    }
    drop(field);
    wait_for("the microphone", || now() == ShieldMode::Normal);

    let field = desk.focus().expect("as before");
    wait_for("the shield", || now() == ShieldMode::HardMute);
    std::mem::forget(field);
    desk.kill();
    let killed = Instant::now();
    wait_for("the microphone after the program has ended", || {
        now() == ShieldMode::Normal
    });
    let back = killed.elapsed().as_millis();
    println!(
        "the program was killed while a password was typed, and the microphone was back after {back} ms"
    );
    assert!(back <= 2000, "{back} ms");
    let _ = helper.id();
    stop();
}

#[cfg(target_os = "linux")]
#[test]
fn a_window_of_gtk_4_that_opens_with_a_password_field_is_noticed() {
    let _alone = alone("pass");
    let mut helper = Running::start(&["--verbose"]);
    let memory = memory();
    let shield = &memory.segment().shield;
    let now = || shield.read_active_mode(current_time_ms());
    let _listener = Listener::new();
    thread::sleep(Duration::from_millis(500));
    assert_eq!(now(), ShieldMode::Normal);
    if let Some(window) = password::Desk::open_gtk4() {
        wait_for("the shield", || now() == ShieldMode::HardMute);
        drop(window);
        wait_for("the microphone", || now() == ShieldMode::Normal);
    }
    let _ = helper.id();
    stop();
}

#[test]
fn a_key_is_reported_once_with_its_time_however_long_it_is_held() {
    let _alone = alone("keys");
    if !press::allowed() {
        eprintln!("SKIPPED: this test presses a key. KEYCLOAK_PRESS_KEYS=1 allows it.");
        return;
    }
    let helper = Running::start(&["--verbose"]);
    let memory = memory();
    let keys = &memory.segment().keys;
    // The helper begins to watch a moment after it has said that it is there.
    thread::sleep(Duration::from_millis(500));
    let (status, _) = ask(&["--status"]);
    println!("{status}");
    if !press::key(false) {
        eprintln!("NOT CHECKED: no key can be pressed here.");
        stop();
        return;
    }
    assert!(keys.alive(), "the helper sees no keys here:\n{status}");
    thread::sleep(Duration::from_millis(300));
    let mut cursor = keys.end();
    let mut moved = Vec::new();
    let mut reports = Vec::new();
    // Down and up, twelve times, and then down for longer than it takes a key to repeat.
    for held_ms in [60; 12].into_iter().chain([900]) {
        for down in [true, false] {
            moved.push((audio_clock_ns(), down));
            assert!(press::key(down));
            thread::sleep(Duration::from_millis(if down { held_ms } else { 150 }));
            reports.extend(std::iter::from_fn(|| keys.next(&mut cursor)));
        }
    }
    println!(
        "{} of {} moves of a key were reported",
        reports.len(),
        moved.len()
    );
    assert!(
        reports.iter().map(|r| r.1).eq(moved.iter().map(|m| m.1)),
        "{reports:?} for {moved:?}"
    );
    // Each report belongs to its own move: while no filter listens, the helper looks ten times a second, and then the
    // word of a short press often comes only after the key is up again.
    let late: Vec<i64> = reports
        .iter()
        .zip(&moved)
        .map(|(report, moved)| (report.0 as i64 - moved.0 as i64) / 1_000_000)
        .collect();
    println!("as having moved {late:?} ms after they did");
    // The time is the time of the key, not the time at which the helper happened to look.
    assert!(late.iter().all(|ms| (-5..=60).contains(ms)), "{late:?}");
    assert!(memory.segment().shield.is_typing_recent(current_time_ms(), 2000));
    stop();
    let (said, content) = helper.said();
    assert!(content, "{said}");
    says_nothing_else(&said);
}

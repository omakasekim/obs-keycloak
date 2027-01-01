//! Linux: programs tell the accessibility service of the desktop (AT-SPI) which of their fields has the keyboard, and
//! what kind of field it is. Of that, this program takes one thing: whether it is a field for a password.
//!
//! The library of that service is looked for when the program runs. Where it is missing, or where there is no such
//! service, nothing is known about passwords, and the shield stays off.

use keycloak_hook::Library;
use std::{
    ffi::{c_char, c_int, c_void},
    os::fd::RawFd,
    ptr::null_mut,
    sync::{
        atomic::{AtomicBool, AtomicI32, AtomicPtr, Ordering::Relaxed},
        mpsc, OnceLock,
    },
    time::Duration,
};

/// `AtspiEvent`, as far as it is read here.
#[repr(C)]
struct Event {
    kind: *const c_char,
    source: *mut c_void,
    /// For "focused": 1 if the field got the keyboard, 0 if it lost it.
    detail1: c_int,
    detail2: c_int,
}

/// `ATSPI_ROLE_PASSWORD_TEXT`.
const PASSWORD_TEXT: c_int = 40;
/// A program that does not answer within this time is not asked any longer what its field is.
const ANSWER_MS: c_int = 800;

type Error = *mut c_void;
type Callback = unsafe extern "C" fn(*mut Event, *mut c_void);

struct Functions {
    role: unsafe extern "C" fn(*mut c_void, *mut Error) -> c_int,
    event_type: unsafe extern "C" fn() -> usize,
    free: unsafe extern "C" fn(usize, *mut c_void),
    clear: unsafe extern "C" fn(*mut Error),
    keep: unsafe extern "C" fn(*mut c_void) -> *mut c_void,
    let_go: unsafe extern "C" fn(*mut c_void),
}

static FUNCTIONS: OnceLock<Functions> = OnceLock::new();
static PASSWORD: AtomicBool = AtomicBool::new(false);
/// The password field that has the keyboard, to know it again when it says that it lost it.
static FIELD: AtomicPtr<c_void> = AtomicPtr::new(null_mut());
/// Where a byte is left when `PASSWORD` changes, so that the program wakes at once: see [`Focus::wake`].
static WAKE: AtomicI32 = AtomicI32::new(-1);

fn set(password: bool) {
    if PASSWORD.swap(password, Relaxed) != password {
        let wake = WAKE.load(Relaxed);
        if wake >= 0 {
            // It never blocks: if the pipe is full, the program is about to wake anyway.
            unsafe { libc::write(wake, c"x".as_ptr().cast(), 1) };
        }
    }
}

/// Called by the library, in the thread of [`listen`], whenever a field of any program gets or loses the keyboard.
unsafe extern "C" fn on_focus(event: *mut Event, _: *mut c_void) {
    let Some(f) = FUNCTIONS.get() else { return };
    if event.is_null() {
        return;
    }
    let (source, got) = unsafe { ((*event).source, (*event).detail1 != 0) };
    if got {
        let mut error = null_mut();
        let password = !source.is_null() && unsafe { (f.role)(source, &mut error) } == PASSWORD_TEXT;
        if !error.is_null() {
            unsafe { (f.clear)(&mut error) };
        }
        let field = if password {
            unsafe { (f.keep)(source) }
        } else {
            null_mut()
        };
        set(password);
        let before = FIELD.swap(field, Relaxed);
        if !before.is_null() {
            unsafe { (f.let_go)(before) };
        }
    } else if !source.is_null() && source == FIELD.load(Relaxed) {
        // Two programs do not say things in the order in which they happened. So only the field itself counts here:
        // another one that loses the keyboard a moment late must not open the microphone.
        set(false);
        unsafe { (f.let_go)(FIELD.swap(null_mut(), Relaxed)) };
    }
    // The event belongs to whoever is called with it.
    unsafe { (f.free)((f.event_type)(), event.cast()) };
}

/// Listens for as long as the program runs. Says once through `ready` how that began.
fn listen(ready: &mpsc::Sender<&'static str>) {
    let missing = "not noticed: the accessibility library of the desktop (libatspi) is not installed";
    let libraries = (
        Library::open(c"libatspi.so.0"),
        Library::open(c"libglib-2.0.so.0"),
        Library::open(c"libgobject-2.0.so.0"),
    );
    let (Some(atspi), Some(glib), Some(gobject)) = libraries else {
        let _ = ready.send(missing);
        return;
    };
    type New = unsafe extern "C" fn(Callback, *mut c_void, *mut c_void) -> *mut c_void;
    type Register = unsafe extern "C" fn(*mut c_void, *const c_char, *mut Error) -> c_int;
    let functions = || unsafe {
        let init: unsafe extern "C" fn() -> c_int = atspi.get(c"atspi_init")?;
        let timeout: unsafe extern "C" fn(c_int, c_int) = atspi.get(c"atspi_set_timeout")?;
        let new: New = atspi.get(c"atspi_event_listener_new")?;
        let register: Register = atspi.get(c"atspi_event_listener_register")?;
        let iterate: unsafe extern "C" fn(*mut c_void, c_int) -> c_int =
            glib.get(c"g_main_context_iteration")?;
        let functions = Functions {
            role: atspi.get(c"atspi_accessible_get_role")?,
            event_type: atspi.get(c"atspi_event_get_type")?,
            free: gobject.get(c"g_boxed_free")?,
            clear: glib.get(c"g_clear_error")?,
            keep: gobject.get(c"g_object_ref")?,
            let_go: gobject.get(c"g_object_unref")?,
        };
        Some((init, timeout, new, register, iterate, functions))
    };
    let Some((init, timeout, new, register, iterate, functions)) = functions() else {
        let _ = ready.send(missing);
        return;
    };
    let functions = FUNCTIONS.get_or_init(|| functions);
    unsafe {
        // 0 if it began now, 1 if it had begun before.
        if !(0..=1).contains(&init()) {
            let _ = ready.send("not noticed: the accessibility service of the desktop does not start");
            return;
        }
        timeout(ANSWER_MS, ANSWER_MS);
        let listener = new(on_focus, null_mut(), null_mut());
        let mut error = null_mut();
        let heard = !listener.is_null()
            && register(listener, c"object:state-changed:focused".as_ptr(), &mut error) != 0;
        if !error.is_null() {
            (functions.clear)(&mut error);
        }
        if !heard {
            let _ = ready.send("not noticed: the accessibility service of the desktop does not answer");
            return;
        }
        let _ = ready.send("the accessibility service of the desktop says when one is typed");
        loop {
            // Waits until a program says something, and calls `on_focus` with it.
            iterate(null_mut(), 1);
        }
    }
}

pub struct Focus {
    how: &'static str,
    /// The end of a pipe that can be read from when something has changed. It stays open for as long as the program
    /// runs, as the thread that writes into the other end does.
    wake: Option<RawFd>,
}

impl Focus {
    pub fn new() -> Self {
        let mut ends = [-1; 2];
        let piped = unsafe { libc::pipe2(ends.as_mut_ptr(), libc::O_NONBLOCK | libc::O_CLOEXEC) } == 0;
        if piped {
            WAKE.store(ends[1], Relaxed);
        }
        let (ready, began) = mpsc::channel();
        let thread = std::thread::Builder::new()
            .name("focus".into())
            .spawn(move || listen(&ready));
        let how = match thread {
            // The service is started when it is first asked for, which can take a moment.
            Ok(_) => began
                .recv_timeout(Duration::from_secs(3))
                .unwrap_or("the accessibility service of the desktop has not answered yet"),
            Err(_) => "not noticed: no thread to listen in",
        };
        Self {
            how,
            wake: piped.then_some(ends[0]),
        }
    }

    /// Whether a password field has the keyboard.
    pub fn password(&mut self) -> bool {
        PASSWORD.load(Relaxed)
    }

    /// Whether the system has to be asked again and again. Not here: the desktop says when something changes, and
    /// then [`Focus::wake`] can be read from. Without that, the program looks as often as it would have to ask.
    pub fn asks(&self) -> bool {
        self.wake.is_none()
    }

    /// When this can be read from, another field has the keyboard: time to look.
    pub fn wake(&self) -> Option<RawFd> {
        self.wake
    }

    pub fn how(&self) -> &'static str {
        self.how
    }
}

pub fn about() -> Option<String> {
    None
}

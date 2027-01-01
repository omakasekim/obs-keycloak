//! Linux: programs tell the accessibility service of the desktop (AT-SPI) which of their fields has the keyboard, and
//! what kind of field it is. Of that, this program takes one thing: whether it is a field for a password.
//!
//! The library of that service is looked for when the program runs. Where it is missing, or where there is no such
//! service, nothing is known about passwords, and the shield stays off.
//!
//! What programs say is not enough. One that ends while its password field has the keyboard says nothing more, and one
//! that is busy does not answer at once. So as long as a password field has the keyboard, or may have it, its program
//! is asked again from time to time.

use keycloak_hook::Library;
use std::{
    cell::{Cell, RefCell},
    ffi::{c_char, c_int, c_uint, c_void, CStr},
    os::fd::RawFd,
    ptr::{null, null_mut},
    sync::{
        atomic::{AtomicBool, AtomicI32, Ordering::Relaxed},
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

/// What is listened for. GTK 2 and 3 only say the second when a window opens, or comes to the front, with the keyboard in
/// one of its fields. Such an event means that the field got the keyboard.
const KINDS: [&CStr; 2] = [c"object:state-changed:focused", c"focus:"];
/// `ATSPI_ROLE_PASSWORD_TEXT`.
const PASSWORD_TEXT: c_int = 40;
/// `ATSPI_STATE_ACTIVE`, of the window in front, and `ATSPI_STATE_FOCUSED`.
const ACTIVE: c_int = 1;
const FOCUSED: c_int = 12;
/// So long a program may take to answer. If it takes longer, it is asked again.
const ANSWER_MS: c_int = 250;
/// So often it is asked whether the password field still has the keyboard.
const ASK_MS: c_uint = 250;
/// After so many questions without an answer a field counts as no password field, or the microphone would stay silent for
/// a program that is long gone. Within a second if it has ended, two if it hangs.
const SILENT: u32 = 4;
/// After so many it is not asked any longer.
const GIVEN_UP: u32 = 40;
/// At the start, no more than so many parts of the window in front are looked at for the one that has the keyboard.
const LOOK_AT: u32 = 2000;

type Object = *mut c_void;
type Error = *mut c_void;
type Callback = unsafe extern "C" fn(*mut Event, *mut c_void);
type Timer = unsafe extern "C" fn(*mut c_void) -> c_int;

struct Functions {
    role: unsafe extern "C" fn(Object, *mut Error) -> c_int,
    states: unsafe extern "C" fn(Object) -> Object,
    contains: unsafe extern "C" fn(Object, c_int) -> c_int,
    forget: unsafe extern "C" fn(Object),
    desktop: unsafe extern "C" fn(c_int) -> Object,
    children: unsafe extern "C" fn(Object, *mut Error) -> c_int,
    child: unsafe extern "C" fn(Object, c_int, *mut Error) -> Object,
    event_type: unsafe extern "C" fn() -> usize,
    free: unsafe extern "C" fn(usize, *mut c_void),
    clear: unsafe extern "C" fn(*mut Error),
    keep: unsafe extern "C" fn(Object) -> Object,
    let_go: unsafe extern "C" fn(Object),
    timer: unsafe extern "C" fn(c_uint, Timer, *mut c_void) -> c_uint,
}

static FUNCTIONS: OnceLock<Functions> = OnceLock::new();
static PASSWORD: AtomicBool = AtomicBool::new(false);
/// Where a byte is left when `PASSWORD` changes, so that the program wakes at once: see [`Focus::wake`].
static WAKE: AtomicI32 = AtomicI32::new(-1);

thread_local! {
    /// The field that has the keyboard, if it is one for a password or has not said yet what it is. Only the thread of
    /// [`listen`] knows of it. It is taken out while its program is asked: other programs may be heard meanwhile.
    static FIELD: RefCell<Option<Field>> = const { RefCell::new(None) };
    /// Whether there is a timer that asks again.
    static ASKING: Cell<bool> = const { Cell::new(false) };
}

fn set(password: bool) {
    if PASSWORD.swap(password, Relaxed) != password {
        let wake = WAKE.load(Relaxed);
        if wake >= 0 {
            // It never blocks: if the pipe is full, the program is about to wake anyway.
            unsafe { libc::write(wake, c"x".as_ptr().cast(), 1) };
        }
    }
}

/// An object of the library, for as long as it is needed.
struct Owned(Object, &'static Functions);

impl Owned {
    /// `object` belongs to the caller, who gives it away.
    fn new(object: Object, f: &'static Functions) -> Option<Self> {
        (!object.is_null()).then_some(Self(object, f))
    }

    /// None if the program does not answer.
    fn role(&self) -> Option<c_int> {
        let mut error = null_mut();
        let role = unsafe { (self.1.role)(self.0, &mut error) };
        if error.is_null() {
            return Some(role);
        }
        unsafe { (self.1.clear)(&mut error) };
        None
    }

    fn is(&self, state: c_int) -> bool {
        let states = Self::new(unsafe { (self.1.states)(self.0) }, self.1);
        states.is_some_and(|s| unsafe { (self.1.contains)(s.0, state) } != 0)
    }

    /// What it consists of. Ends where the program does not answer.
    fn children(&self) -> impl Iterator<Item = Self> + '_ {
        let count = unsafe { (self.1.children)(self.0, null_mut()) };
        (0..count).map_while(|i| Self::new(unsafe { (self.1.child)(self.0, i, null_mut()) }, self.1))
    }

    /// The part of it that has the keyboard. Looks at no more than `left` parts.
    fn focused(self, left: &mut u32) -> Option<Self> {
        let mut parts = vec![self];
        while let Some(part) = parts.pop() {
            *left = left.checked_sub(1)?;
            if part.is(FOCUSED) {
                return Some(part);
            }
            parts.extend(part.children().take(*left as usize));
        }
        None
    }
}

impl Drop for Owned {
    fn drop(&mut self) {
        unsafe { (self.1.let_go)(self.0) };
    }
}

struct Field {
    what: Owned,
    /// It said that it has the keyboard. Only then it counts when it says that it has not: for some programs the one and
    /// the other do not agree.
    had: bool,
    /// So many questions in a row were not answered.
    silent: u32,
}

impl Field {
    /// Asks what it is, and sets `PASSWORD` to the answer. True if there is a reason to ask again.
    fn ask(&mut self) -> bool {
        // What the library remembers is no answer.
        unsafe { (self.what.1.forget)(self.what.0) };
        let Some(role) = self.what.role() else {
            self.silent += 1;
            if self.silent == SILENT {
                set(false);
            }
            return self.silent < GIVEN_UP;
        };
        self.silent = 0;
        let has = role == PASSWORD_TEXT && self.what.is(FOCUSED);
        let password = role == PASSWORD_TEXT && (has || !self.had);
        self.had |= has;
        set(password);
        password
    }
}

/// `field` got the keyboard.
fn got(what: Owned) {
    let f = what.1;
    let field = Field {
        what,
        had: false,
        silent: 0,
    };
    FIELD.replace(Some(field));
    if ask() && !ASKING.replace(true) {
        unsafe { (f.timer)(ASK_MS, ask_again, null_mut()) };
    }
}

/// Asks the field that has the keyboard. True if there is a reason to ask again.
fn ask() -> bool {
    let Some(mut field) = FIELD.take() else {
        return false;
    };
    let again = field.ask();
    FIELD.with_borrow_mut(|now| {
        // Unless another one got the keyboard meanwhile.
        if now.is_none() && again {
            *now = Some(field);
        }
        now.is_some()
    })
}

unsafe extern "C" fn ask_again(_: *mut c_void) -> c_int {
    let again = ask();
    ASKING.set(again);
    c_int::from(again)
}

/// Called by the library, in the thread of [`listen`], whenever a field of any program gets or loses the keyboard.
unsafe extern "C" fn on_focus(event: *mut Event, _: *mut c_void) {
    let Some(f) = FUNCTIONS.get() else { return };
    if event.is_null() {
        return;
    }
    let (kind, source, detail) = unsafe { ((*event).kind, (*event).source, (*event).detail1) };
    let by_name = !kind.is_null() && unsafe { CStr::from_ptr(kind) }.to_bytes().starts_with(b"focus");
    if source.is_null() {
        // Nobody knows what has the keyboard now.
    } else if by_name || detail != 0 {
        if let Some(what) = Owned::new(unsafe { (f.keep)(source) }, f) {
            got(what);
        }
    } else if FIELD.with_borrow(|field| field.as_ref().is_some_and(|f| f.what.0 == source)) {
        // Two programs do not say things in the order in which they happened. So only the field itself counts here:
        // another one that loses the keyboard a moment late must not open the microphone.
        set(false);
        drop(FIELD.take());
    }
    // The event belongs to whoever is called with it.
    unsafe { (f.free)((f.event_type)(), event.cast()) };
}

/// A password field may have got the keyboard before anybody listened.
fn look(f: &'static Functions) {
    let Some(desktop) = Owned::new(unsafe { (f.desktop)(0) }, f) else {
        return;
    };
    let count = unsafe { (f.children)(desktop.0, null_mut()) };
    for program in (0..count).filter_map(|i| Owned::new(unsafe { (f.child)(desktop.0, i, null_mut()) }, f)) {
        // One that does not answer is asked no more.
        if program.role().is_none() {
            continue;
        }
        let Some(window) = program.children().find(|w| w.is(ACTIVE)) else {
            continue;
        };
        let found = window.focused(&mut LOOK_AT.clone());
        if let Some(field) = found.filter(|f| f.role() == Some(PASSWORD_TEXT)) {
            return got(field);
        }
    }
}

/// Whether programs are told that somebody listens. GTK always says where the keyboard is. Qt and others only do so if this
/// is switched on, which it is not on most desktops. None if the desktop does not say.
fn told() -> Option<bool> {
    let (gio, glib, gobject) = (
        Library::open(c"libgio-2.0.so.0")?,
        Library::open(c"libglib-2.0.so.0")?,
        Library::open(c"libgobject-2.0.so.0")?,
    );
    type Bus = unsafe extern "C" fn(c_int, Object, *mut Error) -> Object;
    type Call = unsafe extern "C" fn(
        Object,
        *const c_char,
        *const c_char,
        *const c_char,
        *const c_char,
        Object,
        *const c_void,
        c_int,
        c_int,
        Object,
        *mut Error,
    ) -> Object;
    type Parse = unsafe extern "C" fn(*const c_void, *const c_char, Object, Object, *mut Error) -> Object;
    /// `G_BUS_TYPE_SESSION`.
    const SESSION: c_int = 2;
    unsafe {
        let bus: Bus = gio.get(c"g_bus_get_sync")?;
        let call: Call = gio.get(c"g_dbus_connection_call_sync")?;
        let parse: Parse = glib.get(c"g_variant_parse")?;
        let print: unsafe extern "C" fn(Object, c_int) -> *mut c_char = glib.get(c"g_variant_print")?;
        let unref: unsafe extern "C" fn(Object) = glib.get(c"g_variant_unref")?;
        let free: unsafe extern "C" fn(*mut c_void) = glib.get(c"g_free")?;
        let let_go: unsafe extern "C" fn(Object) = gobject.get(c"g_object_unref")?;
        let desktop = bus(SESSION, null_mut(), null_mut());
        if desktop.is_null() {
            return None;
        }
        let question = c"('org.a11y.Status', 'IsEnabled')";
        let question = parse(null(), question.as_ptr(), null_mut(), null_mut(), null_mut());
        // The question belongs to the call, if there is one.
        let answer = call(
            desktop,
            c"org.a11y.Bus".as_ptr(),
            c"/org/a11y/bus".as_ptr(),
            c"org.freedesktop.DBus.Properties".as_ptr(),
            c"Get".as_ptr(),
            question,
            null(),
            0,
            ANSWER_MS * 4,
            null_mut(),
            null_mut(),
        );
        let_go(desktop);
        if answer.is_null() {
            return None;
        }
        let text = print(answer, 0);
        unref(answer);
        let told = match CStr::from_ptr(text).to_bytes() {
            b"(<true>,)" => Some(true),
            b"(<false>,)" => Some(false),
            _ => None,
        };
        free(text.cast());
        told
    }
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
            states: atspi.get(c"atspi_accessible_get_state_set")?,
            contains: atspi.get(c"atspi_state_set_contains")?,
            forget: atspi.get(c"atspi_accessible_clear_cache")?,
            desktop: atspi.get(c"atspi_get_desktop")?,
            children: atspi.get(c"atspi_accessible_get_child_count")?,
            child: atspi.get(c"atspi_accessible_get_child_at_index")?,
            event_type: atspi.get(c"atspi_event_get_type")?,
            free: gobject.get(c"g_boxed_free")?,
            clear: glib.get(c"g_clear_error")?,
            keep: gobject.get(c"g_object_ref")?,
            let_go: gobject.get(c"g_object_unref")?,
            timer: glib.get(c"g_timeout_add")?,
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
        let hears = |kind: &CStr| {
            let mut error = null_mut();
            let heard = !listener.is_null() && register(listener, kind.as_ptr(), &mut error) != 0;
            if !error.is_null() {
                (functions.clear)(&mut error);
            }
            heard
        };
        if !KINDS.map(hears)[0] {
            let _ = ready.send("not noticed: the accessibility service of the desktop does not answer");
            return;
        }
        let _ = ready.send("the accessibility service of the desktop says when one is typed");
        look(functions);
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
    let problem = match told() {
        Some(true) => return None,
        Some(false) => "passwords: some programs, such as those made with Qt, do not say when one is typed, because \
                  accessibility is switched off on this desktop. To switch it on, run this, and then start those \
                  programs again:\n  gsettings set org.gnome.desktop.interface toolkit-accessibility true",
        None => "passwords: not noticed, because the accessibility service of the desktop (at-spi2-core) does not answer",
    };
    Some(problem.into())
}

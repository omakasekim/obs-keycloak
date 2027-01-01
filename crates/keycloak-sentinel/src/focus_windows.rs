//! Windows: UI Automation says which field has the keyboard, and whether it is one for a password. It is asked in a
//! thread of its own: an answer from another program can take its time, and the keyboard must never wait for it.
//!
//! A window of an administrator's program does not answer a program without those rights. Then nothing is known,
//! and the shield stays off.

use std::{
    ffi::c_void,
    sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering::Relaxed},
    thread::JoinHandle,
};
use windows::{
    core::{implement, Ref, Result},
    Win32::{
        Foundation::{CloseHandle, HANDLE, WAIT_TIMEOUT},
        System::{
            Com::{
                CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
            },
            Threading::{CreateEventW, SetEvent, WaitForSingleObject},
            Variant::VT_BOOL,
        },
        UI::Accessibility::{
            CUIAutomation, IUIAutomation, IUIAutomationElement, IUIAutomationFocusChangedEventHandler,
            IUIAutomationFocusChangedEventHandler_Impl, UIA_HasKeyboardFocusPropertyId,
            UIA_IsPasswordPropertyId, UIA_PROPERTY_ID,
        },
    },
};

/// So often is asked as well, in milliseconds: a program may forget to say that its field lost the keyboard.
const ASK_MS: u32 = 1000;
/// After so many times of asking in vain, a password field counts as gone.
const IN_VAIN: u32 = 5;

static PASSWORD: AtomicBool = AtomicBool::new(false);
/// How often Windows has said that another field got the keyboard.
static CHANGES: AtomicU32 = AtomicU32::new(0);
/// The event that is set when `PASSWORD` changes, so that the program wakes at once: see [`Focus::wake`]. A number,
/// which every thread may read.
static WAKE: AtomicIsize = AtomicIsize::new(0);

fn set(password: bool) {
    if PASSWORD.swap(password, Relaxed) != password {
        let wake = WAKE.load(Relaxed);
        if wake != 0 {
            let _ = unsafe { SetEvent(HANDLE(wake as *mut c_void)) };
        }
    }
}

/// A yes or a no that a field says about itself. None if it does not answer.
fn says(field: &IUIAutomationElement, what: UIA_PROPERTY_ID) -> Option<bool> {
    let value = unsafe { field.GetCurrentPropertyValueEx(what, false) }.ok()?;
    let value = unsafe { &value.Anonymous.Anonymous };
    (value.vt == VT_BOOL).then(|| unsafe { value.Anonymous.boolVal }.as_bool())
}

/// What the field is that has the keyboard, when Windows was asked for it: one for a password, not one, or None if
/// that could not be found out.
fn looked(field: &IUIAutomationElement) -> Option<bool> {
    if says(field, UIA_IsPasswordPropertyId)? {
        return Some(true);
    }
    // Where the field itself cannot be found, the answer is about the window around it or the whole desktop, and
    // that is no news: a "no" only counts from what says that it has the keyboard. (Wine, on which this is tested
    // where there is no Windows, always answers with the desktop.)
    says(field, UIA_HasKeyboardFocusPropertyId)?.then_some(false)
}

/// Called by Windows, in a thread of its own, whenever another field gets the keyboard.
#[implement(IUIAutomationFocusChangedEventHandler)]
struct OnFocus;

impl IUIAutomationFocusChangedEventHandler_Impl for OnFocus_Impl {
    fn HandleFocusChangedEvent(&self, sender: Ref<'_, IUIAutomationElement>) -> Result<()> {
        CHANGES.fetch_add(1, Relaxed);
        // This is the field that has the keyboard now. One that does not say what it is counts as none for a
        // password.
        let password = sender
            .as_ref()
            .and_then(|field| says(field, UIA_IsPasswordPropertyId));
        set(password.unwrap_or(false));
        Ok(())
    }
}

fn watch(end: isize) {
    let end = HANDLE(end as *mut c_void);
    // Whether it says that COM begins here or that it had begun already: the thread has to say when it is done. If
    // it says that the thread was set up another way before, COM works all the same, and is not for this one to end.
    let begun = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let automation: Result<IUIAutomation> =
        unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) };
    if let Ok(automation) = automation {
        let handler: IUIAutomationFocusChangedEventHandler = OnFocus.into();
        let listening = unsafe { automation.AddFocusChangedEventHandler(None, &handler) }.is_ok();
        // How often in a row nothing was found out, and the last thing that Windows said by itself.
        let (mut in_vain, mut heard) = (0, CHANGES.load(Relaxed));
        loop {
            let before = CHANGES.load(Relaxed);
            if before != heard {
                (in_vain, heard) = (0, before);
            }
            let field = unsafe { automation.GetFocusedElement() }.ok();
            match field.as_ref().and_then(looked) {
                Some(password) => {
                    in_vain = 0;
                    // Unless Windows has said something newer while this was asked.
                    if CHANGES.load(Relaxed) == before {
                        set(password);
                    }
                }
                // No answer is no news, and changes nothing. But no field holds the shield for ever of which
                // nothing is heard any more.
                None => {
                    in_vain += 1;
                    if in_vain >= IN_VAIN && CHANGES.load(Relaxed) == before {
                        set(false);
                    }
                }
            }
            drop(field);
            if unsafe { WaitForSingleObject(end, ASK_MS) } != WAIT_TIMEOUT {
                break;
            }
        }
        if listening {
            let _ = unsafe { automation.RemoveFocusChangedEventHandler(&handler) };
        }
        // Everything that came from COM has to be gone before COM is.
        drop(handler);
        drop(automation);
    }
    set(false);
    if begun.is_ok() {
        unsafe { CoUninitialize() };
    }
}

pub struct Focus {
    end: HANDLE,
    /// Set when something has changed. It lets go by itself once somebody has waited for it.
    wake: HANDLE,
    thread: Option<JoinHandle<()>>,
}

impl Focus {
    pub fn new() -> Self {
        let end = unsafe { CreateEventW(None, true, false, None) }.unwrap_or_default();
        let wake = unsafe { CreateEventW(None, false, false, None) }.unwrap_or_default();
        WAKE.store(wake.0 as isize, Relaxed);
        let number = end.0 as isize;
        let thread = std::thread::Builder::new()
            .name("focus".into())
            .spawn(move || watch(number))
            .ok();
        Self { end, wake, thread }
    }

    /// Whether a password field has the keyboard.
    pub fn password(&mut self) -> bool {
        PASSWORD.load(Relaxed)
    }

    /// Whether the system has to be asked again and again. Not here: the thread that watches sets [`Focus::wake`]
    /// when something changes. Without that, the program looks as often as it would have to ask.
    pub fn asks(&self) -> bool {
        self.wake.is_invalid()
    }

    /// Set when another field has the keyboard: time to look. Waiting for it is all it takes.
    pub fn wake(&self) -> HANDLE {
        self.wake
    }

    pub fn how(&self) -> &'static str {
        if self.thread.is_some() {
            "Windows says when one is typed (UI Automation)"
        } else {
            "not noticed: no thread to ask Windows in"
        }
    }
}

impl Drop for Focus {
    fn drop(&mut self) {
        unsafe {
            let _ = SetEvent(self.end);
            if let Some(thread) = self.thread.take() {
                let _ = thread.join();
            }
            // Nobody sets it any more.
            WAKE.store(0, Relaxed);
            let _ = CloseHandle(self.wake);
            let _ = CloseHandle(self.end);
        }
    }
}

pub fn about() -> Option<String> {
    None
}

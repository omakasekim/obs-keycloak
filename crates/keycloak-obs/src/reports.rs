//! Receives what keycloak-hook reports: one byte per packet, from this computer only.

use crate::{ffi, log};
use keycloak_dsp::TriggerBus;
use std::{
    io::ErrorKind,
    net::UdpSocket,
    sync::{
        atomic::{AtomicBool, Ordering::Relaxed},
        Mutex, PoisonError,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

const ADDRESS: &str = "127.0.0.1:47821";
const ALIVE: u8 = 0;
const PRESS: u8 = 1;
/// The hook runs, but the system hides the keys from it at present.
const HIDDEN: u8 = 3;
/// The hook sends something every second.
const GONE_AFTER: Duration = Duration::from_secs(3);

/// Read by all filters.
pub static BUS: TriggerBus = TriggerBus::new();
static STOP: AtomicBool = AtomicBool::new(false);
static THREAD: Mutex<Option<JoinHandle<()>>> = Mutex::new(None);

/// Starts to listen, with the first filter.
pub fn start() {
    let mut thread = THREAD.lock().unwrap_or_else(PoisonError::into_inner);
    if thread.is_none() {
        STOP.store(false, Relaxed);
        match thread::Builder::new().name("keycloak".into()).spawn(listen) {
            Ok(handle) => *thread = Some(handle),
            Err(e) => log(ffi::LOG_ERROR, &format!("no thread for the keyboard hook: {e}")),
        }
    }
}

pub fn stop() {
    STOP.store(true, Relaxed);
    let thread = THREAD.lock().unwrap_or_else(PoisonError::into_inner).take();
    if thread.is_some_and(|t| t.join().is_err()) {
        log(ffi::LOG_ERROR, "the thread for the keyboard hook had failed");
    }
}

/// When a key was pressed is measured by when its report arrives: a game must not keep this thread waiting.
fn hurry() {
    #[cfg(target_os = "macos")]
    unsafe {
        ffi::pthread_set_qos_class_self_np(ffi::QOS_CLASS_USER_INTERACTIVE, 0);
    }
    #[cfg(windows)]
    unsafe {
        ffi::SetThreadPriority(ffi::GetCurrentThread(), ffi::THREAD_PRIORITY_TIME_CRITICAL);
    }
}

fn listen() {
    hurry();
    let mut warned = false;
    while !STOP.load(Relaxed) {
        let socket = UdpSocket::bind(ADDRESS).and_then(|socket| {
            socket
                .set_read_timeout(Some(Duration::from_millis(200)))
                .map(|()| socket)
        });
        match socket {
            Ok(socket) => {
                receive(&socket);
                BUS.set_alive(false);
            }
            Err(e) => {
                if !warned {
                    log(
                        ffi::LOG_WARNING,
                        &format!("{ADDRESS}: {e}. Trying again until it is free."),
                    );
                    warned = true;
                }
                (0..20)
                    .take_while(|_| !STOP.load(Relaxed))
                    .for_each(|_| thread::sleep(Duration::from_millis(100)));
            }
        }
    }
    BUS.set_alive(false);
}

fn receive(socket: &UdpSocket) {
    let mut last: Option<Instant> = None;
    while !STOP.load(Relaxed) {
        let mut packet = [0u8; 2];
        match socket.recv_from(&mut packet) {
            Ok((1, from)) if from.ip().is_loopback() && packet[0] <= HIDDEN => {
                if last.is_none() {
                    log(ffi::LOG_INFO, "the keyboard hook reports");
                }
                last = Some(Instant::now());
                match packet[0] {
                    ALIVE => BUS.set_alive(true),
                    HIDDEN => BUS.set_alive(false),
                    // A key on its way while they were being hidden does not mean that the next one is seen.
                    key => BUS.push(unsafe { ffi::os_gettime_ns() }, key == PRESS),
                }
            }
            // Not from the hook.
            Ok(_) => {}
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
            Err(e) if e.kind() == ErrorKind::NotConnected => return,
            // On Windows, a packet that is too long is an error.
            Err(_) => thread::sleep(Duration::from_millis(1)),
        }
        if last.is_some_and(|l| l.elapsed() > GONE_AFTER) {
            log(ffi::LOG_INFO, "the keyboard hook is gone");
            BUS.set_alive(false);
            last = None;
        }
    }
}

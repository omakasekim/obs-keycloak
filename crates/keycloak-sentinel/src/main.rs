//! Tells the KeyCloak filter in OBS when a password is typed, and when a key moves. Never which key.
//!
//! It writes into a small piece of memory that the filter reads (`keycloak-ipc`): what the shield for passwords is
//! to do, ten times a second that it is still there, and the times of keys. If it ends, crashes or hangs, the filter
//! notices within half a second and goes on without it. Nothing is written to a file but the number of this process,
//! so that `--stop` finds it.

mod cli;
#[cfg_attr(target_os = "macos", path = "focus_macos.rs")]
#[cfg_attr(target_os = "linux", path = "focus_linux.rs")]
#[cfg_attr(windows, path = "focus_windows.rs")]
#[cfg_attr(
    not(any(windows, target_os = "macos", target_os = "linux")),
    path = "focus_other.rs"
)]
mod focus;
#[cfg_attr(unix, path = "unix.rs")]
#[cfg_attr(windows, path = "windows.rs")]
mod os;

use cli::{Options, Task};
use keycloak_hook::Watcher;
use keycloak_ipc::{current_time_ms, ShieldMode, ShmPulseWriter, ShmReader, ShmWriter};
use std::{
    io::{ErrorKind, Write},
    process::ExitCode,
    time::Duration,
};

const VERSION: &str = env!("CARGO_PKG_VERSION");
/// So often is looked whether a password field has the keyboard, where the system does not say so by itself, and
/// whether the shield has stayed long enough after one.
const POLL_MS: u64 = 30;
/// After the field has lost the keyboard, the shield stays for this long: the Return key is still to be heard.
const HOLD_OFF_MS: u64 = 250;
/// So often the program says that it is there. After five times as long without a word, it counts as gone.
const HEARTBEAT_MS: u64 = 100;
/// A filter says every second that it listens. After this long without a word, none does.
const LISTENER_MS: u64 = 10_000;

// Four words may be lost before the helper counts as gone, and it never waits longer than for the next one.
const _: () = assert!(HEARTBEAT_MS * 5 <= keycloak_ipc::HEARTBEAT_TIMEOUT_MS && POLL_MS <= HEARTBEAT_MS);

/// What the shield is to do, from whether a password field has the keyboard.
#[derive(Default)]
struct Shield {
    mode: ShieldMode,
    /// Since when the field has been without the keyboard.
    left_at: Option<u64>,
}

impl Shield {
    fn next(&mut self, password: bool, action: ShieldMode, now_ms: u64) -> ShieldMode {
        if password {
            (self.mode, self.left_at) = (action, None);
        } else if self.mode != ShieldMode::Normal {
            let left_at = *self.left_at.get_or_insert(now_ms);
            if now_ms.saturating_sub(left_at) >= HOLD_OFF_MS {
                (self.mode, self.left_at) = (ShieldMode::Normal, None);
            }
        }
        self.mode
    }
}

fn name(mode: ShieldMode) -> &'static str {
    match mode {
        ShieldMode::Normal => "off",
        ShieldMode::HardMute => "on, silence (hard-mute)",
        ShieldMode::DecoyFlood => "on, invented keystrokes (decoy-flood)",
    }
}

/// On the screen, if there is one. Whether that works is not this program's worry.
fn say(text: &str) {
    let _ = writeln!(std::io::stdout(), "{text}");
}

/// The memory for the filter. A helper that was killed a moment ago still seems to be there for half a second.
fn memory() -> Result<ShmWriter, String> {
    let mut tries = 0;
    loop {
        match ShmWriter::create() {
            Ok(writer) => return Ok(writer),
            Err(e) if e.kind() == ErrorKind::AlreadyExists && tries < 3 => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(300));
            }
            Err(e) => return Err(format!("no memory to share with OBS: {e}")),
        }
    }
}

fn run(options: Options) -> Result<(), String> {
    let Some(_single) = os::Single::take()? else {
        if options.verbose {
            say("keycloak-sentinel runs already: one is enough");
        }
        return Ok(());
    };
    let stop = os::Stop::new()?;
    // Before the filter is told that a helper is there: on some systems this takes a moment, and whoever says that
    // he is there has to go on saying so.
    let mut focus = focus::Focus::new();
    let mut writer = memory()?;
    writer.remove_on_drop(true);
    let keys = ShmPulseWriter::try_open().ok_or("the memory shared with OBS is gone again")?;
    // What was made last ends first: the watcher says that keys are no longer seen before the memory goes.
    let mut watcher = Watcher::new(keys);
    if options.verbose {
        say(&format!(
            "keycloak-sentinel {VERSION} runs.\n  keys: {}\n  passwords: {}",
            watcher.how(),
            focus.how()
        ));
    }
    let started = current_time_ms();
    let mut shield = Shield::default();
    let mut beat_at = 0;
    loop {
        let wait = watcher.turn();
        let now = current_time_ms();
        let before = shield.mode;
        if shield.next(focus.password(), options.action, now) != before {
            // The filter hears of it at once.
            beat_at = 0;
            if options.verbose {
                say(&format!("shield {}", name(shield.mode)));
            }
        }
        if now >= beat_at {
            writer.write_state(shield.mode);
            beat_at = now + HEARTBEAT_MS;
        }
        let listened = writer.segment().shield.is_client_recent(now, LISTENER_MS);
        if options.with_obs && !listened && now.saturating_sub(started) > LISTENER_MS {
            break;
        }
        // While no filter listens, nothing is urgent. While one does, the next look is due soon where the system
        // has to be asked, and while the shield is on, which ends by the clock. Otherwise the system wakes this
        // program when another field gets the keyboard, and there is nothing to do but to say that it is there.
        let most = if listened && (focus.asks() || shield.mode != ShieldMode::Normal) {
            wait.min(Duration::from_millis(POLL_MS))
        } else if listened {
            wait.min(Duration::from_millis(HEARTBEAT_MS))
        } else {
            Duration::from_millis(HEARTBEAT_MS)
        };
        // A clock that counts in steps, as that of Windows, would otherwise let a word wait for another whole turn.
        let next_word = Duration::from_millis(beat_at.saturating_sub(current_time_ms()).max(1));
        if os::wait(&stop, most.min(next_word), &watcher, &focus) {
            break;
        }
    }
    if options.verbose {
        say("keycloak-sentinel ends");
    }
    Ok(())
}

/// Whether one runs, and what it does. True if one runs.
fn status() -> bool {
    say(&format!("keycloak-sentinel {VERSION}"));
    let reader = ShmReader::try_open();
    let now = current_time_ms();
    let Some(segment) = reader
        .as_ref()
        .map(ShmReader::segment)
        .filter(|s| s.shield.is_alive(now))
    else {
        say("state: not running");
        return false;
    };
    say(&format!("state: running (number {})", segment.shield.epoch()));
    say(&format!(
        "shield for passwords: {}",
        name(segment.shield.read_active_mode(now))
    ));
    say(if segment.keys.alive() {
        "keys: seen"
    } else {
        "keys: not seen at present, so the filter finds them by ear"
    });
    say(if segment.shield.is_client_recent(now, LISTENER_MS) {
        "filter in OBS: listens"
    } else {
        "filter in OBS: none listens"
    });
    if let Some(more) = focus::about() {
        say(&more);
    }
    true
}

fn work() -> Result<ExitCode, String> {
    let options = cli::parse(std::env::args().skip(1))?;
    match options.task {
        Task::Help => say(cli::HELP),
        Task::Version => say(&format!("keycloak-sentinel {VERSION}")),
        Task::Status => {
            if !status() {
                return Ok(ExitCode::FAILURE);
            }
        }
        Task::Stop => say(if os::stop_running()? {
            "keycloak-sentinel has ended"
        } else {
            "keycloak-sentinel was not running"
        }),
        Task::Run => run(options)?,
    }
    Ok(ExitCode::SUCCESS)
}

fn main() -> ExitCode {
    work().unwrap_or_else(|e| {
        let _ = writeln!(std::io::stderr(), "keycloak-sentinel: {e}");
        ExitCode::FAILURE
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shield_goes_on_at_once_and_stays_for_a_quarter_of_a_second_after_the_field() {
        let mut shield = Shield::default();
        let action = ShieldMode::HardMute;
        assert_eq!(shield.next(false, action, 1000), ShieldMode::Normal);
        assert_eq!(shield.next(true, action, 1030), action);
        assert_eq!(shield.next(true, action, 5000), action);
        // The field loses the keyboard at 5030.
        assert_eq!(shield.next(false, action, 5030), action);
        assert_eq!(shield.next(false, action, 5030 + HOLD_OFF_MS - 1), action);
        assert_eq!(shield.next(false, action, 5030 + HOLD_OFF_MS), ShieldMode::Normal);
        assert_eq!(shield.next(false, action, 9000), ShieldMode::Normal);
    }

    #[test]
    fn a_field_that_gets_the_keyboard_back_in_time_leaves_no_gap() {
        let mut shield = Shield::default();
        let action = ShieldMode::DecoyFlood;
        assert_eq!(shield.next(true, action, 100), action);
        assert_eq!(shield.next(false, action, 200), action);
        assert_eq!(shield.next(true, action, 300), action);
        // The quarter of a second begins anew.
        assert_eq!(shield.next(false, action, 400), action);
        assert_eq!(shield.next(false, action, 400 + HOLD_OFF_MS - 1), action);
        assert_eq!(shield.next(false, action, 400 + HOLD_OFF_MS), ShieldMode::Normal);
    }

    #[test]
    fn a_clock_that_stands_still_ends_nothing_early() {
        let mut shield = Shield::default();
        assert_eq!(shield.next(true, ShieldMode::HardMute, 100), ShieldMode::HardMute);
        assert_eq!(
            shield.next(false, ShieldMode::HardMute, 100),
            ShieldMode::HardMute
        );
        assert_eq!(shield.next(false, ShieldMode::HardMute, 90), ShieldMode::HardMute);
    }
}

//! Tells the KeyCloak filter in OBS that a key moved, and never which one.
//!
//! Every report is a packet of one byte to 127.0.0.1, so nothing leaves this computer: 1 for a key that went down,
//! 2 for one that came up. Once a second a 0 says that this program still runs, or a 3 that the system hides the
//! keys from it at present. Nothing is written to a file.

use std::{net::UdpSocket, process::ExitCode, time::Duration};

#[cfg_attr(target_os = "macos", path = "macos.rs")]
#[cfg_attr(windows, path = "windows.rs")]
#[cfg_attr(not(any(windows, target_os = "macos")), path = "other.rs")]
mod keys;

const PORT: u16 = 47821;
const HELP: &str = "\
Tells the KeyCloak filter in OBS that a key was pressed, never which one.

usage: keycloak-hook [options]

  (none)       runs until Ctrl+C
  --check      says whether this program may notice key presses, and ends
  --test N     reports N key presses that nobody made, two a second, and ends
  --port N     reports to another port than 47821 of this computer
  --version
  --help";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Report {
    Alive = 0,
    Press = 1,
    Release = 2,
    /// The system hides the keys at present, for example while a password is typed on macOS.
    Hidden = 3,
}

/// Sends the reports. It does not matter whether OBS runs: a packet nobody waits for is lost.
pub struct Sender(UdpSocket);

impl Sender {
    fn new(port: u16) -> std::io::Result<Self> {
        let socket = UdpSocket::bind("127.0.0.1:0")?;
        socket.connect(("127.0.0.1", port))?;
        socket.set_nonblocking(true)?;
        Ok(Self(socket))
    }

    pub fn send(&self, report: Report) {
        // The error of a packet that nobody received is reported with the next one, which is then not sent.
        if self.0.send(&[report as u8]).is_err() {
            let _ = self.0.send(&[report as u8]);
        }
    }
}

#[derive(Debug, PartialEq)]
enum Task {
    Run,
    Check,
    Test(u32),
    Help,
    Version,
}

fn options(mut args: impl Iterator<Item = String>) -> Result<(Task, u16), String> {
    let (mut task, mut port) = (Task::Run, PORT);
    while let Some(arg) = args.next() {
        let mut number = |most: u32| {
            let value = args.next().ok_or(format!("{arg} needs a number"))?;
            match value.parse::<u32>() {
                Ok(n) if (1..=most).contains(&n) => Ok(n),
                _ => Err(format!("{arg}: {value} is not a number from 1 to {most}")),
            }
        };
        match arg.as_str() {
            "--check" => task = Task::Check,
            "--test" => task = Task::Test(number(1000)?),
            "--port" => port = number(65_535)? as u16,
            "--help" | "-h" => task = Task::Help,
            "--version" | "-V" => task = Task::Version,
            _ => return Err(format!("no option is called {arg}, see --help")),
        }
    }
    Ok((task, port))
}

fn work() -> Result<(), String> {
    let (task, port) = options(std::env::args().skip(1))?;
    let sender = || Sender::new(port).map_err(|e| format!("no connection to this computer itself: {e}"));
    match task {
        Task::Help => println!("{HELP}"),
        Task::Version => println!("keycloak-hook {}", env!("CARGO_PKG_VERSION")),
        Task::Check => println!("{}", keys::check()?),
        Task::Test(count) => {
            let sender = sender()?;
            for _ in 0..count {
                sender.send(Report::Press);
                std::thread::sleep(Duration::from_millis(100));
                sender.send(Report::Release);
                std::thread::sleep(Duration::from_millis(400));
            }
            println!("{count} key presses reported that nobody made");
        }
        Task::Run => keys::run(sender()?)?,
    }
    Ok(())
}

fn main() -> ExitCode {
    match work() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("keycloak-hook: {e}");
            ExitCode::FAILURE
        }
    }
}

/// What to say once keys are noticed.
#[cfg(any(windows, target_os = "macos"))]
fn running() {
    println!(
        "keycloak-hook {} runs: it tells OBS on this computer that a key moved, never which one. Ctrl+C ends it.",
        env!("CARGO_PKG_VERSION")
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(args: &[&str]) -> Result<(Task, u16), String> {
        options(args.iter().map(|a| a.to_string()))
    }

    #[test]
    fn options_are_understood() {
        assert_eq!(read(&[]), Ok((Task::Run, 47821)));
        assert_eq!(read(&["--check"]), Ok((Task::Check, 47821)));
        assert_eq!(
            read(&["--port", "5000", "--test", "3"]),
            Ok((Task::Test(3), 5000))
        );
        for wrong in [
            &["--tset"][..],
            &["--test"],
            &["--test", "0"],
            &["--port", "70000"],
            &["x"],
        ] {
            assert!(read(wrong).is_err(), "{wrong:?}");
        }
    }

    #[test]
    fn a_report_is_one_byte_and_a_missing_receiver_does_no_harm() {
        let obs = UdpSocket::bind("127.0.0.1:0").unwrap();
        obs.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let sender = Sender::new(obs.local_addr().unwrap().port()).unwrap();
        for report in [Report::Press, Report::Release, Report::Alive, Report::Hidden] {
            sender.send(report);
            let mut packet = [0u8; 16];
            let (long, from) = obs.recv_from(&mut packet).unwrap();
            assert_eq!((long, packet[0]), (1, report as u8));
            assert!(from.ip().is_loopback());
        }
        // OBS ends and starts again: at most one report is lost on the way.
        let port = obs.local_addr().unwrap().port();
        drop(obs);
        (0..5).for_each(|_| sender.send(Report::Press));
        let obs = UdpSocket::bind(("127.0.0.1", port)).unwrap();
        obs.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        (0..3).for_each(|_| sender.send(Report::Release));
        assert_eq!(obs.recv(&mut [0u8; 4]).unwrap(), 1);
    }
}

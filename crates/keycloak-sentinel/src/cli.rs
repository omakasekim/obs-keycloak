//! What the program is asked to do. Read by hand: a library for that would be larger than the rest of it.

use keycloak_ipc::ShieldMode;

pub const HELP: &str = "\
Tells the KeyCloak filter in OBS when a password is typed, and when a key moves. Never which key:
nothing of what is typed is stored, written down or sent anywhere, and neither is the name of any window.

usage: keycloak-sentinel [options]

  (none)             runs until it is stopped. OBS starts it by itself as soon as a KeyCloak filter is there.
  --action ACTION    what comes out of the microphone while a password is typed:
                       hard-mute    silence (this is the default)
                       decoy-flood  keystrokes that nobody made
  --verbose, -v      says when the shield goes on and off, and nothing else
  --status           says whether it runs, and what it does at present
  --stop             ends the one that runs
  --with-obs         for OBS: ends by itself when no filter has listened for ten seconds
  --version, -V
  --help, -h";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Task {
    Run,
    Status,
    Stop,
    Help,
    Version,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Options {
    pub task: Task,
    /// What the shield does while a password is typed.
    pub action: ShieldMode,
    pub verbose: bool,
    pub with_obs: bool,
}

fn action(name: &str) -> Result<ShieldMode, String> {
    match name {
        "hard-mute" => Ok(ShieldMode::HardMute),
        "decoy-flood" => Ok(ShieldMode::DecoyFlood),
        _ => Err(format!("--action: {name} is neither hard-mute nor decoy-flood")),
    }
}

pub fn parse(mut args: impl Iterator<Item = String>) -> Result<Options, String> {
    let mut options = Options {
        task: Task::Run,
        action: ShieldMode::HardMute,
        verbose: false,
        with_obs: false,
    };
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--action" => {
                options.action = action(&args.next().ok_or("--action needs hard-mute or decoy-flood")?)?;
            }
            "--verbose" | "-v" => options.verbose = true,
            "--with-obs" => options.with_obs = true,
            "--status" => options.task = Task::Status,
            "--stop" => options.task = Task::Stop,
            "--help" | "-h" => options.task = Task::Help,
            "--version" | "-V" => options.task = Task::Version,
            other => match other.strip_prefix("--action=") {
                Some(name) => options.action = action(name)?,
                None => return Err(format!("no option is called {other}, see --help")),
            },
        }
    }
    Ok(options)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(args: &[&str]) -> Result<Options, String> {
        parse(args.iter().map(|a| a.to_string()))
    }

    #[test]
    fn options_are_understood() {
        let plain = Options {
            task: Task::Run,
            action: ShieldMode::HardMute,
            verbose: false,
            with_obs: false,
        };
        assert_eq!(read(&[]), Ok(plain));
        assert_eq!(read(&["--action", "hard-mute"]), Ok(plain));
        let decoys = Options {
            action: ShieldMode::DecoyFlood,
            ..plain
        };
        assert_eq!(read(&["--action", "decoy-flood"]), Ok(decoys));
        assert_eq!(read(&["--action=decoy-flood"]), Ok(decoys));
        let all = Options {
            verbose: true,
            with_obs: true,
            ..decoys
        };
        assert_eq!(read(&["-v", "--with-obs", "--action", "decoy-flood"]), Ok(all));
        assert_eq!(read(&["--verbose"]).map(|o| o.verbose), Ok(true));
        for (arg, task) in [
            ("--status", Task::Status),
            ("--stop", Task::Stop),
            ("--help", Task::Help),
            ("-h", Task::Help),
            ("--version", Task::Version),
            ("-V", Task::Version),
        ] {
            assert_eq!(read(&[arg]).map(|o| o.task), Ok(task));
        }
    }

    #[test]
    fn what_is_not_understood_is_said_so() {
        for wrong in [
            &["--acton"][..],
            &["--action"],
            &["--action", "mute"],
            &["--action=loud"],
            &["status"],
            &["--status", "x"],
        ] {
            assert!(read(wrong).is_err(), "{wrong:?}");
        }
    }

    #[test]
    fn the_help_names_every_option() {
        for option in [
            "--action",
            "hard-mute",
            "decoy-flood",
            "--verbose",
            "-v",
            "--status",
            "--stop",
            "--with-obs",
            "--version",
            "--help",
        ] {
            assert!(HELP.contains(option), "{option}");
        }
    }
}

use std::path::Path;
use std::process::ExitCode;
use std::time::Duration;

use nix::sys::signal::{SigSet, Signal};
use nix::sys::signalfd::SignalFd;
use osmund_sound::speakers::{self, Trust};
use osmund_sound::{aoc, notify};

const HELP: &str = "osmund-sound: the Pixel 6 Pro's sound processor and speakers
  aoc [--retry]       start the sound processor (once per boot)
  speakers [--retry]  protect the speakers, unmute them and keep watching
  microphones         bring the sound card up with the speakers muted
  verify              play a quiet test sound and check that the protection works. After that this phone
                      may play a little louder, from the next start of the speakers
  check               check that everything the speakers need is there, without touching them
  mute                mute the speakers now
  status              say whether the speakers are protected";

fn speakers(root: &Path, retry: bool) -> bool {
    // Blocked, so that a stop is noticed between two rounds and the speakers are muted first
    let mut signals = SigSet::empty();
    signals.add(Signal::SIGTERM);
    signals.add(Signal::SIGINT);
    let Ok(stop) = signals
        .thread_block()
        .and_then(|()| SignalFd::new(&signals))
    else {
        println!("speakers: signals can't be watched");
        return false;
    };
    let stopping =
        |wait: Duration| notify::readable(&stop, wait) && matches!(stop.read_signal(), Ok(Some(_)));
    speakers::run(root, retry, &stopping, &|| notify::ready())
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let root = Path::new("/");
    let done = match args[..] {
        ["aoc"] => aoc::start(root, false),
        ["aoc", "--retry"] => aoc::start(root, true),
        ["speakers"] => return ExitCode::from(u8::from(!speakers(root, false))),
        ["speakers", "--retry"] => return ExitCode::from(u8::from(!speakers(root, true))),
        ["microphones"] => speakers::microphones_only(root),
        ["verify"] => speakers::verify(root).map(|()| println!("speakers: checked")),
        ["check"] => speakers::check(root).map(|()| println!("sound: everything is in place")),
        ["mute"] => {
            speakers::silence(root, "asked to");
            Ok(())
        }
        ["status"] => {
            let on = speakers::protected(root);
            match on {
                Some(Trust::Checked) => println!("protected, checked"),
                Some(Trust::Unchecked) => println!("protected, not checked yet: quieter"),
                None => println!("muted"),
            }
            return ExitCode::from(u8::from(on.is_none()));
        }
        _ => {
            println!("{HELP}");
            return ExitCode::from(2);
        }
    };
    if let Err(e) = done {
        println!("sound: {e}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

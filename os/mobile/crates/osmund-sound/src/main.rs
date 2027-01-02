use std::io;
use std::path::Path;
use std::process::ExitCode;
use std::time::Duration;

use nix::sys::signal::{SigSet, Signal};
use nix::sys::signalfd::SignalFd;
use osmund_sound::headset::{self, Line};
use osmund_sound::speakers::{self, Trust};
use osmund_sound::trial::{self, Wish};
use osmund_sound::{aoc, downlink, notify};

const HELP: &str = "osmund-sound: the Pixel 6 Pro's sound processor and speakers
  aoc [--retry]       start the sound processor (once per boot)
  speakers [--retry]  protect the speakers, unmute them and keep watching
  microphones         bring the sound card up with the speakers muted
  verify              play a quiet test sound and check that the protection works. After that this phone
                      may play a little louder, from the next start of the speakers
  check               check that everything the speakers need is there, without touching them
  level-test [--stock] [--warm] [--keep]
                      play a tune louder step by step and stop at the first reading that makes no sense.
                      osmund-speakers must be stopped. scripts/speaker-level/test.sh does all of it
  level [everyday]    say which level is kept from the test, or go back to the everyday one
  call-level          in a call: measure for ten seconds how loud the other side arrives; keeps no sound
  call-gain [1000-1778]
                      in a call: show the sound processor's gain for it, or set it up to 5 dB higher
  call-headset [narrow|wide]
                      in a call: show how the line to the Bluetooth chip is set, or try the call on a headset
                      for 15 seconds. docs/BLUETOOTH.md says what has to be in place first
  mute                mute the speakers now
  status              say whether the speakers are protected";

/// Runs `work`, which asks between two steps whether a stop was asked for. The signals are blocked, so that the
/// speakers are muted first.
fn until_stopped<T>(
    work: impl FnOnce(&dyn Fn(Duration) -> bool) -> io::Result<T>,
) -> io::Result<T> {
    let mut signals = SigSet::empty();
    for s in [Signal::SIGTERM, Signal::SIGINT, Signal::SIGHUP] {
        signals.add(s);
    }
    signals.thread_block()?;
    let stop = SignalFd::new(&signals)?;
    work(&|wait| notify::readable(&stop, wait) && matches!(stop.read_signal(), Ok(Some(_))))
}

fn speakers(root: &Path, retry: bool) -> bool {
    until_stopped(|stopping| Ok(speakers::run(root, retry, stopping, &|| notify::ready())))
        .unwrap_or_else(|e| {
            println!("speakers: signals can't be watched: {e}");
            false
        })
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
        ["level-test", ref more @ ..]
            if more
                .iter()
                .all(|m| ["--stock", "--warm", "--keep"].contains(m)) =>
        {
            let wish = Wish {
                stock: more.contains(&"--stock"),
                warm: more.contains(&"--warm"),
                keep: more.contains(&"--keep"),
            };
            until_stopped(|stopping| trial::run(root, &wish, stopping))
        }
        ["level"] => speakers::kept(root).map(|d| match d {
            Some(d) => println!("{d}/17, booster on"),
            None => println!("everyday: 757/17, booster off"),
        }),
        ["level", "everyday"] => speakers::prove(root, None)
            .map(|()| println!("everyday, from the next start of osmund-speakers")),
        ["call-level"] => downlink::measure(root),
        ["call-gain"] => downlink::gain(root, None),
        ["call-gain", v] => v
            .parse()
            .map_err(|_| io::Error::other("a number from 1000 to 1778"))
            .and_then(|v| downlink::gain(root, Some(v))),
        ["call-headset"] => headset::run(root, None, &|_| false),
        ["call-headset", line] if Line::named(line).is_some() => {
            until_stopped(|stopping| headset::run(root, Line::named(line), stopping))
        }
        ["mute"] => {
            speakers::silence(root, "asked to");
            Ok(())
        }
        ["status"] => {
            let on = speakers::protected(root);
            match on {
                Some(Trust::Checked) => println!("protected, checked"),
                Some(Trust::Proven(d)) => println!("protected, checked, louder: {d}/17"),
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

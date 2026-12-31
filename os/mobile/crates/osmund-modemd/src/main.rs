use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use nix::libc::O_NONBLOCK;
use nix::sys::signal::{SigSet, Signal};
use nix::sys::signalfd::SignalFd;
use nix::unistd::Group;
use osmund_modemd::at::Typed;
use osmund_modemd::carrier::Settings;
use osmund_modemd::link::Link;
use osmund_modemd::net::{Linux, Route};
use osmund_modemd::service::{Pace, Parts, Service};
use osmund_modemd::store::Store;
use osmund_modemd::{recording, server, start};
use osmund_sound::{notify, voice::VoiceCall};

const HELP: &str = "osmund-modemd: OSmund's modem service for the Pixel 6 Pro
  start     start the modem and serve its memory (osmund-modem.service)
  serve     register, and serve calls, texts and mobile data (osmund-modemd.service)
  check     check everything the start needs, without touching the modem. May be followed by the folder
            with Google's files, the file with the checksums and the file with the board's number
  forgive   let the modem start again after a hang that you have looked at";

const FINE: &str = "modem: everything is in place";
const RUN: &str = "/run/osmund-modem";
const STATE: &str = "/var/lib/osmund-modem";
const SETTINGS: &str = "/etc/osmund/modem.conf";

/// Signals to stop, seen between two steps rather than in the middle of one.
struct Stop(SignalFd);

impl Stop {
    fn new() -> io::Result<Self> {
        let mut signals = SigSet::empty();
        signals.add(Signal::SIGTERM);
        signals.add(Signal::SIGINT);
        signals.thread_block()?;
        Ok(Self(SignalFd::new(&signals)?))
    }
    /// Waits for one, at most `wait`. It stays there to be seen again.
    fn asked(&self, wait: Duration) -> bool {
        notify::readable(&self.0, wait)
    }
}

fn device(path: &'static str) -> io::Result<fs::File> {
    OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(O_NONBLOCK)
        .open(path)
}

fn serve() -> io::Result<()> {
    let stop = Stop::new()?;
    let run = PathBuf::from(RUN);
    fs::create_dir_all(&run)?;
    let route = Linux::new(&run);
    let end = Instant::now() + Duration::from_secs(90);
    let boot = loop {
        if let Ok(boot) = device(start::BOOT) {
            if start::state(&boot) == start::RUNNING {
                break boot;
            }
        }
        if stop.asked(Duration::from_millis(500)) {
            return Ok(());
        }
        if Instant::now() > end {
            route.clear(); // nothing may still lead to a modem that has gone
            return Err(io::Error::other("the modem is not running"));
        }
    };
    let settings = Settings::read(&fs::read_to_string(SETTINGS).unwrap_or_default());
    let group = Group::from_name(&settings.group)?.map(|g| g.gid.as_raw());
    if group.is_none() {
        println!(
            "modem: there is no group {}, so only root can use the modem",
            settings.group
        );
    }
    fs::create_dir_all(STATE)?;
    let (link, news) = Link::open(device("/dev/umts_ipc0")?)?;
    let parts = Parts {
        typed: Typed::new(Box::new(|| device("/dev/umts_router"))),
        settings,
        route: Box::new(route),
        sound: Box::new(|volume| Ok(Box::new(VoiceCall::start(volume)?))),
        store: Store::open(Path::new(STATE))?,
        run: run.clone(),
        keep: PathBuf::from(STATE),
        vendor: start::vendor(),
        pace: Pace::default(),
    };
    let service = Service::new(link, parts);
    let keeper = service.start(news)?;
    let socket = server::open(&run.join("socket"), group)?;
    let served = Arc::clone(&service);
    thread::spawn(move || server::serve(&served, &socket));
    notify::ready();

    let mut result = Ok(());
    while !stop.asked(Duration::from_secs(2)) {
        if keeper.is_finished() || start::state(&boot) != start::RUNNING {
            service.route.clear();
            result = Err(io::Error::other("the modem has gone"));
            break;
        }
    }
    for file in ["socket", "state.json"] {
        let _ = fs::remove_file(run.join(file));
    }
    // A stuck modem must not hold up a restart of the phone
    let ends = Arc::clone(&service);
    let ending = thread::spawn(move || ends.end_calls());
    let end = Instant::now() + Duration::from_secs(3);
    while !ending.is_finished() && Instant::now() < end {
        thread::sleep(Duration::from_millis(20));
    }
    result
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    let done = match words[..] {
        ["start"] => Stop::new().and_then(|s| start::run(&|w| s.asked(w), &|| notify::ready())),
        ["serve"] => serve(),
        ["check"] => start::check(&start::Needs::usual(), true).map(|()| println!("{FINE}")),
        ["check", vendor, sums, board] => {
            let needs = start::Needs {
                vendor: vendor.into(),
                sums: sums.into(),
                board: board.into(),
            };
            start::check(&needs, true).map(|()| println!("{FINE}"))
        }
        ["forgive"] => start::forgive(),
        // The two below are for this program itself
        ["inside", root, program, ..] => Err(start::inside(Path::new(root), program, &args[3..])),
        ["keep-recording"] => {
            let home = std::env::var_os("HOME").unwrap_or_default();
            recording::keep(Path::new(&home), &recording::name(), io::stdin().lock())
        }
        _ => {
            println!("{HELP}");
            return ExitCode::from(2);
        }
    };
    let code = match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            println!("modem: {e}");
            ExitCode::FAILURE
        }
    };
    let _ = io::stdout().flush();
    code
}

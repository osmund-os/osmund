//! The service. It sleeps until the screen goes on or dark, and looks a few times a day in between.

use std::fs;
use std::path::Path;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rustix::event::{poll, PollFd, PollFlags, Timespec};
use rustix::fs::inotify;
use serde_json::Value;

use crate::places::{replace, Places};
use crate::processor::{self, Settings};
use crate::usage::Record;
use crate::{Problem, Result};

const LIT: i64 = 10 * 60;
const DARK: i64 = 30 * 60;
/// The disk is written to this often at most. What happened since is lost when the phone is switched off
const KEEP: Duration = Duration::from_secs(30 * 60);

pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_secs()).ok())
        .unwrap_or(0)
}

/// Nothing when the file is missing or half written: then things stay as they are.
fn is_dark(file: &Path) -> Option<bool> {
    let v: Value = serde_json::from_str(&fs::read_to_string(file).ok()?).ok()?;
    v["screen_off"].as_bool()
}

pub fn settings(places: &Places) -> Settings {
    Settings::read(&fs::read_to_string(&places.settings).unwrap_or_default())
}

pub fn run(places: &Places) -> Result<()> {
    let set = settings(places);
    processor::display(places, &set);
    let broken = || Problem("The service can't wait for the buttons".into());
    let watch = inotify::init(inotify::CreateFlags::NONBLOCK | inotify::CreateFlags::CLOEXEC)
        .map_err(|_| broken())?;
    let mut watched = false;
    let mut dark = false;
    let mut record = Record::load(places);
    let mut kept: Option<Instant> = None;
    loop {
        // The file is written in place, so this watch lasts. At the start it may not be there yet
        if !watched {
            watched =
                inotify::add_watch(&watch, places.buttons(), inotify::WatchFlags::CLOSE_WRITE)
                    .is_ok();
        }
        dark = is_dark(&places.buttons()).unwrap_or(dark);
        if dark {
            processor::dark(places, &set);
        } else {
            processor::light(places);
        }
        record.add(places, now(), dark);
        keep(places, &record, &mut kept);

        let wait = if !watched {
            30
        } else if dark {
            DARK
        } else {
            LIT
        };
        let end = Instant::now() + Duration::from_secs(wait.unsigned_abs());
        // Volume keys write the same file: only a screen that changed is worth a look at everything
        loop {
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            let left = Timespec {
                tv_sec: i64::try_from(left.as_secs()).unwrap_or(wait) + 1,
                tv_nsec: 0,
            };
            match poll(&mut [PollFd::new(&watch, PollFlags::IN)], Some(&left)) {
                Ok(_) | Err(rustix::io::Errno::INTR) => {}
                Err(_) => return Err(broken()),
            }
            let mut room = [0u8; 1024];
            while rustix::io::read(&watch, &mut room).is_ok_and(|n| n > 0) {}
            if is_dark(&places.buttons()).is_some_and(|d| d != dark) {
                break;
            }
        }
    }
}

fn keep(places: &Places, record: &Record, kept: &mut Option<Instant>) {
    let text = serde_json::to_string(record).unwrap_or_default();
    // Which apps somebody uses is theirs alone: the files belong to the phone's owner, like the session's folder
    let _ = replace(&places.now(), &text, Some(&places.session));
    if kept.is_none_or(|at| at.elapsed() >= KEEP)
        && replace(&places.kept, &text, Some(&places.session)).is_ok()
    {
        *kept = Some(Instant::now());
    }
}

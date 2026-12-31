//! Running other programs so that Stop always stops them.

use std::io::{Read, Write};
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, RecvTimeoutError};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use rustix::process::{kill_process_group, Pid, Signal};

use crate::{said, Result};

/// Counts how often Stop was pressed. Work begun before the last time is over.
#[derive(Clone, Default)]
pub struct Stops(Arc<AtomicU64>);

/// One piece of work, and whether it was stopped.
#[derive(Clone)]
pub struct Work {
    stops: Stops,
    at: u64,
}

impl Stops {
    pub fn begin(&self) -> Work {
        Work {
            stops: self.clone(),
            at: self.0.load(Ordering::SeqCst),
        }
    }
    pub fn stop(&self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

impl Work {
    pub fn stopped(&self) -> bool {
        self.stops.0.load(Ordering::SeqCst) != self.at
    }
}

pub const STOPPED: &str = "Stopped";

pub struct Done {
    pub ok: bool,
    pub out: Vec<u8>,
    pub err: String,
}

/// Runs a program with `input` on its stdin. Stopped, out of time or too talkative, it is ended with
/// everything it started.
pub fn run(
    mut cmd: Command,
    input: Vec<u8>,
    limit: Duration,
    work: &Work,
    most: u64,
) -> Result<Done> {
    let name = cmd
        .get_program()
        .to_string_lossy()
        .rsplit('/')
        .next()
        .unwrap_or("")
        .to_string();
    let child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .spawn();
    let Ok(mut child) = child else {
        return said(format!("{name} is not installed on this phone"));
    };
    let (tell, hear) = channel();
    if let Some(mut to) = child.stdin.take() {
        thread::spawn(move || to.write_all(&input));
    }
    if let Some(from) = child.stdout.take() {
        let tell = tell.clone();
        thread::spawn(move || {
            let mut b = Vec::new();
            let _ = from.take(most).read_to_end(&mut b);
            let _ = tell.send((true, b));
        });
    }
    if let Some(from) = child.stderr.take() {
        thread::spawn(move || {
            let mut b = Vec::new();
            let _ = from.take(4000).read_to_end(&mut b);
            let _ = tell.send((false, b));
        });
    }
    let end = Instant::now() + limit;
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let mut why = None;
    loop {
        match hear.recv_timeout(Duration::from_millis(50)) {
            Ok((true, b)) => out = b,
            Ok((false, b)) => err = b,
            Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => {}
        }
        if work.stopped() {
            why = Some(STOPPED);
        } else if Instant::now() > end {
            why = Some("It took too long");
        }
        if why.is_some() {
            break;
        }
    }
    if why.is_some() || out.len() as u64 >= most {
        if let Some(p) = i32::try_from(child.id()).ok().and_then(Pid::from_raw) {
            let _ = kill_process_group(p, Signal::KILL);
        }
    }
    let status = child.wait();
    match why {
        Some(w) => said(w),
        None => Ok(Done {
            ok: status.is_ok_and(|s| s.success()),
            out,
            err: String::from_utf8_lossy(&err).trim().to_string(),
        }),
    }
}

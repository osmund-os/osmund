//! The model takes a moment to read and a good deal of memory, so one program in the background holds it while it
//! is being used and a minute longer. Then it ends, and everything it held is gone. It starts when it is needed.
//!
//! Over a socket only the owner can reach: one line of JSON (`how`: words, listen or type; `lines`; `names`), then
//! the sound as blocks, each with its length in four bytes before it, 0 for the end. Back come lines of JSON. When
//! the other side goes away without the 0, all work for it stops at once.

use std::env;
use std::fs::{self, OpenOptions};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, TryRecvError};
use std::thread;
use std::time::{Duration, Instant};

use rustix::event::{poll, PollFd, PollFlags, Timespec};
use rustix::fs::{flock, FlockOperation};
use rustix::process::DumpableBehavior;
use serde_json::{json, Value};

use crate::listen::{whole, Heard, Listener};
use crate::names::MOST as MOST_NAMES;
use crate::typing::Typing;
use crate::wav::{samples, MOST};
use crate::{cores, Engine, Stop};

/// The weights, as `osmund-speech-convert` writes them
pub const MODEL: &str = "/usr/share/osmund/speech/model";
/// What a contact's name is worth for each of its pieces. Measured: see docs/SPEECH.md
pub const HELP: f32 = 1.5;
/// Sound in one block, in bytes
const BLOCK: usize = 64_000;
/// Seconds the model is kept after it was last needed
const IDLE: u64 = 60;
/// Nobody has said anything for this long while typing by voice, in 20 ms
const NOBODY: usize = 50 * 10;

pub fn model() -> PathBuf {
    env::var_os("OSMUND_SPEECH_MODEL").map_or_else(|| MODEL.into(), PathBuf::from)
}

fn place() -> Option<PathBuf> {
    env::var_os("XDG_RUNTIME_DIR")
        .filter(|d| !d.is_empty())
        .map(|d| PathBuf::from(d).join("speech.sock"))
}

/// The background program. Ends by itself when nobody has needed it for a minute.
pub fn serve() -> io::Result<()> {
    let at = place().ok_or_else(|| io::Error::other("XDG_RUNTIME_DIR is not set"))?;
    let lock = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(at.with_extension("lock"))?;
    if flock(&lock, FlockOperation::NonBlockingLockExclusive).is_err() {
        return Ok(()); // There is one
    }
    let _ = fs::remove_file(&at);
    let door = UnixListener::bind(&at)?;
    fs::set_permissions(&at, fs::Permissions::from_mode(0o600))?;
    // What was said must not end up in a crash report
    let _ = rustix::process::set_dumpable_behavior(DumpableBehavior::NotDumpable);
    cores::stay_on_fast();
    let engine = Engine::open(&model());
    let idle = env::var("OSMUND_SPEECH_IDLE")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(IDLE);
    let busy = AtomicUsize::new(0);
    let mut used = Instant::now();
    thread::scope(|s| loop {
        let wait = Timespec {
            tv_sec: 1,
            tv_nsec: 0,
        };
        let came = poll(&mut [PollFd::new(&door, PollFlags::IN)], Some(&wait)).is_ok_and(|n| n > 0);
        if came {
            if let Ok((mut to, _)) = door.accept() {
                match &engine {
                    Err(e) => {
                        let _ = say(
                            &mut to,
                            &json!({"problem": format!("The speech model can't be used: {e}")}),
                        );
                        return;
                    }
                    Ok(_) if busy.load(Ordering::SeqCst) >= 2 => {
                        let _ = say(&mut to, &json!({"problem": "Speech is busy"}));
                    }
                    Ok(e) => {
                        busy.fetch_add(1, Ordering::SeqCst);
                        let busy = &busy;
                        s.spawn(move || {
                            let _ = answer(e, to);
                            busy.fetch_sub(1, Ordering::SeqCst);
                        });
                    }
                }
            }
        }
        if came || busy.load(Ordering::SeqCst) > 0 {
            used = Instant::now();
        } else if used.elapsed().as_secs() >= idle {
            let _ = fs::remove_file(&at);
            return;
        }
    });
    Ok(())
}

fn say(to: &mut impl Write, v: &Value) -> io::Result<()> {
    to.write_all(format!("{v}\n").as_bytes())
}

/// Blocks of sound as they come. When the other side goes away, `stop` is set.
fn blocks(mut from: BufReader<UnixStream>, stop: Stop) -> Receiver<Vec<f32>> {
    let (tell, next) = sync_channel(4096);
    thread::spawn(move || {
        let mut all = 0;
        loop {
            let mut n = [0; 4];
            let fine = from.read_exact(&mut n).is_ok();
            let n = u32::from_le_bytes(n) as usize;
            if fine && n == 0 {
                drop(tell);
                // It has sent everything and waits. If it goes now, the answer isn't wanted
                let _ = from.read(&mut [0]);
                stop.store(true, Ordering::Relaxed);
                return;
            }
            let mut b = vec![0; n.min(BLOCK)];
            all += n / 2;
            let most = MOST * 12;
            if !fine || n > BLOCK || all > most || from.read_exact(&mut b).is_err() {
                stop.store(true, Ordering::Relaxed);
                return;
            }
            if tell.send(samples(&b)).is_err() {
                return;
            }
        }
    });
    next
}

fn answer(e: &Engine, mut to: UnixStream) -> io::Result<()> {
    let mut from = BufReader::new(to.try_clone()?);
    let mut line = String::new();
    from.by_ref().take(200_000).read_line(&mut line)?;
    let ask: Value = serde_json::from_str(&line).map_err(io::Error::other)?;
    let names: Vec<String> = ask["names"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|n| n.as_str().map(str::to_string))
        .take(MOST_NAMES)
        .collect();
    let help = e.names(names.iter().map(String::as_str), HELP);
    let stop = Stop::default();
    let next = blocks(from, stop.clone());
    if ask["how"] == "words" {
        let mut all: Vec<f32> = Vec::new();
        for b in next {
            all.extend(b);
            all.truncate(MOST);
        }
        if let Some(text) = whole(e, &all, &help, &stop) {
            say(&mut to, &json!({"words": text}))?;
        }
        return Ok(());
    }
    let typing = ask["how"] == "type";
    let mut keys = Typing::new(ask["lines"] == true);
    let mut l = Listener::new(e, &help, if typing { 45 } else { 40 }, &stop);
    loop {
        let (sound, behind) = match next.try_recv() {
            Ok(b) => {
                let mut b = b;
                let mut more = 0;
                while let Ok(c) = next.try_recv() {
                    b.extend(c);
                    more += 1;
                }
                (Some(b), more > 8)
            }
            Err(TryRecvError::Empty) => (next.recv().ok(), false),
            Err(TryRecvError::Disconnected) => (None, false),
        };
        let over = sound.is_none();
        let heard = match sound {
            Some(b) => l.hear(&b, behind),
            None if stop.load(Ordering::Relaxed) => None,
            None => l.end().map(|h| h.into_iter().collect()),
        };
        let Some(heard) = heard else { return Ok(()) };
        for h in heard {
            match h {
                Heard::SoFar(t) => say(&mut to, &json!({"so_far": t}))?,
                Heard::Words(t) if typing => {
                    let t = keys.typed(&t, &names);
                    if !t.is_empty() {
                        say(&mut to, &json!({"put": t}))?;
                    }
                }
                Heard::Words(t) => return say(&mut to, &json!({"words": t})),
            }
        }
        if over || l.silent > NOBODY {
            return say(&mut to, &json!({"over": true}));
        }
    }
}

/// Reaches the background program, and starts it if it isn't there.
pub fn reach(how: &str, lines: bool, names: &[String]) -> io::Result<UnixStream> {
    let at = place().ok_or_else(|| io::Error::other("XDG_RUNTIME_DIR is not set"))?;
    let began = Instant::now();
    let mut started = None;
    let mut to = loop {
        if let Ok(s) = UnixStream::connect(&at) {
            break s;
        }
        // It may just have ended, holding the lock a moment longer
        if started.is_none_or(|t: Instant| t.elapsed() > Duration::from_secs(1)) {
            Command::new(env::current_exe()?)
                .arg("serve")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .process_group(0)
                .spawn()?;
            started = Some(Instant::now());
        }
        if began.elapsed() > Duration::from_secs(8) {
            return Err(io::Error::other("the speech program didn't start"));
        }
        thread::sleep(Duration::from_millis(10));
    };
    say(
        &mut to,
        &json!({"how": how, "lines": lines, "names": names}),
    )?;
    Ok(to)
}

/// Sends sound. An empty piece is left out, because that means the end.
pub fn send(to: &mut UnixStream, pcm: &[u8]) -> io::Result<()> {
    for b in pcm.chunks(BLOCK).filter(|b| !b.is_empty()) {
        to.write_all(&u32::try_from(b.len()).unwrap_or(0).to_le_bytes())?;
        to.write_all(b)?;
    }
    Ok(())
}

pub fn finish(to: &mut UnixStream) -> io::Result<()> {
    to.write_all(&[0; 4])
}

//! Saying an answer. Off until its owner turns it on. It never speaks in Silent, in a call, while something rings or
//! while a microphone listens, and a finger anywhere on the screen, a button, Stop or a new request ends it at once.
//! The words go to the voice on its stdin, so they are in no list of programs and in no file.

use std::fs;
use std::io::Write;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use rustix::process::{kill_process_group, Pid, Signal};

use crate::screen::Shell;
use crate::store::{Places, Settings};

/// How often it looks whether it still may
const LOOK: Duration = Duration::from_millis(50);
/// No answer takes longer to say
const LONGEST: Duration = Duration::from_secs(60);

fn program(p: &Places) -> PathBuf {
    p.helpers.join("voice/osmund")
}

/// The voices there are, by name. None if there is no voice on this phone.
pub fn voices(p: &Places) -> Vec<String> {
    if !program(p).is_file() {
        return Vec::new();
    }
    let all = fs::read_to_string(p.helpers.join("voice/voices")).unwrap_or_default();
    all.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_string)
        .collect()
}

/// Where the touchscreen's reader (osmund-mobile-keys) says that a finger landed
pub fn touched_file() -> PathBuf {
    std::env::var_os("OSMUND_TOUCHED").map_or_else(|| "/run/osmund/touched".into(), PathBuf::from)
}

/// Each thing said has a number. A higher one, and it is over
#[derive(Default)]
pub struct Aloud(AtomicU64);

/// What can end it from outside
struct Around {
    silent: PathBuf,
    touched: PathBuf,
    touch: Option<String>,
    /// The shell said that it must be quiet. Asked for in a thread of its own: a shell that is slow to answer must
    /// not keep a finger waiting
    told: Arc<AtomicBool>,
    /// Goes with this, and the thread ends
    _here: Arc<()>,
}

/// A call, something that rings, or a microphone. If the shell can't say what goes on, it may not speak either.
fn must_not(shell: &Shell) -> bool {
    shell
        .whereabouts()
        .map_or(true, |w| !w.busy.is_empty() || w.listens)
}

impl Around {
    /// None if it may not speak now.
    fn new(p: &Places) -> Option<Self> {
        let (silent, touched) = (p.config.join("volume/silent"), touched_file());
        let touch = fs::read_to_string(&touched).ok();
        let shell = Shell::new(p.runtime.clone());
        if silent.exists() || must_not(&shell) {
            return None;
        }
        let (told, here) = (Arc::new(AtomicBool::new(false)), Arc::new(()));
        let (tell, there) = (told.clone(), Arc::downgrade(&here));
        thread::spawn(move || {
            while there.upgrade().is_some() {
                if must_not(&shell) {
                    tell.store(true, Ordering::SeqCst);
                    break;
                }
                thread::sleep(LOOK * 3);
            }
        });
        Some(Self {
            silent,
            touched,
            touch,
            told,
            _here: here,
        })
    }
    fn quiet(&self) -> bool {
        self.told.load(Ordering::SeqCst)
            || self.silent.exists()
            || fs::read_to_string(&self.touched).ok() != self.touch
    }
}

struct Ends(Child);

impl Drop for Ends {
    fn drop(&mut self) {
        if let Some(p) = i32::try_from(self.0.id()).ok().and_then(Pid::from_raw) {
            let _ = kill_process_group(p, Signal::KILL);
        }
        let _ = self.0.wait();
    }
}

impl Aloud {
    /// Ends what is being said, and begins nothing that was about to be.
    pub fn hush(&self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }

    /// The moment to give to `say`: what is hushed after it is not said
    pub fn now(&self) -> u64 {
        self.0.load(Ordering::SeqCst)
    }

    /// Says it, if it may. Comes back when it is over.
    pub fn say(&self, p: &Places, s: &Settings, words: &str, at: u64) {
        let over = || self.now() != at;
        if !s.aloud || words.trim().is_empty() || voices(p).is_empty() {
            return;
        }
        let Some(around) = Around::new(p).filter(|_| !over()) else {
            return;
        };
        let mut c = Command::new(program(p));
        if !s.voice.is_empty() {
            c.arg(&s.voice);
        }
        let child = c
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0)
            .spawn();
        let Ok(mut child) = child.map(Ends) else {
            return;
        };
        if let Some(mut to) = child.0.stdin.take() {
            let _ = to.write_all(words.as_bytes());
        }
        let began = Instant::now();
        while matches!(child.0.try_wait(), Ok(None))
            && !over()
            && !around.quiet()
            && began.elapsed() < LONGEST
        {
            thread::sleep(LOOK);
        }
    }
}

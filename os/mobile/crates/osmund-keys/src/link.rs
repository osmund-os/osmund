//! What the shell and the typist say to each other. The shell puts what was pressed in a small file in the
//! session's private folder in memory, each thing with a number; the typist says on its output how far it got,
//! what to show, and what to change in the shell's own boxes. The shell then empties the file.

use std::path::PathBuf;
use std::{env, fs};

use serde::{Deserialize, Serialize};

use crate::talk::Sign;
use crate::typist::{Field, Kind, Shown};

#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "op", rename_all = "lowercase")]
pub enum Op {
    /// From a key
    Text {
        text: String,
    },
    /// From the strip
    Pick {
        text: String,
    },
    /// In place of the letter just typed, whose key was held
    Swap {
        text: String,
    },
    /// Whole, from the clipboard or the emoji page
    Put {
        text: String,
    },
    Press {
        key: String,
        #[serde(default)]
        ctrl: bool,
        #[serde(default)]
        alt: bool,
        #[serde(default)]
        shift: bool,
        #[serde(default = "one")]
        times: u32,
    },
    /// One of the shell's own boxes is typed into from now on
    Local {
        #[serde(default)]
        field: Field,
        #[serde(default)]
        before: String,
        #[serde(default)]
        after: String,
    },
    /// From the emoji page
    Emoji {
        text: String,
    },
    /// Every emoji, once; and the recent ones
    Emojis,
    /// Those that fit some words, or the skin tones of one
    Find {
        text: String,
    },
    Tones {
        text: String,
    },
    /// A finger slid over the letters: where it was, where they are, and how wide one is
    Swipe {
        points: Vec<(f32, f32)>,
        keys: Vec<(char, f32, f32)>,
        wide: f32,
    },
    /// The text or the cursor in it changed without the keyboard
    Here {
        before: String,
        #[serde(default)]
        after: String,
    },
    /// Puts text on the clipboard; `secret` keeps it out of the recent ones
    Copy {
        text: String,
        #[serde(default)]
        secret: bool,
    },
    /// Pastes what is on the clipboard into what is typed into, or `text`, which goes on the clipboard first
    Paste {
        #[serde(default)]
        text: Option<String>,
    },
    /// Forgets the recent copies
    Unclip,
    /// How much of the screen's foot the keyboard covers, in points, 0 when it is away
    Covers {
        points: u32,
    },
    /// A key went down: what Settings wants felt and heard
    Down,
    /// A pulse for any other touch in the shell, within hard limits: at most 60 ms and 60 percent
    Buzz {
        ms: u32,
        strength: u32,
    },
    /// A finger was somewhere else on the screen, so the cursor may be too
    Moved,
    /// Voice typing into this box: begins, or with `on` false ends and keeps what was said
    Talk {
        #[serde(default = "yes")]
        on: bool,
    },
    /// Voice typing ends at once, and what wasn't typed yet is thrown away
    Hush,
    /// Back to the programs
    Away,
    Forget,
}

fn yes() -> bool {
    true
}

fn one() -> u32 {
    1
}

#[derive(Default, Deserialize)]
struct Queue {
    #[serde(default)]
    ops: Vec<serde_json::Value>,
}

/// The things in the file that are newer than `last`, in order. A file that is half written gives none; it will be
/// read again when it is whole.
pub fn newer(text: &str, last: &mut u64) -> Vec<(u64, Op)> {
    let queue: Queue = serde_json::from_str(text).unwrap_or_default();
    let mut out = Vec::new();
    for v in queue.ops {
        // One that makes no sense is passed over, not waited for
        let n = v.get("n").and_then(serde_json::Value::as_u64).unwrap_or(0);
        if n <= *last {
            continue;
        }
        *last = n;
        if let Ok(op) = serde_json::from_value(v) {
            out.push((n, op));
        }
    }
    out
}

/// Everything the keys depend on
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct State {
    /// A program wants typing
    pub on: bool,
    /// Goes up each time it asks
    pub asked: u32,
    /// What follows is about one of the shell's own boxes
    pub local: bool,
    pub kind: Kind,
    pub enter: String,
    pub lines: bool,
    pub private: bool,
    /// Keys can be felt or heard, so the shell says when one goes down
    pub feel: bool,
    /// Voice typing would work here
    pub talks: bool,
    /// It listens now
    pub talk: Option<Sign>,
    /// Why voice typing ended, if it wasn't asked to
    pub trouble: String,
    #[serde(flatten)]
    pub shown: Shown,
    /// The number of the last thing that was done
    pub done: u64,
}

/// The clipboard: what is on it, and the recent copies, the newest first
#[derive(Serialize)]
pub struct Clips<'a> {
    pub clips: Vec<&'a str>,
    pub clip: &'a str,
}

/// For the emoji page
#[derive(Serialize)]
pub struct Page<'a> {
    pub emoji: Vec<&'a str>,
    pub groups: Vec<usize>,
    pub recent: &'a [String],
}

#[derive(Serialize)]
pub struct Found {
    pub found: Vec<String>,
    pub asked: String,
}

/// Something to do in the shell's own box
#[derive(Serialize)]
pub struct Local<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub edit: Option<Edit<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub press: Option<Press<'a>>,
}

#[derive(Serialize)]
pub struct Edit<'a> {
    pub erase: usize,
    pub text: &'a str,
}

#[derive(Serialize)]
pub struct Press<'a> {
    pub key: &'a str,
    pub ctrl: bool,
    pub times: u32,
}

pub struct Places {
    pub queue: PathBuf,
    /// For osmund-mobile-keys: whether typing is wanted, and where the keyboard is
    pub wanted: PathBuf,
    pub settings: PathBuf,
    /// What /usr/lib/osmund/volume keeps
    pub volume: PathBuf,
    pub learned: PathBuf,
}

impl Places {
    pub fn from_env() -> Option<Self> {
        let home = PathBuf::from(env::var_os("HOME")?);
        let dir = |name: &str, usual: &str| {
            env::var_os(name)
                .filter(|v| !v.is_empty())
                .map_or_else(|| home.join(usual), PathBuf::from)
        };
        Some(Self {
            queue: PathBuf::from(env::var_os("XDG_RUNTIME_DIR")?).join("keyboard-queue.json"),
            wanted: PathBuf::from(env::var_os("XDG_RUNTIME_DIR")?).join("keys.json"),
            settings: dir("XDG_CONFIG_HOME", ".config").join("osmund/keyboard.json"),
            volume: dir("XDG_CONFIG_HOME", ".config").join("osmund/volume"),
            learned: dir("XDG_DATA_HOME", ".local/share").join("osmund/keyboard/learned.json"),
        })
    }

    pub fn read_settings(&self) -> crate::typist::Settings {
        fs::read_to_string(&self.settings)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_thing_is_done_once_and_in_order() {
        let mut last = 0;
        let first =
            r#"{"ops":[{"n":1,"op":"text","text":"a"},{"n":2,"op":"press","key":"erase"}]}"#;
        assert_eq!(newer(first, &mut last).len(), 2);
        assert_eq!(newer(first, &mut last).len(), 0);
        assert_eq!(newer(r#"{"ops":[{"n":2,"op":"pre"#, &mut last).len(), 0);
        let more = r#"{"ops":[{"n":2,"op":"press","key":"erase"},{"n":3,"op":"what"},{"n":4,"op":"away"}]}"#;
        assert!(matches!(newer(more, &mut last)[..], [(4, Op::Away)]));
        assert_eq!(last, 4);
    }
}

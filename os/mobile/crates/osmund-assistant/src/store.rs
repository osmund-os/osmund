//! The owner's choices, the key, and the log, each in a file only its owner can read.

use std::collections::VecDeque;
use std::env;
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::{said, Result};

#[derive(Clone)]
pub struct Places {
    pub home: PathBuf,
    pub config: PathBuf,
    pub data: PathBuf,
    /// Gone after a restart: the socket, the state file, and a recording while it is being heard
    pub runtime: PathBuf,
    /// Where the phone's other programs are
    pub helpers: PathBuf,
}

impl Places {
    pub fn from_env() -> Self {
        let var = |n| env::var_os(n).filter(|v| !v.is_empty()).map(PathBuf::from);
        let home = var("HOME").unwrap_or_else(|| "/".into());
        Self {
            config: var("XDG_CONFIG_HOME")
                .unwrap_or_else(|| home.join(".config"))
                .join("osmund"),
            data: var("XDG_DATA_HOME")
                .unwrap_or_else(|| home.join(".local/share"))
                .join("osmund"),
            // The buttons' program runs as root, outside the session
            runtime: var("XDG_RUNTIME_DIR").unwrap_or_else(|| "/run/osmund-phone".into()),
            helpers: var("OSMUND_HELPERS").unwrap_or_else(|| "/usr/lib/osmund".into()),
            home,
        }
    }
    pub fn socket(&self) -> PathBuf {
        self.runtime.join("assistant.sock")
    }
    pub fn state(&self) -> PathBuf {
        self.runtime.join("assistant.json")
    }
    fn settings(&self) -> PathBuf {
        self.config.join("assistant.json")
    }
    fn key(&self) -> PathBuf {
        self.config.join("assistant.key")
    }
    pub fn log(&self) -> PathBuf {
        self.data.join("assistant.log")
    }
}

/// A new file in place of the old one, whole or not at all.
pub fn replace(path: &Path, text: &str) -> std::io::Result<()> {
    replace_bytes(path, text.as_bytes())
}

pub fn replace_bytes(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
    }
    let fresh = path.with_extension("new");
    let _ = fs::remove_file(&fresh);
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&fresh)?
        .write_all(bytes)?;
    fs::rename(&fresh, path)
}

const FULL: &str = "It could not be saved. The phone's storage may be full";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// off, claude-code, claude-api or computer
    pub ai: String,
    pub model: String,
    /// The owner's own computer, by its Tailscale address
    pub computer: String,
    pub computer_model: String,
    /// The AI may be told what is on the screen
    pub screen: bool,
    /// It may use other apps: off, names (it is told what they say), or pictures (and may see them)
    pub apps: String,
    /// The Claude that uses apps. Its own choice, as it is asked at every step
    pub apps_model: String,
    /// off, computer, or the name of an engine in /usr/lib/osmund/speech
    pub speech: String,
    pub speech_computer: String,
    /// Short answers are said
    pub aloud: bool,
    /// By whom. Without a name, the first voice there is
    pub voice: String,
}

/// The latest Opus: what Anthropic suggests for most work.
pub const MODEL: &str = "claude-opus-5-6";
/// Suggested for using apps: half the price of Opus, and asked many times for one task.
pub const APPS_MODEL: &str = "claude-sonnet-5-6";
pub const MODELS: [(&str, &str); 4] = [
    (MODEL, "Opus 5.6"),
    ("claude-sonnet-5-6", "Sonnet 5.6"),
    ("claude-haiku-5-5", "Haiku 5.5"),
    ("claude-fable-5-2", "Fable 5.2"),
];

impl Default for Settings {
    fn default() -> Self {
        Self {
            ai: "off".into(),
            model: MODEL.into(),
            computer: String::new(),
            computer_model: String::new(),
            screen: false,
            apps: "off".into(),
            apps_model: APPS_MODEL.into(),
            speech: "off".into(),
            speech_computer: String::new(),
            aloud: false,
            voice: String::new(),
        }
    }
}

impl Settings {
    pub fn load(p: &Places) -> Self {
        fs::read(p.settings())
            .ok()
            .and_then(|t| serde_json::from_slice(&t).ok())
            .unwrap_or_default()
    }
    pub fn save(&self, p: &Places) -> Result<()> {
        replace(&p.settings(), &(json!(self).to_string() + "\n")).or_else(|_| said(FULL))
    }
    /// Changes one choice, if it is one there is.
    pub fn set(&mut self, name: &str, value: &Value, engines: &[String]) -> Result<()> {
        let v = value.as_str().unwrap_or("").trim().to_string();
        match name {
            "ai" if ["off", "claude-code", "claude-api", "computer"].contains(&v.as_str()) => {
                self.ai = v
            }
            "apps_model" if MODELS.iter().any(|m| m.0 == v) => self.apps_model = v,
            "model" if MODELS.iter().any(|m| m.0 == v) => self.model = v,
            "computer" => self.computer = if v.is_empty() { v } else { own_computer(&v)? },
            "speech_computer" => {
                self.speech_computer = if v.is_empty() { v } else { own_computer(&v)? }
            }
            "computer_model" if v.len() <= 120 && !v.chars().any(char::is_control) => {
                self.computer_model = v
            }
            "screen" => self.screen = value == true,
            "aloud" => self.aloud = value == true,
            "voice" if (1..=20).contains(&v.len()) && v.bytes().all(|b| b.is_ascii_lowercase()) => {
                self.voice = v
            }
            "apps" if ["off", "names", "pictures"].contains(&v.as_str()) => self.apps = v,
            "speech" if v == "off" || v == "computer" || engines.contains(&v) => self.speech = v,
            _ => return said("That is not a choice there is"),
        }
        Ok(())
    }
}

/// An address on the owner's own Tailscale network, or on this phone. Nothing else: the words go there
/// without a certificate, and Tailscale is what keeps them private on the way.
pub fn own_computer(typed: &str) -> Result<String> {
    let t = typed.trim().trim_end_matches('/');
    let t = t.strip_suffix("/v1").unwrap_or(t);
    let (scheme, rest) = t.split_once("://").unwrap_or(("http", t));
    let wrong = || {
        said("That needs your computer's Tailscale address, like 100.101.102.103:8080 or desk.tail1234.ts.net:8080")
    };
    let fine = |c: char| c.is_ascii_alphanumeric() || ".-:[]".contains(c);
    if !["http", "https"].contains(&scheme) || rest.is_empty() || !rest.chars().all(fine) {
        return wrong();
    }
    let (host, port) = if let Some(v6) = rest.strip_prefix('[') {
        let Some((h, p)) = v6.split_once(']') else {
            return wrong();
        };
        (h, p.strip_prefix(':'))
    } else {
        rest.split_once(':')
            .map_or((rest, None), |(h, p)| (h, Some(p)))
    };
    if port.is_some_and(|p| p.parse::<u16>().is_err()) {
        return wrong();
    }
    let ours = match host.parse::<std::net::IpAddr>() {
        Ok(std::net::IpAddr::V4(a)) => {
            a.is_loopback() || (a.octets()[0] == 100 && a.octets()[1] & 0xc0 == 64)
        }
        Ok(std::net::IpAddr::V6(a)) => {
            a.is_loopback() || a.segments()[..3] == [0xfd7a, 0x115c, 0xa1e0]
        }
        Err(_) => host
            .to_ascii_lowercase()
            .strip_suffix(".ts.net")
            .is_some_and(|n| !n.is_empty()),
    };
    if ours {
        Ok(format!("{scheme}://{rest}"))
    } else {
        wrong()
    }
}

pub fn key(p: &Places) -> Option<String> {
    fs::read_to_string(p.key())
        .ok()
        .map(|k| k.trim().to_string())
        .filter(|k| !k.is_empty())
}

pub fn set_key(p: &Places, typed: &str) -> Result<()> {
    let k = typed.trim();
    if k.is_empty() {
        return match fs::remove_file(p.key()) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                said("The key could not be removed")
            }
            _ => Ok(()),
        };
    }
    if !k.starts_with("sk-ant-")
        || k.len() > 300
        || !k
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return said("That is not an Anthropic API key. It starts with sk-ant-");
    }
    replace(&p.key(), &format!("{k}\n")).or_else(|_| said(FULL))
}

const KEPT: usize = 400;

/// Adds a line to the log: when, what sort, and the words.
pub fn note(p: &Places, kind: &str, words: &str) {
    let at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let line =
        json!({"at": at, "kind": kind, "text": crate::one_line(words, 500)}).to_string() + "\n";
    let path = p.log();
    if let Some(d) = path.parent() {
        let _ = DirBuilder::new().recursive(true).mode(0o700).create(d);
    }
    let f = OpenOptions::new()
        .append(true)
        .create(true)
        .mode(0o600)
        .open(&path);
    if let Ok(mut f) = f {
        let _ = f.write_all(line.as_bytes());
        // Now and then the oldest go
        if f.metadata().is_ok_and(|m| m.len() > 200_000) {
            let last = lines(p, KEPT)
                .iter()
                .rev()
                .map(|v| format!("{v}\n"))
                .collect::<String>();
            let _ = replace(&path, &last);
        }
    }
}

/// The last lines of the log, newest first.
pub fn lines(p: &Places, most: usize) -> Vec<Value> {
    let text = fs::read_to_string(p.log()).unwrap_or_default();
    let mut last: VecDeque<Value> = VecDeque::new();
    for v in text.lines().filter_map(|l| serde_json::from_str(l).ok()) {
        if last.len() == most {
            last.pop_back();
        }
        last.push_front(v);
    }
    last.into()
}

pub fn clear_log(p: &Places) -> Result<()> {
    match fs::remove_file(p.log()) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => said("The log could not be cleared"),
        _ => Ok(()),
    }
}

//! Camera and microphone access: the user decides once per app and kind, in OSmund's own
//! form, and the answer is remembered in `~/.config/osmund/mac-aot/privacy` (reading legacy
//! `~/.config/obuntu-mac/privacy` as a fallback).

use super::util::{class, lock, send, text};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Mutex;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Camera,
    Microphone,
}

impl Kind {
    fn key(self) -> &'static str {
        match self {
            Kind::Camera => "camera",
            Kind::Microphone => "microphone",
        }
    }
}

// AVAuthorizationStatus
pub const NOT_DETERMINED: i64 = 0;
pub const DENIED: i64 = 2;
pub const AUTHORIZED: i64 = 3;

fn config_root() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".config"))
}

fn env_override_store() -> Option<PathBuf> {
    std::env::var_os("OSMUND_MAC_PRIVACY_FILE")
        .or_else(|| std::env::var_os("OBUNTU_MAC_PRIVACY_FILE"))
        .map(PathBuf::from)
}

fn store() -> PathBuf {
    env_override_store().unwrap_or_else(|| config_root().join("osmund/mac-aot/privacy"))
}

fn legacy_store() -> PathBuf {
    config_root().join("obuntu-mac/privacy")
}

/// `(identity remembered with the answer, name shown to the user)` of the running app.
fn app() -> (String, String) {
    let name = obuntu_bridge_audio::backend::app_name().to_string();
    let bundle = send(class("NSBundle"), "mainBundle", &[]);
    let id = text(send(bundle, "bundleIdentifier", &[]));
    (if id.is_empty() { name.clone() } else { id }, name)
}

static STORE_LOCK: Mutex<()> = Mutex::new(());

/// Lines of `app <tab> kind <tab> allow|deny`.
fn read() -> Vec<(String, String, bool)> {
    let text = if let Some(explicit) = env_override_store() {
        std::fs::read_to_string(explicit).unwrap_or_default()
    } else {
        std::fs::read_to_string(store())
            .or_else(|_| std::fs::read_to_string(legacy_store()))
            .unwrap_or_default()
    };
    let line = |l: &str| {
        let mut p = l.split('\t');
        Some((p.next()?.to_string(), p.next()?.to_string(), p.next()? == "allow"))
    };
    text.lines().filter_map(line).collect()
}

fn remembered(kind: Kind) -> Option<bool> {
    let _g = lock(&STORE_LOCK);
    let (id, _) = app();
    read().into_iter().find(|(a, k, _)| *a == id && k == kind.key()).map(|(_, _, allow)| allow)
}

fn remember(kind: Kind, allow: bool) {
    let _g = lock(&STORE_LOCK);
    let (id, _) = app();
    let mut all = read();
    all.retain(|(a, k, _)| !(*a == id && k == kind.key()));
    all.push((id, kind.key().to_string(), allow));
    let lines: String = all.iter().map(|(a, k, v)| format!("{a}\t{k}\t{}\n", if *v { "allow" } else { "deny" })).collect();
    let path = store();
    let written = path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|_| std::fs::write(&path, lines));
    if let Err(e) = written {
        eprintln!("[media] could not remember the {} answer: {e}", kind.key());
    }
}

/// `AVAuthorizationStatus` for this app.
pub fn status(kind: Kind) -> i64 {
    match remembered(kind) {
        Some(true) => AUTHORIZED,
        Some(false) => DENIED,
        None => NOT_DETERMINED,
    }
}

/// Asks the user, unless they already answered, and waits for the answer.
pub fn request(kind: Kind) -> bool {
    if let Some(answer) = remembered(kind) {
        return answer;
    }
    let (_, name) = app();
    let noun = kind.key();
    let form = Command::new("obuntu-form")
        .args(["--confirm", &format!("Allow {name} to use your {noun}?"), &format!("{name} wants to use your {noun}. You can change this later in Privacy settings."), "Allow"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    match form.ok().and_then(|s| s.code()) {
        Some(code @ (0 | 1)) => {
            remember(kind, code == 0);
            code == 0
        }
        // Nobody could be asked: refuse now and leave the question open.
        _ => false,
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// Points the store at a scratch file with the given answers, so no test asks the user or
    /// touches their settings. Returns the guard that keeps tests from sharing it.
    pub fn answers(list: &[(Kind, bool)]) -> std::sync::MutexGuard<'static, ()> {
        static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
        let guard = lock(&ONE_AT_A_TIME);
        let path = std::env::temp_dir().join(format!("obuntu-privacy-{}", std::process::id()));
        std::env::set_var("OBUNTU_MAC_PRIVACY_FILE", &path);
        let _ = std::fs::remove_file(&path);
        for (k, allow) in list {
            remember(*k, *allow);
        }
        guard
    }

    #[test]
    fn answers_are_kept_per_kind_and_not_asked_again() {
        crate::tests::syms();
        let _g = answers(&[(Kind::Microphone, false)]);
        assert_eq!((status(Kind::Camera), status(Kind::Microphone)), (NOT_DETERMINED, DENIED));
        assert!(!request(Kind::Microphone));
        remember(Kind::Camera, true);
        remember(Kind::Microphone, true);
        assert!(request(Kind::Camera) && request(Kind::Microphone));
        assert_eq!(std::fs::read_to_string(store()).unwrap().lines().count(), 2);
    }
}

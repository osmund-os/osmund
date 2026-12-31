//! File names as Flea writes them, and as people read them.
//!
//! A name that is no proper text comes from Flea as what can be read of it, a zero character, and its
//! bytes in hex. The shell can't hold a zero character, so between us and the shell it is `MARK`.

use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

const MARK: char = '\u{e000}';

fn bytes(hex: &str) -> Option<Vec<u8>> {
    if hex.is_empty() || hex.len() % 2 == 1 || !hex.is_ascii() {
        return None;
    }
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).ok())
        .collect()
}

/// The exact bytes of a marked name, or nothing for an ordinary one.
fn exact(name: &str) -> Option<Vec<u8>> {
    let (shown, hex) = name.rsplit_once(MARK)?;
    let raw = bytes(hex)?;
    (String::from_utf8_lossy(&raw) == shown).then_some(raw)
}

/// From Flea to the shell.
pub fn from_flea(text: &str) -> String {
    text.replace('\0', "\u{e000}")
}

/// From the shell to Flea.
pub fn to_flea(path: &str) -> String {
    path.split('/')
        .map(|part| match (exact(part), part.rsplit_once(MARK)) {
            (Some(_), Some((shown, hex))) => format!("{shown}\0{hex}"),
            _ => part.to_string(),
        })
        .collect::<Vec<_>>()
        .join("/")
}

/// The real path of what the shell names.
pub fn real(path: &str) -> PathBuf {
    let mut out = Vec::new();
    for (i, part) in path.split('/').enumerate() {
        if i > 0 {
            out.push(b'/');
        }
        match exact(part) {
            Some(raw) => out.extend(raw),
            None => out.extend(part.as_bytes()),
        }
    }
    PathBuf::from(OsStr::from_bytes(&out))
}

fn mark(part: &[u8]) -> String {
    match std::str::from_utf8(part) {
        Ok(text) => text.to_string(),
        Err(_) => {
            let hex: String = part.iter().map(|b| format!("{b:02x}")).collect();
            format!("{}{MARK}{hex}", String::from_utf8_lossy(part))
        }
    }
}

/// What the shell calls a real path.
pub fn tell(path: &Path) -> String {
    path.as_os_str()
        .as_bytes()
        .split(|b| *b == b'/')
        .map(mark)
        .collect::<Vec<_>>()
        .join("/")
}

/// A name for people: on one line, without the mark.
pub fn shown(name: &str) -> String {
    let name = match (exact(name), name.rsplit_once(MARK)) {
        (Some(_), Some((text, _))) => text,
        _ => name,
    };
    name.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

/// The last part of a path.
pub fn last(path: &str) -> &str {
    path.trim_end_matches('/').rsplit('/').next().unwrap_or("")
}

/// Everything before the last part.
pub fn parent(path: &str) -> &str {
    match path.trim_end_matches('/').rsplit_once('/') {
        Some(("", _)) | None => "/",
        Some((up, _)) => up,
    }
}

/// A path as an address a browser takes.
pub fn url(path: &Path) -> String {
    format!("file://{}", percent(path.as_os_str().as_bytes()))
}

pub fn percent(raw: &[u8]) -> String {
    raw.iter()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' => {
                char::from(*b).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

pub fn unpercent(text: &str) -> Vec<u8> {
    let raw = text.as_bytes();
    let (mut out, mut i) = (Vec::new(), 0);
    while i < raw.len() {
        let hex = raw
            .get(i + 1..i + 3)
            .and_then(|h| std::str::from_utf8(h).ok());
        match (raw[i], hex.and_then(|h| u8::from_str_radix(h, 16).ok())) {
            (b'%', Some(b)) => {
                out.push(b);
                i += 3;
            }
            (b, _) => {
                out.push(b);
                i += 1;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_that_is_no_text_keeps_its_bytes() {
        let path = Path::new(OsStr::from_bytes(b"/home/a/bad\xff.txt"));
        let told = tell(path);
        assert!(!told.contains('\0'));
        assert_eq!(real(&told), path);
        assert_eq!(shown(last(&told)), "bad\u{fffd}.txt");
        assert_eq!(
            to_flea(&told),
            "/home/a/bad\u{fffd}.txt\u{0}626164ff2e747874"
        );
        assert_eq!(from_flea(&to_flea(&told)), told);
    }

    #[test]
    fn odd_names_stay_as_they_are() {
        for name in [
            "a b'c\"d.txt",
            "new\nline",
            "smile \u{1f600}",
            "\u{e000}",
            "x\u{e000}zz",
            "50%41",
        ] {
            let path = format!("/h/{name}");
            assert_eq!(real(&path), Path::new(&path));
            assert_eq!(to_flea(&path), path);
            assert_eq!(unpercent(&percent(path.as_bytes())), path.as_bytes());
        }
        assert_eq!(shown("new\nline"), "new line");
        assert_eq!(
            (parent("/a/b"), parent("/a"), last("/a/b/")),
            ("/a", "/", "b")
        );
    }
}

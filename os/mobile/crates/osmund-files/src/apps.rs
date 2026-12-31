//! Finding an app for a file, starting it, and passing files on.

use std::fs;
use std::io::Write;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::{json, Value};

use crate::names;

fn shares() -> Vec<PathBuf> {
    let home = std::env::var("HOME").unwrap_or_default();
    let own = std::env::var("XDG_DATA_HOME").unwrap_or_else(|_| format!("{home}/.local/share"));
    let all =
        std::env::var("XDG_DATA_DIRS").unwrap_or_else(|_| "/usr/local/share:/usr/share".into());
    std::iter::once(own)
        .chain(all.split(':').map(String::from))
        .map(PathBuf::from)
        .collect()
}

/// What kind of file a name says it is, from the system's own list.
fn mime(name: &str) -> Option<String> {
    let name = name.to_lowercase();
    let mut best: Option<(usize, String)> = None;
    for s in shares() {
        let list = fs::read_to_string(s.join("mime/globs2")).unwrap_or_default();
        for l in list.lines().filter(|l| !l.starts_with('#')) {
            let mut p = l.splitn(3, ':').skip(1);
            let (Some(kind), Some(glob)) = (p.next(), p.next()) else {
                continue;
            };
            let Some(end) = glob.split(':').next().and_then(|g| g.strip_prefix('*')) else {
                continue;
            };
            if name.ends_with(&end.to_lowercase()) && best.as_ref().is_none_or(|b| b.0 < end.len())
            {
                best = Some((end.len(), kind.to_string()));
            }
        }
    }
    best.map(|b| b.1)
}

pub struct App {
    pub name: String,
    words: Vec<String>,
}

/// The words of an Exec line, by the desktop entry rules. No shell ever reads it.
fn words(line: &str) -> Vec<String> {
    let (mut out, mut word, mut quoted, mut any) = (Vec::new(), String::new(), false, false);
    let mut c = line.chars();
    while let Some(ch) = c.next() {
        match ch {
            '"' => {
                quoted = !quoted;
                any = true;
            }
            '\\' if quoted => word.extend(c.next()),
            ' ' if !quoted => {
                if any || !word.is_empty() {
                    out.push(std::mem::take(&mut word));
                }
                any = false;
            }
            _ => word.push(ch),
        }
    }
    if any || !word.is_empty() {
        out.push(word);
    }
    out
}

fn entry(text: &str, kind: Option<&str>) -> Option<App> {
    let body = text.split("[Desktop Entry]").nth(1)?.split("\n[").next()?;
    let field = |key: &str| {
        body.lines()
            .find_map(|l| l.strip_prefix(key)?.strip_prefix('='))
    };
    if field("Terminal") == Some("true") || field("Hidden") == Some("true") {
        return None;
    }
    if kind.is_some_and(|k| !field("MimeType").unwrap_or("").split(';').any(|m| m == k)) {
        return None;
    }
    let words = words(field("Exec")?);
    // Only one that takes files can open this
    words
        .iter()
        .any(|w| ["%f", "%F", "%u", "%U"].contains(&w.as_str()))
        .then_some(())?;
    Some(App {
        name: field("Name").unwrap_or("an app").into(),
        words,
    })
}

/// The app for a file: the one chosen for its kind, or the first that says it can.
pub fn find(name: &str) -> Option<App> {
    let kind = mime(name)?;
    let home = std::env::var("HOME").unwrap_or_default();
    let mut lists = vec![
        PathBuf::from(home).join(".config/mimeapps.list"),
        "/etc/xdg/mimeapps.list".into(),
    ];
    lists.extend(
        shares()
            .iter()
            .map(|s| s.join("applications/mimeapps.list")),
    );
    for l in lists {
        let text = fs::read_to_string(l).unwrap_or_default();
        let part = text
            .split("[Default Applications]")
            .nth(1)
            .and_then(|p| p.split("\n[").next());
        let picks = part.and_then(|p| {
            p.lines()
                .find_map(|l| l.strip_prefix(&kind)?.strip_prefix('='))
        });
        for id in picks
            .unwrap_or("")
            .split(';')
            .filter(|i| !i.is_empty() && !i.contains('/'))
        {
            let found = shares()
                .iter()
                .find_map(|s| fs::read_to_string(s.join("applications").join(id)).ok());
            if let Some(a) = found.and_then(|t| entry(&t, None)) {
                return Some(a);
            }
        }
    }
    for s in shares() {
        let mut all: Vec<_> = fs::read_dir(s.join("applications"))
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .collect();
        all.sort();
        for f in all
            .iter()
            .filter(|f| f.extension().is_some_and(|e| e == "desktop"))
        {
            if let Some(a) = fs::read_to_string(f)
                .ok()
                .and_then(|t| entry(&t, Some(&kind)))
            {
                return Some(a);
            }
        }
    }
    None
}

impl App {
    fn line(&self, path: &Path) -> Vec<std::ffi::OsString> {
        let mut out = Vec::new();
        for w in &self.words {
            match w.as_str() {
                "%f" | "%F" => out.push(path.into()),
                "%u" | "%U" => out.push(names::url(path).into()),
                w if w.len() == 2 && w.starts_with('%') => {}
                w => out.push(w.replace("%%", "%").into()),
            }
        }
        out
    }

    pub fn open(&self, path: &Path) -> Result<(), String> {
        let line = self.line(path);
        let mut child = Command::new(&line[0])
            .args(&line[1..])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            // It stays when we go
            .process_group(0)
            .spawn()
            .map_err(|_| format!("{} didn't start", self.name))?;
        std::thread::spawn(move || child.wait());
        Ok(())
    }
}

/// The user's other devices that files can go to.
pub fn devices() -> Value {
    let out = Command::new("tailscale")
        .args(["status", "--json"])
        .output();
    let v: Value = out
        .ok()
        .and_then(|o| serde_json::from_slice(&o.stdout).ok())
        .unwrap_or(Value::Null);
    if v["BackendState"] != "Running" {
        return json!({ "on": false, "devices": [] });
    }
    let own = &v["Self"]["UserID"];
    let mut all: Vec<Value> = v["Peer"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(_, p)| p)
        // Tailscale only takes files between one person's own devices
        .filter(|p| p["Online"] == true && p["UserID"] == *own)
        .filter_map(|p| {
            Some(json!({ "name": p["HostName"].as_str()?, "to": p["TailscaleIPs"][0].as_str()? }))
        })
        .collect();
    all.sort_by_key(|d| d["name"].as_str().unwrap_or("").to_lowercase());
    json!({ "on": true, "devices": all })
}

pub fn send(paths: &[PathBuf], to: &str) -> Result<(), String> {
    if !to
        .chars()
        .all(|c| c.is_ascii_hexdigit() || c == '.' || c == ':')
        || to.is_empty()
    {
        return Err("That device isn't known".into());
    }
    let to = if to.contains(':') {
        format!("[{to}]:")
    } else {
        format!("{to}:")
    };
    let out = Command::new("tailscale")
        .args(["file", "cp", "--"])
        .args(paths)
        .arg(to)
        .output();
    match out {
        Ok(o) if o.status.success() => Ok(()),
        Ok(o) if String::from_utf8_lossy(&o.stderr).contains("ccess denied") => {
            Err("Tailscale doesn't let this phone's user send files yet".into())
        }
        _ => Err("It wasn't sent. The other device may be off".into()),
    }
}

/// Files on the clipboard, for another app to paste.
pub fn clip(paths: &[PathBuf]) -> Result<(), String> {
    let no = |_| "Copying didn't work".to_string();
    let mut child = Command::new("wl-copy")
        .args(["--type", "text/uri-list"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(no)?;
    let list: String = paths
        .iter()
        .map(|p| format!("{}\r\n", names::url(p)))
        .collect();
    child
        .stdin
        .take()
        .map_or(Ok(()), |mut i| i.write_all(list.as_bytes()))
        .map_err(no)?;
    match child.wait() {
        Ok(s) if s.success() => Ok(()),
        _ => Err("Copying didn't work".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_app_gets_the_file_and_no_shell() {
        let text = "[Desktop Entry]\nName=View\nExec=\"/opt/my app/run\" --new %U %i\nMimeType=a/b;c/d;\n[Desktop Action x]\nExec=evil\n";
        let a = entry(text, Some("c/d")).unwrap();
        assert_eq!(
            a.line(Path::new("/h/$(x) \"y\";.b")),
            [
                "/opt/my app/run",
                "--new",
                "file:///h/%24%28x%29%20%22y%22%3B.b"
            ]
        );
        assert!(entry(text, Some("c")).is_none());
        assert!(entry("[Desktop Entry]\nExec=thing\nMimeType=a/b;\n", Some("a/b")).is_none());
    }
}

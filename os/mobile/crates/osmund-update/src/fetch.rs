//! Getting an update from OSmund's releases. Nothing that comes from there is believed: the list's signature and
//! the hashes decide. curl does the talking, as it does for the rest of the phone.

use std::fs::{self, File};
use std::io::Cursor;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::thread::sleep;
use std::time::Duration;

use serde_json::Value;

use crate::bundle::{self, LONGEST_HEAD};
use crate::state::{seconds, Waiting};
use crate::work::Worker;
use crate::{said, Problem, Result};

const FEED: &str = "https://api.github.com/repos/osmund-os/osmund/releases?per_page=30";
const OFFLINE: &str = "No internet, or OSmund's page does not answer. Try again later";

fn curl(url: &str, to: &Path, most: u64, go_on: bool) -> Result<Child> {
    // Only tests set this, in the service's own environment
    let how = std::env::var("OSMUND_UPDATE_PROTOCOL").unwrap_or_else(|_| "=https".into());
    let mut c = Command::new("curl");
    c.args(["--fail", "--silent", "--show-error", "--location"])
        .args(["--proto", &how, "--proto-redir", &how])
        .args(["--max-redirs", "5", "--connect-timeout", "15"])
        .args(["--speed-limit", "500", "--speed-time", "60"])
        .args(["--max-filesize", &most.to_string()])
        .args(["--user-agent", "osmund-update/1"])
        .arg("--output")
        .arg(to);
    if go_on {
        c.args(["--continue-at", "-"]);
    }
    c.arg("--")
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .spawn()
        .map_err(|_| Problem("The phone can't download anything: curl is missing".into()))
}

fn small(w: &Worker, url: &str, most: u64) -> Result<Vec<u8>> {
    let to = w.p.kept().join("look.part");
    let _ = fs::remove_file(&to);
    let good = curl(url, &to, most, false)?
        .wait()
        .is_ok_and(|s| s.success());
    let bytes = fs::read(&to).ok().filter(|b| b.len() as u64 <= most);
    let _ = fs::remove_file(&to);
    match bytes {
        Some(b) if good => Ok(b),
        _ => said(OFFLINE),
    }
}

/// Looks for the newest update for this phone, and reads its signed list. Nothing else is fetched.
pub fn look(w: &mut Worker) -> Result<()> {
    if w.keys.is_empty() && w.pqc_keys.is_empty() {
        return said("This phone has no key to check updates with yet, so it can't take any");
    }
    w.busy("search", 0.0);
    let feed = std::env::var("OSMUND_UPDATE_FEED").unwrap_or_else(|_| FEED.into());
    let list: Value =
        serde_json::from_slice(&small(w, &feed, 8 << 20)?).map_err(|_| Problem(OFFLINE.into()))?;
    let installed = w.p.installed().number;
    let mut best: Option<Waiting> = None;
    // Newest first, and one that can't be put on this phone is passed over for the one before it
    for release in list.as_array().into_iter().flatten().take(10) {
        let tag = release["tag_name"].as_str().unwrap_or("");
        let url = |ending: &str| {
            release["assets"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|a| {
                    a["name"]
                        .as_str()
                        .is_some_and(|n| n == format!("osmund-mobile-{}{ending}", w.phone_name()))
                })
                .and_then(|a| a["browser_download_url"].as_str())
                .map(str::to_string)
        };
        let (Some(head), Some(whole)) = (url(".update-list"), url(".update")) else {
            continue;
        };
        if !tag.starts_with("mobile-v") {
            continue;
        }
        let bytes = small(w, &head, LONGEST_HEAD)?;
        let Ok(h) = bundle::read_head_hybrid(&mut Cursor::new(&bytes), &w.keys, &w.pqc_keys) else {
            continue;
        };
        let m = h.manifest;
        if w.suits(&m) == Ok(true)
            && m.number > installed
            && best.as_ref().is_none_or(|b| m.number > b.number)
        {
            best = Some(Waiting {
                number: m.number,
                name: m.name,
                notes: m.notes,
                size: h.length + m.packed.size,
                url: whole,
                ..Waiting::default()
            });
        }
    }
    w.state.looked = seconds();
    // One that is here already, from a file or from an earlier look, is not thrown away for the same one
    let have = w.state.waiting.as_ref();
    let same = have.is_some_and(|h| {
        h.ready
            && (h.file || best.as_ref().is_some_and(|b| b.number == h.number))
            && best.as_ref().is_none_or(|b| b.number <= h.number)
    });
    if !same {
        let _ = fs::remove_file(w.bundle());
        w.state.waiting = best;
    }
    w.state.save(&w.p)
}

/// Fetches what was found, going on where it stopped the last time.
pub fn get(w: &mut Worker) -> Result<()> {
    let Some(found) = w.state.waiting.clone() else {
        return said("There is no update to get");
    };
    if found.ready {
        return Ok(());
    }
    let part = w.p.kept().join(format!("get-{}.part", found.number));
    for e in fs::read_dir(w.p.kept())?.flatten() {
        let name = e.file_name();
        if name.to_string_lossy().ends_with(".part") && e.path() != part {
            let _ = fs::remove_file(e.path());
        }
    }
    let asked = w.p.run().join("updates-stop");
    let _ = fs::remove_file(&asked);
    let size = |p: &Path| fs::metadata(p).map_or(0, |m| m.len());
    if size(&part) >= found.size {
        let _ = fs::remove_file(&part);
    }
    w.busy("get", 0.0);
    let mut child = curl(&found.url, &part, found.size, true)?;
    let good = loop {
        if let Some(s) = child.try_wait()? {
            break s.success();
        }
        if asked.exists() {
            let _ = child.kill();
            let _ = child.wait();
            let _ = fs::remove_file(&asked);
            return said("Stopped. What was fetched is kept for the next time");
        }
        #[allow(clippy::cast_precision_loss)]
        w.busy("get", size(&part) as f64 / found.size.max(1) as f64);
        sleep(Duration::from_millis(500));
    };
    if !good {
        return said("The download stopped. Try again, and it goes on from there");
    }
    File::open(&part)?.sync_all()?;
    w.accept(&part, false)?;
    if w.state
        .waiting
        .as_ref()
        .is_some_and(|n| n.number != found.number)
    {
        return said("Something else came than what was asked for");
    }
    Ok(())
}

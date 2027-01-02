//! Making an update, on a computer: a folder that looks like the phone's root, a few rules, and a key.

use std::collections::BTreeSet;
use std::fs;
use std::io::{Seek, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use ed25519_dalek::pkcs8::DecodePrivateKey;
use ed25519_dalek::SigningKey;
use flate2::{write::GzEncoder, Compression};
use serde::Deserialize;

use crate::bundle::{self, may, Entry, From, Manifest, Packed};
use crate::{disk, said, Problem, Result};

/// os/mobile/image/update-rules.json
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Rules {
    /// What a change needs, by how the path begins. The first that fits counts
    pub needs: Vec<(String, String)>,
    pub folders: Vec<String>,
    pub start: Vec<String>,
    /// Left out if the program is not in this update
    pub tries: Vec<String>,
    /// Paths that belong to the boot image, the person or this one phone
    pub leave: Vec<String>,
}

pub struct Making<'a> {
    pub root: &'a Path,
    pub rules: &'a Rules,
    /// The repository's own folder of settings files, whose history says what was once shipped
    pub history: Option<&'a Path>,
    pub number: u64,
    pub name: String,
    pub phones: Vec<String>,
    pub from: u64,
    pub made: i64,
    pub notes: Vec<String>,
}

fn walk(dir: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
    let mut all: Vec<_> = fs::read_dir(dir)?.collect::<std::io::Result<_>>()?;
    all.sort_by_key(fs::DirEntry::file_name);
    for e in all {
        let m = fs::metadata(e.path())
            .map_err(|_| Problem(format!("{} leads nowhere", e.path().display())))?;
        if m.is_dir() {
            walk(&e.path(), out)?;
        } else {
            out.push(e.path());
        }
    }
    Ok(())
}

/// Every version this file ever had, by its hash.
fn once(history: &Path, path: &str) -> Vec<String> {
    let git = |args: &[&str]| {
        Command::new("git")
            .arg("-C")
            .arg(history)
            .args(args)
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| o.stdout)
    };
    let list = git(&["log", "--format=%H", "--", path]).unwrap_or_default();
    let mut out = BTreeSet::new();
    for c in String::from_utf8_lossy(&list).lines() {
        if let Some(b) = git(&["show", &format!("{c}:./{path}")]) {
            if let Ok((_, h)) = disk::pour(&mut b.as_slice(), &mut std::io::sink()) {
                out.insert(h);
            }
        }
    }
    out.into_iter().collect()
}

pub fn key(pem: &str) -> Result<SigningKey> {
    SigningKey::from_pkcs8_pem(pem.trim()).map_err(|_| {
        Problem("That is no Ed25519 key as openssl makes them (-----BEGIN PRIVATE KEY-----)".into())
    })
}

/// Reads a file of an update and keeps nothing.
pub fn through(f: &Entry, from: From) -> Result<(u64, String)> {
    match from {
        From::Packed(mut r) => Ok(disk::pour(&mut r, &mut std::io::sink())?),
        From::Same(_) => Ok((f.size, f.sha256.clone())),
    }
}

/// Writes the update to `to`, and its signed list alone beside it, which is what a phone looks at first.
pub fn make(m: &Making, keys: &[SigningKey], to: &Path) -> Result<Manifest> {
    let mut files = Vec::new();
    walk(m.root, &mut files)?;
    let packed = disk::beside(to, "packed");
    let mut zip = GzEncoder::new(fs::File::create(&packed)?, Compression::best());
    let mut entries = Vec::new();
    let mut had = BTreeSet::new();
    for at in files {
        let path = at
            .strip_prefix(m.root)
            .ok()
            .and_then(Path::to_str)
            .ok_or_else(|| Problem(format!("{} has a strange name", at.display())))?
            .to_string();
        let left = |l: &String| {
            path == *l
                || (l.ends_with('/') && path.starts_with(l.as_str()))
                || path.ends_with(".orig")
        };
        if m.rules.leave.iter().any(left) {
            continue;
        }
        if !may(&path) {
            return said(format!("{path} is not for an update: say so in the rules"));
        }
        let mut f = fs::File::open(&at)?;
        let run = f.metadata()?.permissions().mode() & 0o100 != 0;
        let (size, sha256) = disk::pour(&mut f, &mut std::io::sink())?;
        // A library often has several names
        if had.insert(sha256.clone()) {
            f.rewind()?;
            disk::pour(&mut f, &mut zip)?;
        }
        if let Some(k) = bundle::kernel_of(&path) {
            if !bundle::is_for_kernel(&fs::read(&at)?, k) {
                return said(format!("{path} was not built for the kernel it is under"));
            }
        }
        let needs = m
            .rules
            .needs
            .iter()
            .find(|(start, _)| path.starts_with(start))
            .map_or(String::new(), |(_, n)| n.clone());
        let was = match m.history {
            Some(h) if path.starts_with("etc/") => once(h, &path),
            _ => Vec::new(),
        };
        entries.push(Entry {
            path,
            size,
            sha256,
            mode: if run { 0o755 } else { 0o644 },
            needs,
            was,
        });
    }
    zip.finish()?.sync_all()?;
    // The drivers of each kernel there are some for
    let kernels: BTreeSet<String> = entries
        .iter()
        .filter_map(|f| bundle::kernel_of(&f.path))
        .map(|k| format!("usr/lib/modules/{k}/extra"))
        .collect();
    let has = |p: &str| entries.iter().any(|f| f.path == p);
    let manifest = Manifest {
        format: 1,
        phones: m.phones.clone(),
        number: m.number,
        name: m.name.clone(),
        from: m.from,
        made: m.made,
        notes: m.notes.clone(),
        packed: Packed {
            size: fs::metadata(&packed)?.len(),
            sha256: disk::hash(&packed)?,
        },
        folders: m
            .rules
            .folders
            .iter()
            .filter(|d| entries.iter().any(|f| f.path.starts_with(&format!("{d}/"))))
            .cloned()
            .chain(kernels)
            .collect(),
        start: m
            .rules
            .start
            .iter()
            .filter(|s| {
                s.split(' ')
                    .next()
                    .is_some_and(|u| has(&format!("etc/systemd/system/{u}")))
            })
            .cloned()
            .collect(),
        tries: m
            .rules
            .tries
            .iter()
            .filter(|t| t.split(' ').next().is_some_and(has))
            .cloned()
            .collect(),
        files: entries,
    };
    manifest.check()?;
    let list = serde_json::to_vec(&manifest).map_err(|e| Problem(e.to_string()))?;
    if list.len() > bundle::LONGEST_LIST {
        return said("There are too many files in this update");
    }
    let head = bundle::head(&list, keys);
    let mut out = fs::File::create(to)?;
    out.write_all(&head)?;
    std::io::copy(&mut fs::File::open(&packed)?, &mut out)?;
    out.sync_all()?;
    fs::write(to.with_extension("update-list"), &head)?;
    fs::remove_file(&packed)?;
    // Read back the way a phone does
    let public: Vec<_> = keys.iter().map(SigningKey::verifying_key).collect();
    bundle::check(to, &public)?.unpack(through)?;
    Ok(manifest)
}

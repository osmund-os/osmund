//! How an update lies on the disk.
//!
//! ```text
//! /usr/lib/osmund-system/trees/12/manifest.json
//! /usr/lib/osmund-system/trees/12/files/usr/local/bin/osmund-clock
//! /usr/lib/osmund-system/now -> trees/12
//! /usr/local/bin/osmund-clock -> ../../lib/osmund-system/now/files/usr/local/bin/osmund-clock
//! ```
//!
//! Every installed name is a link that goes through `now`, so giving `now` another target changes all of them in
//! one rename. Everything before that rename changes nothing anyone can see, and everything after it is tidying up.

use std::collections::HashSet;
use std::fs::{self, File};
use std::path::{Path, PathBuf};

use crate::bundle::{Checked, Entry, From, Manifest};
use crate::{disk, said, Problem, Result};

pub const SYSTEM: &str = "usr/lib/osmund-system";
/// What was there before the first update
pub const BEFORE: &str = "before";

#[derive(Clone, Debug)]
pub struct Places {
    pub root: PathBuf,
}

/// What is at an installed name.
#[derive(Debug, PartialEq, Eq)]
pub enum There {
    Nothing,
    Ours,
    File,
    Folder,
    /// Somebody's own link, or something odder
    Other,
}

pub fn is_settings(path: &str) -> bool {
    path.starts_with("etc/")
}

fn is_service(path: &str) -> bool {
    path.starts_with("etc/systemd/system/")
}

impl Places {
    pub fn from_env() -> Self {
        Self {
            root: std::env::var_os("OSMUND_UPDATE_ROOT").map_or_else(|| "/".into(), PathBuf::from),
        }
    }
    pub fn at(&self, path: &str) -> PathBuf {
        self.root.join(path)
    }
    pub fn now(&self) -> PathBuf {
        self.root.join(SYSTEM).join("now")
    }
    pub fn tree(&self, name: &str) -> PathBuf {
        self.root.join(SYSTEM).join("trees").join(name)
    }
    pub fn keeper(&self) -> PathBuf {
        self.root.join(SYSTEM).join("keeper")
    }
    pub fn kept(&self) -> PathBuf {
        self.root.join("var/lib/osmund/updates")
    }
    pub fn run(&self) -> PathBuf {
        self.root.join("run/osmund")
    }
    pub fn phone(&self) -> PathBuf {
        self.root.join("run/osmund-phone")
    }

    /// The name of the tree in use, if this phone has had an update.
    pub fn current(&self) -> Option<String> {
        let to = fs::read_link(self.now()).ok()?;
        Some(to.file_name()?.to_str()?.to_string())
    }
    pub fn manifest(&self, tree: &str) -> Result<Manifest> {
        fs::read(self.tree(tree).join("manifest.json"))
            .ok()
            .and_then(|t| serde_json::from_slice(&t).ok())
            .ok_or_else(|| Problem("That version is no longer on the phone".into()))
    }
    /// What is installed: an empty list on a phone that was only ever set up by hand.
    pub fn installed(&self) -> Manifest {
        self.current()
            .and_then(|t| self.manifest(&t).ok())
            .unwrap_or_default()
    }

    pub fn link_target(path: &str) -> PathBuf {
        let up = "../".repeat(path.matches('/').count());
        PathBuf::from(format!("{up}{SYSTEM}/now/files/{path}"))
    }
    pub fn there(&self, path: &str) -> There {
        let at = self.at(path);
        match fs::symlink_metadata(&at) {
            Err(_) => There::Nothing,
            Ok(m) if m.is_symlink() => match fs::read_link(&at) {
                Ok(t) if t == Self::link_target(path) => There::Ours,
                _ => There::Other,
            },
            Ok(m) if m.is_dir() => There::Folder,
            Ok(m) if m.is_file() => There::File,
            Ok(_) => There::Other,
        }
    }

    /// Unpacks a checked update beside what is there. Nothing uses it yet.
    pub fn unpack(&self, bundle: &mut Checked, told: &mut dyn FnMut(f64)) -> Result<String> {
        let name = bundle.manifest.number.to_string();
        let (tree, part) = (self.tree(&name), self.tree(&format!("{name}.part")));
        if self.current().as_deref() == Some(&name) {
            return said("This version is on the phone already");
        }
        self.drop_tree(&format!("{name}.part"))?;
        disk::folder(&part.join("files"), 0o755)?;
        disk::step();
        let all = bundle.manifest.size().max(1);
        let mut done = 0;
        bundle.unpack(|f, from| {
            let to = part.join("files").join(&f.path);
            if let Some(p) = to.parent() {
                disk::folder(p, 0o755)?;
            }
            let mut out = File::create_new(&to)?;
            let got = match from {
                From::Packed(mut r) => disk::pour(&mut r, &mut out)?,
                From::Same(f) => {
                    disk::pour(&mut File::open(part.join("files").join(&f.path))?, &mut out)?
                }
            };
            out.set_permissions(std::os::unix::fs::PermissionsExt::from_mode(f.mode))?;
            disk::step();
            done += f.size;
            #[allow(clippy::cast_precision_loss)]
            told(done as f64 / all as f64);
            Ok(got)
        })?;
        for d in &bundle.manifest.folders {
            disk::folder(&part.join("files").join(d), 0o755)?;
        }
        let list = serde_json::to_vec(&bundle.manifest).unwrap_or_default();
        disk::write(&part.join("manifest.json"), &list, 0o644)?;
        disk::settle_all(&part)?;
        self.drop_tree(&name)?;
        fs::rename(&part, &tree)?;
        disk::step();
        disk::settle(&tree)?;
        Ok(name)
    }

    pub fn drop_tree(&self, name: &str) -> Result<()> {
        match fs::remove_dir_all(self.tree(name)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
            _ => {
                disk::step();
                Ok(())
            }
        }
    }

    /// Makes links of what `new` needs, each of them showing what was there until now. What was put there by hand
    /// goes into the tree in use first, so nothing is lost and going back finds it. Gives the settings files
    /// that someone changed: those stay what they are.
    pub fn take_in(&self, new: &Manifest) -> Result<Vec<String>> {
        let current = match self.current() {
            Some(c) => c,
            None => {
                let tree = self.tree(BEFORE);
                disk::folder(&tree.join("files"), 0o755)?;
                disk::write(
                    &tree.join("manifest.json"),
                    &serde_json::to_vec(&Manifest {
                        format: 1,
                        name: "As it was before".into(),
                        ..Manifest::default()
                    })
                    .unwrap_or_default(),
                    0o644,
                )?;
                disk::settle_all(&tree)?;
                disk::link(&Path::new("trees").join(BEFORE), &self.now())?;
                disk::settle(&self.now())?;
                BEFORE.into()
            }
        };
        let tree = self.tree(&current).join("files");
        let mut old = self.manifest(&current)?;
        let mut kept = Vec::new();

        // A settings file that was edited through its link: from now on it is the person's own
        for f in old.files.iter().filter(|f| is_settings(&f.path)) {
            if self.there(&f.path) != There::Ours {
                continue;
            }
            let mine = tree.join(&f.path);
            if fs::symlink_metadata(&mine).is_ok() && disk::hash(&mine)? != f.sha256 {
                disk::write(&self.at(&f.path), &fs::read(&mine)?, f.mode)?;
            }
        }

        // First copies, then the list, then all of it on the disk, and only then the links
        let mut links = Vec::new();
        let mut fresh: Vec<Entry> = Vec::new();
        for f in &new.files {
            if new.folder_of(&f.path).is_some() {
                continue;
            }
            match self.there(&f.path) {
                There::Ours => {}
                There::Nothing => {
                    // One that was ours and that someone took away stays away. A service loses its name when it is
                    // switched off, and needs it back to be switched on again
                    if is_settings(&f.path) && !is_service(&f.path) && old.file(&f.path).is_some() {
                        kept.push(f.path.clone());
                    } else {
                        links.push(f.path.clone());
                    }
                }
                There::File => {
                    let sum = disk::hash(&self.at(&f.path))?;
                    let known = sum == f.sha256
                        || f.was.contains(&sum)
                        || old
                            .file(&f.path)
                            .is_some_and(|o| o.sha256 == sum || o.was.contains(&sum));
                    if is_settings(&f.path) && !known {
                        kept.push(f.path.clone());
                        continue;
                    }
                    fresh.push(self.copy_in(&tree, &f.path, &f.needs)?);
                    links.push(f.path.clone());
                }
                There::Folder | There::Other => kept.push(f.path.clone()),
            }
        }
        let mut folders = Vec::new();
        for d in &new.folders {
            match self.there(d) {
                There::Ours => {}
                There::Nothing => links.push(d.clone()),
                There::Folder => {
                    old.files.retain(|f| {
                        !f.path
                            .strip_prefix(d.as_str())
                            .is_some_and(|r| r.starts_with('/'))
                    });
                    let needs = new
                        .files
                        .iter()
                        .find(|f| new.folder_of(&f.path) == Some(d))
                        .map_or("", |f| f.needs.as_str());
                    self.copy_folder(&tree, d, needs, &mut fresh)?;
                    if !old.folders.contains(d) {
                        old.folders.push(d.clone());
                    }
                    folders.push(d.clone());
                }
                There::File | There::Other => kept.push(d.clone()),
            }
        }
        if !fresh.is_empty() || !folders.is_empty() {
            let names: HashSet<&str> = fresh.iter().map(|f| f.path.as_str()).collect();
            old.files.retain(|f| !names.contains(f.path.as_str()));
            old.files.extend(fresh);
            disk::write(
                &self.tree(&current).join("manifest.json"),
                &serde_json::to_vec(&old).unwrap_or_default(),
                0o644,
            )?;
        }
        disk::settle_all(&tree)?;
        for path in links {
            let at = self.at(&path);
            if let Some(p) = at.parent() {
                disk::folder(p, 0o755)?;
            }
            disk::link(&Self::link_target(&path), &at)?;
        }
        for path in folders {
            disk::link_for_folder(&Self::link_target(&path), &self.at(&path))?;
        }
        disk::settle_all(&tree)?;
        kept.sort();
        Ok(kept)
    }

    fn copy_in(&self, tree: &Path, path: &str, needs: &str) -> Result<Entry> {
        use std::os::unix::fs::PermissionsExt;
        let to = tree.join(path);
        if let Some(p) = to.parent() {
            disk::folder(p, 0o755)?;
        }
        let aside = disk::beside(&to, "new");
        let (size, sha256) = disk::copy(&self.at(path), &aside)?;
        fs::rename(&aside, &to)?;
        disk::step();
        Ok(Entry {
            path: path.into(),
            size,
            sha256,
            mode: fs::metadata(&to)?.permissions().mode() & 0o777,
            needs: needs.into(),
            was: Vec::new(),
        })
    }

    fn copy_folder(
        &self,
        tree: &Path,
        folder: &str,
        needs: &str,
        out: &mut Vec<Entry>,
    ) -> Result<()> {
        disk::folder(&tree.join(folder), 0o755)?;
        for e in fs::read_dir(self.at(folder))? {
            let e = e?;
            let Ok(name) = e.file_name().into_string() else {
                continue;
            };
            let path = format!("{folder}/{name}");
            // What a link leads to, as the files of an update are all plain
            let Ok(m) = fs::metadata(e.path()) else {
                continue;
            };
            if m.is_dir() && !e.file_type()?.is_symlink() {
                self.copy_folder(tree, &path, needs, out)?;
            } else if m.is_file() {
                out.push(self.copy_in(tree, &path, needs)?);
            }
        }
        Ok(())
    }

    /// The switch. Before it everything is the old version, after it everything is the new one.
    pub fn switch(&self, tree: &str) -> Result<()> {
        if !self.tree(tree).join("manifest.json").exists() {
            return said("That version is no longer on the phone");
        }
        disk::settle_all(&self.tree(tree))?;
        disk::link(&Path::new("trees").join(tree), &self.now())?;
        disk::settle(&self.now())?;
        disk::step();
        Ok(())
    }

    /// Links that lead nowhere since the switch, and trees nobody will go back to.
    pub fn tidy(&self, keep: &[&str]) -> Result<()> {
        let now = self.installed();
        for e in fs::read_dir(self.root.join(SYSTEM).join("trees"))
            .into_iter()
            .flatten()
            .flatten()
        {
            let Ok(name) = e.file_name().into_string() else {
                continue;
            };
            if let Ok(old) = self.manifest(&name) {
                for path in old.files.iter().map(|f| &f.path).chain(&old.folders) {
                    let gone = now.file(path).is_none() && !now.folders.contains(path);
                    if gone && self.there(path) == There::Ours {
                        fs::remove_file(self.at(path))?;
                        disk::step();
                    }
                }
            }
            if !keep.contains(&name.as_str()) && self.current().as_deref() != Some(&name) {
                self.drop_tree(&name)?;
            }
        }
        Ok(())
    }

    /// Puts back names that should be there: "systemctl disable" takes away a service that is a link, and a folder that
    /// was changed over may have left its old self. Says whether a service came back.
    pub fn mend(&self) -> Result<bool> {
        let now = self.installed();
        let mut services = false;
        for f in &now.files {
            if now.folder_of(&f.path).is_none()
                && self.there(&f.path) == There::Nothing
                && (is_service(&f.path) || !is_settings(&f.path))
            {
                if let Some(p) = self.at(&f.path).parent() {
                    disk::folder(p, 0o755)?;
                }
                disk::link(&Self::link_target(&f.path), &self.at(&f.path))?;
                services |= is_service(&f.path);
            }
        }
        for d in &now.folders {
            let old = disk::beside(&self.at(d), "old");
            if self.there(d) == There::Ours && fs::symlink_metadata(&old).is_ok_and(|m| m.is_dir())
            {
                fs::remove_dir_all(&old)?;
                disk::step();
            }
        }
        Ok(services)
    }

    /// Whether a tree is still what it was. Settings that someone edited are fine.
    pub fn sound(&self, tree: &str) -> Result<Manifest> {
        let m = self.manifest(tree)?;
        for f in m.files.iter().filter(|f| !is_settings(&f.path)) {
            let at = self.tree(tree).join("files").join(&f.path);
            if disk::hash(&at).ok().as_deref() != Some(f.sha256.as_str()) {
                return said(format!(
                    "The version before is damaged ({}), so it can't be used",
                    f.path
                ));
            }
        }
        Ok(m)
    }
}

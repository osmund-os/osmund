//! The file server for apps: a file system of ours (FUSE) that Android's container sees as its storage.
//!
//! The kernel says which user asks, and Android gives every app a user of its own. Each request is looked
//! up in the rules again, also for files that are open already, so that taking something back works at
//! once. Android has no part in it.

use crate::share::{open_below, Real, Rules, PHONE};
use rustix::fs::{AtFlags, Dir, FileType, Mode, OFlags, RenameFlags, Stat, Timespec, Timestamps};
use rustix::io::Errno;
use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{Read, Write};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::FileExt;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};

/// A folder that is open, what is in it, and whether it is the app's own.
type Listed = (File, Vec<(OsString, u32)>, bool);
type R<T> = std::result::Result<T, Errno>;

const ROOT: u64 = 1;
const LARGEST_WRITE: u32 = 1 << 20;
const MOST_OPEN: usize = 8192;

/// The kernel's numbers for what it asks.
mod op {
    pub const LOOKUP: u32 = 1;
    pub const FORGET: u32 = 2;
    pub const GETATTR: u32 = 3;
    pub const SETATTR: u32 = 4;
    pub const MKDIR: u32 = 9;
    pub const UNLINK: u32 = 10;
    pub const RMDIR: u32 = 11;
    pub const RENAME: u32 = 12;
    pub const OPEN: u32 = 14;
    pub const READ: u32 = 15;
    pub const WRITE: u32 = 16;
    pub const STATFS: u32 = 17;
    pub const RELEASE: u32 = 18;
    pub const FSYNC: u32 = 20;
    pub const FLUSH: u32 = 25;
    pub const INIT: u32 = 26;
    pub const OPENDIR: u32 = 27;
    pub const READDIR: u32 = 28;
    pub const RELEASEDIR: u32 = 29;
    pub const FSYNCDIR: u32 = 30;
    pub const ACCESS: u32 = 34;
    pub const CREATE: u32 = 35;
    pub const INTERRUPT: u32 = 36;
    pub const DESTROY: u32 = 38;
    pub const BATCH_FORGET: u32 = 42;
    pub const RENAME2: u32 = 45;
}

/// Fields of a request, one after another.
struct Ask<'a>(&'a [u8]);

impl<'a> Ask<'a> {
    fn take(&mut self, n: usize) -> R<&'a [u8]> {
        let (a, b) = self.0.split_at_checked(n).ok_or(Errno::INVAL)?;
        self.0 = b;
        Ok(a)
    }
    fn u32(&mut self) -> R<u32> {
        Ok(u32::from_ne_bytes(self.take(4)?.try_into().expect("four")))
    }
    fn u64(&mut self) -> R<u64> {
        Ok(u64::from_ne_bytes(self.take(8)?.try_into().expect("eight")))
    }
    fn name(&mut self) -> R<OsString> {
        let n = self.0.iter().position(|b| *b == 0).ok_or(Errno::INVAL)?;
        let name = self.take(n + 1)?[..n].to_vec();
        if name.is_empty() || name.contains(&b'/') || name == b"." || name == b".." {
            return Err(Errno::INVAL);
        }
        Ok(OsString::from_vec(name))
    }
}

#[derive(Default)]
struct Put(Vec<u8>);

impl Put {
    fn u16(mut self, n: u16) -> Self {
        self.0.extend(n.to_ne_bytes());
        self
    }
    fn u32(mut self, n: u32) -> Self {
        self.0.extend(n.to_ne_bytes());
        self
    }
    fn u64(mut self, n: u64) -> Self {
        self.0.extend(n.to_ne_bytes());
        self
    }
}

/// A place somebody has looked at. Two apps never share one, even for the same file.
struct Node {
    user: u32,
    path: Vec<OsString>,
    looks: u64,
}

struct Open {
    user: u32,
    path: Vec<OsString>,
    file: File,
    write: bool,
    /// Opened in its own storage, and not among the person's files. A path can turn from one into the
    /// other when something is taken back, and an open file must not turn with it.
    own: bool,
    /// For a folder: what is in it, read once.
    list: Option<Vec<(OsString, u32)>>,
}

#[derive(Default)]
struct State {
    rules: Arc<Rules>,
    nodes: HashMap<u64, Node>,
    by_place: HashMap<(u32, Vec<OsString>), u64>,
    open: HashMap<u64, Arc<Open>>,
    last: u64,
}

pub struct Server {
    fuse: File,
    /// The first user number of the container: what the kernel tells us is that much higher.
    base: u32,
    state: Mutex<State>,
}

struct Asker {
    user: u32,
    node: u64,
}

fn kind(t: FileType) -> u32 {
    t.as_raw_mode()
}

impl Server {
    pub fn new(fuse: File, base: u32, rules: Rules) -> Arc<Self> {
        let state = State {
            rules: Arc::new(rules),
            last: ROOT,
            ..Default::default()
        };
        Arc::new(Self {
            fuse,
            base,
            state: Mutex::new(state),
        })
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// New rules count from this moment, for open files too. What the kernel kept in memory of files that
    /// may have been taken back is thrown away, also where an app has it mapped.
    pub fn change(&self, rules: Rules) {
        let shown: Vec<u64> = {
            let mut s = self.state();
            s.rules = Arc::new(rules);
            s.nodes
                .iter()
                .filter(|(_, n)| n.path.iter().take(2).any(|f| f == PHONE))
                .map(|(id, _)| *id)
                .collect()
        };
        for id in shown {
            // Kind 2, "forget what is in this file": its number, from where, and how much (0 is all)
            let body = Put::default().u64(id).u64(0).u64(0);
            let head = Put::default().u32(16 + body.0.len() as u32).u32(2).u64(0);
            let _ = (&self.fuse).write(&[head.0, body.0].concat());
        }
    }

    /// Serves until the file system is taken down. Several threads may do this at once.
    pub fn run(&self) -> std::io::Result<()> {
        let mut b = vec![0; LARGEST_WRITE as usize + 4096];
        loop {
            match (&self.fuse).read(&mut b) {
                Ok(0) => return Ok(()),
                Ok(n) => self.one(&b[..n]),
                // Taken down
                Err(e) if e.raw_os_error() == Some(Errno::NODEV.raw_os_error()) => return Ok(()),
                Err(e)
                    if [Errno::INTR, Errno::NOENT, Errno::AGAIN]
                        .iter()
                        .any(|n| e.raw_os_error() == Some(n.raw_os_error())) => {}
                Err(e) => return Err(e),
            }
        }
    }

    fn one(&self, b: &[u8]) {
        let mut a = Ask(b);
        let head = (|| -> R<_> {
            let (_, op, id, node) = (a.u32()?, a.u32()?, a.u64()?, a.u64()?);
            let user = a.u32()?;
            a.take(12)?;
            Ok((op, id, node, user))
        })();
        let Ok((what, id, node, user)) = head else {
            return;
        };
        // Somebody from outside the container, such as root on the phone, is nobody here
        let who = Asker {
            user: user.wrapping_sub(self.base),
            node,
        };
        let r = match what {
            op::FORGET | op::BATCH_FORGET | op::INTERRUPT => {
                let _ = self.forget(what, node, &mut a);
                return;
            }
            _ if user < self.base
                && !matches!(what, op::INIT | op::DESTROY | op::RELEASE | op::RELEASEDIR) =>
            {
                Err(Errno::ACCESS)
            }
            _ => self.answer(what, &who, &mut a),
        };
        let (error, body) = match r {
            Ok(p) => (0, p.0),
            Err(e) => (-e.raw_os_error(), vec![]),
        };
        let head = Put::default()
            .u32(16 + body.len() as u32)
            .u32(error as u32)
            .u64(id);
        // An answer nobody waits for any more fails, and that is fine
        let _ = (&self.fuse).write(&[head.0, body].concat());
    }

    fn forget(&self, what: u32, node: u64, a: &mut Ask) -> R<()> {
        let mut s = self.state();
        let mut one = |id: u64, n: u64| {
            if let Some(e) = s.nodes.get_mut(&id) {
                e.looks = e.looks.saturating_sub(n);
                if e.looks == 0 && id != ROOT {
                    let e = s.nodes.remove(&id).expect("was just there");
                    let place = (e.user, e.path);
                    if s.by_place.get(&place) == Some(&id) {
                        s.by_place.remove(&place);
                    }
                }
            }
        };
        match what {
            op::FORGET => one(node, a.u64()?),
            op::BATCH_FORGET => {
                let n = a.u32()?;
                a.u32()?;
                for _ in 0..n {
                    let (id, n) = (a.u64()?, a.u64()?);
                    one(id, n);
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn path(&self, who: &Asker) -> R<Vec<OsString>> {
        if who.node == ROOT {
            return Ok(vec![]);
        }
        let s = self.state();
        // A place is only good for the one who looked it up
        s.nodes
            .get(&who.node)
            .filter(|n| n.user == who.user)
            .map(|n| n.path.clone())
            .ok_or(Errno::STALE)
    }

    fn below(&self, who: &Asker, name: &OsStr) -> R<Vec<OsString>> {
        let mut p = self.path(who)?;
        p.push(name.into());
        Ok(p)
    }

    fn find(&self, user: u32, path: &[OsString]) -> R<Real> {
        let rules = self.state().rules.clone();
        rules.find(user, path).ok_or(Errno::NOENT)
    }

    fn open_at(&self, user: u32, path: &[OsString], flags: OFlags, mode: Mode) -> R<(File, bool)> {
        match self.find(user, path)? {
            Real::Phone | Real::People => Err(Errno::ISDIR),
            Real::At {
                from,
                inside,
                write,
                own,
            } => {
                if !write
                    && flags
                        .intersects(OFlags::WRONLY | OFlags::RDWR | OFlags::CREATE | OFlags::TRUNC)
                {
                    return Err(Errno::ACCESS);
                }
                if own {
                    // Its own storage is made when it is first used
                    let _ = std::fs::create_dir_all(&from);
                }
                let f = open_below(&from, &inside, flags, mode)
                    .map_err(|e| Errno::from_io_error(&e).unwrap_or(Errno::IO))?;
                Ok((f.into(), own))
            }
        }
    }

    /// The folder something is in, open, and its name there. For making, moving and removing.
    fn parent(&self, user: u32, path: &[OsString]) -> R<(File, OsString)> {
        let Real::At {
            from,
            inside,
            write,
            own,
        } = self.find(user, path)?
        else {
            return Err(Errno::ACCESS);
        };
        if !write || inside.as_os_str().is_empty() {
            return Err(Errno::ACCESS);
        }
        // A file or folder that was shared by itself cannot be removed or renamed, only what is in it
        let rules = self.state().rules.clone();
        let shared = |n: &OsString| {
            rules
                .apps
                .get(&user)
                .is_some_and(|a| a.storage.shared.iter().any(|s| s.name == *n))
        };
        if !own && matches!(rules.inner(path), Some([_, name]) if shared(name)) {
            return Err(Errno::ACCESS);
        }
        let _ = own && std::fs::create_dir_all(&from).is_ok();
        let name = inside.file_name().ok_or(Errno::INVAL)?.to_os_string();
        let up = inside.parent().unwrap_or(Path::new(""));
        let f = open_below(&from, up, OFlags::PATH | OFlags::DIRECTORY, Mode::empty());
        Ok((
            f.map_err(|e| Errno::from_io_error(&e).unwrap_or(Errno::IO))?
                .into(),
            name,
        ))
    }

    /// Every file looks as if it belonged to whoever asks.
    fn about(&self, who: &Asker, id: u64, path: &[OsString]) -> R<Put> {
        let (s, write) = match self.find(who.user, path)? {
            Real::Phone | Real::People => (None, false),
            Real::At { write, .. } => {
                let (f, _) = self.open_at(who.user, path, OFlags::PATH, Mode::empty())?;
                let s = rustix::fs::fstat(&f)?;
                if !matches!(
                    FileType::from_raw_mode(s.st_mode),
                    FileType::RegularFile | FileType::Directory
                ) {
                    return Err(Errno::NOENT);
                }
                (Some(s), write)
            }
        };
        Ok(attributes(
            Put::default(),
            id,
            s.as_ref(),
            write,
            who.user.wrapping_add(self.base),
        ))
    }

    fn look(&self, who: &Asker, path: Vec<OsString>) -> R<Put> {
        // Is it there, and may this user know?
        self.about(who, 0, &path)?;
        let id = {
            let mut s = self.state();
            let key = (who.user, path.clone());
            let id = match s.by_place.get(&key) {
                Some(id) => *id,
                None => {
                    s.last += 1;
                    let id = s.last;
                    s.by_place.insert(key, id);
                    s.nodes.insert(
                        id,
                        Node {
                            user: who.user,
                            path: path.clone(),
                            looks: 0,
                        },
                    );
                    id
                }
            };
            s.nodes.get_mut(&id).ok_or(Errno::STALE)?.looks += 1;
            id
        };
        // How long the kernel may believe this without asking: not at all
        let p = Put::default().u64(id).u64(0).u64(0).u64(0).u32(0).u32(0);
        Ok(Put([p.0, self.about(who, id, &path)?.0].concat()))
    }

    fn keep(&self, o: Open) -> R<u64> {
        let mut s = self.state();
        if s.open.len() >= MOST_OPEN {
            return Err(Errno::MFILE);
        }
        s.last += 1;
        let id = s.last;
        s.open.insert(id, Arc::new(o));
        Ok(id)
    }

    /// An open file, if it may still be used that way.
    fn opened(&self, id: u64, write: bool) -> R<Arc<Open>> {
        let (o, rules) = {
            let s = self.state();
            (
                s.open.get(&id).cloned().ok_or(Errno::BADF)?,
                s.rules.clone(),
            )
        };
        // Open files stay tied to the app that opened them, also when it hands one to another
        match rules.find(o.user, &o.path) {
            Some(Real::Phone | Real::People) if !o.own && o.list.is_some() => Ok(o),
            Some(Real::At {
                write: may, own, ..
            }) if own == o.own && (may || !write) => Ok(o),
            _ => Err(Errno::ACCESS),
        }
    }

    fn answer(&self, what: u32, who: &Asker, a: &mut Ask) -> R<Put> {
        match what {
            op::INIT => {
                let (major, _minor, ahead, can) = (a.u32()?, a.u32()?, a.u32()?, a.u32()?);
                if major != 7 {
                    return Err(Errno::PROTO);
                }
                // Big writes, and throw away what is kept when a file has changed outside
                let want = can & (1 << 5 | 1 << 12 | 1 << 3);
                let p = Put::default().u32(7).u32(31).u32(ahead).u32(want);
                Ok((0..8).fold(
                    p.u16(16).u16(12).u32(LARGEST_WRITE).u32(1).u16(256).u16(0),
                    |p, _| p.u32(0),
                ))
            }
            op::DESTROY | op::FLUSH | op::FSYNCDIR => Ok(Put::default()),
            op::LOOKUP => {
                let name = a.name()?;
                self.look(who, self.below(who, &name)?)
            }
            op::GETATTR => {
                let path = self.path(who)?;
                Ok(Put([
                    Put::default().u64(0).u32(0).u32(0).0,
                    self.about(who, who.node, &path)?.0,
                ]
                .concat()))
            }
            op::SETATTR => self.set(who, a),
            op::ACCESS => self
                .path(who)
                .and_then(|p| self.about(who, who.node, &p))
                .map(|_| Put::default()),
            op::OPEN => {
                let flags = a.u32()?;
                let path = self.path(who)?;
                let keep = OFlags::from_bits_truncate(flags)
                    & (OFlags::WRONLY | OFlags::RDWR | OFlags::TRUNC | OFlags::APPEND);
                let wants = keep.intersects(OFlags::WRONLY | OFlags::RDWR);
                let (file, own) =
                    self.open_at(who.user, &path, keep | OFlags::NONBLOCK, Mode::empty())?;
                if !file.metadata().is_ok_and(|m| m.is_file()) {
                    return Err(Errno::ACCESS);
                }
                let id = self.keep(Open {
                    user: who.user,
                    path,
                    file,
                    write: wants,
                    own,
                    list: None,
                })?;
                Ok(Put::default().u64(id).u32(0).u32(0))
            }
            op::CREATE => {
                let (flags, _) = (a.u32()?, a.take(12)?);
                let path = self.below(who, &a.name()?)?;
                let keep = OFlags::from_bits_truncate(flags)
                    & (OFlags::WRONLY
                        | OFlags::RDWR
                        | OFlags::TRUNC
                        | OFlags::APPEND
                        | OFlags::EXCL);
                let (file, own) = self.open_at(
                    who.user,
                    &path,
                    keep | OFlags::CREATE | OFlags::NONBLOCK,
                    Mode::from_raw_mode(0o600),
                )?;
                let entry = self.look(who, path.clone())?;
                let id = self.keep(Open {
                    user: who.user,
                    path,
                    file,
                    write: true,
                    own,
                    list: None,
                })?;
                Ok(Put(
                    [entry.0, Put::default().u64(id).u32(0).u32(0).0].concat()
                ))
            }
            op::READ => {
                let (id, at, n) = (a.u64()?, a.u64()?, a.u32()?.min(LARGEST_WRITE));
                let o = self.opened(id, false)?;
                let mut b = vec![0; n as usize];
                let mut got = 0;
                while got < b.len() {
                    match o.file.read_at(&mut b[got..], at + got as u64) {
                        Ok(0) => break,
                        Ok(n) => got += n,
                        Err(e) => return Err(Errno::from_io_error(&e).unwrap_or(Errno::IO)),
                    }
                }
                b.truncate(got);
                Ok(Put(b))
            }
            op::WRITE => {
                let (id, at, n) = (a.u64()?, a.u64()?, a.u32()?);
                a.take(20)?;
                let o = self.opened(id, true)?;
                if !o.write {
                    return Err(Errno::BADF);
                }
                let b = a.take(n as usize)?;
                o.file
                    .write_all_at(b, at)
                    .map_err(|e| Errno::from_io_error(&e).unwrap_or(Errno::IO))?;
                Ok(Put::default().u32(n).u32(0))
            }
            op::FSYNC => {
                let o = self.opened(a.u64()?, false)?;
                rustix::fs::fdatasync(&o.file)?;
                Ok(Put::default())
            }
            op::RELEASE | op::RELEASEDIR => {
                let id = a.u64()?;
                self.state().open.remove(&id);
                Ok(Put::default())
            }
            op::OPENDIR => {
                let path = self.path(who)?;
                let (file, list, own) = self.list(who, &path)?;
                let id = self.keep(Open {
                    user: who.user,
                    path,
                    file,
                    write: false,
                    own,
                    list: Some(list),
                })?;
                Ok(Put::default().u64(id).u32(0).u32(0))
            }
            op::READDIR => {
                let (id, from, n) = (a.u64()?, a.u64()?, a.u32()? as usize);
                let o = self.opened(id, false)?;
                let list = o.list.as_ref().ok_or(Errno::NOTDIR)?;
                let mut out = Put::default();
                for (i, (name, kind)) in list.iter().enumerate().skip(from as usize) {
                    let size = 24 + name.len().next_multiple_of(8);
                    if out.0.len() + size > n {
                        break;
                    }
                    out = out
                        .u64(i as u64 + 2)
                        .u64(i as u64 + 1)
                        .u32(name.len() as u32)
                        .u32(kind >> 12);
                    out.0.extend(name.as_bytes());
                    out.0.resize(out.0.len().next_multiple_of(8), 0);
                }
                Ok(out)
            }
            op::MKDIR => {
                a.take(8)?;
                let path = self.below(who, &a.name()?)?;
                let (dir, name) = self.parent(who.user, &path)?;
                rustix::fs::mkdirat(&dir, &name, Mode::from_raw_mode(0o700))?;
                self.look(who, path)
            }
            op::UNLINK | op::RMDIR => {
                let path = self.below(who, &a.name()?)?;
                let (dir, name) = self.parent(who.user, &path)?;
                rustix::fs::unlinkat(
                    &dir,
                    &name,
                    if what == op::RMDIR {
                        AtFlags::REMOVEDIR
                    } else {
                        AtFlags::empty()
                    },
                )?;
                Ok(Put::default())
            }
            op::RENAME | op::RENAME2 => {
                let to = a.u64()?;
                let flags = if what == op::RENAME2 {
                    RenameFlags::from_bits_truncate(a.u64()? as u32)
                } else {
                    RenameFlags::empty()
                };
                let (from, to_name) = (self.below(who, &a.name()?)?, a.name()?);
                let to = self.below(
                    &Asker {
                        user: who.user,
                        node: to,
                    },
                    &to_name,
                )?;
                let ((a_dir, a_name), (b_dir, b_name)) =
                    (self.parent(who.user, &from)?, self.parent(who.user, &to)?);
                if flags.intersects(RenameFlags::EXCHANGE | RenameFlags::WHITEOUT) {
                    return Err(Errno::INVAL);
                }
                rustix::fs::renameat_with(&a_dir, &a_name, &b_dir, &b_name, flags)?;
                self.moved(who.user, &from, &to);
                Ok(Put::default())
            }
            op::STATFS => {
                let rules = self.state().rules.clone();
                let s = rustix::fs::statfs(&rules.own)?;
                let p = Put::default()
                    .u64(s.f_blocks)
                    .u64(s.f_bfree)
                    .u64(s.f_bavail)
                    .u64(s.f_files)
                    .u64(s.f_ffree);
                Ok((0..7).fold(
                    p.u32(s.f_bsize as u32).u32(255).u32(s.f_bsize as u32),
                    |p, _| p.u32(0),
                ))
            }
            _ => Err(Errno::NOSYS),
        }
    }

    /// What the kernel knows by the old name goes by the new one from now on.
    fn moved(&self, user: u32, from: &[OsString], to: &[OsString]) {
        let mut s = self.state();
        let old: Vec<u64> = s
            .nodes
            .iter()
            .filter(|(_, n)| n.user == user && n.path.starts_with(from))
            .map(|(id, _)| *id)
            .collect();
        // Whatever was at the new name is gone
        s.by_place
            .retain(|(u, p), _| *u != user || !(p.starts_with(to) || p.starts_with(from)));
        for id in old {
            let n = s.nodes.get_mut(&id).expect("just listed");
            n.path = to.iter().chain(&n.path[from.len()..]).cloned().collect();
            let key = (user, n.path.clone());
            s.by_place.insert(key, id);
        }
    }

    fn list(&self, who: &Asker, path: &[OsString]) -> R<Listed> {
        let rules = self.state().rules.clone();
        let real = rules.find(who.user, path).ok_or(Errno::NOENT)?;
        if real == Real::People {
            let only = vec![("0".into(), kind(FileType::Directory))];
            return Ok((File::open("/dev/null").map_err(|_| Errno::IO)?, only, false));
        }
        let Real::At { .. } = &real else {
            let names = rules.phone(who.user).into_iter().filter_map(|n| {
                let p: Vec<OsString> = path.iter().cloned().chain([n.clone()]).collect();
                let (f, _) = self
                    .open_at(who.user, &p, OFlags::PATH, Mode::empty())
                    .ok()?;
                Some((
                    n,
                    FileType::from_raw_mode(rustix::fs::fstat(&f).ok()?.st_mode),
                ))
            });
            let names = names.map(|(n, t)| (n, kind(t))).collect();
            return Ok((
                File::open("/dev/null").map_err(|_| Errno::IO)?,
                names,
                false,
            ));
        };
        let (file, own) = self.open_at(
            who.user,
            path,
            OFlags::RDONLY | OFlags::DIRECTORY,
            Mode::empty(),
        )?;
        let mut out = vec![];
        for e in Dir::read_from(&file)? {
            let e = e?;
            let name = OsString::from_vec(e.file_name().to_bytes().to_vec());
            if name == "." || name == ".." {
                continue;
            }
            let mut below = path.to_vec();
            below.push(name.clone());
            let shown = own || rules.find(who.user, &below).is_some();
            if shown && matches!(e.file_type(), FileType::RegularFile | FileType::Directory) {
                out.push((name, kind(e.file_type())));
            }
        }
        // Its own storage has one more folder when something is shared
        let phone: Vec<OsString> = path.iter().cloned().chain([PHONE.into()]).collect();
        if rules.inner(path).is_some_and(<[_]>::is_empty)
            && rules.find(who.user, &phone) == Some(Real::Phone)
        {
            out.retain(|(n, _)| n != PHONE);
            out.push((PHONE.into(), kind(FileType::Directory)));
        }
        Ok((file, out, own))
    }

    fn set(&self, who: &Asker, a: &mut Ask) -> R<Put> {
        let (what, _, handle, size) = (a.u32()?, a.u32()?, a.u64()?, a.u64()?);
        a.u64()?;
        let (at, mt, _) = (a.u64()?, a.u64()?, a.u64()?);
        let (an, mn) = (a.u32()?, a.u32()?);
        let path = self.path(who)?;
        // Rights and owners are not the app's to change, and asking is not an error
        if what & 8 != 0 {
            if what & 64 != 0 {
                let o = self.opened(handle, true)?;
                rustix::fs::ftruncate(&o.file, size)?;
            } else {
                let (f, _) = self.open_at(
                    who.user,
                    &path,
                    OFlags::WRONLY | OFlags::NONBLOCK,
                    Mode::empty(),
                )?;
                rustix::fs::ftruncate(&f, size)?;
            }
        }
        if what & (16 | 32 | 128 | 256) != 0 {
            let time = |given: u32, now: u32, s: u64, n: u32| {
                let tv_nsec = if what & now != 0 {
                    rustix::fs::UTIME_NOW
                } else if what & given == 0 {
                    rustix::fs::UTIME_OMIT
                } else {
                    n as _
                };
                Timespec {
                    tv_sec: s as i64,
                    tv_nsec,
                }
            };
            let times = Timestamps {
                last_access: time(16, 128, at, an),
                last_modification: time(32, 256, mt, mn),
            };
            let (dir, name) = self.parent(who.user, &path)?;
            rustix::fs::utimensat(&dir, &name, &times, AtFlags::SYMLINK_NOFOLLOW)?;
        }
        Ok(Put([
            Put::default().u64(0).u32(0).u32(0).0,
            self.about(who, who.node, &path)?.0,
        ]
        .concat()))
    }
}

fn attributes(p: Put, id: u64, s: Option<&Stat>, write: bool, user: u32) -> Put {
    let (folder, size, blocks) = match s {
        Some(s) => (
            FileType::from_raw_mode(s.st_mode) == FileType::Directory,
            s.st_size as u64,
            s.st_blocks as u64,
        ),
        None => (true, 4096, 8),
    };
    let times = s.map_or([0; 3], |s| {
        [s.st_atime as u64, s.st_mtime as u64, s.st_ctime as u64]
    });
    let parts = s.map_or([0; 3], |s| {
        [
            s.st_atime_nsec as u32,
            s.st_mtime_nsec as u32,
            s.st_ctime_nsec as u32,
        ]
    });
    let mode = match (folder, write) {
        (true, true) => 0o40770,
        (true, false) => 0o40550,
        (false, true) => 0o100660,
        (false, false) => 0o100440,
    };
    let p = times
        .into_iter()
        .fold(p.u64(id).u64(size).u64(blocks), Put::u64);
    parts
        .into_iter()
        .fold(p, Put::u32)
        .u32(mode)
        .u32(if folder { 2 } else { 1 })
        .u32(user)
        .u32(user)
        .u32(0)
        .u32(4096)
        .u32(0)
}

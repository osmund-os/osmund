//! The whole way: from a file to an update that is kept, or taken back.

use std::collections::BTreeSet;
use std::fs::{self, File, OpenOptions};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant};

use ed25519_dalek::VerifyingKey;
use serde_json::{json, Value};

use crate::bundle::{self, Manifest};
use crate::phone::{self, Health, Wait};
use crate::place::{Places, BEFORE};
use crate::state::{seconds, show, Failed, State, Trial, Waiting};
use crate::{disk, fetch, said, shell, Problem, Result};

const GUARD: &str = include_str!("../units/osmund-update-guard.service");
const SETTLE: &str = include_str!("../units/osmund-update-settle.service");

/// What has to happen for a changed file to count.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Needs {
    /// A new shell in the open session
    pub shell: bool,
    /// A new session: open apps close
    pub session: bool,
    /// A restart of the phone, whenever that is
    pub phone: bool,
    /// The device rules are read again
    pub rules: bool,
    /// Drivers changed: the list of them is made again. They are loaded at the next start
    pub drivers: bool,
    pub units: BTreeSet<String>,
}

impl Needs {
    /// "shell", "session", "phone", "rules", "drivers" and "unit:osmund-modemd.service", with spaces between.
    pub fn read(text: &str) -> Result<Self> {
        let mut n = Self::default();
        for word in text.split_whitespace() {
            match word.split_once(':') {
                None if word == "shell" => n.shell = true,
                None if word == "session" => n.session = true,
                None if word == "phone" => n.phone = true,
                None if word == "rules" => n.rules = true,
                None if word == "drivers" => n.drivers = true,
                Some(("unit", u)) if bundle::is_unit(u) => {
                    n.units.insert(u.into());
                }
                _ => return said(format!("This update was made wrongly ({word})")),
            }
        }
        Ok(n)
    }

    fn add(&mut self, more: Self) {
        self.shell |= more.shell;
        self.session |= more.session;
        self.phone |= more.phone;
        self.rules |= more.rules;
        self.drivers |= more.drivers;
        self.units.extend(more.units);
    }

    /// What is different between two versions, without the files someone keeps their own of.
    pub fn between(old: &Manifest, new: &Manifest, kept: &[String]) -> (Self, bool) {
        let mut n = Self::default();
        let mut services = false;
        let paths: BTreeSet<&str> = old
            .files
            .iter()
            .chain(&new.files)
            .map(|f| f.path.as_str())
            .filter(|p| !kept.iter().any(|k| k == p))
            .collect();
        let of = |m: &'_ Manifest| {
            m.files
                .iter()
                .map(|f| (f.path.clone(), (f.sha256.clone(), f.mode, f.needs.clone())))
                .collect::<std::collections::HashMap<_, _>>()
        };
        let (a, b) = (of(old), of(new));
        for p in paths {
            let (was, is) = (a.get(p), b.get(p));
            if was.map(|w| (&w.0, w.1)) == is.map(|w| (&w.0, w.1)) {
                continue;
            }
            services |= p.starts_with("etc/systemd/system/");
            // The newer one knows best
            let both = [is, was].into_iter().flatten().find(|w| !w.2.is_empty());
            if let Some(w) = both {
                n.add(Self::read(&w.2).unwrap_or_default());
            }
        }
        (n, services)
    }
}

/// What the person has said yes to.
#[derive(Debug, Clone, Default)]
pub struct Yes {
    /// Reasons to wait that don't count this time
    pub anyway: Vec<String>,
    pub older: bool,
}

#[derive(Debug)]
pub enum Stop {
    Wait(Vec<Wait>),
    Wrong(Problem),
}

impl<E: Into<Problem>> From<E> for Stop {
    fn from(e: E) -> Self {
        Self::Wrong(e.into())
    }
}

pub struct Worker {
    pub p: Places,
    pub state: State,
    pub keys: Vec<VerifyingKey>,
    pub pqc_keys: Vec<bundle::PqcPublicKey>,
    /// The version being tried has the screen
    shown: bool,
    _lock: File,
}

fn patience(usual: u64) -> Duration {
    let set = std::env::var("OSMUND_UPDATE_PATIENCE").ok();
    Duration::from_secs(set.and_then(|s| s.parse().ok()).unwrap_or(usual))
}

pub fn keys(p: &Places) -> Vec<VerifyingKey> {
    fs::read_to_string(p.at("usr/lib/osmund/update-keys"))
        .map(|t| bundle::keys(&t))
        .unwrap_or_default()
}

pub fn pqc_keys(p: &Places) -> Vec<bundle::PqcPublicKey> {
    fs::read_to_string(p.at("usr/lib/osmund/update-keys"))
        .map(|t| bundle::pqc_keys(&t))
        .unwrap_or_default()
}

impl Worker {
    /// Nobody else works on updates until this goes. None: somebody does.
    pub fn take(p: &Places) -> Result<Option<Self>> {
        disk::folder(&p.kept(), 0o700)?;
        let lock = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .open(p.kept().join("lock"))?;
        if lock.try_lock().is_err() {
            return Ok(None);
        }
        let mut w = Self {
            p: p.clone(),
            state: State::load(p),
            keys: keys(p),
            pqc_keys: pqc_keys(p),
            shown: true,
            _lock: lock,
        };
        // One that was being tried when whoever tried it was stopped
        let left = w.state.trial.clone();
        if left.is_some_and(|t| !t.restart && t.boot == phone::boot_id(p)) {
            w.take_back("it was interrupted")?;
        }
        Ok(Some(w))
    }

    pub fn bundle(&self) -> PathBuf {
        self.p.kept().join("update")
    }

    pub fn busy(&self, at: &str, part: f64) {
        show(
            &self.p,
            &self.state.shown(
                &self.p,
                &json!({"at": at, "part": (part * 100.0).round() / 100.0}),
                self.keys.len(),
            ),
        );
    }
    pub fn idle(&self) {
        show(
            &self.p,
            &self.state.shown(&self.p, &Value::Null, self.keys.len()),
        );
    }
    pub fn end(&mut self, words: &str, wrong: bool) -> Result<()> {
        self.state.note = words.into();
        self.state.wrong = wrong;
        self.state.save(&self.p)?;
        self.idle();
        Ok(())
    }

    /// Which phone this is, from what its boot image says.
    pub fn phone_name(&self) -> String {
        fs::read_to_string(self.p.at("etc/osmund/device.conf"))
            .unwrap_or_default()
            .lines()
            .find_map(|l| l.strip_prefix("DEVICE_ID="))
            .map(|v| v.trim().trim_matches('"').to_string())
            .unwrap_or_default()
    }

    /// Whether a signed update is for this phone, and whether it goes forward.
    pub fn suits(&self, m: &Manifest) -> Result<bool> {
        let phone = self.phone_name();
        if !m.phones.contains(&phone) {
            return said("This update is for another phone");
        }
        // Drivers only fit the kernel they were built for, and what else is in the update may count on them
        let (kernels, kernel) = (m.kernels(), phone::kernel(&self.p));
        if !kernels.is_empty() && !kernels.contains(&kernel.as_str()) {
            return said(format!(
                "This update is for another kernel ({}). The phone runs {kernel}",
                kernels.join(", ")
            ));
        }
        let now = self.p.installed().number;
        if now < m.from {
            return said(
                "This update can't be put on a version this old. Install the one before it first",
            );
        }
        Ok(m.number > now)
    }

    /// A file that came from somewhere: checked as a whole, and then it waits for a yes.
    pub fn accept(&mut self, got: &Path, from_file: bool) -> Result<()> {
        self.busy("check", 0.0);
        let checked = bundle::check_hybrid(got, &self.keys, &self.pqc_keys);
        let result = checked.and_then(|c| Ok((self.suits(&c.manifest)?, c.manifest)));
        let (newer, m) = match result {
            Ok(r) => r,
            Err(e) => {
                let _ = fs::remove_file(got);
                return Err(e);
            }
        };
        if m.number == self.p.installed().number {
            let _ = fs::remove_file(got);
            return said("This version is on the phone already");
        }
        fs::rename(got, self.bundle())?;
        disk::settle(&self.bundle())?;
        self.state.waiting = Some(Waiting {
            number: m.number,
            name: m.name,
            notes: m.notes,
            size: m.packed.size,
            ready: true,
            older: !newer,
            file: from_file,
            url: String::new(),
        });
        self.state.save(&self.p)
    }

    /// Installs what waits.
    pub fn install(&mut self, yes: &Yes) -> Result<(), Stop> {
        self.finished()?;
        let Some(w) = self.state.waiting.clone().filter(|w| w.ready) else {
            return Err(Problem("There is no update on the phone to install".into()).into());
        };
        self.busy("check", 0.0);
        let mut b = bundle::check_hybrid(&self.bundle(), &self.keys, &self.pqc_keys)?;
        let newer = self.suits(&b.manifest)?;
        if !newer && !yes.older {
            return Err(Problem(format!(
                "Version {} is older than what is installed",
                w.name
            ))
            .into());
        }
        // Before the work, and once more just before the switch
        self.may(&Needs::default(), yes)?;
        self.room(b.manifest.size())?;
        let (p, state) = (self.p.clone(), self.state.clone());
        let keys = self.keys.len();
        let mut last = -1.0;
        let tree = p.unpack(&mut b, &mut |part| {
            if part - last >= 0.02 {
                last = part;
                show(
                    &p,
                    &state.shown(&p, &json!({"at": "unpack", "part": part}), keys),
                );
            }
        })?;
        drop(b);
        let done = self.change_to(&tree, yes, false);
        if done.is_ok() {
            self.state.waiting = None;
            let _ = fs::remove_file(self.bundle());
            self.state.save(&self.p)?;
            self.idle();
        }
        done
    }

    /// Goes back to the version before this one.
    pub fn back(&mut self, yes: &Yes) -> Result<(), Stop> {
        self.finished()?;
        if self.state.previous.is_empty() {
            return Err(Problem("There is no version before this one on the phone".into()).into());
        }
        self.busy("check", 0.0);
        let to = self.state.previous.clone();
        self.p.sound(&to)?;
        let leaves = self.p.installed().number;
        self.change_to(&to, yes, true)?;
        self.state.skip = leaves;
        self.state.save(&self.p)?;
        self.idle();
        Ok(())
    }

    /// One update at a time: the last one may still need its restart.
    fn finished(&self) -> Result<()> {
        if self.state.trial.is_some() {
            return said("Restart the phone first. The last update is finished then");
        }
        Ok(())
    }

    fn room(&self, size: u64) -> Result<()> {
        let s = rustix::fs::statvfs(&self.p.root).map_err(std::io::Error::from)?;
        if s.f_bavail * s.f_frsize < size + size / 10 + 200_000_000 {
            return said("There isn't enough room on the phone for this update");
        }
        Ok(())
    }

    fn may(&self, needs: &Needs, yes: &Yes) -> Result<(), Stop> {
        let waits: Vec<Wait> = phone::waits(&self.p, needs.session)
            .into_iter()
            .filter(|w| !yes.anyway.iter().any(|a| a == w.id))
            .collect();
        if waits.is_empty() {
            Ok(())
        } else {
            Err(Stop::Wait(waits))
        }
    }

    fn change_to(&mut self, tree: &str, yes: &Yes, back: bool) -> Result<(), Stop> {
        let new = self.p.manifest(tree)?;
        self.busy("try", 0.0);
        self.try_out(tree, &new)?;
        let kept = self.p.take_in(&new)?;
        let from = self.p.current().unwrap_or_else(|| BEFORE.into());
        let old = self.p.manifest(&from)?;
        let (mut needs, services) = Needs::between(&old, &new, &kept);
        let session = phone::runs("osmund-phone.service");
        if needs.shell && !needs.session && !shell::can(&self.p) {
            needs.session = true;
        }
        if !session {
            (needs.shell, needs.session) = (false, false);
        }
        self.may(&needs, yes)?;
        let before = phone::health(&self.p);
        let (fresh, wants) = self.switch_on(&old, &new)?;
        self.state.trial = Some(Trial {
            from: from.clone(),
            to: tree.into(),
            boot: phone::boot_id(&self.p),
            restart: false,
            starts: 0,
            wants,
            back,
            modem: before.modem,
            touch: before.touch,
        });
        self.state.save(&self.p)?;
        disk::step();
        self.make_wants(&fresh)?;

        self.busy("switch", 0.0);
        self.shown = false;
        self.p.switch(tree)?;
        let tried = self
            .follow(&needs, services, &fresh)
            .and_then(|()| self.look_after(before));
        if let Err(e) = tried {
            self.take_back(&e.0)?;
            return Err(Problem(format!(
                "{} did not work on this phone: {e}. Everything is back as it was",
                if back { "That version" } else { "The update" }
            ))
            .into());
        }
        self.state.kept = kept;
        if needs.phone {
            // What only works after a restart is not proven yet, and may still be taken back then
            if let Some(t) = &mut self.state.trial {
                t.restart = true;
            }
            self.state.updated = seconds();
            self.state.save(&self.p)?;
            self.idle();
            return Ok(());
        }
        self.keep()?;
        Ok(())
    }

    /// Services that this version switches on and the one before it didn't have.
    #[allow(clippy::type_complexity)]
    fn switch_on(
        &self,
        old: &Manifest,
        new: &Manifest,
    ) -> Result<(Vec<(String, String)>, Vec<String>)> {
        let mut fresh = Vec::new();
        let mut wants = Vec::new();
        for s in new.start.iter().filter(|s| !old.start.contains(s)) {
            let Some((unit, target)) = s.split_once(' ') else {
                continue;
            };
            let at = format!("etc/systemd/system/{target}.wants/{unit}");
            // One that is on already, or that was there and is off, stays as it is
            let known = old.file(&format!("etc/systemd/system/{unit}")).is_some();
            if !known && fs::symlink_metadata(self.p.at(&at)).is_err() {
                wants.push(at);
                fresh.push((unit.to_string(), target.to_string()));
            }
        }
        Ok((fresh, wants))
    }

    fn make_wants(&self, fresh: &[(String, String)]) -> Result<()> {
        for (unit, target) in fresh {
            let at = self
                .p
                .at(&format!("etc/systemd/system/{target}.wants/{unit}"));
            if let Some(d) = at.parent() {
                disk::folder(d, 0o755)?;
            }
            disk::link(&Path::new("/etc/systemd/system").join(unit), &at)?;
        }
        Ok(())
    }

    /// The new shell loads the lock screen, home and the keyboard where nobody sees it, and every program starts.
    fn try_out(&self, tree: &str, m: &Manifest) -> Result<()> {
        let files = self.p.tree(tree).join("files");
        let own = files.join("usr/local/bin/osmund-shell");
        let program = match std::env::var_os("OSMUND_SHELL") {
            Some(s) => PathBuf::from(s),
            None if own.exists() => own,
            None => self.p.at("usr/local/bin/osmund-shell"),
        };
        let screens = files.join("usr/share/osmund/mobile/quickshell/phone-session.qml");
        let dir = std::env::temp_dir().join(format!("osmund-try-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        disk::folder(&dir, 0o700)?;
        let who = if rustix::process::geteuid().is_root() {
            phone::owner(&self.p)
        } else {
            None
        };
        if let Some(who) = &who {
            phone::run(&["chown", who, &dir.to_string_lossy()]);
        }
        let as_owner = |program: &Path, args: &[&str]| {
            let mut c = match &who {
                Some(w) => {
                    let mut c = Command::new("runuser");
                    c.args(["-u", w, "--"]).arg(program);
                    c
                }
                None => Command::new(program),
            };
            c.args(args)
                .env("HOME", &dir)
                .env("XDG_RUNTIME_DIR", &dir)
                .env("OSMUND_FORM", "phone")
                .env_remove("WAYLAND_DISPLAY")
                .env_remove("DISPLAY")
                .env_remove("HYPRLAND_INSTANCE_SIGNATURE")
                .env_remove("SWAYSOCK")
                .env_remove("DBUS_SESSION_BUS_ADDRESS")
                .current_dir(&dir)
                .stdin(Stdio::null());
            c
        };
        let tried = (|| {
            if screens.exists() {
                for view in ["", "home"] {
                    let mut c = as_owner(
                        &program,
                        &[
                            "--eval-once",
                            "--headless",
                            "--width",
                            "480",
                            "--height",
                            "1040",
                            "-p",
                            &screens.to_string_lossy(),
                        ],
                    );
                    if !view.is_empty() {
                        c.env("OSMUND_PHONE_VIEW", view);
                    }
                    let out = finish(&mut c, Duration::from_secs(60), &dir)?;
                    let facts: Value = out
                        .lines()
                        .rev()
                        .find_map(|l| serde_json::from_str(l).ok())
                        .unwrap_or(Value::Null);
                    // A page that is missing leaves next to nothing
                    if facts["nodes"].as_i64().unwrap_or(0) < 1000 {
                        return said("its screens don't load");
                    }
                }
            }
            for f in &m.files {
                if let Some(k) = bundle::kernel_of(&f.path) {
                    if !bundle::is_for_kernel(&fs::read(files.join(&f.path))?, k) {
                        return said(format!("{} is for another kernel", f.path));
                    }
                }
            }
            for t in &m.tries {
                let mut words = t.split(' ');
                let path = files.join(words.next().unwrap_or(""));
                let args: Vec<&str> = words.collect();
                finish(&mut as_owner(&path, &args), Duration::from_secs(10), &dir)
                    .map_err(|e| Problem(format!("{t}: {e}")))?;
            }
            Ok(())
        })();
        let _ = fs::remove_dir_all(&dir);
        tried.map_err(|e| {
            Problem(format!(
                "This version doesn't work on this phone ({e}). Nothing was changed"
            ))
        })
    }

    /// Makes the switch count: what changed is started again, and nothing else.
    fn follow(&mut self, needs: &Needs, services: bool, fresh: &[(String, String)]) -> Result<()> {
        if services || !fresh.is_empty() {
            phone::run(&["systemctl", "daemon-reload"]);
        }
        if needs.drivers && !self.list_drivers() {
            return said("the list of drivers could not be made");
        }
        if needs.rules {
            phone::run(&["udevadm", "control", "--reload"]);
        }
        for u in &needs.units {
            if !phone::run(&["systemctl", "try-restart", u]) {
                return said(format!("{u} did not start"));
            }
        }
        for (u, target) in fresh {
            if target != "sysinit.target" && !phone::run(&["systemctl", "start", u]) {
                return said(format!("{u} did not start"));
            }
        }
        if needs.session {
            if !phone::run(&["systemctl", "restart", "osmund-phone.service"]) {
                return said("the screen did not come back");
            }
        } else if needs.shell {
            shell::change(&self.p)?;
        }
        self.shown = true;
        Ok(())
    }

    /// modprobe finds a driver by this list. It belongs to the kernel's folder, and follows what is in there.
    fn list_drivers(&self) -> bool {
        let root = self.p.root.to_string_lossy().into_owned();
        phone::run(&["depmod", "-b", &root, "-a", &phone::kernel(&self.p)])
    }

    fn look_after(&self, before: Health) -> Result<()> {
        self.busy("look", 0.0);
        before
            .back(&self.p, patience(120))
            .map_err(|w| Problem(w.into()))
    }

    /// Everything works: this is the version now, and the one before it is the way back.
    pub fn keep(&mut self) -> Result<()> {
        let Some(t) = self.state.trial.take() else {
            return Ok(());
        };
        self.state.previous = t.from;
        self.state.failed = None;
        self.state.updated = seconds();
        self.state.save(&self.p)?;
        disk::step();
        self.p.tidy(&[&self.state.previous])?;
        self.keeper()
    }

    /// The part that takes updates back at a start of the phone is a copy of a version that was kept. So no update
    /// can break its own way back.
    pub fn keeper(&self) -> Result<()> {
        let program = match std::env::var_os("OSMUND_UPDATE_SELF") {
            Some(s) => PathBuf::from(s),
            None => fs::canonicalize(self.p.at("usr/local/bin/osmund-update"))
                .or_else(|_| std::env::current_exe())?,
        };
        let bytes = fs::read(program)?;
        let at = self.p.keeper();
        if fs::read(&at).ok().as_deref() != Some(&bytes) {
            disk::folder(at.parent().unwrap_or(&self.p.root), 0o755)?;
            disk::write(&at, &bytes, 0o755)?;
        }
        let units = self.p.at("etc/systemd/system");
        disk::folder(&units.join("sysinit.target.wants"), 0o755)?;
        for (name, text) in [
            ("osmund-update-guard.service", GUARD),
            ("osmund-update-settle.service", SETTLE),
        ] {
            let at = units.join(name);
            if fs::read_to_string(&at).ok().as_deref() != Some(text) {
                disk::write(&at, text.as_bytes(), 0o644)?;
            }
            let want = units.join("sysinit.target.wants").join(name);
            if fs::symlink_metadata(&want).is_err() {
                disk::link(&Path::new("/etc/systemd/system").join(name), &want)?;
            }
        }
        Ok(())
    }

    /// Back to the version before, at once, with what runs started again.
    fn take_back(&mut self, why: &str) -> Result<()> {
        let Some(t) = self.state.trial.clone() else {
            return Ok(());
        };
        self.busy("back", 0.0);
        let old = self.p.manifest(&t.from)?;
        let new = self.p.manifest(&t.to).unwrap_or_default();
        let was_in = self.p.current().as_deref() == Some(&t.to);
        self.only_back(why)?;
        if was_in {
            let (mut needs, services) = Needs::between(&new, &old, &[]);
            let session = phone::runs("osmund-phone.service");
            needs.session |= needs.shell && !shell::can(&self.p);
            if !session {
                (needs.shell, needs.session) = (false, true);
            } else if !self.shown && !needs.session {
                // The new shell never got as far as the screen: the old one is still there
                needs.shell = false;
            }
            // Whatever doesn't start now did not start before either
            let _ = self.follow(&needs, services || !t.wants.is_empty(), &[]);
        }
        Ok(())
    }

    /// The disk's part of going back. Safe to do again, from anywhere in it.
    fn only_back(&mut self, why: &str) -> Result<()> {
        let Some(t) = self.state.trial.clone() else {
            return Ok(());
        };
        let to = self.p.manifest(&t.to).unwrap_or_default();
        let from = self.p.manifest(&t.from).unwrap_or_default();
        if self.p.current().as_deref() == Some(&t.to) {
            self.p.switch(&t.from)?;
        }
        if Needs::between(&to, &from, &[]).0.drivers {
            self.list_drivers();
        }
        for w in &t.wants {
            let _ = fs::remove_file(self.p.at(w));
            disk::step();
        }
        if !t.back {
            self.state.failed = Some(Failed {
                number: to.number,
                name: to.name,
                why: why.into(),
                at: seconds(),
            });
        }
        self.state.trial = None;
        self.state.save(&self.p)?;
        disk::step();
        let keep = [self.state.previous.clone(), t.from];
        self.p.tidy(&[&keep[0], &keep[1]])
    }

    // ---- At a start of the phone

    /// Before anything of ours has started. True: this start has to be done over, with the old version.
    pub fn guard(&mut self) -> Result<bool> {
        let services = self.p.mend()?;
        if let Some(t) = self.state.trial.clone() {
            // It was never asked to survive a restart, or the last start with it did not say it went well
            if !t.restart || t.starts > 0 {
                let why = if t.restart {
                    "the phone did not come up with it"
                } else {
                    "the phone went off while it was being tried"
                };
                let was_in = self.p.current().as_deref() == Some(&t.to);
                self.only_back(why)?;
                self.p.mend()?;
                self.state.note = format!("The update was taken back: {why}");
                self.state.wrong = true;
                self.state.save(&self.p)?;
                self.may_start_again();
                return Ok(was_in);
            }
            if let Some(t) = &mut self.state.trial {
                t.starts += 1;
            }
            self.state.save(&self.p)?;
            // The rescue in the boot image would keep the next start from getting here
            self.may_start_again();
        }
        if services {
            phone::run(&["systemctl", "daemon-reload"]);
        }
        Ok(false)
    }

    fn may_start_again(&self) {
        let _ = fs::remove_file(self.p.at("var/lib/osmund/boot-pending"));
    }

    /// After a start with an update that needed one: kept when everything works, taken back when it doesn't. True:
    /// the phone has to start again.
    pub fn settle(&mut self) -> Result<bool> {
        let Some(t) = self.state.trial.clone() else {
            return Ok(false);
        };
        let set_up = phone::owner(&self.p).is_some();
        // Somebody may have a compositor.conf of their own, with the shell started in another way
        let keeps = fs::read_to_string(self.p.at("etc/osmund/mobile/compositor.conf"))
            .is_ok_and(|t| t.contains("phone-shell"));
        // A network is not asked for: the phone may be somewhere without one
        let wanted = Health {
            session: set_up,
            shell: set_up && keeps,
            modem: t.modem,
            touch: t.touch,
            network: false,
        };
        match wanted.back(&self.p, patience(300)) {
            Ok(()) => {
                self.keep()?;
                self.end("", false)?;
                Ok(false)
            }
            Err(why) => {
                self.only_back(why)?;
                self.end(&format!("The update was taken back: {why}"), true)?;
                self.may_start_again();
                Ok(true)
            }
        }
    }

    // ---- By itself

    /// Once an hour. Looks once a day at most, and installs only at night, if that is what the person chose.
    pub fn round(&mut self) -> Result<()> {
        if self.state.how == "off" || self.keys.is_empty() || self.state.trial.is_some() {
            return Ok(());
        }
        if !phone::on_wifi(&self.p) {
            return Ok(());
        }
        if seconds() - self.state.looked > 20 * 3600 {
            fetch::look(self)?;
        }
        let Some(w) = self.state.waiting.clone() else {
            return Ok(());
        };
        let failed = self.state.failed.as_ref().map_or(0, |f| f.number);
        let wanted = !w.file && !w.older && w.number != self.state.skip && w.number != failed;
        if self.state.how != "night" || !wanted || !phone::asleep(&self.p) {
            return Ok(());
        }
        if !w.ready {
            fetch::get(self)?;
        }
        match self.install(&Yes::default()) {
            Ok(()) => self.end(&format!("Updated to {} in the night", w.name), false),
            Err(Stop::Wait(_)) => {
                self.idle();
                Ok(())
            }
            Err(Stop::Wrong(e)) => self.end(&e.0, true),
        }
    }
}

/// Runs to its end, or not past `most`. Its output goes to a file, as a pipe could fill up.
fn finish(c: &mut Command, most: Duration, dir: &Path) -> Result<String> {
    let log = dir.join(format!("out-{}", disk::hex(&seconds().to_le_bytes())));
    let out = File::create(&log)?;
    let mut child = c
        .stdout(out.try_clone()?)
        .stderr(out)
        .spawn()
        .map_err(|e| Problem(e.to_string()))?;
    let end = Instant::now() + most;
    let status = loop {
        if let Some(s) = child.try_wait()? {
            break s;
        }
        if Instant::now() > end {
            let _ = child.kill();
            let _ = child.wait();
            return said("it took too long");
        }
        sleep(Duration::from_millis(20));
    };
    let text = String::from_utf8_lossy(&disk::peek(&log, 1 << 20).unwrap_or_default()).into_owned();
    if status.success() {
        return Ok(text);
    }
    let last = text.lines().rev().find(|l| !l.trim().is_empty());
    said(
        last.unwrap_or("it stopped")
            .chars()
            .take(200)
            .collect::<String>(),
    )
}

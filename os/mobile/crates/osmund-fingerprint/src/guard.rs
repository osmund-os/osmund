//! What must hold before the phone's secure storage may be written: copies, the owner's agreement, and
//! nothing changed since.
use crate::{fail, sha256_file, Result};
use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, IsTerminal, Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;

const SENTENCE: &str = "write to the secure storage";

/// Where things are. The tests have their own.
pub struct Phone {
    /// Google's programs, from the owner's image, with our two beside them
    pub files: PathBuf,
    pub state: PathBuf,
    pub run: PathBuf,
    pub block: PathBuf,
    pub dev: PathBuf,
    pub mounts: PathBuf,
    pub boot_id: PathBuf,
    pub set_readonly: fn(&Path) -> Result<()>,
}

impl Phone {
    pub fn real() -> Phone {
        let paths =
            osmund_core::OsPaths::resolve(osmund_core::OsKind::Linux, "/root", None, None, None);
        Phone {
            files: paths.fingerprint_files_dir(),
            state: paths.fingerprint_state_dir(),
            run: paths.fingerprint_run_dir(),
            block: "/sys/class/block".into(),
            dev: "/dev".into(),
            mounts: "/proc/mounts".into(),
            boot_id: "/proc/sys/kernel/random/boot_id".into(),
            set_readonly: |dev| {
                let ask = |what: &str| Command::new("blockdev").arg(what).arg(dev).output();
                ask("--setro")?;
                match ask("--getro")?.stdout.trim_ascii() {
                    b"1" => Ok(()),
                    _ => fail(format!("{} would not become read-only", dev.display())),
                }
            },
        }
    }

    /// Trusty's lasting store, as Linux has it.
    pub fn store(&self) -> PathBuf {
        self.state.join("store/0")
    }
    pub fn calibration(&self) -> PathBuf {
        self.state.join("mfg_data.img")
    }
    pub fn started(&self) -> PathBuf {
        self.run.join("started")
    }

    fn partition(&self, name: &str) -> Result<PathBuf> {
        for e in fs::read_dir(&self.block)? {
            let e = e?;
            let about = fs::read_to_string(e.path().join("uevent")).unwrap_or_default();
            if about
                .lines()
                .any(|l| l.strip_prefix("PARTNAME=") == Some(name))
            {
                return Ok(self.dev.join(e.file_name()));
            }
        }
        fail(format!("this phone has no {name} partition"))
    }

    /// The partition, sure to be neither mounted nor writable. Mounting it even to read can write to it, to
    /// repair its journal.
    pub fn untouched(&self, name: &str) -> Result<PathBuf> {
        let dev = self.partition(name)?;
        let mounts = fs::read_to_string(&self.mounts)?;
        if mounts
            .lines()
            .any(|l| l.split(' ').next().is_some_and(|d| Path::new(d) == dev))
        {
            return fail(format!("{name} is mounted. Nothing was read or started"));
        }
        (self.set_readonly)(&dev)?;
        Ok(dev)
    }
}

// --- what was copied and agreed --------------------------------------------------------------------------

/// `name value` lines. The names: store, mfg_data (sha256 of each copy), agreed, agreed-changed (when).
#[derive(Default)]
pub struct Record(BTreeMap<String, String>);

impl Record {
    pub fn load(p: &Phone) -> Result<Record> {
        let path = p.state.join("record");
        let text = match fs::read_to_string(&path) {
            Ok(t) => t,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Record::default()),
            Err(e) => return Err(e.into()),
        };
        let r = Record(
            text.lines()
                .filter_map(|l| l.split_once(' '))
                .map(|(k, v)| (k.into(), v.into()))
                .collect(),
        );
        // Losing the record must never look like a fresh phone
        if r.get("store").len() != 64 || r.get("mfg_data").len() != 64 {
            return fail(format!(
                "{} is damaged. Do not delete it: ask first",
                path.display()
            ));
        }
        Ok(r)
    }
    pub fn get(&self, name: &str) -> &str {
        self.0.get(name).map_or("", String::as_str)
    }
    pub fn has(&self, name: &str) -> bool {
        self.0.contains_key(name)
    }
    fn save(&self, p: &Phone) -> Result<()> {
        let text: String = self.0.iter().map(|(k, v)| format!("{k} {v}\n")).collect();
        write_safely(&p.state.join("record"), text.as_bytes())
    }
}

/// On the disk before it counts: a phone that stops next must not come back without it.
fn write_safely(path: &Path, data: &[u8]) -> Result<()> {
    let new = path.with_extension("new");
    let _ = fs::remove_file(&new);
    let mut f = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&new)?;
    f.write_all(data)?;
    f.sync_all()?;
    fs::rename(&new, path)?;
    if let Some(dir) = path.parent() {
        File::open(dir)?.sync_all()?;
    }
    Ok(())
}

fn now() -> String {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
        .to_string()
}

// --- the copies ------------------------------------------------------------------------------------------

/// persist:/ss/0, read without mounting persist.
fn read_store(persist: &Path, to: &Path) -> Result<()> {
    let ask = |what: String| {
        Command::new("debugfs")
            .arg("-R")
            .arg(what)
            .arg(persist)
            .output()
    };
    let _ = fs::remove_file(to);
    ask(format!("dump /ss/0 {}", to.display()))?;
    let about = ask("stat /ss/0".into())?;
    let about = String::from_utf8_lossy(&about.stdout).into_owned();
    let size = about
        .split("Size: ")
        .nth(1)
        .and_then(|s| s.split_whitespace().next()?.parse::<u64>().ok());
    let got = fs::metadata(to).map_or(0, |m| m.len());
    if got == 0 || size != Some(got) {
        return fail("Trusty's store could not be read from persist, or is empty");
    }
    fs::set_permissions(to, fs::Permissions::from_mode(0o600))?;
    File::open(to)?.sync_all()?;
    Ok(())
}

pub fn copy(p: &Phone) -> Result<String> {
    if Record::load(p)?.has("store") || p.state.join("store").exists() {
        return fail("the copies are already made");
    }
    let (persist, mfg) = (p.untouched("persist")?, p.untouched("mfg_data")?);
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(p.state.join("store.new"))?;
    fs::set_permissions(&p.state, fs::Permissions::from_mode(0o700))?;
    let new = p.state.join("store.new/0");
    read_store(&persist, &new)?;
    let mut calibration = Vec::new();
    File::open(mfg)?.read_to_end(&mut calibration)?;
    if calibration.is_empty() {
        return fail("mfg_data could not be read");
    }
    write_safely(&p.calibration(), &calibration)?;
    let mut r = Record::default();
    r.0.insert("store".into(), sha256_file(&new)?);
    r.0.insert("mfg_data".into(), sha256_file(&p.calibration())?);
    fs::rename(p.state.join("store.new"), p.state.join("store"))?;
    r.save(p)?;
    let note = if calibration.iter().all(|b| *b == 0) {
        "\nmfg_data is all zeros: the sensor has no factory calibration"
    } else {
        ""
    };
    Ok(format!(
        "{}  store/0\n{}  mfg_data.img\nin {}{note}",
        r.get("store"),
        r.get("mfg_data"),
        p.state.display()
    ))
}

// --- the owner's agreement ---------------------------------------------------------------------------------

fn changed(p: &Phone, r: &Record) -> Result<bool> {
    Ok(sha256_file(&p.store())? != r.get("store"))
}

pub fn agree(p: &Phone) -> Result<()> {
    if !(io::stdin().is_terminal() && io::stdout().is_terminal()) {
        return fail("only the owner can agree, typing at a terminal");
    }
    let text = agree_with(p, &mut io::stdin().lock(), &mut io::stdout())?;
    println!("{text}");
    Ok(())
}

/// Never call this with answers that did not come from a person.
pub fn agree_with(
    p: &Phone,
    answers: &mut impl BufRead,
    out: &mut impl Write,
) -> Result<&'static str> {
    let mut r = Record::load(p)?;
    if !r.has("store") {
        return fail("make the copies first: osmund-fingerprint copy");
    }
    let again = r.has("agreed") && changed(p, &r)?;
    if r.has("agreed") && (!again || r.has("agreed-changed")) {
        return fail("already agreed");
    }
    let mut ask = |question: String| -> Result<String> {
        write!(out, "{question} ")?;
        out.flush()?;
        let mut line = String::new();
        answers.read_line(&mut line)?;
        Ok(line.trim().to_string())
    };
    if again {
        ask("\nTrusty has changed its lasting store since fingerprints were first started. Linux has the new one, and\n\
             the one in persist is out of date. If you go back to Android, it may take its secure storage as\n\
             tampered with, and keys kept there can be lost for good. Press Enter to go on."
            .into())?;
    } else {
        ask(format!(
            "\nStarting fingerprints writes to the phone's secure storage (RPMB). It cannot be backed up or put back.\n\n\
             - Android's fingerprints, PIN checks and stored keys on this phone may stop working for good, even\n  \
               after Android is installed again.\n\
             - persist and mfg_data are not written. Trusty uses a copy of its store, and that copy and the\n  \
               original can drift apart.\n\n\
             First copy store/0 and mfg_data.img from {} to another computer. Press Enter when they are there.",
            p.state.display()
        ))?;
        for (file, name) in [("store/0", "store"), ("mfg_data.img", "mfg_data")] {
            let typed = ask(format!(
                "On that computer, run: sha256sum {file}\nThe first 12 characters it shows:"
            ))?
            .to_lowercase();
            if typed.len() < 12 || !r.get(name).starts_with(&typed) {
                return fail(format!(
                    "that is not the {file} on this phone. Nothing was changed"
                ));
            }
        }
    }
    if ask(format!("Type \"{SENTENCE}\" to agree:"))? != SENTENCE {
        return fail("not agreed. Nothing was changed");
    }
    r.0.insert(
        if again { "agreed-changed" } else { "agreed" }.into(),
        now(),
    );
    r.save(p)?;
    Ok("Agreed. Nothing has been written yet. That happens at the first start.")
}

/// Every check before Trusty's storage service runs. If it returns Ok, this start is the only one until
/// the phone restarts, even if a later step fails: Trusty remembers its storage until then, and a second
/// start in the same boot has crashed it on another phone.
pub fn before_storage(p: &Phone) -> Result<()> {
    if p.started().exists() {
        return fail("already started since the phone was switched on. Restart it to start again");
    }
    let r = Record::load(p)?;
    if !r.has("agreed") {
        return fail(
            "the owner has not agreed to write the secure storage: osmund-fingerprint agree",
        );
    }
    if !p.store().is_file() {
        return fail("the copy of Trusty's store is gone. Do not make a new one: ask first");
    }
    if changed(p, &r)? && !r.has("agreed-changed") {
        return fail("Trusty changed its lasting store. The owner has to agree again: osmund-fingerprint agree");
    }
    let persist = p.untouched("persist")?;
    p.untouched("mfg_data")?;
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&p.run)?;
    let now = p.run.join("store-in-persist");
    read_store(&persist, &now)?;
    let same = sha256_file(&now)? == r.get("store");
    fs::remove_file(&now)?;
    if !same {
        return fail("the store in persist changed since it was copied. Did Android run? Ask before going on");
    }
    // A start that never finished may have stopped Trusty, and the sound processor with it: sit a boot out
    let (pending, boot) = (
        p.state.join("start-pending"),
        fs::read_to_string(&p.boot_id)?,
    );
    if fs::read_to_string(&pending).is_ok_and(|b| b != boot) {
        fs::remove_file(&pending)?;
        return fail("the last start never finished. Fingerprints stay off until the next restart");
    }
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(p.started())?;
    write_safely(&pending, boot.as_bytes())
}

/// The start got as far as it should.
pub fn finished(p: &Phone) {
    let _ = fs::remove_file(p.state.join("start-pending"));
}

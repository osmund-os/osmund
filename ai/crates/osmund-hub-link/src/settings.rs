//! Our own settings (on or off, and what each phone may do), and what we read of the phone
//! companion's: its one list of paired phones. Theirs is read and never written.

use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use osmund_ai_core::link::{auth, Level, Permissions};
use p256::{pkcs8::DecodePrivateKey, SecretKey};
use serde::{Deserialize, Serialize};
use serde_json::Value;

fn dir(var: &str, fallback: &str) -> PathBuf {
    std::env::var_os(var).filter(|v| !v.is_empty()).map(PathBuf::from).unwrap_or_else(|| home().join(fallback))
}
pub fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| "/nonexistent".into())
}
fn file() -> PathBuf {
    dir("XDG_CONFIG_HOME", ".config").join("osmund/hub-link.json")
}
pub fn state_dir() -> PathBuf {
    dir("XDG_STATE_HOME", ".local/state").join("osmund/hub-link")
}
/// The phone companion's folder is moving from obuntu to osmund: the new place counts once it has the file.
fn first_there(base: PathBuf, name: &str) -> PathBuf {
    let new = base.join("osmund/phone").join(name);
    if new.exists() { new } else { base.join("obuntu/phone").join(name) }
}
fn companion(name: &str) -> PathBuf {
    first_there(dir("XDG_CONFIG_HOME", ".config"), name)
}

pub fn private_dir(p: &Path) -> io::Result<()> {
    fs::DirBuilder::new().recursive(true).mode(0o700).create(p)
}

/// All or nothing, 0600.
fn write_private(p: &Path, bytes: &[u8]) -> io::Result<()> {
    let tmp = p.with_extension(format!("{}.tmp", std::process::id()));
    let _ = fs::remove_file(&tmp);
    let mut f = OpenOptions::new().write(true).create_new(true).mode(0o600).open(&tmp)?;
    f.write_all(bytes)?;
    fs::rename(tmp, p)
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Phone {
    /// AI Hub is switched on for this phone.
    pub on: bool,
    /// Its Tailscale device, by Tailscale's own lasting id. Its key is good from there only.
    pub node: String,
    pub node_name: String,
    pub last_seen: u64,
    #[serde(flatten)]
    pub permissions: Permissions,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub enabled: bool,
    /// By the companion's id. One that the companion no longer has was removed there.
    pub phones: BTreeMap<String, Phone>,
}

impl Settings {
    /// A damaged file is the same as none: everything off.
    pub fn load() -> Settings {
        let mut s: Settings = fs::read(file()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        for p in s.phones.values_mut() {
            p.permissions.level = p.permissions.level.min(Level::Sandbox);
        }
        s
    }

    /// Changes the file while nobody else can.
    pub fn change<T>(f: impl FnOnce(&mut Settings) -> T) -> io::Result<T> {
        let path = file();
        private_dir(path.parent().unwrap_or(Path::new("/")))?;
        let lock: File = OpenOptions::new().create(true).truncate(false).write(true).mode(0o600).open(path.with_extension("lock"))?;
        lock.lock()?;
        let mut s = Settings::load();
        let out = f(&mut s);
        write_private(&path, &serde_json::to_vec_pretty(&s).map_err(io::Error::other)?)?;
        Ok(out)
    }
}

/// A phone in the companion's list.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Paired {
    pub id: String,
    pub name: String,
    #[serde(rename = "pub")]
    pub key: String,
}

fn read_json(p: PathBuf) -> Value {
    fs::read(p).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or(Value::Null)
}

pub fn paired() -> Vec<Paired> {
    let v = read_json(companion("devices.json"));
    let rows = v.get("devices").and_then(Value::as_array).cloned().unwrap_or_default();
    rows.into_iter()
        .filter_map(|r| serde_json::from_value::<Paired>(r).ok())
        .filter(|d| d.id.len() == 16 && d.id.bytes().all(|b| b.is_ascii_hexdigit()))
        .collect()
}

pub fn companion_on() -> bool {
    read_json(companion("phone.json")).get("enabled") == Some(&Value::Bool(true))
}

/// Is a pairing code showing right now?
pub fn pairing_open() -> bool {
    let run = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).filter(|p| p.is_dir());
    let p = first_there(run.unwrap_or_else(|| dir("XDG_STATE_HOME", ".local/state")), "pairing.json");
    read_json(p).get("expires").and_then(Value::as_f64).is_some_and(|t| t > auth::now() as f64)
}

/// This computer's identity key, which phones learnt when they were paired.
pub fn identity() -> Result<SecretKey, String> {
    let pem = fs::read_to_string(companion("identity.pem"))
        .map_err(|_| "no phone has been paired yet: turn the phone companion on first".to_string())?;
    SecretKey::from_pkcs8_pem(&pem).map_err(|_| "the phone companion's identity key is damaged".into())
}

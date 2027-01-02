//! The update as one file:
//!
//! ```text
//! "OSMUND-UPDATE 1\n"
//! how many signatures (4 bytes), then for each: the public key (32) and the signature (64)
//! how long the list is (4 bytes), then the list, as JSON
//! the files one after another in the order of the list, gzip over all of it. One that is the same as an earlier
//! one is not there again
//! ```
//!
//! The signature is over the list, and the list has the SHA-256 of the packed files and of every file in them. So
//! the order is: the lengths above, the signature, the list, the packed hash, and only then anything is unpacked.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Component, Path};

use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use fips204::ml_dsa_65;
use fips204::traits::{SerDes, Signer as PqcSigner, Verifier as PqcVerifier};
use serde::{Deserialize, Serialize};

use crate::{disk, said, Problem, Result};

pub const MAGIC: &[u8; 16] = b"OSMUND-UPDATE 1\n";
/// Hybrid Ed25519 + NIST FIPS 204 ML-DSA-65 update bundle magic.
pub const MAGIC_PQC: &[u8; 16] = b"OSMUND-UPDATE 2\n";
/// What is signed begins with this, so the key's signatures can't be taken for anything else.
const SIGNED: &[u8] = b"osmund-update 1\0";
/// Domain-separation prefix & FIPS 204 context for hybrid ML-DSA-65 + Ed25519 bundles.
const SIGNED_PQC: &[u8] = b"osmund-update 2\0";
const MOST_KEYS: usize = 4;
pub const ML_DSA_65_PK_LEN: usize = ml_dsa_65::PK_LEN;
pub const ML_DSA_65_SIG_LEN: usize = ml_dsa_65::SIG_LEN;
pub type PqcPublicKey = ml_dsa_65::PublicKey;
pub type PqcPrivateKey = ml_dsa_65::PrivateKey;
pub const LONGEST_LIST: usize = 8 << 20;
pub const LONGEST_HEAD: u64 =
    (LONGEST_LIST + 28 + MOST_KEYS * (96 + ML_DSA_65_PK_LEN + ML_DSA_65_SIG_LEN)) as u64;
pub const LARGEST: u64 = 2 << 30;

const BROKEN: &str = "This is not an OSmund update, or it did not arrive whole";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Entry {
    /// From the root, without a slash in front
    pub path: String,
    pub size: u64,
    pub sha256: String,
    pub mode: u32,
    /// What a change to it needs: see [`crate::work::Needs`]. Empty: nothing
    #[serde(skip_serializing_if = "String::is_empty")]
    pub needs: String,
    /// Settings files only: how it was in earlier versions. One that is none of these was changed by someone, and stays
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub was: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Packed {
    pub size: u64,
    pub sha256: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Manifest {
    pub format: u32,
    /// Which phones it is for
    pub phones: Vec<String>,
    /// Only ever goes up
    pub number: u64,
    /// What people call it
    pub name: String,
    /// The oldest number it can be put on. 0 is a phone that was set up by hand
    pub from: u64,
    /// Seconds since 1970
    pub made: i64,
    /// What's new, in plain words
    pub notes: Vec<String>,
    pub packed: Packed,
    pub files: Vec<Entry>,
    /// Folders that are ours as a whole
    pub folders: Vec<String>,
    /// Services to switch on where they are new: "osmund-update.socket sockets.target"
    pub start: Vec<String>,
    /// Programs that must at least start, with what to ask them
    pub tries: Vec<String>,
}

/// Where an update may put something.
const MAY: [&str; 31] = [
    // Our graphics library
    "opt/osmund-mesa/",
    // Only /extra of a kernel: see may()
    "usr/lib/modules/",
    "usr/local/bin/osmund-",
    "usr/local/bin/obuntu-",
    "usr/lib/osmund/",
    "usr/share/osmund/",
    "usr/share/obuntu/",
    "usr/share/applications/",
    "usr/share/alsa/ucm2/",
    "usr/share/pipewire/",
    "usr/share/wireplumber/",
    "usr/share/doc/osmund",
    "etc/osmund/",
    "etc/systemd/system/osmund-",
    "etc/systemd/network/",
    "etc/systemd/logind.conf.d/",
    "etc/systemd/sleep.conf.d/",
    "etc/systemd/system.conf.d/",
    "etc/udev/rules.d/",
    "etc/polkit-1/rules.d/",
    "etc/NetworkManager/conf.d/",
    "etc/nftables.d/",
    "etc/modprobe.d/",
    "etc/modules-load.d/",
    "etc/fonts/",
    "etc/firefox/",
    "etc/xdg/",
    "etc/sway/",
    "etc/sysctl.d/",
    "etc/tmpfiles.d/",
    "etc/pipewire/",
];

/// And where not, although it is under one of those: what the boot image writes there itself at every start,
/// what belongs to this one phone, and the part that takes an update back.
const MAY_NOT: [&str; 11] = [
    "usr/lib/osmund/usb-gadget-keeper",
    "etc/systemd/system/osmund-usb-gadget.service",
    "etc/systemd/system.conf.d/10-osmund-watchdog.conf",
    "etc/osmund/device.conf",
    "etc/osmund/modem/",
    "etc/osmund/mobile/theme",
    "etc/osmund/mobile/use-gpu",
    "usr/lib/osmund/modem-vendor",
    "etc/systemd/system/osmund-update-guard.service",
    "etc/systemd/system/osmund-update-settle.service",
    "etc/systemd/system/osmund-phone.service.d",
];

const MODULES: &str = "usr/lib/modules/";

/// The kernel a driver is for: "7.4.0-osmund" of "usr/lib/modules/7.4.0-osmund/extra/lwis.ko". Everything else that
/// belongs to a kernel comes with that kernel.
pub fn kernel_of(path: &str) -> Option<&str> {
    let (kernel, rest) = path.strip_prefix(MODULES)?.split_once('/')?;
    let driver = rest.strip_prefix("extra/")?;
    let plain = |b: u8| b.is_ascii_alphanumeric() || b"._+-".contains(&b);
    (kernel.bytes().all(plain) && !kernel.starts_with('.') && driver.ends_with(".ko"))
        .then_some(kernel)
}

/// Folders that an update may own as a whole.
fn may_own(path: &str) -> bool {
    path == "opt/osmund-mesa"
        || (path.starts_with("usr/share/osmund/") && may(path))
        || kernel_of(&format!("{path}/x.ko")).is_some_and(|k| path == format!("{MODULES}{k}/extra"))
}

/// Whether a driver was built for this kernel. It says so itself, and the kernel refuses it otherwise.
pub fn is_for_kernel(driver: &[u8], kernel: &str) -> bool {
    let wanted = format!("vermagic={kernel} ");
    driver.windows(wanted.len()).any(|w| w == wanted.as_bytes())
}

/// A plain path from the root, somewhere an update may write.
pub fn may(path: &str) -> bool {
    path.len() < 400
        && !path.ends_with('/')
        && !path.chars().any(char::is_control)
        && Path::new(path)
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
        && !path.contains("//")
        && !path.contains("/./")
        && MAY.iter().any(|m| path.starts_with(m))
        && (!path.starts_with(MODULES) || kernel_of(path).is_some())
        && !MAY_NOT.iter().any(|m| {
            path.strip_prefix(m.trim_end_matches('/'))
                .is_some_and(|r| r.is_empty() || r.starts_with('/'))
        })
}

fn is_hash(h: &str) -> bool {
    h.len() == 64 && h.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

pub fn is_unit(name: &str) -> bool {
    name.starts_with("osmund-")
        && name.len() < 100
        && name.rsplit_once('.').is_some_and(|(_, kind)| {
            ["service", "socket", "timer", "path", "target"].contains(&kind)
        })
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.@".contains(&b))
}

impl Manifest {
    /// Signed or not, a list that makes no sense goes no further.
    pub fn check(&self) -> Result<()> {
        let bad = |what: &str| said(format!("This update was made wrongly ({what})"));
        if self.format != 1 {
            return said("This update is for a newer OSmund. Install the one before it first");
        }
        if self.number == 0 || self.number >= 1 << 53 || self.name.is_empty() {
            return bad("number");
        }
        if self.name.len() > 60 || self.notes.len() > 60 || self.notes.iter().any(|n| n.len() > 600)
        {
            return bad("words");
        }
        if self.packed.size > LARGEST || !is_hash(&self.packed.sha256) {
            return bad("size");
        }
        let mut seen = HashSet::new();
        for p in &self.folders {
            let inside = self.folder_of(p).is_some();
            if inside || !may_own(p) || !seen.insert(p.as_str()) {
                return bad(p);
            }
        }
        let mut total = 0_u64;
        for f in &self.files {
            if !may(&f.path) || !seen.insert(&f.path) || f.mode & !0o755 != 0 || f.mode & 0o400 == 0
            {
                return bad(&f.path);
            }
            if !is_hash(&f.sha256) || !f.was.iter().all(|h| is_hash(h)) {
                return bad(&f.path);
            }
            total = total.saturating_add(f.size);
            crate::work::Needs::read(&f.needs)?;
        }
        // No file where another one's folder should be
        for f in &self.files {
            let mut up = Path::new(&f.path).parent();
            while let Some(p) = up {
                let p_str = p.to_str().unwrap_or("");
                if seen.contains(p_str) && !self.folders.iter().any(|x| x == p_str) {
                    return bad(&f.path);
                }
                up = p.parent();
            }
        }
        if total > LARGEST {
            return bad("size");
        }
        for s in &self.start {
            if !s
                .split_once(' ')
                .is_some_and(|(u, t)| is_unit(u) && t.ends_with(".target") && !t.contains('/'))
            {
                return bad(s);
            }
        }
        for t in &self.tries {
            if !self
                .files
                .iter()
                .any(|f| t.split(' ').next() == Some(&f.path) && f.mode & 0o100 != 0)
            {
                return bad(t);
            }
        }
        Ok(())
    }

    /// The folder of ours that this is in, if any.
    pub fn folder_of(&self, path: &str) -> Option<&str> {
        self.folders
            .iter()
            .map(String::as_str)
            .find(|d| path.strip_prefix(d).is_some_and(|r| r.starts_with('/')))
    }
    pub fn file(&self, path: &str) -> Option<&Entry> {
        self.files.iter().find(|f| f.path == path)
    }
    /// The kernels it has drivers for.
    pub fn kernels(&self) -> Vec<&str> {
        let mut all: Vec<&str> = self
            .files
            .iter()
            .filter_map(|f| kernel_of(&f.path))
            .collect();
        all.sort_unstable();
        all.dedup();
        all
    }
    pub fn size(&self) -> u64 {
        self.files.iter().map(|f| f.size).sum()
    }
}

/// The public keys this phone trusts: one of 64 hex digits on a line, and what follows a # is for people.
pub fn keys(text: &str) -> Vec<VerifyingKey> {
    text.lines()
        .map(|l| l.split('#').next().unwrap_or("").trim())
        .filter_map(|l| VerifyingKey::from_bytes(&unhex(l)?).ok())
        // A key so weak that anyone can sign for it
        .filter(|k| !k.is_weak())
        .take(MOST_KEYS)
        .collect()
}

/// Post-quantum ML-DSA-65 (NIST FIPS 204) public keys this phone trusts:
/// `ml-dsa-65:<3904 hex digits>` on a line, with `#` comments ignored.
pub fn pqc_keys(text: &str) -> Vec<PqcPublicKey> {
    text.lines()
        .map(|l| l.split('#').next().unwrap_or("").trim())
        .filter_map(|l| {
            let hex_part = l.strip_prefix("ml-dsa-65:")?.trim();
            let bytes = unhex_vec(hex_part, ML_DSA_65_PK_LEN)?;
            let arr: [u8; ML_DSA_65_PK_LEN] = bytes.try_into().ok()?;
            PqcPublicKey::try_from_bytes(arr).ok()
        })
        .take(MOST_KEYS)
        .collect()
}

fn unhex_vec(s: &str, expected_len: usize) -> Option<Vec<u8>> {
    let b = s.as_bytes();
    if b.len() != expected_len * 2 || !b.iter().all(u8::is_ascii_hexdigit) {
        return None;
    }
    let mut out = Vec::with_capacity(expected_len);
    for two in b.chunks(2) {
        out.push(u8::from_str_radix(std::str::from_utf8(two).ok()?, 16).ok()?);
    }
    Some(out)
}

fn unhex(s: &str) -> Option<[u8; 32]> {
    let bytes = unhex_vec(s, 32)?;
    bytes.try_into().ok()
}

fn words_to_sign(list: &[u8]) -> Vec<u8> {
    [SIGNED, list].concat()
}

fn words_to_sign_pqc(list: &[u8]) -> Vec<u8> {
    [SIGNED_PQC, list].concat()
}

/// The part before the packed files (v1 Ed25519).
pub fn head(list: &[u8], keys: &[SigningKey]) -> Vec<u8> {
    let len = |n: usize| u32::try_from(n).unwrap_or(u32::MAX).to_le_bytes();
    let mut out = MAGIC.to_vec();
    out.extend(len(keys.len()));
    for k in keys {
        out.extend(k.verifying_key().as_bytes());
        out.extend(k.sign(&words_to_sign(list)).to_bytes());
    }
    out.extend(len(list.len()));
    out.extend(list);
    out
}

/// Hybrid v2 header signed with Ed25519 and NIST FIPS 204 ML-DSA-65 keys.
pub fn head_hybrid(
    list: &[u8],
    ed_keys: &[SigningKey],
    pqc_keys: &[PqcPrivateKey],
) -> Result<Vec<u8>> {
    if pqc_keys.is_empty() || pqc_keys.len() > MOST_KEYS || ed_keys.len() > MOST_KEYS {
        return said("Hybrid update requires between 1 and 4 ML-DSA-65 keys");
    }
    let len = |n: usize| u32::try_from(n).unwrap_or(u32::MAX).to_le_bytes();
    let mut out = MAGIC_PQC.to_vec();
    out.extend(len(ed_keys.len()));
    let ed_words = words_to_sign_pqc(list);
    for k in ed_keys {
        out.extend(k.verifying_key().as_bytes());
        out.extend(k.sign(&ed_words).to_bytes());
    }
    out.extend(len(pqc_keys.len()));
    for sk in pqc_keys {
        let pk_bytes = sk.get_public_key().into_bytes();
        let sig_bytes = sk
            .try_sign(list, SIGNED_PQC)
            .map_err(|e| Problem(format!("ML-DSA-65 signing failed: {e}")))?;
        out.extend(pk_bytes);
        out.extend(sig_bytes);
    }
    out.extend(len(list.len()));
    out.extend(list);
    Ok(out)
}

/// A signed list, and how many bytes came before the packed files.
pub struct Head {
    pub manifest: Manifest,
    pub length: u64,
}

/// Reads and checks everything before the packed files (classical v1 trust store).
pub fn read_head(from: &mut impl Read, trusted: &[VerifyingKey]) -> Result<Head> {
    read_head_hybrid(from, trusted, &[])
}

/// Reads and checks everything before the packed files, enforcing FIPS 204 ML-DSA-65
/// whenever post-quantum keys are pinned on the phone (preventing downgrade to Ed25519-only).
pub fn read_head_hybrid(
    from: &mut impl Read,
    trusted_ed: &[VerifyingKey],
    trusted_pqc: &[PqcPublicKey],
) -> Result<Head> {
    if trusted_ed.is_empty() && trusted_pqc.is_empty() {
        return said("This phone has no key to check updates with yet, so it can't take any");
    }
    let broken = |_| Problem(BROKEN.into());
    let mut magic = [0; 16];
    from.read_exact(&mut magic).map_err(broken)?;
    if &magic == MAGIC {
        if !trusted_pqc.is_empty() {
            return said(
                "This update is missing a post-quantum ML-DSA-65 signature. It was not opened",
            );
        }
        return read_head_v1(from, trusted_ed);
    }
    if &magic == MAGIC_PQC {
        return read_head_v2(from, trusted_ed, trusted_pqc);
    }
    said(BROKEN)
}

fn read_head_v1(from: &mut impl Read, trusted: &[VerifyingKey]) -> Result<Head> {
    let broken = |_| Problem(BROKEN.into());
    let mut four = [0; 4];
    from.read_exact(&mut four).map_err(broken)?;
    let count = u32::from_le_bytes(four) as usize;
    if count == 0 || count > MOST_KEYS {
        return said(BROKEN);
    }
    let mut signed = Vec::new();
    for _ in 0..count {
        let (mut key, mut sig) = ([0; 32], [0; 64]);
        from.read_exact(&mut key).map_err(broken)?;
        from.read_exact(&mut sig).map_err(broken)?;
        signed.push((key, Signature::from_bytes(&sig)));
    }
    from.read_exact(&mut four).map_err(broken)?;
    let n = u32::from_le_bytes(four) as usize;
    if n > LONGEST_LIST {
        return said(BROKEN);
    }
    let mut list = Vec::new();
    from.take(n as u64).read_to_end(&mut list).map_err(broken)?;
    if list.len() != n {
        return said(BROKEN);
    }
    let words = words_to_sign(&list);
    let good = signed.iter().any(|(key, sig)| {
        trusted
            .iter()
            .any(|t| t.as_bytes() == key && t.verify_strict(&words, sig).is_ok())
    });
    if !good {
        return said("This update is not signed by OSmund. It was not opened");
    }
    let manifest: Manifest = serde_json::from_slice(&list)
        .map_err(|_| Problem("This update was made wrongly (list)".into()))?;
    manifest.check()?;
    Ok(Head {
        manifest,
        length: (16 + 4 + count * 96 + 4 + n) as u64,
    })
}

fn read_head_v2(
    from: &mut impl Read,
    trusted_ed: &[VerifyingKey],
    trusted_pqc: &[PqcPublicKey],
) -> Result<Head> {
    if trusted_pqc.is_empty() {
        return said("This phone has no post-quantum ML-DSA-65 update key configured yet");
    }
    let broken = |_| Problem(BROKEN.into());
    let mut four = [0; 4];
    from.read_exact(&mut four).map_err(broken)?;
    let ed_count = u32::from_le_bytes(four) as usize;
    if ed_count > MOST_KEYS {
        return said(BROKEN);
    }
    let mut ed_signed = Vec::with_capacity(ed_count);
    for _ in 0..ed_count {
        let (mut key, mut sig) = ([0; 32], [0; 64]);
        from.read_exact(&mut key).map_err(broken)?;
        from.read_exact(&mut sig).map_err(broken)?;
        ed_signed.push((key, Signature::from_bytes(&sig)));
    }

    from.read_exact(&mut four).map_err(broken)?;
    let pqc_count = u32::from_le_bytes(four) as usize;
    if pqc_count == 0 || pqc_count > MOST_KEYS {
        return said(BROKEN);
    }
    let mut pqc_signed = Vec::with_capacity(pqc_count);
    for _ in 0..pqc_count {
        let mut pk = vec![0u8; ML_DSA_65_PK_LEN];
        let mut sig = vec![0u8; ML_DSA_65_SIG_LEN];
        from.read_exact(&mut pk).map_err(broken)?;
        from.read_exact(&mut sig).map_err(broken)?;
        pqc_signed.push((pk, sig));
    }

    from.read_exact(&mut four).map_err(broken)?;
    let n = u32::from_le_bytes(four) as usize;
    if n > LONGEST_LIST {
        return said(BROKEN);
    }
    let mut list = Vec::new();
    from.take(n as u64).read_to_end(&mut list).map_err(broken)?;
    if list.len() != n {
        return said(BROKEN);
    }

    // Verify FIPS 204 ML-DSA-65 signature first.
    let pqc_good = pqc_signed.iter().any(|(pk_bytes, sig_bytes)| {
        let Ok(sig_arr): std::result::Result<[u8; ML_DSA_65_SIG_LEN], _> =
            sig_bytes.as_slice().try_into()
        else {
            return false;
        };
        trusted_pqc.iter().any(|trusted_pk| {
            trusted_pk.clone().into_bytes().as_slice() == pk_bytes.as_slice()
                && trusted_pk.verify(&list, &sig_arr, SIGNED_PQC)
        })
    });
    if !pqc_good {
        return said("This update failed post-quantum ML-DSA-65 verification. It was not opened");
    }

    // When Ed25519 keys are also configured, enforce hybrid verification (both classical & PQC).
    if !trusted_ed.is_empty() {
        let ed_words = words_to_sign_pqc(&list);
        let ed_good = ed_signed.iter().any(|(key, sig)| {
            trusted_ed
                .iter()
                .any(|t| t.as_bytes() == key && t.verify_strict(&ed_words, sig).is_ok())
        });
        if !ed_good {
            return said("This update failed hybrid Ed25519 verification. It was not opened");
        }
    }

    let manifest: Manifest = serde_json::from_slice(&list)
        .map_err(|_| Problem("This update was made wrongly (list)".into()))?;
    manifest.check()?;
    let header_len =
        16 + 4 + ed_count * 96 + 4 + pqc_count * (ML_DSA_65_PK_LEN + ML_DSA_65_SIG_LEN) + 4 + n;
    Ok(Head {
        manifest,
        length: header_len as u64,
    })
}

/// Where a file of an update comes from.
pub enum From<'a> {
    Packed(&'a mut dyn Read),
    Same(&'a Entry),
}

/// A file whose signature and packed hash are right, ready to be unpacked.
pub struct Checked {
    pub manifest: Manifest,
    file: File,
    start: u64,
}

pub fn check(path: &Path, trusted: &[VerifyingKey]) -> Result<Checked> {
    check_hybrid(path, trusted, &[])
}

pub fn check_hybrid(
    path: &Path,
    trusted_ed: &[VerifyingKey],
    trusted_pqc: &[PqcPublicKey],
) -> Result<Checked> {
    let mut file = File::open(path)?;
    let head = read_head_hybrid(&mut file, trusted_ed, trusted_pqc)?;
    let packed = &head.manifest.packed;
    if file.metadata()?.len() != head.length + packed.size {
        return said(BROKEN);
    }
    let (_, sum) = disk::pour(&mut (&file).take(packed.size), &mut std::io::sink())?;
    if sum != packed.sha256 {
        return said("This update did not arrive whole. Nothing was opened");
    }
    Ok(Checked {
        manifest: head.manifest,
        file,
        start: head.length,
    })
}

impl Checked {
    /// Hands every file to `put`, in order, and checks that `put` took what the list says. For one that is the same as
    /// an earlier one, `put` gets that one's entry instead of anything to read.
    pub fn unpack(
        &mut self,
        mut put: impl FnMut(&Entry, From) -> Result<(u64, String)>,
    ) -> Result<()> {
        self.file.seek(SeekFrom::Start(self.start))?;
        let mut all = flate2::read::GzDecoder::new((&self.file).take(self.manifest.packed.size));
        let mut had: HashMap<&str, &Entry> = HashMap::new();
        for f in &self.manifest.files {
            let (n, sum) = match had.get(f.sha256.as_str()) {
                Some(first) => put(f, From::Same(first))?,
                None => put(f, From::Packed(&mut (&mut all).take(f.size)))?,
            };
            had.entry(&f.sha256).or_insert(f);
            if n != f.size || sum != f.sha256 {
                return said(format!("A part of this update is damaged ({})", f.path));
            }
        }
        if all.read(&mut [0])? != 0 {
            return said("There is more in this update than it says");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn where_an_update_may_write() {
        for good in [
            "usr/local/bin/osmund-clock",
            "etc/systemd/system/osmund-phone.service",
            "usr/share/osmund/mobile/quickshell/phone-session.qml",
            "opt/osmund-mesa/lib/libEGL.so.1",
            "usr/lib/modules/7.4.0-osmund/extra/lwis.ko",
        ] {
            assert!(may(good), "{good}");
        }
        for bad in [
            "",
            "/usr/lib/osmund/x",
            "usr/lib/osmund/../../../etc/shadow",
            "usr/lib/osmund/./x",
            "usr/lib/osmund//x",
            "usr/lib/osmund/",
            "usr/lib/osmund/a\nb",
            "etc/shadow",
            "etc/sudoers.d/x",
            "boot/vmlinuz",
            "dev/block/sda",
            "usr/bin/sudo",
            "etc/systemd/system/ssh.service",
            "etc/osmund/device.conf",
            "etc/osmund/modem/board.props",
            "usr/lib/osmund/modem-vendor/x",
            "etc/systemd/system/osmund-update-guard.service",
            "opt/other/x",
            "usr/lib/modules/7.4.0/kernel/x.ko",
            "usr/lib/modules/7.4.0/modules.dep",
            "usr/lib/modules/7.4.0/extra/x.sh",
            "usr/lib/modules/../extra/x.ko",
            "usr/lib/modules/.x/extra/x.ko",
        ] {
            assert!(!may(bad), "{bad}");
        }
        assert!(may("etc/osmund/modem.conf"), "only the folder is closed");
        assert!(may_own("opt/osmund-mesa") && may_own("usr/lib/modules/7.4.0/extra"));
        for bad in [
            "opt",
            "usr/lib/modules/7.4.0",
            "usr/lib/modules",
            "usr/lib/osmund",
            "usr/share/osmund/",
        ] {
            assert!(!may_own(bad), "{bad}");
        }
    }

    #[test]
    fn keys_are_read_strictly() {
        let k = SigningKey::from_bytes(&[7; 32]).verifying_key();
        let good = disk::hex(k.as_bytes());
        assert_eq!(
            keys(&format!("# ours\n{good} # the first\n\nzz\n")).len(),
            1
        );
        assert!(keys(&"0".repeat(64)).is_empty(), "a weak key is no key");
        assert!(keys(&good[1..]).is_empty());
    }

    #[test]
    fn hybrid_mldsa65_and_ed25519_verification_and_downgrade_protection() {
        use fips204::traits::KeyGen;

        let ed_sk = SigningKey::from_bytes(&[9; 32]);
        let ed_pk = ed_sk.verifying_key();
        let (pqc_pk, pqc_sk) = ml_dsa_65::KG::keygen_from_seed(&[42; 32]);
        let (wrong_pqc_pk, _wrong_pqc_sk) = ml_dsa_65::KG::keygen_from_seed(&[99; 32]);

        let manifest = Manifest {
            format: 1,
            phones: vec!["raven".into()],
            number: 42,
            name: "2027.01-pqc".into(),
            from: 0,
            made: 1_767_374_000,
            notes: vec!["ML-DSA-65 hybrid signed A/B OTA".into()],
            packed: Packed {
                size: 0,
                sha256: "a".repeat(64),
            },
            files: vec![],
            folders: vec![],
            start: vec![],
            tries: vec![],
        };
        let list = serde_json::to_vec(&manifest).unwrap();

        // Parse ml-dsa-65:<hex> key from update-keys format
        let pqc_hex = disk::hex(&pqc_pk.clone().into_bytes());
        let parsed_pqc = pqc_keys(&format!(
            "# release keys\nml-dsa-65:{pqc_hex} # FIPS 204\nml-dsa-65:deadbeef\n"
        ));
        assert_eq!(parsed_pqc.len(), 1);

        // Hybrid v2 header verifies with both Ed25519 and ML-DSA-65 trusted keys
        let v2 = head_hybrid(&list, std::slice::from_ref(&ed_sk), &[pqc_sk]).unwrap();
        let checked = read_head_hybrid(&mut v2.as_slice(), &[ed_pk], &parsed_pqc).unwrap();
        assert_eq!(checked.manifest.number, 42);
        assert_eq!(checked.length, v2.len() as u64);

        // Tampering with a single manifest byte fails closed
        let mut tampered = v2.clone();
        let last = tampered.len() - 1;
        tampered[last] ^= 0x01;
        assert!(read_head_hybrid(&mut tampered.as_slice(), &[ed_pk], &parsed_pqc).is_err());

        // Wrong ML-DSA-65 public key fails closed
        assert!(read_head_hybrid(&mut v2.as_slice(), &[ed_pk], &[wrong_pqc_pk]).is_err());

        // Classical-only v1 bundle is rejected fail-closed when ML-DSA-65 keys are pinned (no downgrade)
        let v1 = head(&list, &[ed_sk]);
        let downgrade = read_head_hybrid(&mut v1.as_slice(), &[ed_pk], &parsed_pqc);
        assert!(downgrade.is_err());
    }
}

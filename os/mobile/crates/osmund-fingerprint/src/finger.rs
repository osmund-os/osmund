//! "finger": asks the reader service. On other phones, the fingerprint readers Ubuntu's fprintd knows.
//!
//! The last line says how it went: verify-match, verify-no-match, verify-timeout, verify-blocked,
//! enroll-completed, done, or "error" and why.
use crate::{fail, reader, Result};
use osmund_core::biometrics::{
    BiometricCapability, BiometricKind, BiometricProvider, BiometricVerifyOutcome,
};
use osmund_core::json::Json;
use osmund_core::{OsKind, OsPaths};
use std::fs;
use std::io::{self, BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

/// Concrete OSmund Mobile implementation of [`osmund_core::biometrics::BiometricProvider`]
/// backed by the local `osmund-fingerprint` reader Unix socket.
#[derive(Debug, Clone)]
pub struct MobileFingerprintProvider {
    socket: PathBuf,
    owner_file: PathBuf,
}

impl MobileFingerprintProvider {
    /// Constructs a provider using canonical system paths from [`osmund_core::OsPaths`].
    pub fn system() -> Self {
        let paths = OsPaths::resolve(OsKind::Linux, "/root", None, None, None);
        Self {
            socket: paths.fingerprint_socket(),
            owner_file: paths.fingerprint_owner_file(),
        }
    }

    /// Constructs a provider bound to explicit socket and owner-file paths (for tests).
    pub fn new(socket: impl Into<PathBuf>, owner_file: impl Into<PathBuf>) -> Self {
        Self {
            socket: socket.into(),
            owner_file: owner_file.into(),
        }
    }

    fn query_owner_uid(&self) -> Option<u32> {
        fs::read_to_string(&self.owner_file)
            .ok()?
            .trim()
            .parse::<u32>()
            .ok()
    }
}

impl BiometricProvider for MobileFingerprintProvider {
    fn capability(&self) -> std::result::Result<BiometricCapability, String> {
        let Ok(mut service) = UnixStream::connect(&self.socket) else {
            return Ok(BiometricCapability::unavailable(BiometricKind::Fingerprint));
        };
        if service.write_all(b"list\n\n").is_err() {
            return Ok(BiometricCapability::unavailable(BiometricKind::Fingerprint));
        }
        let mut last = String::new();
        for line in BufReader::new(service).lines() {
            match line {
                Ok(l) => last = l,
                Err(_) => return Ok(BiometricCapability::unavailable(BiometricKind::Fingerprint)),
            }
        }
        let Ok(json) = Json::parse(&last) else {
            return Ok(BiometricCapability::unavailable(BiometricKind::Fingerprint));
        };
        let hardware_present = json.get("reader").and_then(Json::as_bool).unwrap_or(false);
        let enrolled_count = json.get("enrolled").and_then(Json::as_u32).unwrap_or(0);
        let hbm_illuminated = json.get("hbm").and_then(Json::as_bool).unwrap_or(false);
        Ok(BiometricCapability {
            kind: BiometricKind::Fingerprint,
            hardware_present,
            enrolled_count,
            hbm_illuminated,
            ready: hardware_present && enrolled_count > 0,
        })
    }

    fn enrolled_ids(&self) -> std::result::Result<Vec<String>, String> {
        let cap = self.capability()?;
        if !cap.hardware_present || cap.enrolled_count == 0 {
            return Ok(Vec::new());
        }
        Ok((0..cap.enrolled_count)
            .map(|idx| format!("finger-{idx}"))
            .collect())
    }

    fn verify(&self, user: &str) -> std::result::Result<BiometricVerifyOutcome, String> {
        let user = user.trim();
        if user.is_empty() {
            return Ok(BiometricVerifyOutcome::Unavailable);
        }
        let Some(owner_uid) = self.query_owner_uid() else {
            return Ok(BiometricVerifyOutcome::Unavailable);
        };
        if reader::user_name(owner_uid).as_deref() != Some(user) {
            return Ok(BiometricVerifyOutcome::Unavailable);
        }
        let Ok(mut service) = UnixStream::connect(&self.socket) else {
            return Ok(BiometricVerifyOutcome::Unavailable);
        };
        if service.write_all(b"verify\n\n").is_err() {
            return Ok(BiometricVerifyOutcome::Unavailable);
        }
        let mut last = String::new();
        for line in BufReader::new(service).lines() {
            match line {
                Ok(l) => last = l,
                Err(_) => return Ok(BiometricVerifyOutcome::Unavailable),
            }
        }
        Ok(match last.as_str() {
            "verify-match" => BiometricVerifyOutcome::Matched {
                id: format!("owner-{owner_uid}"),
            },
            "verify-no-match" => BiometricVerifyOutcome::NoMatch,
            "verify-blocked" => BiometricVerifyOutcome::LockedOut,
            "verify-timeout" | "verify-cancelled" => BiometricVerifyOutcome::Cancelled,
            _ => BiometricVerifyOutcome::Unavailable,
        })
    }
}

pub fn pam_real(user: Option<&str>) -> Result<ExitCode> {
    let env_user = std::env::var("PAM_USER").ok();
    let target = user.or(env_user.as_deref());
    let provider = MobileFingerprintProvider::system();
    pam(&provider.socket, &provider.owner_file, target)
}

/// PAM authentication entry point for `pam_exec.so`. Fails closed unless the target user matches
/// the enrolled owner and the reader service returns `verify-match`.
pub fn pam(socket: &Path, owner_file: &Path, user: Option<&str>) -> Result<ExitCode> {
    let Some(user) = user.filter(|u| !u.is_empty()) else {
        return Ok(ExitCode::FAILURE);
    };
    let provider = MobileFingerprintProvider::new(socket, owner_file);
    let matched = provider
        .verify(user)
        .map(|outcome| outcome.is_matched())
        .unwrap_or(false);
    Ok(if matched {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

pub fn run(args: &[&str]) -> Result<ExitCode> {
    let Some(what @ ("list" | "verify" | "enroll" | "forget" | "unblock")) = args.first().copied()
    else {
        return fail("finger list, verify, enroll, forget or unblock");
    };
    let socket = OsPaths::resolve(OsKind::Linux, "/root", None, None, None).fingerprint_socket();
    let Ok(mut service) = UnixStream::connect(socket) else {
        return fprintd(what, args.get(1).copied());
    };
    let mut pin = String::new();
    if !matches!(what, "list" | "verify") && !rustix::process::getuid().is_root() {
        io::stdin().lock().read_line(&mut pin)?;
    }
    service
        .write_all(format!("{}\n{}\n", args.join(" "), pin.trim_end_matches('\n')).as_bytes())?;
    let mut last = String::new();
    for line in BufReader::new(service).lines() {
        last = line?;
        println!("{last}");
    }
    let good = last.starts_with('{')
        || matches!(last.as_str(), "verify-match" | "enroll-completed" | "done");
    Ok(if good {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

fn fprintd(what: &str, user: Option<&str>) -> Result<ExitCode> {
    let me = std::env::var("USER").unwrap_or_default();
    let user = user.unwrap_or(&me);
    if what == "list" {
        let out = Command::new("fprintd-list").arg(user).output();
        let text = out
            .as_ref()
            .map(|o| String::from_utf8_lossy(&[&o.stdout[..], &o.stderr].concat()).into_owned())
            .unwrap_or_default();
        let reader = out.is_ok_and(|o| o.status.success()) && !text.contains("No devices");
        let n = if reader {
            text.matches(" - #").count()
        } else {
            0
        };
        println!("{{\"reader\": {reader}, \"enrolled\": {n}}}");
        return Ok(ExitCode::SUCCESS);
    }
    let mut c = match what {
        "verify" => Command::new("fprintd-verify"),
        "forget" => Command::new("fprintd-delete"),
        "enroll" => {
            let mut c = Command::new("fprintd-enroll");
            c.args(["-f", "right-index-finger"]);
            c
        }
        _ => return fail("this reader cannot do that"),
    };
    let why = c.arg(user).exec();
    fail(format!("there is no fingerprint reader: {why}"))
}

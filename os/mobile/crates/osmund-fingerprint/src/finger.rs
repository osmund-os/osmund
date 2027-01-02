//! "finger": asks the reader service. On other phones, the fingerprint readers Ubuntu's fprintd knows.
//!
//! The last line says how it went: verify-match, verify-no-match, verify-timeout, verify-blocked,
//! enroll-completed, done, or "error" and why.
use crate::{fail, reader, reader::SOCKET, Result};
use std::fs;
use std::io::{self, BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, ExitCode};

const OWNER_FILE: &str = "/var/lib/osmund/fingerprint/owner";

pub fn pam_real(user: Option<&str>) -> Result<ExitCode> {
    let env_user = std::env::var("PAM_USER").ok();
    let target = user.or(env_user.as_deref());
    pam(Path::new(SOCKET), Path::new(OWNER_FILE), target)
}

/// PAM authentication entry point for `pam_exec.so`. Fails closed unless the target user matches
/// the enrolled owner and the reader service returns `verify-match`.
pub fn pam(socket: &Path, owner_file: &Path, user: Option<&str>) -> Result<ExitCode> {
    let Some(user) = user.filter(|u| !u.is_empty()) else {
        return Ok(ExitCode::FAILURE);
    };
    let Ok(owner_text) = fs::read_to_string(owner_file) else {
        return Ok(ExitCode::FAILURE);
    };
    let Ok(owner_uid) = owner_text.trim().parse::<u32>() else {
        return Ok(ExitCode::FAILURE);
    };
    if reader::user_name(owner_uid).as_deref() != Some(user) {
        return Ok(ExitCode::FAILURE);
    }
    let Ok(mut service) = UnixStream::connect(socket) else {
        return Ok(ExitCode::FAILURE);
    };
    if service.write_all(b"verify\n\n").is_err() {
        return Ok(ExitCode::FAILURE);
    }
    let mut last = String::new();
    for line in BufReader::new(service).lines() {
        match line {
            Ok(l) => last = l,
            Err(_) => return Ok(ExitCode::FAILURE),
        }
    }
    Ok(if last == "verify-match" {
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
    let Ok(mut service) = UnixStream::connect(SOCKET) else {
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

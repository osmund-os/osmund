//! "finger": asks the reader service. On other phones, the fingerprint readers Ubuntu's fprintd knows.
//!
//! The last line says how it went: verify-match, verify-no-match, verify-timeout, verify-blocked,
//! enroll-completed, done, or "error" and why.
use crate::{fail, reader::SOCKET, Result};
use std::io::{self, BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::process::{Command, ExitCode};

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

#![forbid(unsafe_code)]
//! The Pixel 6 Pro's under-screen fingerprint sensor (root, except "finger").
//!
//! The sensor belongs to the phone's secure world (Trusty). Fingers are read, kept and matched there, in
//! Google's g6.app, and Google's own services are the only way in. They run here in a private root with
//! nothing else in it. OSmund does not ship them: each owner takes them from their own factory image.
//!
//! Starting them writes the phone's secure storage (RPMB), which can never be backed up or put back. So
//! nothing starts until the owner has agreed at a terminal, with a backup on another computer. persist and
//! mfg_data are set read-only, and only ever read. Findings and plan: os/mobile/docs/FINGERPRINT-RAVEN.md.
mod elf;
mod extract;
mod finger;
mod guard;
mod props;
mod reader;
mod stack;
#[cfg(test)]
mod tests;
mod zip;

use std::fmt;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const USE: &str = "\
osmund-fingerprint finger list|verify|enroll|forget|unblock [USER]
    the reader, for the lock screen and setup. The last three want the owner's PIN on standard input
osmund-fingerprint pam [USER]      verify PAM_USER via the reader for pam_exec.so (exits 0 on match)

osmund-fingerprint status          what is here and what is missing; changes nothing
osmund-fingerprint look            start only what writes nothing, and ask Trusty which services answer
osmund-fingerprint copy            copy the calibration and Trusty's store; the originals are only read
osmund-fingerprint agree           the owner's agreement to the step that cannot be undone
osmund-fingerprint start STAGE     storage, loader, keys, hal or bridge: each with all before it
osmund-fingerprint stop            stop in the right order, and wait for it
osmund-fingerprint light           light the sensor's circle for a second, to see that it works
osmund-fingerprint reader          the service behind \"finger\"

osmund-fingerprint extract --out DIR (--factory ZIP | --images DIR) [--scratch DIR]
    on a computer: take Google's programs out of your own factory image. Needs 2 GB in the scratch
    directory (/dev/shm unless given)";

/// Why something was not done, in words for the owner.
#[derive(Debug)]
pub struct Reason(String);
pub type Result<T> = std::result::Result<T, Reason>;

impl fmt::Display for Reason {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&self.0)
    }
}
impl From<String> for Reason {
    fn from(s: String) -> Reason {
        Reason(s)
    }
}
impl From<std::io::Error> for Reason {
    fn from(e: std::io::Error) -> Reason {
        Reason(e.to_string())
    }
}
impl From<rustix::io::Errno> for Reason {
    fn from(e: rustix::io::Errno) -> Reason {
        Reason(e.to_string())
    }
}
pub fn fail<T>(why: impl Into<String>) -> Result<T> {
    Err(Reason(why.into()))
}

pub fn say(text: impl fmt::Display) {
    eprintln!("fingerprint: {text}");
}

pub fn sha256_file(path: &Path) -> Result<String> {
    let data = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(osmund_doctor_core::crypto::sha256_hex(&data))
}

fn run(args: &[&str]) -> Result<ExitCode> {
    let needs_root = !matches!(args.first(), Some(&"finger" | &"pam" | &"extract") | None);
    if needs_root && !rustix::process::geteuid().is_root() {
        return fail("root only");
    }
    let phone = guard::Phone::real();
    match args {
        ["finger", rest @ ..] => return finger::run(rest),
        ["pam"] => return finger::pam_real(None),
        ["pam", user] => return finger::pam_real(Some(user)),
        ["status"] => println!("{}", stack::status(&phone)),
        ["look"] => return stack::start(&phone, "look"),
        ["copy"] => println!("{}", guard::copy(&phone)?),
        ["agree"] => guard::agree(&phone)?,
        ["start", stage] => return stack::start(&phone, stage),
        ["inside", me, stage] => return stack::inside(&phone, Path::new(me), stage),
        ["enter", root, side, program @ ..] if !program.is_empty() => {
            return stack::enter(root, side, program)
        }
        ["stop"] => stack::stop(&phone)?,
        ["light"] => reader::light_test()?,
        ["reader"] => reader::Reader::real()?.serve()?,
        ["extract", options @ ..] => {
            let mut given = std::collections::BTreeMap::new();
            for pair in options.chunks(2) {
                match pair {
                    [name @ ("--out" | "--factory" | "--images" | "--scratch"), value] => {
                        given.insert(*name, PathBuf::from(value))
                    }
                    _ => return fail(USE),
                };
            }
            let get = |n| given.get(n).map(PathBuf::as_path);
            let Some(out) = get("--out") else {
                return fail(USE);
            };
            let scratch = get("--scratch").unwrap_or(Path::new("/dev/shm"));
            println!(
                "{}",
                extract::extract(get("--factory"), get("--images"), out, scratch)?
            );
            println!("These are Google's own programs. Keep them to yourself.");
        }
        _ => {
            eprintln!("{USE}");
            return Ok(ExitCode::from(2));
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    run(&args).unwrap_or_else(|why| {
        say(why);
        ExitCode::FAILURE
    })
}

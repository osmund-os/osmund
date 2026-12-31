//! The first process in a box: keeps Android's settings and log, and starts everything else.

use crate::profile::{Profile, Service};
use crate::{doing, props, Result};
use std::collections::HashMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixDatagram, UnixListener};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// A service that keeps ending is left alone after this many starts.
const MOST_STARTS: u32 = 5;

fn open_to_all(path: &str) -> Result<()> {
    doing(
        path,
        fs::set_permissions(path, fs::Permissions::from_mode(0o666)),
    )
}

fn settings(p: &Profile) -> Result<()> {
    let mut all = props::Props::default();
    for f in ["/system/build.prop", "/vendor/build.prop"] {
        all.set_all(&fs::read_to_string(f).unwrap_or_default())?;
    }
    for (name, value) in &p.settings {
        all.set(name, value)?;
    }
    all.set("ro.property_service.version", "2")?;
    all.set("servicemanager.ready", "true")?;
    all.publish(Path::new("/dev/__properties__"))?;
    let door = "/dev/socket/property_service";
    let l = doing(door, UnixListener::bind(door))?;
    open_to_all(door)?;
    std::thread::spawn(move || {
        for s in l.incoming().flatten() {
            match props::serve(s).and_then(|(name, value)| {
                println!("driver-host: setting {name}={value}");
                all.set(&name, &value)
            }) {
                Ok(()) => {}
                Err(e) => println!("driver-host: {e}"),
            }
        }
    });
    Ok(())
}

/// Android's programs send their log here: 11 bytes of head, how serious, then who and what.
fn log() -> Result<()> {
    let door = "/dev/socket/logdw";
    let l = doing(door, UnixDatagram::bind(door))?;
    open_to_all(door)?;
    std::thread::spawn(move || {
        let mut b = [0; 5000];
        while let Ok(n) = l.recv(&mut b) {
            let Some((level, text)) = b[..n].get(11..).and_then(|t| t.split_first()) else {
                continue;
            };
            // Warnings and worse
            if *level >= 5 {
                let text = String::from_utf8_lossy(text);
                println!("log: {}", text.trim_end_matches('\0').replace('\0', ": "));
            }
        }
    });
    Ok(())
}

fn start(s: &Service) -> Result<Child> {
    let mut c = Command::new(&s.run[0]);
    c.args(&s.run[1..])
        .uid(s.user)
        .gid(s.user)
        .stdin(Stdio::null());
    c.env_clear()
        .env("PATH", "/vendor/bin:/system/bin")
        .env("ANDROID_ROOT", "/system")
        .env("ANDROID_DATA", "/data");
    doing(&s.run[0], c.spawn())
}

/// Runs the box: the list of services first, then the maker's services, then the bridges, which are
/// this same program. `bridges` are the commands for those; when the first one ends, so does the box.
pub fn run(p: &Profile, bridges: &[Vec<String>]) -> Result<i32> {
    settings(p)?;
    log()?;
    let me = doing("this program", std::env::current_exe())?;
    let expected = p
        .services
        .iter()
        .flat_map(|s| s.offers.iter().map(|o| format!("{o}={}", s.user)));
    let mut manager = doing(
        "manager",
        Command::new(&me).arg("manager").args(expected).spawn(),
    )?;

    let mut bridge = vec![];
    for (i, b) in bridges.iter().enumerate() {
        // Each its own user, away from the maker's
        let user = 90_000 + i as u32;
        bridge.push(doing(
            "bridge",
            Command::new(&me).args(b).uid(user).gid(user).spawn(),
        )?);
    }
    let mut running: HashMap<&str, (Option<Child>, u32, Instant)> = HashMap::new();
    loop {
        if let Some(first) = bridge.first_mut() {
            if let Some(end) = doing("bridge", first.try_wait())? {
                return Ok(end.code().unwrap_or(1));
            }
        }
        if doing("manager", manager.try_wait())?.is_some() {
            return Err("the list of services ended".into());
        }
        for s in &p.services {
            let (child, starts, next) = running.entry(&s.name).or_insert((None, 0, Instant::now()));
            if let Some(end) = child.as_mut().and_then(|c| c.try_wait().ok().flatten()) {
                println!("driver-host: {} ended: {end}", s.name);
                (*child, *next) = (
                    None,
                    Instant::now() + Duration::from_secs(1 << (*starts).min(5)),
                );
            }
            if child.is_none() && *starts < MOST_STARTS && Instant::now() >= *next {
                *starts += 1;
                match start(s) {
                    Ok(c) => *child = Some(c),
                    Err(e) => {
                        println!("driver-host: {e}");
                        *starts = MOST_STARTS;
                    }
                }
            }
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

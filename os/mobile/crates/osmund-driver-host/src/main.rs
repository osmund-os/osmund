//! osmund-driver-host: runs a phone maker's hardware services in a box, and OSmund's bridges to them.

use osmund_driver_host::{boxed, doing, manager, power::Power, profile::Profile, Result};
use std::io::BufRead;
use std::time::Duration;

const USAGE: &str = "Usage:
  osmund-driver-host devices PROFILE     what to give osmund-android-sandbox: one --device for each
  osmund-driver-host box PROFILE power   the first process inside a box, with the bridge for IPower";

fn bridge_power() -> Result<()> {
    let p = Power::find(Duration::from_secs(60))?;
    for line in std::io::stdin().lock().lines().map_while(|l| l.ok()) {
        println!(
            "power: {line}: {}",
            p.line(&line).unwrap_or_else(|e| format!("error: {e}"))
        );
    }
    Ok(())
}

fn run(args: &[&str]) -> Result<i32> {
    let profile = |path| doing(path, std::fs::read_to_string(path)).and_then(|t| Profile::read(&t));
    match args {
        ["devices", path] => {
            for d in profile(path)?.devices() {
                println!("--device\n{}:{}", d.path.display(), d.user);
            }
        }
        ["box", path, "power"] => {
            return boxed::run(&profile(path)?, &[vec!["bridge-power".into()]])
        }
        ["bridge-power"] => bridge_power()?,
        ["manager", expected @ ..] => {
            let one = |e: &&str| {
                e.rsplit_once('=')
                    .and_then(|(n, u)| Some((n.to_string(), u.parse().ok()?)))
            };
            manager::run(expected.iter().filter_map(one).collect())?;
        }
        _ => {
            eprintln!("{USAGE}");
            return Ok(2);
        }
    }
    Ok(0)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    std::process::exit(run(&args).unwrap_or_else(|e| {
        eprintln!("osmund-driver-host: {e}");
        1
    }));
}

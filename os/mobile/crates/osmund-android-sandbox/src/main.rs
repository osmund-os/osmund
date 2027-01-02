//! osmund-android-sandbox: starts, freezes and stops the Android container.

use osmund_android_sandbox::{
    cgroup::Group,
    launch,
    policy::{Device, Policy},
};
use std::path::Path;

const USAGE: &str = "Usage:
  osmund-android-sandbox run NAME --image DIR --data DIR [--memory MB] [--window SOCKET] [--network phone]
      [--device /dev/NAME:USER ...] -- PROGRAM [ARGS]
  osmund-android-sandbox enter NAME USER -- PROGRAM [ARGS]
  osmund-android-sandbox place NAME FOLDER AT...
  osmund-android-sandbox freeze|thaw NAME [--timing]
  osmund-android-sandbox stop|state|first NAME";

fn run(args: &[String]) -> Result<i32, String> {
    let (what, name) = match args {
        [w, n, ..] => (w.as_str(), n.as_str()),
        _ => return Err(USAGE.into()),
    };
    match (what, args.len()) {
        ("freeze", 2) => Group::named(name)?.freeze(true).map(|_| 0),
        ("freeze", 3) if args[2] == "--timing" => Group::named(name)?.freeze_timed(true).map(|d| {
            println!("frozen in {:.3} ms", d.as_secs_f64() * 1000.0);
            0
        }),
        ("thaw", 2) => Group::named(name)?.freeze(false).map(|_| 0),
        ("thaw", 3) if args[2] == "--timing" => Group::named(name)?.freeze_timed(false).map(|d| {
            println!("thawed in {:.3} ms", d.as_secs_f64() * 1000.0);
            0
        }),
        ("stop", 2) => Group::named(name)?.kill().map(|_| 0),
        ("state", 2) => launch::state(name).map(|s| {
            println!("{s}");
            0
        }),
        ("enter", 5..) if args[3] == "--" => {
            let user = args[2].parse().map_err(|_| USAGE)?;
            launch::enter(name, user, &args[4..])
        }
        ("place", 4..) => launch::place(name, Path::new(&args[2]), &args[3..]).map(|_| 0),
        ("first", 2) => launch::first(name).map(|pid| {
            println!("{pid}");
            0
        }),
        ("run", _) => {
            let split = args.iter().position(|a| a == "--").ok_or(USAGE)?;
            let mut p = Policy::new(name, Path::new(""), Path::new(""));
            for pair in args[2..split].chunks(2) {
                let [key, value] = pair else {
                    return Err(USAGE.into());
                };
                match key.as_str() {
                    "--image" => p.image = value.into(),
                    "--data" => p.data = value.into(),
                    "--device" => {
                        let (path, user) = value
                            .rsplit_once(':')
                            .ok_or("--device takes /dev/NAME:USER")?;
                        let user = user.parse().map_err(|_| "--device takes /dev/NAME:USER")?;
                        p.devices.push(Device {
                            path: path.into(),
                            user,
                        });
                    }
                    "--network" if value == "phone" => p.network = true,
                    "--window" => p.window_socket = Some(value.into()),
                    "--memory" => {
                        p.memory_max_mb = value.parse().map_err(|_| "--memory takes a number")?
                    }
                    _ => return Err(USAGE.into()),
                }
            }
            launch::run(&p, &args[split + 1..])
        }
        _ => Err(USAGE.into()),
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    std::process::exit(run(&args).unwrap_or_else(|e| {
        eprintln!("{e}");
        1
    }));
}

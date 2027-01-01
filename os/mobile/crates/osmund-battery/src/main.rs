#![forbid(unsafe_code)]
//! `osmund-battery`: see `--help`.

use std::io::{self, Read};
use std::process::ExitCode;

use serde_json::{json, Value};

use osmund_battery::choices::{self, How};
use osmund_battery::places::Places;
use osmund_battery::usage::Record;
use osmund_battery::{processor, serve, Problem, Result};

const HELP: &str =
    "osmund-battery: what used the battery, and the processor while the screen is dark

  serve        the service: counts, and slows the processor while the screen is dark (root)
  light        put the processor back as it was (root; also when the service ends)
  use          what used the processor in the last day, as JSON
  ask          one request as JSON on standard input: {\"cmd\":\"use\"}
               or {\"cmd\":\"choose\",\"app\":\"firefox\",\"how\":\"on\"|\"normal\"|\"frozen\"}

Settings: /etc/osmund/mobile/battery.conf. How it works: os/mobile/docs/BATTERY.md";

fn used(places: &Places) -> Value {
    let (mut record, now) = (Record::load(places), serve::now());
    let dark = false;
    record.add(places, now, dark);
    record.show(places, now)
}

fn ask(places: &Places) -> Result<Value> {
    let mut text = String::new();
    io::stdin()
        .take(4096)
        .read_to_string(&mut text)
        .map_err(|_| Problem("The request could not be read".into()))?;
    let odd = || Problem("The request was not understood".into());
    let v: Value = serde_json::from_str(&text).map_err(|_| odd())?;
    match v["cmd"].as_str() {
        Some("use") => Ok(used(places)),
        Some("choose") => {
            let how: How = serde_json::from_value(v["how"].clone()).map_err(|_| odd())?;
            choices::choose(places, v["app"].as_str().unwrap_or(""), how)?;
            Ok(used(places))
        }
        _ => Err(odd()),
    }
}

fn main() -> ExitCode {
    let places = Places::here();
    let word = std::env::args().nth(1).unwrap_or_default();
    let done = match word.as_str() {
        "serve" => serve::run(&places),
        "light" => {
            processor::light(&places);
            Ok(())
        }
        "use" => {
            println!("{}", used(&places));
            Ok(())
        }
        "ask" => {
            let reply =
                ask(&places).unwrap_or_else(|Problem(why)| json!({ "ok": false, "error": why }));
            println!("{reply}");
            Ok(())
        }
        "--help" | "-h" | "help" => {
            println!("{HELP}");
            Ok(())
        }
        _ => {
            eprintln!("{HELP}");
            return ExitCode::from(2);
        }
    };
    if let Err(Problem(why)) = done {
        eprintln!("osmund-battery: {why}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

#![forbid(unsafe_code)]
//! `osmund-backup`, which the shell knows as /usr/lib/osmund/backup.

use std::process::ExitCode;

use osmund_backup::ask;
use osmund_backup::things::Places;
use serde_json::json;

const HELP: &str = "osmund-backup ask     one question as JSON on stdin: {\"cmd\": \"state\"}, or set, pass, is-pass, make, look,
                      put, undo, cable, stop. Passphrases come this way only
osmund-backup round   makes a backup if it is time for one and the phone charges
osmund-backup work    for itself: the long part of make, put and cable
";

fn main() -> ExitCode {
    let what = std::env::args().nth(1).unwrap_or_default();
    let p = Places::from_env();
    let done = match what.as_str() {
        "ask" => {
            let r = ask::input().and_then(|q| ask::answer(&p, &q));
            let v = match r {
                Ok(mut v) => {
                    v["ok"] = json!(true);
                    v
                }
                Err(e) => json!({"ok": false, "error": e.0}),
            };
            println!("{v}");
            return ExitCode::SUCCESS;
        }
        "work" => ask::input().and_then(|q| ask::work(&p, &q)),
        "round" => ask::round(&p),
        "round-now" => ask::round_now(&p),
        "" | "-h" | "--help" | "help" => {
            print!("{HELP}");
            return ExitCode::SUCCESS;
        }
        _ => {
            eprint!("{HELP}");
            return ExitCode::FAILURE;
        }
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("osmund-backup: {e}");
            ExitCode::FAILURE
        }
    }
}

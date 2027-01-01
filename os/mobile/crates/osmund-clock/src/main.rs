#![forbid(unsafe_code)]
//! `osmund-clock`, which the shell knows as /usr/lib/osmund/clock.

use std::env;
use std::process::ExitCode;

use osmund_clock::commands::{arguments, run, HELP};
use osmund_clock::store::{now, Places};
use osmund_clock::{rtc, watch};
use serde_json::{json, Value};

fn answer(reply: &Value, code: u8) -> ExitCode {
    println!("{reply}");
    ExitCode::from(code)
}

/// The command line as the JSON request it stands for.
fn request(mut args: Vec<String>) -> (String, Value) {
    let cmd = args.remove(0);
    let mut q = json!({});
    let names = arguments(&cmd).unwrap_or(&[]);
    // The words of a label need no quotes
    if names.last() == Some(&"label") && args.len() > names.len() {
        let text = args.split_off(names.len() - 1).join(" ");
        args.push(text);
    }
    for (name, value) in names.iter().zip(args) {
        q[*name] = json!(value);
    }
    (cmd, q)
}

fn main() -> ExitCode {
    let mut args: Vec<String> = env::args().skip(1).collect();
    if args.is_empty() {
        args.push("status".into());
    }
    let places = Places::from_env();
    let done = |r: osmund_clock::Result<()>| match r {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("clock: {e}");
            ExitCode::FAILURE
        }
    };
    let (cmd, q) = match args[0].as_str() {
        "-h" | "--help" | "help" => {
            println!("{HELP}");
            return ExitCode::SUCCESS;
        }
        "watch" => return done(watch::run(&places)),
        "arm-rtc" => {
            return done(rtc::arm(now().wall / 1000).map(|s| match s {
                Some(s) => println!("clock: the phone will wake in {s} s"),
                None => println!("clock: nothing to wake for"),
            }))
        }
        "ask" => {
            let mut line = String::new();
            let _ = std::io::stdin().read_line(&mut line);
            let q: Value = serde_json::from_str(&line).unwrap_or(Value::Null);
            (q["cmd"].as_str().unwrap_or("").to_string(), q)
        }
        _ => request(args),
    };
    if arguments(&cmd).is_none() {
        return answer(
            &json!({"ok": false, "error": "That is not something the clock does. See clock --help"}),
            2,
        );
    }
    match run(&cmd, &q, &places) {
        Ok(mut reply) => {
            reply["ok"] = json!(true);
            answer(&reply, 0)
        }
        Err(e) => answer(&json!({"ok": false, "error": e.to_string()}), 1),
    }
}

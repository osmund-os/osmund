#![forbid(unsafe_code)]
//! `osmund-telephony`, which the shell knows as /usr/lib/osmund/telephony.

use std::env;
use std::io::Write;
use std::process::ExitCode;

use osmund_telephony::commands::{arguments, deliver, run, HELP};
use osmund_telephony::socket_modem::SocketModem;
use osmund_telephony::store::{Places, Store};
use osmund_telephony::{copy, watch};
use serde_json::{json, Value};

fn answer(reply: &Value, code: u8) -> ExitCode {
    println!("{reply}");
    ExitCode::from(code)
}

/// The command line as the JSON request it stands for.
fn request(mut args: Vec<String>) -> (String, Value) {
    let cmd = args.remove(0);
    let mut q = json!({"wait": true});
    let names = arguments(&cmd).unwrap_or(&[]);
    // The words of a text need no quotes
    if names.last() == Some(&"text") && args.len() > names.len() {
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
    let (modem, places) = (SocketModem::from_env(), Places::from_env());
    let (cmd, q) = match args[0].as_str() {
        "-h" | "--help" | "help" => {
            println!("{HELP}");
            return ExitCode::SUCCESS;
        }
        "watch" => {
            return match watch::run(modem, &places) {
                Ok(()) => ExitCode::SUCCESS,
                Err(e) => {
                    eprintln!("telephony: {e}");
                    ExitCode::FAILURE
                }
            };
        }
        // How `sms-send` gives a stored text to a process of its own
        "deliver" => {
            let id = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(0);
            let done = Store::open(&places).and_then(|s| deliver(&s, &modem, id));
            return if done.is_ok() {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            };
        }
        what @ ("copy" | "put-back") => {
            let kinds: Vec<String> = args[1..].to_vec();
            let done = Store::open(&places).and_then(|s| {
                if what == "put-back" {
                    return copy::take(&s, &kinds, &mut std::io::stdin().lock());
                }
                let mut out = std::io::BufWriter::new(std::io::stdout().lock());
                copy::give(&s, &kinds, &mut out)?;
                out.flush().map_err(|_| {
                    osmund_telephony::Problem::Said("It could not be written".into())
                })?;
                Ok(Value::Null)
            });
            return match done {
                Ok(Value::Null) => ExitCode::SUCCESS,
                Ok(mut v) => {
                    v["ok"] = json!(true);
                    answer(&v, 0)
                }
                Err(e) => {
                    eprintln!("telephony: {e}");
                    ExitCode::FAILURE
                }
            };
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
            &json!({"ok": false, "error": "That is not something telephony does. See telephony --help"}),
            2,
        );
    }
    match run(&cmd, &q, &modem, &places) {
        Ok(mut reply) => {
            reply["ok"] = json!(true);
            answer(&reply, 0)
        }
        Err(e) => answer(&json!({"ok": false, "error": e.to_string()}), 1),
    }
}

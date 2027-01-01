#![forbid(unsafe_code)]
//! `osmund-bluetooth`, which the shell knows as /usr/lib/osmund/bluetooth.

use std::process::ExitCode;

use osmund_bluetooth::service::{send, serve};
use osmund_bluetooth::store::Places;
use serde_json::{json, Value};

const HELP: &str = "Bluetooth on OSmund's phone.

  bluetooth serve             stay running, for the shell
  bluetooth get               everything, as the shell sees it
  bluetooth on | off
  bluetooth connect <id>      a device this phone is paired with. Its id is in what `get` says
  bluetooth disconnect <id>
  bluetooth forget <id>
  bluetooth ask               one request as JSON on stdin: {\"cmd\": \"name\", ...}. The shell uses this, so
                              that names and codes stay out of the process list

Pairing only works from the Bluetooth page in Settings: it needs someone who looks at the screen.";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let p = Places::from_env();
    let id = args.get(1).map_or("", String::as_str);
    let q = match args.first().map_or("get", String::as_str) {
        "-h" | "--help" | "help" => {
            println!("{HELP}");
            return ExitCode::SUCCESS;
        }
        "serve" => {
            return match serve(p) {
                Ok(()) => ExitCode::SUCCESS,
                Err(e) => {
                    eprintln!("bluetooth: {e}");
                    ExitCode::FAILURE
                }
            }
        }
        "get" => json!({"cmd": "get"}),
        c @ ("on" | "off") => json!({"cmd": "power", "on": c == "on"}),
        c @ ("connect" | "disconnect" | "forget") => json!({"cmd": c, "id": id}),
        "ask" => {
            let mut line = String::new();
            let _ = std::io::stdin().read_line(&mut line);
            serde_json::from_str(&line).unwrap_or(Value::Null)
        }
        _ => {
            eprintln!("{HELP}");
            return ExitCode::from(2);
        }
    };
    let reply = send(&p, &q).unwrap_or_else(|e| json!({"ok": false, "error": e.0}));
    println!("{reply}");
    if reply["ok"] == true {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

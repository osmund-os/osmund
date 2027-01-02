#![forbid(unsafe_code)]
//! `osmund-notify`, which the shell knows as /usr/lib/osmund/notify.

use std::env;
use std::io::{stdin, Read};
use std::path::Path;
use std::process::ExitCode;

use osmund_notify::places::Places;
use osmund_notify::{said, send, watch};
use serde_json::json;

const HELP: &str = "Notifications on OSmund's phone.

  notify watch          stay running: take notifications from apps, and keep notifications.json true for the shell
  notify ask            one request as JSON on stdin. The shell uses this, so texts stay out of the process list:
                          status, look, own, add, away, clear, act, set
  notify quiet on|off   Do not disturb. Calls, alarms and timers come through
  notify send [options] TITLE [TEXT]
                        send one, with the options of notify-send: -a -i -u -t -r -c -h -A -e -p -w";

fn main() -> ExitCode {
    let mut args = env::args();
    let called = args.next().unwrap_or_default();
    // As notify-send it is only that
    let done = if Path::new(&called).ends_with("notify-send") {
        send::run(args)
    } else {
        let places = Places::from_env();
        match args.next().as_deref() {
            Some("watch") => watch::run(places),
            Some("send") => send::run(args),
            Some("quiet") => {
                let on = match args.next().as_deref() {
                    Some("on") => true,
                    Some("off") => false,
                    _ => {
                        eprintln!("notify: on or off");
                        return ExitCode::from(2);
                    }
                };
                let q = json!({"cmd": "set", "name": "quiet", "value": on}).to_string();
                watch::ask(&places, &q).map(|_| ())
            }
            Some("ask") => {
                let mut q = String::new();
                let _ = stdin().take(1_000_000).read_to_string(&mut q);
                let a = watch::ask(&places, &q.replace('\n', " "))
                    .unwrap_or_else(|e| json!({"ok": false, "error": e.to_string()}));
                println!("{a}");
                return if a["ok"] == true {
                    ExitCode::SUCCESS
                } else {
                    ExitCode::FAILURE
                };
            }
            Some("-h" | "--help" | "help") => {
                println!("{HELP}");
                Ok(())
            }
            _ => said("See notify --help"),
        }
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("notify: {e}");
            ExitCode::FAILURE
        }
    }
}

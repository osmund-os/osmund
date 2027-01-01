#![forbid(unsafe_code)]
//! `osmund-assistant`, which the shell and the buttons know as /usr/lib/osmund/assistant.

use std::io::Read;
use std::process::ExitCode;

use osmund_assistant::service::{send, serve};
use osmund_assistant::store::{lines, Places};
use osmund_assistant::threads::follow;
use serde_json::{json, Value};

const HELP: &str = "The assistant on OSmund's phone.

  assistant serve            stay running, for the shell
  assistant listen           listen now. While it listens: the words are over
  assistant listen-end       the words are over
  assistant say <words>      the same as speaking them
  assistant stop             stop listening, thinking or acting, at once
  assistant status           everything, as the shell sees it
  assistant ai-watch         what the AI app shows, a line for each change, until it is ended
  assistant log              what it heard, asked, did and sent, newest first
  assistant terminal         what a terminal shows, on stdin. foot runs this when the assistant asks it to
  assistant ask              one request as JSON on stdin: {\"cmd\": \"say\", ...}. The shell uses this,
                             so that words stay out of the process list";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let p = Places::from_env();
    let q = match args.first().map_or("--help", String::as_str) {
        "-h" | "--help" | "help" => {
            println!("{HELP}");
            return ExitCode::SUCCESS;
        }
        "serve" => {
            return match serve(p) {
                Ok(()) => ExitCode::SUCCESS,
                Err(e) => {
                    eprintln!("assistant: {e}");
                    ExitCode::FAILURE
                }
            }
        }
        "ai-watch" => {
            return if follow(&p) {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        "log" => {
            for l in lines(&p, 200) {
                println!("{l}");
            }
            return ExitCode::SUCCESS;
        }
        "terminal" => {
            let mut text = Vec::new();
            let _ = std::io::stdin().take(200_000).read_to_end(&mut text);
            osmund_assistant::pilot::take_terminal(&p, &String::from_utf8_lossy(&text));
            return ExitCode::SUCCESS;
        }
        "say" => json!({"cmd": "say", "text": args[1..].join(" ")}),
        c @ ("listen" | "listen-end" | "stop" | "status") => json!({"cmd": c}),
        "ask" => {
            let mut line = String::new();
            let _ = std::io::stdin().read_line(&mut line);
            serde_json::from_str(&line).unwrap_or(Value::Null)
        }
        _ => {
            println!(
                "{}",
                json!({"ok": false, "error": "That is not something the assistant does. See assistant --help"})
            );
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

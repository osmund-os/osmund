#![forbid(unsafe_code)]
//! `osmund-text`, which the shell knows as /usr/lib/osmund/text.

use std::process::ExitCode;

use osmund_text::acts::answer;
use serde_json::Value;

const HELP: &str = "What a piece of text is, for OSmund's phone. It never uses the network.

  text ask       one request as JSON on stdin, so that words stay out of the process list:
                 {\"cmd\": \"look\", \"before\": ..., \"text\": ..., \"after\": ...}   what can be done with it
                 {\"cmd\": \"links\", \"texts\": [...]}                          what can be tapped in each
                 {\"cmd\": \"link\", \"url\": ...}                              what to know before it opens
                 {\"cmd\": \"page\", \"kind\": \"maps\" or \"mail\", \"value\": ...}  the page for an address
                 {\"cmd\": \"choices\"}, {\"cmd\": \"choose\", \"kind\": ..., \"id\": ...}";

fn main() -> ExitCode {
    if std::env::args().nth(1).as_deref() != Some("ask") {
        println!("{HELP}");
        return ExitCode::SUCCESS;
    }
    let mut line = String::new();
    let _ = std::io::stdin().read_line(&mut line);
    let reply = answer(&serde_json::from_str(&line).unwrap_or(Value::Null));
    println!("{reply}");
    if reply["ok"] == true {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

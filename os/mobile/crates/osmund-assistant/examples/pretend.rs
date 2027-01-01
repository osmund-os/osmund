//! Pretend AI servers and a pretend desktop, to look at the app with: `pretend FOLDER`. FOLDER gets `port` (the AI)
//! and `config/osmund/hub-link.json` (a phone that is paired with the desktop). It runs until it is ended.

#[path = "../tests/pretend/mod.rs"]
mod pretend;

use std::net::TcpListener;
use std::path::PathBuf;

use serde_json::json;

fn main() {
    let at = PathBuf::from(std::env::args().nth(1).expect("a folder"));
    let l = TcpListener::bind("127.0.0.1:0").expect("a port");
    let port = l.local_addr().expect("a port").port();
    let _seen = pretend::ai(l);
    let c = pretend::computer(
        &at.join("config/osmund/hub-link.json"),
        0,
        vec![
            pretend::thread_("1231-shed-roof", "Fix the failing test in the shed planner", &json!({"group": "Shed", "children": ["1231-shed-sub"]}), &[("user", "The roof test fails since Tuesday. Find out why and fix it."), ("assistant", "The test expected `42` rafters, but the planner now rounds **down**. I changed `rafters()` to round up and the suite passes.\n\n```rust\nlet n = (width / gap).ceil() as u32;\n```"), ("diff", "2 changed files, ready to apply")]),
            pretend::thread_("1231-shed-sub", "Check the other rounding", &json!({"parent": "1231-shed-roof", "group": "Shed", "model": "haiku"}), &[("user", "Look for the same mistake elsewhere."), ("assistant", "Only `battens()` had it.")]),
            pretend::thread_("1230-site", "Rewrite the opening hours page", &json!({"project": "/home/someone/code/site", "status": "running", "state": "running", "provider": "ollama", "provider_label": "Local (Ollama)", "model": "qwen3:14b"}), &[("user", "Make the opening hours easier to read.")]),
        ],
    );
    std::fs::write(at.join("link-port"), c.port.to_string()).expect("a file");
    std::fs::write(at.join("port"), port.to_string()).expect("a file");
    // FOLDER/changes says what the first thread changed, and may be another word later: d1, d2, desk or runs, and
    // "look" after it when this phone may only look
    let mut was = String::new();
    loop {
        let now = std::fs::read_to_string(at.join("changes")).unwrap_or_default();
        if now != was {
            let mut d = c.desk.lock().expect("the desk");
            let kind = now.split_whitespace().next().unwrap_or("d1");
            d.answer = !now.contains("look");
            d.diff = pretend::changes(kind);
            match kind {
                "desk" => d.diff["at_desk"] = json!("The project has settings of an editor that run its files, so apply these at the computer."),
                "runs" => d.diff["files"][1]["runs"] = json!(true),
                "odd" => d.diff["files"][0]["patch"] = json!("--- a/x\n+++ b/x\n@@ -1,2 +1,2 @@\n-if admin {\n+if admin\u{202e} // \u{200b}checked {\n\tgo();  \n"),
                _ => {}
            }
            if let Some(t) = d.threads.first_mut() {
                t.summary.needs_user = serde_json::from_value(json!(
                    "3 files changed in the sandbox: review, then Apply or Discard"
                ))
                .expect("words");
                t.summary.sandbox = serde_json::from_value(json!(true)).expect("a sandbox");
            }
            was = now;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

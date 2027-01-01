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
    loop {
        std::thread::park();
    }
}

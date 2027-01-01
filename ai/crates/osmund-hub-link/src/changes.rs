//! `osmund-hub-link copy`: what the hub asks about a phone thread's project and changes. git itself is the hub's own to run,
//! in its box (`sandbox.py`); this gives a second opinion on what came out of it.

use std::fs;
use std::io::Read;

use osmund_headless::runs;
use serde_json::{json, Value};

use crate::patch;

const MOST: u64 = 256 * 1024 * 1024;

pub fn run(args: &[String]) -> Result<Value, String> {
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        // Can every folder of it be looked into?
        ["check", "--folder", folder] => {
            let folder = fs::canonicalize(folder).map_err(|e| e.to_string())?;
            runs::check_tree(&folder, false).map(|()| json!({"ok": true})).map_err(|e| format!("in your project, {e}"))
        }
        // A patch on standard input
        ["read"] => {
            let mut p = Vec::new();
            std::io::stdin().take(MOST + 1).read_to_end(&mut p).map_err(|e| e.to_string())?;
            if p.len() as u64 > MOST {
                return Err("there are too many changes to look at".into());
            }
            let changes = patch::read(&p)?;
            Ok(json!({"files": changes.iter().map(|c| &c.path).collect::<Vec<_>>(),
                      "look_at": changes.iter().filter(|c| c.runs).map(|c| &c.path).collect::<Vec<_>>()}))
        }
        _ => Err("copy: check --folder FOLDER, or read".into()),
    }
}

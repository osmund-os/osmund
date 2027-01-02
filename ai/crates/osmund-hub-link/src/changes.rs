//! `osmund-hub-link copy`: what the hub asks about a phone thread's project and changes. git itself is the hub's own to run,
//! in its box (`sandbox.py`); this gives a second opinion on what came out of it, and looks at where it is to go.

use std::fs;
use std::io::Read;
use std::path::PathBuf;

use osmund_headless::runs;
use serde_json::{json, Value};

use crate::{own, patch, settings};

const MOST: u64 = 256 * 1024 * 1024;

fn project(folder: &str) -> Result<PathBuf, String> {
    fs::canonicalize(folder).map_err(|e| e.to_string())
}

pub fn run(args: &[String]) -> Result<Value, String> {
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        // Can all of it be read?
        ["check", "--folder", folder] => {
            runs::check_tree(&project(folder)?).map(|()| json!({"ok": true})).map_err(|e| format!("in your project, {e}"))
        }
        // A patch on standard input, and the project it is for
        ["read", "--root", root] => {
            let mut p = Vec::new();
            std::io::stdin().take(MOST + 1).read_to_end(&mut p).map_err(|e| e.to_string())?;
            if p.len() as u64 > MOST {
                return Err("there are too many changes to look at".into());
            }
            let changes = patch::read(&p)?;
            let root = project(root)?;
            let home = fs::canonicalize(settings::home()).unwrap_or_else(|_| settings::home());
            let watched = runs::watch(&root, &home).map_err(|e| format!("in your project, {e}"))?;
            let look_at: Vec<&String> = changes.iter().filter(|c| c.runs || watched.leads_to(&c.path)).map(|c| &c.path).collect();
            // A binary file: git shows that it changed, and not what is in it
            let unseen = changes.iter().find(|c| c.lines.is_none()).map(|c| &c.path);
            let named_by = own::names_a_file(&root, &home, changes.iter().map(|c| c.path.as_str()).collect())?;
            Ok(json!({"look_at": look_at, "unseen": unseen, "named_by": named_by, "by_itself": watched.by_itself.or_else(|| runs::by_itself_above(&root, &home))}))
        }
        _ => Err("copy: check --folder FOLDER, or read --root FOLDER".into()),
    }
}

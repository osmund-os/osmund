#![forbid(unsafe_code)]
//! `osmund-everyday`, which the shell knows as /usr/lib/osmund/everyday.

use std::io::Read;
use std::process::ExitCode;

use osmund_everyday::ask::{answer, Places};
use serde_json::Value;

const HELP: &str = "Behind Calculator, Notes, Calendar and Weather on OSmund's phone.

  everyday ask    one request as JSON on stdin, so that nothing of it is in the process list:
                  {\"app\": \"calc\", \"cmd\": \"work\", \"text\": \"0.1+0.2\"}
                  {\"app\": \"calc\", \"cmd\": \"history\"} or \"keep\" or \"clear\" or \"angle\"
                  {\"app\": \"notes\", \"cmd\": \"list\"} or glance, open, save, pin, delete, undo
                  {\"app\": \"calendar\", \"cmd\": \"span\"} or event, save, delete, undo, peek, take, give, remind, set
                  {\"app\": \"weather\", \"cmd\": \"places\"} or find, add, remove, first, forecast";

fn main() -> ExitCode {
    if std::env::args().nth(1).as_deref() != Some("ask") {
        println!("{HELP}");
        return ExitCode::SUCCESS;
    }
    let mut line = String::new();
    let _ = std::io::stdin().take(4_000_000).read_to_string(&mut line);
    let reply = answer(
        &serde_json::from_str(&line).unwrap_or(Value::Null),
        &Places::from_env(),
    );
    println!("{reply}");
    if reply["ok"] == true {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

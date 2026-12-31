#![forbid(unsafe_code)]
//! `osmund-keys`, which the shell starts as /usr/lib/osmund/keyboard.

use std::process::ExitCode;

use osmund_keys::{link::Places, run};

const HELP: &str =
    "osmund-keys: types what OSmund's on-screen keyboard says, and guesses words on the phone.

  osmund-keys          run beside the shell, which starts it
  osmund-keys forget   forget every learned word

Needs WAYLAND_DISPLAY and XDG_RUNTIME_DIR. Settings: ~/.config/osmund/keyboard.json
Learned words: ~/.local/share/osmund/keyboard/learned.json";

fn main() -> ExitCode {
    let Some(places) = Places::from_env() else {
        eprintln!("osmund-keys: HOME and XDG_RUNTIME_DIR must be set");
        return ExitCode::FAILURE;
    };
    let result = match std::env::args().nth(1).as_deref() {
        None => run::run(places),
        Some("forget") => osmund_keys::learned::Learned::default().forget(&places.learned),
        Some("-h" | "--help" | "help") => {
            println!("{HELP}");
            Ok(())
        }
        Some(_) => {
            eprintln!("{HELP}");
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("osmund-keys: {e}");
            ExitCode::FAILURE
        }
    }
}

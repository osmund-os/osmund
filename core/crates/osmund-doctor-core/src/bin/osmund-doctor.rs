//! `osmund-doctor`: lightweight, zero-dependency, `#![forbid(unsafe_code)]` cross-OS CLI
//! for OSmund Doctor.

use std::env;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let code = osmund_doctor_core::cli::run_system_cli(&args);
    ExitCode::from(u8::try_from(code.clamp(0, 255)).unwrap_or(1))
}

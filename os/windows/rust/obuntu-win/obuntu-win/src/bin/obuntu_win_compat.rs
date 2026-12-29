//! Backward-compatible `obuntu-win` CLI alias for existing Obuntu for Windows installs.
//! Forwards all arguments and exit status cleanly to sibling `osmund-win` (`osmund-win.exe` on Windows).

use std::path::PathBuf;
use std::process::{Command, ExitCode};

fn primary_binary_name() -> &'static str {
    if cfg!(windows) {
        "osmund-win.exe"
    } else {
        "osmund-win"
    }
}

fn resolve_primary_cli() -> PathBuf {
    let primary = primary_binary_name();
    if let Ok(cur) = std::env::current_exe() {
        if let Some(dir) = cur.parent() {
            let sibling = dir.join(primary);
            if sibling.is_file() {
                return sibling;
            }
        }
    }
    let bin = obuntu_win_core::theme::default_bin_dir().join(primary);
    if bin.is_file() {
        return bin;
    }
    PathBuf::from(primary)
}

fn main() -> ExitCode {
    let exe = resolve_primary_cli();
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    match Command::new(&exe).args(&args).status() {
        Ok(status) => {
            let code = status.code().unwrap_or(1).clamp(0, 255) as u8;
            ExitCode::from(code)
        }
        Err(err) => {
            eprintln!(
                "obuntu-win (compat alias): failed to launch '{}': {err}",
                exe.display()
            );
            ExitCode::from(1)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_osmund_win_binary_name() {
        let name = primary_binary_name();
        if cfg!(windows) {
            assert_eq!(name, "osmund-win.exe");
        } else {
            assert_eq!(name, "osmund-win");
        }
    }
}

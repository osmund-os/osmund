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

fn is_same_executable(target: &std::path::Path) -> bool {
    if let Ok(cur) = std::env::current_exe() {
        if let (Ok(a), Ok(b)) = (std::fs::canonicalize(&cur), std::fs::canonicalize(target)) {
            if a == b {
                return true;
            }
        }
        if cur
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.eq_ignore_ascii_case(primary_binary_name()))
        {
            return true;
        }
    }
    false
}

fn main() -> ExitCode {
    let exe = resolve_primary_cli();
    if is_same_executable(&exe) {
        eprintln!(
            "obuntu-win (compat alias): refusing recursive self-exec ('{}' is the wrapper binary, not the primary CLI)",
            exe.display()
        );
        return ExitCode::from(1);
    }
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

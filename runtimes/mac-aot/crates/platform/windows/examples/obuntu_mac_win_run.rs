//! Native Windows Mach-O CLI Runner (`obuntu_mac_win_run`).
//!
//! Executes unmodified macOS `arm64` (via native Win64 AOT) or `x86_64` (via direct CPU +
//! SysV64<->Win64 machine-code thunks) executables natively on Windows 11 with zero Wine/WSL/VM.
//!
//! Usage: `obuntu_mac_win_run <path-to-macos-binary> [args...]`

#[cfg(target_os = "windows")]
fn main() {
    let _ = obuntu_platform_windows::register();
    let mut args = std::env::args().skip(1);
    let Some(bin) = args.next() else {
        eprintln!("usage: obuntu_mac_win_run <macos-macho-binary> [args...]");
        std::process::exit(2);
    };
    let rest: Vec<String> = args.collect();
    match obuntu_platform_windows::macho_exec::run_macho_binary(std::path::Path::new(&bin), &rest) {
        Ok(code) => std::process::exit(code),
        Err(e) => {
            eprintln!("[obuntu_mac_win_run] error: {e}");
            std::process::exit(1);
        }
    }
}

#[cfg(not(target_os = "windows"))]
fn main() {
    eprintln!("obuntu_mac_win_run is for native Windows hosts; use `obuntu-mac-aot exec` on Linux.");
    std::process::exit(0);
}

//! Builds the small library that goes into the shells of Mac apps (`src/preload.c`).
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=src/preload.c");
    println!("cargo:rerun-if-env-changed=CC");
    let out = std::path::Path::new(&std::env::var_os("OUT_DIR").expect("cargo sets it")).join("preload.so");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("linux") {
        // LD_PRELOAD shell shim is Linux-only; Windows uses direct Win32 process spawning.
        let _ = std::fs::write(&out, b"");
        if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
            && std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc")
        {
            // Expose non-inline UCRT stdio definitions (fprintf, snprintf, sscanf, vsnprintf, etc.)
            println!("cargo:rustc-link-lib=legacy_stdio_definitions");
        }
        return;
    }
    let cc = std::env::var("CC").unwrap_or_else(|_| "cc".into());
    let made = Command::new(&cc)
        .args(["-shared", "-fPIC", "-Os", "-s", "-Wall", "-Werror", "-Wno-nonnull-compare", "-fno-delete-null-pointer-checks", "-Wl,-z,now", "-o"])
        .arg(&out)
        .args(["src/preload.c", "-ldl"])
        .status();
    assert!(made.as_ref().is_ok_and(|s| s.success()), "{cc} could not build src/preload.c: {made:?}");
}

//! Links QuickJS (Ubuntu package `libquickjs`: static library, MIT), the engine behind the
//! JavaScriptCore API (`src/jsc`). `QUICKJS_DIR` overrides the library directory; the default is
//! `/usr/lib/x86_64-linux-gnu/quickjs`. The headers are not needed: the FFI is hand-written.
//! On non-Linux targets (Windows), `WKWebView` delegates natively to Edge WebView2 (`HostWeb`)
//! and QuickJS linking is optional (enabled automatically if `quickjs.lib` / `libquickjs.a` is present).
use std::path::Path;

fn main() {
    println!("cargo:rustc-check-cfg=cfg(has_quickjs)");
    println!("cargo:rerun-if-env-changed=QUICKJS_DIR");
    println!("cargo:rerun-if-changed=build.rs");
    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let target_arch = std::env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();
    let mut dirs: Vec<String> = std::env::var("QUICKJS_DIR").into_iter().collect();
    if target_os == "linux" {
        if target_arch == "aarch64" {
            dirs.push("/usr/lib/aarch64-linux-gnu/quickjs".into());
        } else {
            dirs.push("/usr/lib/x86_64-linux-gnu/quickjs".into());
        }
        dirs.push("/usr/lib/quickjs".into());
    }
    let found = dirs.iter().find(|d| {
        let p = Path::new(d.as_str());
        p.join("libquickjs.a").exists() || p.join("quickjs.lib").exists()
    });
    match found {
        Some(d) => {
            println!("cargo:rustc-cfg=has_quickjs");
            println!("cargo:rustc-link-search=native={d}");
            println!("cargo:rustc-link-lib=static=quickjs");
            if target_os == "linux" {
                println!("cargo:rustc-link-lib=m");
            }
        }
        None if target_os != "linux" || target_arch == "aarch64" => {
            // Native Windows (WebView2) and ARM64 Mobile cross-builds: QuickJS static lib is optional.
        }
        None => panic!(
            "libquickjs.a not found: install the Ubuntu package libquickjs (apt-get install libquickjs) or set QUICKJS_DIR to the directory holding it"
        ),
    }
}

#![forbid(unsafe_code)]
//! `osmund-ios-aot`: CLI driver for OSmund's native iOS `.ipa` runtime
//! powered by `mac-aot`'s `obuntu-macho` core and `osmund-abi-core`.

use std::env;
use std::fs;
use std::process::ExitCode;

use osmund_abi_core::{AppPackageKind, HostPlatform};
use osmund_ios_ipa::{build_synthetic_ipa, inspect_ipa};
use osmund_ios_uikit::objc_bridge::{bootstrap_uikit_objc_runtime, core_uikit_classes_registered};
use osmund_ios_uikit::{CgRect, SwiftUiNode};

fn main() -> ExitCode {
    let args: Vec<String> = env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("probe") => {
            let host = HostPlatform::current();
            println!(
                "osmund-ios-aot: host={host:?} package={} runtime={} macho_core=obuntu-macho",
                AppPackageKind::IosIpa.file_extension(),
                AppPackageKind::IosIpa.runtime_name()
            );
            ExitCode::SUCCESS
        }
        Some("inspect") => {
            let Some(path) = args.get(2) else {
                eprintln!("usage: osmund-ios-aot inspect <app.ipa>");
                return ExitCode::from(2);
            };
            match fs::read(path).map_err(|e| e.to_string()).and_then(|b| inspect_ipa(&b)) {
                Ok(info) => {
                    println!(
                        "bundle_id={} name={} version={} arch={:?} segments={} dylibs={}",
                        info.bundle_id,
                        info.display_name,
                        info.bundle_version,
                        info.arch,
                        info.segment_count,
                        info.dylib_deps.len()
                    );
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    eprintln!("inspect failed: {e}");
                    ExitCode::FAILURE
                }
            }
        }
        Some("self-test") => match run_self_test() {
            Ok(bundle_id) => {
                println!("osmund-ios-aot self-test OK: bundle_id={bundle_id}");
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("osmund-ios-aot self-test FAILED: {e}");
                ExitCode::FAILURE
            }
        },
        _ => {
            eprintln!("usage: osmund-ios-aot <probe|inspect <app.ipa>|self-test>");
            ExitCode::from(2)
        }
    }
}

fn run_self_test() -> Result<String, String> {
    let ipa = build_synthetic_ipa("uk.osmund.ios.smoke", "SmokeApp");
    let info = inspect_ipa(&ipa)?;
    let tree = SwiftUiNode::VStack {
        spacing_px: 10,
        children: vec![SwiftUiNode::Text(info.display_name.clone())],
    };
    let mut id = 1;
    let mut view = tree.lower_to_uikit(&mut id);
    view.layout_subviews(CgRect {
        x: 0,
        y: 0,
        width: 390,
        height: 844,
    });
    if view.subviews[0].layer.frame.width != 358 {
        return Err("unexpected UIKit label width after layout".into());
    }
    let syms = bootstrap_uikit_objc_runtime();
    if !core_uikit_classes_registered() || !syms.contains_key("_UIApplicationMain") {
        return Err("mac-aot UIKit ObjC runtime classes failed to register".into());
    }
    Ok(info.bundle_id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cli_end_to_end_ipa_macho_swiftui_smoke_passes() {
        assert_eq!(run_self_test().unwrap(), "uk.osmund.ios.smoke");
    }
}

#![forbid(unsafe_code)]
//! `osmund-apk-aot`: CLI driver for OSmund's native Android `.apk` runtime
//! (probe, inspect, run, and self-test).

use std::env;
use std::fs;
use std::process::ExitCode;

use osmund_abi_core::{AppPackageKind, HostPlatform};
use osmund_apk_dex::{build_dex_v039, DexClassLoader, DexFile, DexValue, DexVm};
use osmund_apk_jni::JniEnv;
use osmund_apk_pkg::{
    build_stored_zip, encode_synthetic_axml_manifest, extract_all_dex, extract_primary_dex,
    inspect_apk,
};
use osmund_apk_ui::{BgraColor, Orientation, Rect, ViewNode};

fn main() -> ExitCode {
    let args: Vec<String> = env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("probe") => {
            let host = HostPlatform::current();
            println!(
                "osmund-apk-aot: host={host:?} package={} runtime={} zero_vm=true",
                AppPackageKind::AndroidApk.file_extension(),
                AppPackageKind::AndroidApk.runtime_name()
            );
            ExitCode::SUCCESS
        }
        Some("inspect") => {
            let Some(path) = args.get(2) else {
                eprintln!("usage: osmund-apk-aot inspect <app.apk>");
                return ExitCode::from(2);
            };
            match fs::read(path).map_err(|e| e.to_string()).and_then(|b| inspect_apk(&b)) {
                Ok(info) => {
                    println!("package={} version={} ({}) min_sdk={} target_sdk={} dex={} native_libs={}",
                        info.manifest.package_name,
                        info.manifest.version_name,
                        info.manifest.version_code,
                        info.manifest.min_sdk,
                        info.manifest.target_sdk,
                        info.dex_entries.len(),
                        info.native_libs.len()
                    );
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    eprintln!("inspect failed: {e}");
                    ExitCode::FAILURE
                }
            }
        }
        Some("run") => {
            let (Some(path), Some(class_desc), Some(method_name)) =
                (args.get(2), args.get(3), args.get(4))
            else {
                eprintln!("usage: osmund-apk-aot run <app.apk> <Lpkg/Class;> <method>");
                return ExitCode::from(2);
            };
            match run_apk_method(path, class_desc, method_name) {
                Ok(val) => {
                    println!("osmund-apk-aot run OK: {class_desc}->{method_name} => {val:?}");
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    eprintln!("run failed: {e}");
                    ExitCode::FAILURE
                }
            }
        }
        Some("self-test") => match run_end_to_end_self_test() {
            Ok(result) => {
                println!("osmund-apk-aot self-test OK: dex_result={result}");
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("osmund-apk-aot self-test FAILED: {e}");
                ExitCode::FAILURE
            }
        },
        _ => {
            eprintln!("usage: osmund-apk-aot <probe|inspect <app.apk>|self-test>");
            ExitCode::from(2)
        }
    }
}

fn run_apk_method(path: &str, class_desc: &str, method_name: &str) -> Result<DexValue, String> {
    let apk_bytes = fs::read(path).map_err(|e| format!("failed to read '{path}': {e}"))?;
    let mut loader = DexClassLoader::new();
    for (_name, dex_bytes) in extract_all_dex(&apk_bytes)? {
        loader.add_dex(DexFile::parse(&dex_bytes)?);
    }
    let mut vm = DexVm::new();
    let mut jni = JniEnv::new();
    vm.execute_classloader(&loader, class_desc, method_name, &[], &mut jni)
}

fn run_end_to_end_self_test() -> Result<i32, String> {
    // Build a real APK in memory containing AXML manifest + DEX v039 bytecode
    // that computes (7 * 6) and returns 42.
    // pc 0: const/4 v0, 7   -> 0x7012
    // pc 1: mul-int/lit8 v0, v0, 6 -> 0x00DA, 0x0600
    // pc 3: return v0       -> 0x000F
    let insns: [u16; 4] = [0x7012, 0x00DA, 0x0600, 0x000F];
    let dex_bytes = build_dex_v039(
        "Luk/osmund/Smoke;",
        &[],
        &[("answer", "I", Some((1, 0, 0, &insns)))],
    );
    let manifest = encode_synthetic_axml_manifest(
        "uk.osmund.smoke",
        1,
        "0.1.0",
        "uk.osmund.smoke.MainActivity",
        &[],
    );
    let apk = build_stored_zip(&[
        ("AndroidManifest.xml", &manifest),
        ("classes.dex", &dex_bytes),
    ]);

    let info = inspect_apk(&apk)?;
    if info.manifest.package_name != "uk.osmund.smoke" {
        return Err("unexpected package name".into());
    }
    let primary_dex = extract_primary_dex(&apk)?;
    let dex = DexFile::parse(&primary_dex)?;
    let mut vm = DexVm::new();
    let mut jni = JniEnv::new();
    let val = vm.execute_method(&dex, "Luk/osmund/Smoke;", "answer", &[], &mut jni)?;
    let mut root = ViewNode::linear_layout(1, Orientation::Vertical, BgraColor::rgba(1, 33, 105, 255));
    root.children
        .push(ViewNode::text_view(2, format!("RES {val:?}"), 40));
    root.layout(Rect {
        x: 0,
        y: 0,
        width: 360,
        height: 640,
    });
    if root.children[0].bounds.width != 328 {
        return Err("unexpected laid-out TextView width".into());
    }
    match val {
        DexValue::Int(42) => Ok(42),
        other => Err(format!("expected 42, got {other:?}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cli_end_to_end_apk_dex_jni_smoke_executes_42() {
        assert_eq!(run_end_to_end_self_test().unwrap(), 42);
    }
}

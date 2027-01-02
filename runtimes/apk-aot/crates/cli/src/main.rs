#![forbid(unsafe_code)]
//! `osmund-apk-aot`: CLI driver for OSmund's native Android `.apk` runtime
//! (probe, inspect, run, and self-test).

use std::env;
use std::fs;
use std::process::ExitCode;

use osmund_abi_core::{AppPackageKind, GuestArch, HostPlatform, SurfaceSpec};
use osmund_apk_dex::{build_dex_v039, DexClassLoader, DexFile, DexValue, DexVm};
use osmund_apk_host::{encode_bgra_as_bmp, AppStorageJail, OsmundApkHost};
use osmund_apk_jni::JniEnv;
use osmund_apk_pkg::{
    build_minimal_elf64_so, build_stored_zip, build_synthetic_arsc, encode_axml_tree,
    encode_synthetic_axml_manifest, extract_all_dex, inspect_apk, parse_axml_tree, AxmlAttrValue,
    AxmlNode, Elf64SharedLib, ResourceTable, ZipArchive,
};
use osmund_apk_ui::{
    inflate_axml_layout, ActivityLifecycleState, AndroidActivitySurface, Rect, ViewKind,
};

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
        Some("render-bmp") => {
            let (Some(apk_path), Some(out_bmp)) = (args.get(2), args.get(3)) else {
                eprintln!("usage: osmund-apk-aot render-bmp <app.apk> <out.bmp>");
                return ExitCode::from(2);
            };
            match render_apk_to_bmp(apk_path, out_bmp) {
                Ok((w, h, bytes)) => {
                    println!("osmund-apk-aot render-bmp OK: {w}x{h} ({bytes} bytes) -> {out_bmp}");
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    eprintln!("render-bmp failed: {e}");
                    ExitCode::FAILURE
                }
            }
        }
        Some("build-sample-apk") => {
            let Some(out_apk) = args.get(2) else {
                eprintln!("usage: osmund-apk-aot build-sample-apk <out.apk>");
                return ExitCode::from(2);
            };
            let apk = build_sample_apk_bytes();
            match fs::write(out_apk, &apk) {
                Ok(()) => {
                    println!(
                        "osmund-apk-aot build-sample-apk OK: {} bytes -> {out_apk}",
                        apk.len()
                    );
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    eprintln!("build-sample-apk failed: {e}");
                    ExitCode::FAILURE
                }
            }
        }
        Some("launch") => {
            let Some(apk_path) = args.get(2) else {
                eprintln!("usage: osmund-apk-aot launch <app.apk> [--json]");
                return ExitCode::from(2);
            };
            let json = args.iter().any(|a| a == "--json");
            match launch_apk_native(apk_path) {
                Ok(report) => {
                    if json {
                        println!(
                            "{{\"ok\":true,\"package\":\"{}\",\"version\":\"{}\",\"main_activity\":\"{}\",\"dex_count\":{},\"native_libs\":{},\"elf_wx_ok\":{},\"storage_root\":\"{}\",\"render_w\":{},\"render_h\":{}}}",
                            escape_json(&report.package_name),
                            escape_json(&report.version_name),
                            escape_json(&report.main_activity),
                            report.dex_count,
                            report.native_lib_count,
                            report.elf_wx_ok,
                            escape_json(&report.storage_root),
                            report.render_w,
                            report.render_h
                        );
                    } else {
                        println!(
                            "osmund-apk-aot launch OK: package={} version={} activity={} dex={} native_libs={} elf_wx_ok={} render={}x{}",
                            report.package_name,
                            report.version_name,
                            report.main_activity,
                            report.dex_count,
                            report.native_lib_count,
                            report.elf_wx_ok,
                            report.render_w,
                            report.render_h
                        );
                    }
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    if json {
                        println!("{{\"ok\":false,\"error\":\"{}\"}}", escape_json(&e));
                    } else {
                        eprintln!("launch failed: {e}");
                    }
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
            eprintln!(
                "usage: osmund-apk-aot <probe|inspect <app.apk>|run <app.apk> <Lpkg/Class;> <method>|render-bmp <app.apk> <out.bmp>|build-sample-apk <out.apk>|launch <app.apk> [--json]|self-test>"
            );
            ExitCode::from(2)
        }
    }
}

fn render_apk_to_bmp(apk_path: &str, out_bmp: &str) -> Result<(u32, u32, usize), String> {
    let apk_bytes = fs::read(apk_path).map_err(|e| format!("failed to read '{apk_path}': {e}"))?;
    let info = inspect_apk(&apk_bytes)?;
    let archive = ZipArchive::parse(&apk_bytes)?;
    let res_table = match archive.read_entry("resources.arsc", 16 * 1024 * 1024) {
        Ok(b) => ResourceTable::parse(&b)?,
        Err(_) => ResourceTable::empty(),
    };
    let layout_bytes = archive.read_entry("res/layout/activity_main.xml", 4 * 1024 * 1024)?;
    let layout_tree = parse_axml_tree(&layout_bytes)?;
    let root = inflate_axml_layout(&layout_tree, &res_table);

    let mut host = OsmundApkHost::new();
    let spec = SurfaceSpec {
        width: 360,
        height: 640,
        hidpi_scale_milli: 2000,
    };
    let storage = std::env::temp_dir()
        .join("osmund-apk-render")
        .to_string_lossy()
        .into_owned();
    let mut activity = AndroidActivitySurface::open(
        info.manifest.package_name,
        storage,
        spec,
        root,
        &host,
        &host,
        &host,
    )?;
    activity.transition_lifecycle(ActivityLifecycleState::Resumed);
    let img = activity.render_and_present(&mut host)?;
    let bmp = encode_bgra_as_bmp(&img);
    fs::write(out_bmp, &bmp).map_err(|e| format!("failed to write '{out_bmp}': {e}"))?;
    Ok((img.width, img.height, bmp.len()))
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

struct LaunchReport {
    package_name: String,
    version_name: String,
    main_activity: String,
    dex_count: usize,
    native_lib_count: usize,
    elf_wx_ok: bool,
    storage_root: String,
    render_w: u32,
    render_h: u32,
}

fn escape_json(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

fn launch_apk_native(apk_path: &str) -> Result<LaunchReport, String> {
    let apk_bytes = fs::read(apk_path).map_err(|e| format!("failed to read '{apk_path}': {e}"))?;
    let info = inspect_apk(&apk_bytes)?;
    let archive = ZipArchive::parse(&apk_bytes)?;

    // Verify every ELF64 native library inside the APK is W^X-compliant.
    let mut elf_wx_ok = true;
    for lib_path in &info.native_libs {
        let so_bytes = archive.read_entry(lib_path, 32 * 1024 * 1024)?;
        if Elf64SharedLib::parse(&so_bytes).is_err() {
            elf_wx_ok = false;
        }
    }

    // Load all DEX files into DexClassLoader to verify bytecode integrity.
    let mut loader = DexClassLoader::new();
    for (_name, dex_bytes) in extract_all_dex(&apk_bytes)? {
        loader.add_dex(DexFile::parse(&dex_bytes)?);
    }

    // Inflate layout if present, otherwise synthesize a minimal root View.
    let res_table = match archive.read_entry("resources.arsc", 16 * 1024 * 1024) {
        Ok(b) => ResourceTable::parse(&b)?,
        Err(_) => ResourceTable::empty(),
    };
    let root = match archive.read_entry("res/layout/activity_main.xml", 4 * 1024 * 1024) {
        Ok(b) => {
            let tree = parse_axml_tree(&b)?;
            inflate_axml_layout(&tree, &res_table)
        }
        Err(_) => osmund_apk_ui::ViewNode::text_view(1, info.manifest.package_name.clone(), 48),
    };

    let jail = AppStorageJail::open(
        &std::env::temp_dir().join("osmund-apk-data"),
        &info.manifest.package_name,
    )?;
    let mut host = OsmundApkHost::new();
    let spec = SurfaceSpec {
        width: 360,
        height: 640,
        hidpi_scale_milli: 2000,
    };
    let mut activity = AndroidActivitySurface::open(
        info.manifest.package_name.clone(),
        jail.root_string(),
        spec,
        root,
        &host,
        &host,
        &host,
    )?;
    activity.transition_lifecycle(ActivityLifecycleState::Started);
    activity.transition_lifecycle(ActivityLifecycleState::Resumed);
    let img = activity.render_and_present(&mut host)?;

    Ok(LaunchReport {
        package_name: info.manifest.package_name,
        version_name: info.manifest.version_name,
        main_activity: info
            .manifest
            .main_activity
            .unwrap_or_else(|| ".MainActivity".into()),
        dex_count: loader.dex_count(),
        native_lib_count: info.native_libs.len(),
        elf_wx_ok,
        storage_root: jail.root_string(),
        render_w: img.width,
        render_h: img.height,
    })
}

fn build_sample_apk_bytes() -> Vec<u8> {
    let insns: [u16; 4] = [0x7012, 0x00DA, 0x0600, 0x000F];
    let dex1 = build_dex_v039("Luk/osmund/Primary;", &[], &[]);
    let dex2 = build_dex_v039(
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
    let arsc = build_synthetic_arsc(&["OSMUND APK", "OPEN"], &[0xFF01_2169, 0xFFC8_102E]);
    let layout_axml = encode_axml_tree(&AxmlNode {
        tag: "LinearLayout".into(),
        attrs: vec![
            ("orientation".into(), AxmlAttrValue::String("vertical".into())),
            ("background".into(), AxmlAttrValue::Reference(0x7F02_0000)),
        ],
        children: vec![
            AxmlNode {
                tag: "TextView".into(),
                attrs: vec![
                    ("id".into(), AxmlAttrValue::Int(101)),
                    ("text".into(), AxmlAttrValue::Reference(0x7F01_0000)),
                ],
                children: Vec::new(),
            },
            AxmlNode {
                tag: "Button".into(),
                attrs: vec![
                    ("id".into(), AxmlAttrValue::Int(102)),
                    ("text".into(), AxmlAttrValue::Reference(0x7F01_0001)),
                    ("background".into(), AxmlAttrValue::Reference(0x7F02_0001)),
                ],
                children: Vec::new(),
            },
        ],
    });
    let elf_so = build_minimal_elf64_so(GuestArch::Aarch64);

    build_stored_zip(&[
        ("AndroidManifest.xml", &manifest),
        ("resources.arsc", &arsc),
        ("res/layout/activity_main.xml", &layout_axml),
        ("classes.dex", &dex1),
        ("classes2.dex", &dex2),
        ("lib/arm64-v8a/libapp.so", &elf_so),
    ])
}

fn run_end_to_end_self_test() -> Result<i32, String> {
    let apk = build_sample_apk_bytes();

    let info = inspect_apk(&apk)?;
    if info.manifest.package_name != "uk.osmund.smoke" || info.dex_entries.len() != 2 {
        return Err("unexpected APK inspection metadata".into());
    }

    // 1. Validate ELF64 .so W^X compliance
    let archive = ZipArchive::parse(&apk)?;
    let so_bytes = archive.read_entry("lib/arm64-v8a/libapp.so", 1024 * 1024)?;
    let parsed_so = Elf64SharedLib::parse(&so_bytes)?;
    if parsed_so.arch != GuestArch::Aarch64 {
        return Err("expected ARM64 ELF64 shared library".into());
    }

    // 2. Parse resources.arsc & inflate res/layout/activity_main.xml
    let res_table = ResourceTable::parse(&archive.read_entry("resources.arsc", 1024 * 1024)?)?;
    let layout_tree =
        parse_axml_tree(&archive.read_entry("res/layout/activity_main.xml", 1024 * 1024)?)?;
    let mut root = inflate_axml_layout(&layout_tree, &res_table);
    root.layout(Rect {
        x: 0,
        y: 0,
        width: 360,
        height: 640,
    });
    let Some(tv) = root.find_view_by_id_mut(101) else {
        return Err("inflated layout missing TextView id=101".into());
    };
    if !matches!(&tv.kind, ViewKind::TextView { text } if text == "OSMUND APK") {
        return Err("inflated TextView failed to resolve @string/0x7f010000".into());
    }

    // 3. Load multi-DEX via DexClassLoader and execute classes2.dex method
    let mut loader = DexClassLoader::new();
    for (_name, dex_bytes) in extract_all_dex(&apk)? {
        loader.add_dex(DexFile::parse(&dex_bytes)?);
    }
    let mut vm = DexVm::new();
    let mut jni = JniEnv::new();
    let val = vm.execute_classloader(&loader, "Luk/osmund/Smoke;", "answer", &[], &mut jni)?;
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

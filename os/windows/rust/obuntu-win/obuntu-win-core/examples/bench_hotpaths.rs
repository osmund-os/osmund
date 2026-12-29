//! Release-mode microbenchmark suite for OSmund Windows hot paths (zero external deps, zero `dyn`).
//! Run via: `cargo run --release -p obuntu-win-core --example bench_hotpaths`

use obuntu_win_core::boot_greeter::{
    analyze_login_speed, parse_boot_event100_xml, render_greeter_theme_ini, BootAuditReport,
};
use obuntu_win_core::launcher::{builtin_palette_items, fuzzy_score, search_palette};
use obuntu_win_core::layout::{solve_dwindle, solve_master, LayoutConfig, Rect};
use obuntu_win_core::manifests::{BloatAppxManifest, Profile, ServicesManifest};
use obuntu_win_core::ntfs_index::FlatFileIndex;
use obuntu_win_core::osmund_adapter::{diagnose_windows_static, WindowsOsAdapter};
use obuntu_win_core::redact::redact_secrets;
use obuntu_win_core::simd_ops::{active_simd_tier, darken_bgra32_scale_simd};
use obuntu_win_core::theme::ThemeCatalog;
use osmund_core::SecurityAuditor;
use std::hint::black_box;
use std::time::Instant;

fn bench<F: FnMut()>(name: &str, iters: u32, mut f: F) {
    // Warmup
    for _ in 0..iters.clamp(1, 50) {
        f();
    }
    let start = Instant::now();
    for _ in 0..iters {
        f();
    }
    let elapsed = start.elapsed();
    let ns_per_op = elapsed.as_nanos() as f64 / iters as f64;
    println!("  {name:<42} {:>10.1} ns/op  ({iters} iters, {:.2} ms total)", ns_per_op, elapsed.as_secs_f64() * 1000.0);
}

fn main() {
    println!("=== OSmund Windows Hot-Path Benchmarks (SIMD={}) ===", active_simd_tier());

    // 1. Theme catalog + Manifest guard hot paths
    bench("ThemeCatalog::shared()", 500_000, || {
        let cat = ThemeCatalog::shared().unwrap();
        black_box(cat.themes.len());
    });
    bench("ThemeCatalog::embedded()", 5_000, || {
        let cat = ThemeCatalog::embedded().unwrap();
        black_box(cat.themes.len());
    });
    let svcs = ServicesManifest::embedded().unwrap();
    let appx = BloatAppxManifest::embedded().unwrap();
    bench("ServicesManifest::tunable_services()", 5_000, || {
        let v = svcs.tunable_services(Profile::Workstation, false, true);
        black_box(v.len());
    });
    bench("BloatAppxManifest::removable_for_profile()", 5_000, || {
        let v = appx.removable_for_profile(Profile::Enterprise, false);
        black_box(v.len());
    });

    // 2. PII & Secret Redaction (clean MCP JSON vs dirty log)
    let clean_msg = r#"{"window":"Visual Studio Code — osmund_adapter.rs","elements":24,"status":"active","caption":"Click Build"}"#;
    let dirty_msg = "user alice@osmund.uk used ghp_1234567890abcdef1234 and Bearer eyJhbGciOiJIUzI1NiJ9.payload with password=hunter2!";
    bench("redact_secrets (clean MCP payload)", 50_000, || {
        black_box(redact_secrets(black_box(clean_msg)));
    });
    bench("redact_secrets (dirty PII+tokens)", 20_000, || {
        black_box(redact_secrets(black_box(dirty_msg)));
    });

    // 3. Alt+Space Fuzzy Launcher Palette
    let items = builtin_palette_items();
    bench("search_palette(\"admiralty\", 10)", 20_000, || {
        black_box(search_palette(black_box("admiralty"), black_box(&items), 10));
    });
    bench("fuzzy_score(\"osmd\", \"OSmund Admiralty\")", 200_000, || {
        black_box(fuzzy_score(black_box("osmd"), black_box("OSmund Admiralty")));
    });

    // 4. Flat-Arena NTFS Search (100,000 synthetic files)
    let mut idx = FlatFileIndex::with_capacity("C", 100_000);
    for i in 0..100_000u32 {
        let dir = format!(r"C:\Users\dev\Projects\repo_{}\src", i % 250);
        let name = if i % 5_000 == 0 {
            format!("osmund_config_{i}.toml")
        } else {
            format!("module_component_{i}.rs")
        };
        let full = format!(r"{dir}\{name}");
        idx.add_entry(&full, &name, (i as u64) * 128, false);
    }
    bench("FlatFileIndex::search(100k files)", 200, || {
        black_box(idx.search(black_box("osmund_config"), 20));
    });
    bench("FlatFileIndex::search(100k path query)", 50, || {
        black_box(idx.search(black_box("repo_42/osmund"), 20));
    });

    // 5. Tiling Layout Frame-Pacing (16 windows Dwindle & Master)
    let screen = Rect::new(0, 24, 3840, 2136);
    let cfg = LayoutConfig::default();
    let wins: Vec<u64> = (1..=16).collect();
    bench("solve_dwindle (16 windows, 4K)", 100_000, || {
        black_box(solve_dwindle(black_box(&wins), screen, cfg));
    });
    bench("solve_master (16 windows, 4K)", 100_000, || {
        black_box(solve_master(black_box(&wins), screen, cfg));
    });

    // 6. 4K BGRA32 Snip Overlay Dimming (3840x2160x4 = 33.1 MB)
    let mut fb = vec![200u8; 3840 * 2160 * 4];
    bench("darken_bgra32_scale_simd (4K 33MB)", 30, || {
        darken_bgra32_scale_simd(black_box(&mut fb), 110);
    });

    // 7. Static-Dispatch OS Adapter CE+ Audit & StaticDoctorRunner
    let tmp = std::env::temp_dir().join(format!("osmund-bench-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let adapter = WindowsOsAdapter::new("bench-win", &tmp);
    bench("WindowsOsAdapter::audit_ce_plus()", 2_000, || {
        black_box(adapter.audit_ce_plus().unwrap().passed());
    });
    bench("diagnose_windows_static(clean)", 2_000, || {
        black_box(diagnose_windows_static(&tmp, None, false, 1000).unwrap());
    });
    let _ = std::fs::remove_dir_all(&tmp);

    // 8. Custom Login Greeter & Boot Telemetry Hot Paths
    let cat = ThemeCatalog::shared().unwrap();
    let adm = cat.get("osmund-admiralty").unwrap();
    bench("render_greeter_theme_ini(admiralty)", 100_000, || {
        black_box(render_greeter_theme_ini(black_box(adm)));
    });
    let sample_100 = r#"<Events><Event><EventData>
        <Data Name='BootStartTime'>2026-12-29T18:00:00.000Z</Data>
        <Data Name='BootTime'>14200</Data>
        <Data Name='MainPathBootTime'>6100</Data>
        <Data Name='BootPostBootTime'>8100</Data>
        <Data Name='BootExplorerInitTime'>380</Data>
        <Data Name='WinLogonStartTimeMS'>2200</Data>
        <Data Name='BootSmssInitTime'>1200</Data>
        <Data Name='OSLoaderDuration'>400</Data>
        <Data Name='BootKernelInitTime'>110</Data>
        <Data Name='BootDriverInitTime'>450</Data>
    </EventData></Event></Events>"#;
    bench("parse_boot_event100_xml()", 50_000, || {
        black_box(parse_boot_event100_xml(black_box(sample_100)));
    });
    let audit = BootAuditReport {
        firmware_post_ms: Some(1800),
        hiberboot_enabled: Some(1),
        svchost_split_kb: Some(67_108_864),
        startup_delay_ms: Some(0),
        first_logon_animation: Some(0),
        wait_to_kill_service_ms: Some("2000".into()),
        recent_boots: parse_boot_event100_xml(sample_100),
        slow_items: Vec::new(),
        stale_runonce_bloat: Vec::new(),
        non_delayed_candidates: Vec::new(),
        active_telemetry_autologgers: Vec::new(),
    };
    bench("analyze_login_speed(optimized)", 100_000, || {
        black_box(analyze_login_speed(black_box(&audit)));
    });
}

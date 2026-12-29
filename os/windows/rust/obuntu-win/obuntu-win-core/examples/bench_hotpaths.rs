//! Release-mode microbenchmark suite for OSmund Windows hot paths (zero external deps, zero `dyn`).
//! Run via: `cargo run --release -p obuntu-win-core --example bench_hotpaths`

use obuntu_win_core::ai_control::{default_installed_ai_policy, now_unix};
use obuntu_win_core::boot_greeter::{
    analyze_login_speed, parse_boot_event100_xml, render_greeter_theme_ini, BootAuditReport,
};
use obuntu_win_core::display_safe_area::{usable_rect, EdgeInsets, MonitorSafeArea};
use obuntu_win_core::launcher::{builtin_palette_items, fuzzy_score, search_palette};
use obuntu_win_core::layout::{solve_dwindle, solve_master, LayoutConfig, Rect};
use obuntu_win_core::manifests::{BloatAppxManifest, Profile, ServicesManifest};
use obuntu_win_core::ntfs_index::FlatFileIndex;
use obuntu_win_core::obuntu_config::{default_dock_pins, BarConfig, DockSettings};
use obuntu_win_core::osmund_adapter::{diagnose_windows_static, WindowsOsAdapter};
use obuntu_win_core::redact::redact_secrets;
use obuntu_win_core::semantic_ui::{
    build_semantic_tree, find_nodes, synthesize_osmund_shell_nodes, SemanticQuery,
    WindowsSemanticMcpProvider, WindowsSemanticUiBackend,
};
use obuntu_win_core::simd_ops::{active_simd_tier, darken_bgra32_scale_simd};
use obuntu_win_core::theme::ThemeCatalog;
use osmund_core::{builtin_layout, SecurityAuditor};
use osmund_mcp::semantic::new_semantic_mcp_provider;
use osmund_mcp::{McpJsonRpcServer, SafetyPolicy};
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

    // 9. Zero-Vision Semantic UI & Native JSON-RPC 2.0 MCP Dispatch (<1 ms target, 0 vision tokens)
    let win11 = builtin_layout("windows-11").unwrap();
    let bar_cfg = BarConfig::default();
    let dock_cfg = DockSettings::default();
    let pins = default_dock_pins();
    bench("synthesize_osmund_shell_nodes(win11)", 20_000, || {
        black_box(synthesize_osmund_shell_nodes(
            (1920, 1080), &win11, adm, &bar_cfg, &dock_cfg, &pins, None,
        ));
    });
    let sample_nodes =
        synthesize_osmund_shell_nodes((1920, 1080), &win11, adm, &bar_cfg, &dock_cfg, &pins, None);
    let snap = build_semantic_tree(1920, 1080, false, &win11, adm, sample_nodes);
    let btn_query = SemanticQuery {
        role: Some("button".into()),
        action: Some("click".into()),
        ..SemanticQuery::default()
    };
    bench("find_nodes(win11 buttons)", 100_000, || {
        black_box(find_nodes(black_box(&snap), black_box(&btn_query)));
    });
    let sem_tmp = std::env::temp_dir().join(format!("osmund-bench-sem-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&sem_tmp);
    let sem_provider = WindowsSemanticMcpProvider::new(
        WindowsOsAdapter::new("bench-win11", &sem_tmp),
        &default_installed_ai_policy(),
        snap.clone(),
        true,
    );
    sem_provider.arm_session(now_unix());
    let mcp_srv = McpJsonRpcServer::new(sem_provider);
    let req_obs = r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"observe","arguments":{}}}"#;
    let req_find = r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"find","arguments":{"role":"button","name":"Start"}}}"#;
    let req_click = r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"click","arguments":{"target":"qs:bar:start"}}}"#;
    bench("McpJsonRpcServer::observe(0 vision)", 10_000, || {
        black_box(mcp_srv.handle_message(black_box(req_obs)));
    });
    bench("McpJsonRpcServer::find(Start)", 20_000, || {
        black_box(mcp_srv.handle_message(black_box(req_find)));
    });
    bench("McpJsonRpcServer::click(qs:bar:start)", 20_000, || {
        black_box(mcp_srv.handle_message(black_box(req_click)));
    });

    // Core canonical osmund-ui SemanticMcpProvider (serve_semantic_mcp_stdio backend)
    let core_ui_backend =
        WindowsSemanticUiBackend::new(WindowsOsAdapter::new("bench-core-ui", &sem_tmp), snap);
    let core_ui_provider = new_semantic_mcp_provider(core_ui_backend, SafetyPolicy::default());
    core_ui_provider.arm_at(now_unix());
    let core_ui_srv = McpJsonRpcServer::new(core_ui_provider);
    let req_ui_obs = r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"ui_observe","arguments":{}}}"#;
    let req_ui_find = r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"ui_find","arguments":{"role":"button","name":"Start"}}}"#;
    let req_ui_click = r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"ui_click","arguments":{"id":"qs:bar:start"}}}"#;
    bench("Core osmund-ui::ui_observe(0 vision)", 10_000, || {
        black_box(core_ui_srv.handle_message(black_box(req_ui_obs)));
    });
    bench("Core osmund-ui::ui_find(Start)", 20_000, || {
        black_box(core_ui_srv.handle_message(black_box(req_ui_find)));
    });
    bench("Core osmund-ui::ui_click(qs:bar:start)", 20_000, || {
        black_box(core_ui_srv.handle_message(black_box(req_ui_click)));
    });
    let safe_160 = MonitorSafeArea {
        left: 160,
        ..MonitorSafeArea::default()
    };
    bench("display_safe_area::usable_rect(160px)", 500_000, || {
        black_box(usable_rect(black_box(Rect::new(0, 0, 1920, 1080)), black_box(&safe_160)));
    });
    let _ = EdgeInsets::new(0, 0, 160, 0);
    let _ = std::fs::remove_dir_all(&sem_tmp);
}

#![forbid(unsafe_code)]
//! Deterministic micro-benchmarks & mobile RAM/startup/compositor/battery envelope verification.

use std::hint::black_box;
use std::time::Instant;

use osmund_core::{OsAdapter, SecurityAuditor, OSMUND_ADMIRALTY};
use osmund_mcp::SafetyPolicy;

use crate::app_runtime::{AppEcosystem, MobileNativeAotHost, PerAppSandboxSpec};
use crate::device::{classify_any_phone, ArbitraryPhoneCapabilities, DeviceProfile, MobileTrack};
use crate::mcp_server::build_canonical_mobile_ui_mcp_server;
use crate::payments::{evaluate_uk_payments, AvbBootState};
use crate::power::{evaluate_power_budget, select_ltpo_refresh_hz, PowerTelemetry};
use crate::safe_area::DisplaySafeArea;
use crate::sandbox::{assess_android_sandbox, AndroidSandboxPolicy};
use crate::semantic_ui::MobileUiScene;
use crate::shell_wm::render_wm_mobile_config;
use crate::wallet::evaluate_google_and_apple_wallet;
use crate::MobileAdapter;

#[derive(Debug, Clone)]
pub struct BenchmarkCase {
    pub name: &'static str,
    pub iterations: u64,
    pub avg_ns: f64,
    pub ops_per_sec: f64,
}

#[derive(Debug, Clone)]
pub struct MobileBenchmarkSuite {
    pub device_codename: String,
    pub track: MobileTrack,
    pub idle_ram_budget_mb: u64,
    pub ai_idle_ram_mb: u64,
    pub frame_budget_ms: f64,
    pub cold_boot_target_ms: u64,
    pub warm_vm_resume_target_ms: u64,
    pub estimated_mixed_battery_hours: f64,
    pub all_budgets_pass: bool,
    pub cases: Vec<BenchmarkCase>,
}

/// Runs deterministic hot-path benchmarks for the selected phone profile.
pub fn run_mobile_benchmarks(
    device: &DeviceProfile,
    track: MobileTrack,
    iterations: u64,
) -> MobileBenchmarkSuite {
    let iters = iterations.max(500);
    let boot_state = default_boot_state_for_track(device, track);
    let adapter = MobileAdapter::new(device.clone(), track, boot_state);
    let telemetry = PowerTelemetry::compliant_for(device);
    let power_report = evaluate_power_budget(device, &telemetry);
    let sandbox_policy = AndroidSandboxPolicy::default();
    let aot_host = MobileNativeAotHost::new();
    let apple_sandbox =
        PerAppSandboxSpec::hardened_default(AppEcosystem::AppleIosAot, "uk.osmund.demo");

    let mut cases = Vec::with_capacity(12);

    let cap = ArbitraryPhoneCapabilities {
        soc_family: device.soc_family,
        bootloader_unlockable: true,
        supports_custom_avb_relock: device.supports_custom_avb_relock,
        supports_pkvm_avf: device.supports_pkvm_avf,
        mainline_daily_driver_ready: device.track_b_mainline_hw.is_daily_driver_viable(),
        halium_port_available: device.supports_track(MobileTrack::NativeHalium),
        requires_google_wallet: false,
    };
    cases.push(measure("classify_any_phone", iters, || {
        black_box(classify_any_phone(black_box(&cap)));
    }));

    cases.push(measure("evaluate_uk_payments", iters, || {
        black_box(evaluate_uk_payments(
            black_box(device),
            black_box(track),
            black_box(boot_state),
        ));
    }));

    cases.push(measure("evaluate_wallet", iters, || {
        black_box(evaluate_google_and_apple_wallet(
            black_box(device),
            black_box(track),
            black_box(boot_state),
        ));
    }));

    cases.push(measure("assess_android_sandbox", iters, || {
        black_box(assess_android_sandbox(
            black_box(device),
            black_box(track),
            black_box(&sandbox_policy),
        ));
    }));

    cases.push(measure("aot_open_surface_wx", iters, || {
        if let Ok(h) = aot_host.open_app_surface("osmund-bench", black_box(device)) {
            black_box(h);
        }
        black_box(apple_sandbox.is_zero_trust_compliant());
    }));

    cases.push(measure("select_ltpo_refresh_hz", iters * 10, || {
        black_box(select_ltpo_refresh_hz(
            black_box(&device.display),
            false,
            true,
            420,
            None,
        ));
    }));

    cases.push(measure("audit_ce_plus", iters, || {
        let _ = black_box(adapter.audit_ce_plus());
    }));

    cases.push(measure("health_snapshot", iters, || {
        let _ = black_box(adapter.health_snapshot());
    }));

    cases.push(measure("render_wm_mobile_config", iters, || {
        black_box(render_wm_mobile_config(
            black_box(device),
            black_box(&OSMUND_ADMIRALTY),
        ));
    }));

    // Live zero-vision semantic UI MCP JSON-RPC 2.0 round-trip benchmarks via Core PR #58
    // `osmund_mcp::semantic::SemanticMcpProvider<MobileSemanticBackend>` (< 1 ms budget)
    let mcp_server = build_canonical_mobile_ui_mcp_server(
        MobileUiScene::unlocked_for_device(device),
        SafetyPolicy::default(),
        1_767_000_000,
    );
    mcp_server.provider().arm_at(1_767_000_000);

    let observe_req = r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"ui_observe","arguments":{}}}"#;
    cases.push(measure("mcp_observe_jsonrpc", iters, || {
        black_box(mcp_server.handle_message(black_box(observe_req)));
    }));

    let find_req = r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"ui_find","arguments":{"role":"button","name":"Privacy"}}}"#;
    let tap_req = r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"ui_click","arguments":{"id":"dock-privacy"}}}"#;
    cases.push(measure("mcp_find_and_tap_rt", iters, || {
        black_box(mcp_server.handle_message(black_box(find_req)));
        black_box(mcp_server.handle_message(black_box(tap_req)));
    }));

    let cracked_safe_area = DisplaySafeArea::apply_preset(
        "cracked-bottom",
        device.display.logical_width_dp(),
        device.display.logical_height_dp(),
    )
    .unwrap_or_default();
    cases.push(measure("compute_healthy_viewport", iters * 10, || {
        black_box(cracked_safe_area.compute_healthy_viewport(
            black_box(device.display.logical_width_dp()),
            black_box(device.display.logical_height_dp()),
        ));
    }));

    MobileBenchmarkSuite {
        device_codename: device.codename.clone(),
        track,
        idle_ram_budget_mb: device.budgets.osmund_idle_ram_mb,
        ai_idle_ram_mb: device.budgets.ai_idle_ram_mb,
        frame_budget_ms: device.budgets.target_frame_budget_ms,
        cold_boot_target_ms: device.budgets.cold_boot_ms,
        warm_vm_resume_target_ms: device.budgets.warm_vm_resume_ms,
        estimated_mixed_battery_hours: power_report.estimated_mixed_battery_hours,
        all_budgets_pass: power_report.all_pass(),
        cases,
    }
}

pub fn default_boot_state_for_track(device: &DeviceProfile, track: MobileTrack) -> AvbBootState {
    match track {
        MobileTrack::NativeMainline | MobileTrack::NativeHalium => AvbBootState::LinuxNativeLuks2,
        MobileTrack::TransitionalAvb if device.supports_custom_avb_relock => {
            AvbBootState::YellowCustomAvbRelocked
        }
        MobileTrack::TransitionalAvb => AvbBootState::OrangeUnlocked,
        MobileTrack::CompanionLocked => AvbBootState::GreenFactoryLocked,
    }
}

fn measure<F: FnMut()>(name: &'static str, iterations: u64, mut f: F) -> BenchmarkCase {
    for _ in 0..32 {
        f();
    }
    let start = Instant::now();
    for _ in 0..iterations {
        f();
    }
    let elapsed_ns = start.elapsed().as_nanos().max(1) as f64;
    let avg_ns = elapsed_ns / (iterations as f64);
    let ops_per_sec = 1_000_000_000.0 / avg_ns;
    BenchmarkCase {
        name,
        iterations,
        avg_ns,
        ops_per_sec,
    }
}

#![forbid(unsafe_code)]
//! Deterministic micro-benchmarks & mobile RAM/startup/compositor/battery envelope verification.

use std::hint::black_box;
use std::time::Instant;

use osmund_core::{OsAdapter, SecurityAuditor, OSMUND_ADMIRALTY};

use crate::device::{classify_any_phone, ArbitraryPhoneCapabilities, DeviceProfile, MobileTrack};
use crate::payments::{evaluate_uk_payments, AvbBootState};
use crate::power::{evaluate_power_budget, select_ltpo_refresh_hz, PowerTelemetry};
use crate::shell_wm::render_wm_mobile_config;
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

    let mut cases = Vec::with_capacity(6);

    // 1. Device classification for any phone
    let cap = ArbitraryPhoneCapabilities {
        soc_family: device.soc_family,
        supports_custom_avb_relock: device.supports_custom_avb_relock,
        supports_pkvm_avf: device.supports_pkvm_avf,
        mainline_daily_driver_ready: device.track_b_mainline_hw.is_daily_driver_viable(),
        halium_port_available: false,
        requires_google_wallet: false,
    };
    cases.push(measure("classify_any_phone", iters, || {
        black_box(classify_any_phone(black_box(&cap)));
    }));

    // 2. UK contactless payment & attestation evaluation
    cases.push(measure("evaluate_uk_payments", iters, || {
        black_box(evaluate_uk_payments(
            black_box(device),
            black_box(track),
            black_box(boot_state),
        ));
    }));

    // 3. LTPO / Adaptive VRR refresh-rate selection (per touch/frame tick)
    cases.push(measure("select_ltpo_refresh_hz", iters * 10, || {
        black_box(select_ltpo_refresh_hz(
            black_box(&device.display),
            false,
            true,
            420,
            None,
        ));
    }));

    // 4. CE+ v3.3.1 security audit
    cases.push(measure("audit_ce_plus", iters, || {
        let _ = black_box(adapter.audit_ce_plus());
    }));

    // 5. Health snapshot
    cases.push(measure("health_snapshot", iters, || {
        let _ = black_box(adapter.health_snapshot());
    }));

    // 6. Compositor config generation
    cases.push(measure("render_wm_mobile_config", iters, || {
        black_box(render_wm_mobile_config(
            black_box(device),
            black_box(&OSMUND_ADMIRALTY),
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
        MobileTrack::TrackA if device.supports_custom_avb_relock => {
            AvbBootState::YellowCustomAvbRelocked
        }
        MobileTrack::TrackA => AvbBootState::OrangeUnlocked,
        MobileTrack::TrackB => AvbBootState::LinuxOpenBootLuks2,
        MobileTrack::TrackC => AvbBootState::OrangeUnlocked,
        MobileTrack::TrackD => AvbBootState::GreenFactoryLocked,
    }
}

fn measure<F: FnMut()>(name: &'static str, iterations: u64, mut f: F) -> BenchmarkCase {
    // Warmup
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

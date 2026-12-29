#![forbid(unsafe_code)]

use std::path::PathBuf;

use osmund_core::{
    apply_builtin_theme, audit_ce_plus_redacted, health_snapshot_redacted, CePlusControl,
    ControlStatus, OsAdapter, OsKind, SecurityAuditor, OSMUND_ADMIRALTY, OSMUND_WHITE_CLIFFS,
};
use osmund_doctor_core::{DoctorEngine, DoctorProbe};
use osmund_mcp::{ComputerDriver, SafetyPolicy};

use osmund_mobile::bench::{default_boot_state_for_track, run_mobile_benchmarks};
use osmund_mobile::device::{
    builtin_device_profiles, classify_any_phone, resolve_builtin_device,
    ArbitraryPhoneCapabilities, DeviceProfile, MobileTrack, SocFamily, SupportLevel,
};
use osmund_mobile::doctor::{MobileDoctor, MobileRuntimeState};
use osmund_mobile::mcp::{is_payment_or_banking_surface, MobileTouchDriver};
use osmund_mobile::payments::{
    evaluate_uk_payments, AvbBootState, PaymentSandboxPolicy, PlayIntegrityLevel, UkPaymentRail,
};
use osmund_mobile::power::{evaluate_power_budget, select_ltpo_refresh_hz, PowerTelemetry};
use osmund_mobile::shell_wm::{render_shell_state_json, render_wm_mobile_config};
use osmund_mobile::{canonical_mobile_themes, MobileAdapter};

fn profiles_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../profiles/devices")
}

#[test]
fn all_toml_device_profiles_parse_and_match_invariants() {
    let expected = [
        "google-raven.toml",
        "google-pixel-modern.toml",
        "qualcomm-fairphone5.toml",
        "linux-first-pinephonepro.toml",
        "generic-arm64-phone.toml",
    ];
    for file in expected {
        let path = profiles_dir().join(file);
        let parsed = DeviceProfile::from_toml_file(&path)
            .unwrap_or_else(|e| panic!("failed to parse {}: {e}", path.display()));
        assert_eq!(
            parsed.budgets.ai_idle_ram_mb, 0,
            "{file} must enforce 0 MB idle AI"
        );
        assert!(parsed.budgets.osmund_idle_ram_mb <= 400);
        assert!(!parsed.supported_tracks.is_empty());
        assert!(parsed.supports_track(parsed.default_track));
    }
}

#[test]
fn pixel6pro_raven_hardware_and_uk_payments_are_technically_honest() {
    let raven = DeviceProfile::pixel_6_pro();
    assert_eq!(raven.codename, "google-raven");
    assert!(raven.supports_custom_avb_relock);
    assert!(raven.supports_pkvm_avf);
    assert!(raven.track_a_hw.is_daily_driver_viable());
    assert!(
        !raven.track_b_mainline_hw.is_daily_driver_viable(),
        "mainline GS101 is honestly lab-only today"
    );
    assert_eq!(
        raven.track_b_mainline_hw.modem_5g_volte,
        SupportLevel::Broken
    );
    assert_eq!(raven.track_b_mainline_hw.gpu, SupportLevel::Broken);
    assert!(raven.is_vendor_eol("2026-12-29"));
    assert!(!raven.is_vendor_eol("2026-09-01"));

    // Track A with relocked custom AVB: Curve Pay works, Google Wallet & Linux neard do NOT.
    let eval_a = evaluate_uk_payments(
        &raven,
        MobileTrack::TrackA,
        AvbBootState::YellowCustomAvbRelocked,
    );
    assert_eq!(eval_a.play_integrity, PlayIntegrityLevel::Basic);
    assert_eq!(eval_a.primary_recommendation, UkPaymentRail::CurvePayHce);
    assert_eq!(
        eval_a.privacy_max_recommendation,
        UkPaymentRail::GarminPayDirect
    );
    assert!(eval_a
        .assessments
        .iter()
        .any(|a| a.rail == UkPaymentRail::CurvePayHce && a.works));
    assert!(eval_a
        .assessments
        .iter()
        .any(|a| a.rail == UkPaymentRail::GoogleWalletStock && !a.works));
    assert!(eval_a
        .assessments
        .iter()
        .any(|a| a.rail == UkPaymentRail::BarclaysContactlessMobile && !a.works));
    assert!(eval_a
        .assessments
        .iter()
        .any(|a| a.rail == UkPaymentRail::LinuxNeardLibnfcHce && !a.works));

    // Track B pure mainline Linux: phone HCE unavailable, Garmin/Fidesmo decoupled wearables work.
    let eval_b = evaluate_uk_payments(
        &raven,
        MobileTrack::TrackB,
        AvbBootState::LinuxOpenBootLuks2,
    );
    assert_eq!(
        eval_b.primary_recommendation,
        UkPaymentRail::GarminPayDirect
    );
    assert!(eval_b
        .assessments
        .iter()
        .any(|a| a.rail == UkPaymentRail::CurvePayHce && !a.works));
    assert!(eval_b
        .assessments
        .iter()
        .any(|a| a.rail == UkPaymentRail::GarminPayDirect && a.works));
}

#[test]
fn universal_phone_classifier_handles_any_smartphone_family() {
    // Samsung / Motorola / Sony with non-relockable bootloader -> Track D
    let generic_locked = classify_any_phone(&ArbitraryPhoneCapabilities {
        soc_family: SocFamily::Exynos,
        supports_custom_avb_relock: false,
        supports_pkvm_avf: true,
        mainline_daily_driver_ready: false,
        halium_port_available: false,
        requires_google_wallet: false,
    });
    assert_eq!(generic_locked.recommended_track, MobileTrack::TrackD);

    // OnePlus 6 / PinePhone Pro mainline-ready without custom AVB relock -> Track B
    let mainline_phone = classify_any_phone(&ArbitraryPhoneCapabilities {
        soc_family: SocFamily::Qualcomm,
        supports_custom_avb_relock: false,
        supports_pkvm_avf: false,
        mainline_daily_driver_ready: true,
        halium_port_available: true,
        requires_google_wallet: false,
    });
    assert_eq!(mainline_phone.recommended_track, MobileTrack::TrackB);

    // Pixel / Fairphone with custom AVB relock -> Track A
    let pixel_like = classify_any_phone(&ArbitraryPhoneCapabilities {
        soc_family: SocFamily::Tensor,
        supports_custom_avb_relock: true,
        supports_pkvm_avf: true,
        mainline_daily_driver_ready: false,
        halium_port_available: false,
        requires_google_wallet: false,
    });
    assert_eq!(pixel_like.recommended_track, MobileTrack::TrackA);

    // User strictly requiring Google Wallet on ANY phone -> Track D (zero spoofing)
    let wallet_req = classify_any_phone(&ArbitraryPhoneCapabilities {
        soc_family: SocFamily::Tensor,
        supports_custom_avb_relock: true,
        supports_pkvm_avf: true,
        mainline_daily_driver_ready: false,
        halium_port_available: false,
        requires_google_wallet: true,
    });
    assert_eq!(wallet_req.recommended_track, MobileTrack::TrackD);

    // Aliases resolve cleanly for any phone lookup
    assert_eq!(
        resolve_builtin_device("raven").unwrap().codename,
        "google-raven"
    );
    assert_eq!(
        resolve_builtin_device("fairphone5").unwrap().codename,
        "qualcomm-fairphone5"
    );
    assert_eq!(
        resolve_builtin_device("samsung").unwrap().codename,
        "generic-arm64-phone"
    );
    assert_eq!(builtin_device_profiles().len(), 5);
}

#[test]
fn core_traits_ce_plus_audit_and_anti_spoofing_enforcement() {
    // Active-support Pixel 8/9/10 passes all 5 CE+ controls strictly
    let modern = DeviceProfile::pixel_modern();
    let adapter = MobileAdapter::new(
        modern,
        MobileTrack::TrackA,
        AvbBootState::YellowCustomAvbRelocked,
    );
    assert_eq!(adapter.os_kind(), OsKind::Linux);
    assert_eq!(canonical_mobile_themes().len(), 2);

    let applied = apply_builtin_theme(&adapter, "light").unwrap();
    assert_eq!(applied.id, OSMUND_WHITE_CLIFFS.id);
    let snap = health_snapshot_redacted(&adapter).unwrap();
    assert_eq!(snap.active_theme_id, OSMUND_WHITE_CLIFFS.id);
    assert!(snap.telemetry_disabled);

    let snapshot = adapter.create_snapshot("pre-avf-upgrade").unwrap();
    assert!(snapshot.id.starts_with("avf-rootfs-"));
    assert_eq!(adapter.list_snapshots().unwrap().len(), 1);

    let report = audit_ce_plus_redacted(&adapter).unwrap();
    assert!(report.is_complete_ce_plus_pass());

    // Pixel 6 Pro in Dec 2026 honestly warns on SecurityUpdates (vendor EOL Oct 2026) without failures
    let raven_adapter = MobileAdapter::new(
        DeviceProfile::pixel_6_pro(),
        MobileTrack::TrackA,
        AvbBootState::YellowCustomAvbRelocked,
    )
    .with_date("2026-12-29");
    let raven_audit = raven_adapter.audit_ce_plus().unwrap();
    assert!(raven_audit.has_warnings());
    assert!(!raven_audit.has_failures());
    assert!(raven_audit.findings.iter().any(|f| {
        f.control == CePlusControl::SecurityUpdates && f.status == ControlStatus::Warn
    }));

    // Play Integrity spoofing module triggers immediate CE+ FAIL
    let bad_policy = PaymentSandboxPolicy {
        spoofing_modules_detected: true,
        ..Default::default()
    };
    let spoofed = MobileAdapter::new(
        DeviceProfile::pixel_modern(),
        MobileTrack::TrackA,
        AvbBootState::YellowCustomAvbRelocked,
    )
    .with_payment_policy(bad_policy);
    let spoof_audit = spoofed.audit_ce_plus().unwrap();
    assert!(spoof_audit.has_failures());
}

#[test]
fn mobile_touch_driver_enforces_lockscreen_touch_yank_and_payment_isolation() {
    let driver = MobileTouchDriver::new("google-raven", SafetyPolicy::default());
    driver.arm(1000);
    driver.click("open-terminal", false).unwrap();
    driver
        .type_text(Some("shell"), "osmund status", true)
        .unwrap();
    assert_eq!(driver.recorded_actions().len(), 2);

    // Banking / payment UI hard-blocks MCP automation and redacts observation
    driver.set_active_app("com.imaginecurve.curve.prd");
    assert!(is_payment_or_banking_surface("com.imaginecurve.curve.prd"));
    assert!(driver.click("confirm-pay", false).is_err());
    let obs = driver.observe(false).unwrap();
    assert_eq!(obs.active_window, "<REDACTED_PAYMENT_SURFACE>");

    // Return to normal app -> resumes safely
    driver.set_active_app("osmund-shell");
    driver.click("home", false).unwrap();

    // Physical finger touch cancels immediately
    driver.on_physical_touch_interrupt();
    assert!(driver.click("home", false).is_err());

    // Stop & rearm recovers cleanly
    driver.stop().unwrap();
    driver.click("home", false).unwrap();
}

#[test]
fn mobile_doctor_detects_and_repairs_nfc_lock_and_ai_ram_leaks() {
    let raven = DeviceProfile::pixel_6_pro();
    let mut state =
        MobileRuntimeState::compliant_for(&raven, AvbBootState::YellowCustomAvbRelocked);
    state.screen_locked = true;
    state.nfc_armed = true;
    state.hud_stale = true;
    state.power.ai_model_loaded = true;
    state.power.ai_idle_secs = 120;
    state.power.ai_idle_ram_mb = 1400;
    state.telemetry_packages.push("telemetry-daemon".into());

    let doctor = MobileDoctor::new(raven.clone(), state);
    let initial = doctor.run();
    assert!(initial.iter().any(|f| f.code == "mobile-nfc-armed-locked"));
    assert!(initial.iter().any(|f| f.code == "mobile-ai-idle-ram"));
    assert!(initial
        .iter()
        .any(|f| f.code == "mobile-telemetry-detected"));
    assert!(initial.iter().any(|f| f.code == "mobile-vendor-eol"));

    let mut engine = DoctorEngine::new();
    let state2 = doctor.snapshot_state();
    engine.add_probe(Box::new(MobileDoctor::new(raven.clone(), state2.clone())));
    engine.add_fixer(Box::new(MobileDoctor::new(raven, state2)));
    let findings = engine.diagnose();
    let outcomes = engine.repair_all(&findings);
    // 4 auto-fixable findings (NFC, AI RAM, telemetry, HUD); vendor-eol is advisory only
    assert_eq!(outcomes.len(), 4);
    assert!(outcomes.iter().all(|o| o.fixed));
}

#[test]
fn power_ltpo_compositor_and_benchmarks_verify_across_all_profiles() {
    for device in builtin_device_profiles() {
        let track = device.default_track;
        let telemetry = PowerTelemetry::compliant_for(&device);
        let power = evaluate_power_budget(&device, &telemetry);
        assert!(
            power.all_pass(),
            "power budget failed for {}",
            device.codename
        );
        assert!(power.estimated_mixed_battery_hours >= 12.0);

        // Static LTPO drop on Pixel 6 Pro (10Hz) vs active touch boost (120Hz)
        let static_hz = select_ltpo_refresh_hz(&device.display, false, false, 0, None);
        let active_hz = select_ltpo_refresh_hz(&device.display, false, true, 0, None);
        assert_eq!(active_hz, device.display.max_refresh_hz);
        if device.display.vrr_ltpo {
            assert_eq!(static_hz, device.display.min_refresh_hz);
        }

        let wm_cfg = render_wm_mobile_config(&device, &OSMUND_ADMIRALTY);
        assert!(wm_cfg.contains(&device.codename));
        assert!(wm_cfg.contains("rgba(c8102eff)"));

        let shell_json = render_shell_state_json(
            &device,
            track,
            default_boot_state_for_track(&device, track),
            UkPaymentRail::GarminPayDirect,
            telemetry.osmund_idle_ram_mb,
            0,
            90,
        );
        assert!(shell_json.contains("\"ai_ram_mb\": 0"));

        let bench = run_mobile_benchmarks(&device, track, 500);
        assert!(bench.all_budgets_pass);
        assert_eq!(bench.cases.len(), 6);
    }
}

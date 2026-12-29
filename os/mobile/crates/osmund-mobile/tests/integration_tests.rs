#![forbid(unsafe_code)]

use std::path::PathBuf;

use osmund_abi_core::{
    AudioBackend, GuestBinaryFormat, InputEvent, RuntimeHostAdapter, SurfaceBackend,
    SurfaceMaterial, TouchPhase,
};
use osmund_core::{
    apply_builtin_theme, audit_ce_plus_redacted, health_snapshot_redacted, CePlusControl,
    ControlStatus, OsAdapter, OsKind, SecurityAuditor, ThemeAppearance, OSMUND_ADMIRALTY,
    OSMUND_WHITE_CLIFFS,
};
use osmund_doctor_core::{DoctorEngine, DoctorProbe};
use osmund_mcp::{ComputerDriver, SafetyPolicy};

use osmund_mobile::app_runtime::{AppEcosystem, MobileNativeAotHost, PerAppSandboxSpec};
use osmund_mobile::bench::{default_boot_state_for_track, run_mobile_benchmarks};
use osmund_mobile::daemon::{read_proc_meminfo, run_daemon_once};
use osmund_mobile::device::{
    builtin_device_profiles, classify_any_phone, resolve_builtin_device,
    ArbitraryPhoneCapabilities, DeviceProfile, MobileTrack, SocFamily, SupportLevel,
};
use osmund_mobile::doctor::{MobileDoctor, MobileRuntimeState};
use osmund_mobile::mcp::{is_payment_or_banking_surface, MobileTouchDriver};
use osmund_mobile::nfcd::{
    build_select_aid_apdu, run_nfcd_selftest, NfcHceRouter, NfcRouteDecision, AID_APPLE_VAS,
    AID_GOOGLE_SMART_TAP, AID_PPSE, SW_CONDITIONS_NOT_SATISFIED, SW_FILE_NOT_FOUND, SW_OK,
};
use osmund_mobile::payments::{
    evaluate_uk_payments, AvbBootState, PaymentSandboxPolicy, PlayIntegrityLevel, UkPaymentRail,
};
use osmund_mobile::power::{evaluate_power_budget, select_ltpo_refresh_hz, PowerTelemetry};
use osmund_mobile::sandbox::{
    assess_android_sandbox, render_sandbox_nftables_rules, render_sandbox_systemd_slice,
    AndroidSandboxBackend, AndroidSandboxPolicy, NfcPassthroughMode,
};
use osmund_mobile::shell_wm::{
    canonical_mobile_glass_spec, render_mobile_theme_shell_json, render_shell_state_json,
    render_wm_mobile_config, MobileLiquidGlassSpec,
};
use osmund_mobile::wallet::{
    evaluate_google_and_apple_wallet, GoogleWalletEmvStatus, WalletPassFormat,
};
use osmund_mobile::{canonical_mobile_themes, MobileAdapter};

fn profiles_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../profiles/devices")
}

#[test]
fn all_toml_device_profiles_parse_and_default_to_native_linux_host() {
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
        assert!(
            parsed.default_track.is_native_linux_host(),
            "{file} must default to a Native Linux host track (NOT base Android)"
        );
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
fn inverted_android_sandbox_inside_native_linux_enforces_zero_trust_and_honest_payments() {
    let fp5 = DeviceProfile::qualcomm_fairphone5();
    let policy = AndroidSandboxPolicy::default();
    assert!(policy.is_zero_trust_compliant());
    assert!(!policy.mount_host_home);
    assert!(!policy.allow_privileged_gms);
    assert!(policy.freeze_on_background);
    assert_eq!(policy.backend.frozen_cpu_pct(), 0);

    let report = assess_android_sandbox(&fp5, MobileTrack::NativeMainline, &policy);
    assert!(report.everyday_android_apps_work);
    assert!(report.uk_bank_web_pwa_works);
    assert!(
        !report.google_wallet_in_sandbox_works,
        "Google Wallet never works inside Waydroid/KVM without spoofing"
    );
    assert!(report.reliable_uk_tap_to_pay_today.contains("Garmin Pay"));

    // Generated systemd slice caps RAM and documents cgroup v2 freezer
    let slice = render_sandbox_systemd_slice(&fp5, &policy);
    assert!(slice.contains("MemoryMax="));
    assert!(slice.contains("systemctl freeze"));

    // Generated nftables netns rules drop host loopback & Tailscale probing from Android sandbox
    let nft = render_sandbox_nftables_rules(&policy);
    assert!(nft.contains("policy drop;"));
    assert!(nft.contains("100.64.0.0/10"));

    // Experimental NCI passthrough stays honestly labeled EXPERIMENTAL
    let exp_policy = AndroidSandboxPolicy {
        nfc_passthrough: NfcPassthroughMode::NciOnUnlockExperimental,
        ..Default::default()
    };
    let exp_report = assess_android_sandbox(&fp5, MobileTrack::NativeMainline, &exp_policy);
    assert!(exp_report
        .curve_hce_in_sandbox_status
        .contains("EXPERIMENTAL"));

    // Mounting host /home inside Android sandbox triggers immediate CE+ FAIL
    let bad_sandbox = AndroidSandboxPolicy {
        mount_host_home: true,
        ..Default::default()
    };
    let adapter = MobileAdapter::new(
        fp5,
        MobileTrack::NativeMainline,
        AvbBootState::LinuxNativeLuks2,
    )
    .with_android_sandbox_policy(bad_sandbox);
    let audit = adapter.audit_ce_plus().unwrap();
    assert!(audit.has_failures());
}

#[test]
fn pixel6pro_raven_native_linux_and_uk_payments_are_technically_honest() {
    let raven = DeviceProfile::pixel_6_pro();
    assert_eq!(raven.codename, "google-raven");
    assert_eq!(raven.default_track, MobileTrack::NativeMainline);
    assert!(raven.default_track.is_native_linux_host());
    assert!(
        !raven.track_b_mainline_hw.is_daily_driver_viable(),
        "mainline GS101 is honestly dev bring-up today"
    );
    assert_eq!(
        raven.track_b_mainline_hw.modem_5g_volte,
        SupportLevel::Broken
    );
    assert_eq!(raven.track_b_mainline_hw.gpu, SupportLevel::Broken);
    assert!(raven.is_vendor_eol("2026-12-29"));

    // Native Linux host: decoupled Garmin Pay / Fidesmo work 100%; Google Wallet & Linux neard do NOT.
    let eval_linux = evaluate_uk_payments(
        &raven,
        MobileTrack::NativeMainline,
        AvbBootState::LinuxNativeLuks2,
    );
    assert_eq!(eval_linux.play_integrity, PlayIntegrityLevel::None);
    assert_eq!(
        eval_linux.primary_recommendation,
        UkPaymentRail::GarminPayDirect
    );
    assert!(eval_linux
        .assessments
        .iter()
        .any(|a| a.rail == UkPaymentRail::GarminPayDirect && a.works));
    assert!(eval_linux
        .assessments
        .iter()
        .any(|a| a.rail == UkPaymentRail::FidesmoPayCurve && a.works));
    assert!(eval_linux
        .assessments
        .iter()
        .any(|a| a.rail == UkPaymentRail::GoogleWalletStock && !a.works));
    assert!(eval_linux
        .assessments
        .iter()
        .any(|a| a.rail == UkPaymentRail::SandboxCurveHceExperimental && !a.works));
    assert!(eval_linux
        .assessments
        .iter()
        .any(|a| a.rail == UkPaymentRail::LinuxNeardLibnfcHce && !a.works));

    // Transitional AVB mode still accurately models host Curve Pay HCE if opted into
    let eval_trans = evaluate_uk_payments(
        &raven,
        MobileTrack::TransitionalAvb,
        AvbBootState::YellowCustomAvbRelocked,
    );
    assert_eq!(
        eval_trans.primary_recommendation,
        UkPaymentRail::CurvePayHostHce
    );
}

#[test]
fn universal_phone_classifier_prefers_native_linux_across_any_phone() {
    // 1. Mainline-ready phone -> Native Mainline Linux FIRST (even if custom AVB also exists!)
    let fairphone = classify_any_phone(&ArbitraryPhoneCapabilities {
        soc_family: SocFamily::Qualcomm,
        bootloader_unlockable: true,
        supports_custom_avb_relock: true,
        supports_pkvm_avf: false,
        mainline_daily_driver_ready: true,
        halium_port_available: true,
        requires_google_wallet: false,
    });
    assert_eq!(fairphone.recommended_track, MobileTrack::NativeMainline);

    // 2. Unlockable phone with Halium bridge (mainline WIP) -> Native Halium Linux host
    let halium_phone = classify_any_phone(&ArbitraryPhoneCapabilities {
        soc_family: SocFamily::Tensor,
        bootloader_unlockable: true,
        supports_custom_avb_relock: true,
        supports_pkvm_avf: true,
        mainline_daily_driver_ready: false,
        halium_port_available: true,
        requires_google_wallet: false,
    });
    assert_eq!(halium_phone.recommended_track, MobileTrack::NativeHalium);

    // 3. Physically locked bootloader OEM phone -> Companion Locked fallback
    let locked_oem = classify_any_phone(&ArbitraryPhoneCapabilities {
        soc_family: SocFamily::Exynos,
        bootloader_unlockable: false,
        supports_custom_avb_relock: false,
        supports_pkvm_avf: true,
        mainline_daily_driver_ready: false,
        halium_port_available: false,
        requires_google_wallet: false,
    });
    assert_eq!(locked_oem.recommended_track, MobileTrack::CompanionLocked);

    assert_eq!(
        resolve_builtin_device("raven").unwrap().codename,
        "google-raven"
    );
    assert_eq!(
        resolve_builtin_device("fairphone5").unwrap().codename,
        "qualcomm-fairphone5"
    );
    assert_eq!(builtin_device_profiles().len(), 5);
}

#[test]
fn core_traits_ce_plus_audit_and_anti_spoofing_enforcement() {
    // Active mainline Qualcomm phone passes all 5 CE+ controls cleanly on Native Linux
    let fp5 = DeviceProfile::qualcomm_fairphone5();
    let adapter = MobileAdapter::new(
        fp5,
        MobileTrack::NativeMainline,
        AvbBootState::LinuxNativeLuks2,
    );
    assert_eq!(adapter.os_kind(), OsKind::Linux);
    assert_eq!(canonical_mobile_themes().len(), 2);

    let applied = apply_builtin_theme(&adapter, "light").unwrap();
    assert_eq!(applied.id, OSMUND_WHITE_CLIFFS.id);
    let snap = health_snapshot_redacted(&adapter).unwrap();
    assert_eq!(snap.active_theme_id, OSMUND_WHITE_CLIFFS.id);
    assert!(snap.telemetry_disabled);

    let snapshot = adapter.create_snapshot("pre-kernel-upgrade").unwrap();
    assert!(snapshot.id.starts_with("btrfs-native-mainline-"));
    assert_eq!(adapter.list_snapshots().unwrap().len(), 1);

    let report = audit_ce_plus_redacted(&adapter).unwrap();
    assert!(report.is_complete_ce_plus_pass());

    // Pixel 6 Pro in Dec 2026 honestly warns on SecurityUpdates (vendor EOL Oct 2026) without failures
    let raven_adapter = MobileAdapter::new(
        DeviceProfile::pixel_6_pro(),
        MobileTrack::NativeMainline,
        AvbBootState::LinuxNativeLuks2,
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
        DeviceProfile::qualcomm_fairphone5(),
        MobileTrack::NativeMainline,
        AvbBootState::LinuxNativeLuks2,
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

    driver.set_active_app("com.imaginecurve.curve.prd");
    assert!(is_payment_or_banking_surface("com.imaginecurve.curve.prd"));
    assert!(driver.click("confirm-pay", false).is_err());
    let obs = driver.observe(false).unwrap();
    assert_eq!(obs.active_window, "<REDACTED_PAYMENT_SURFACE>");

    driver.set_active_app("osmund-shell");
    driver.click("home", false).unwrap();

    driver.on_physical_touch_interrupt();
    assert!(driver.click("home", false).is_err());

    driver.stop().unwrap();
    driver.click("home", false).unwrap();
}

#[test]
fn mobile_doctor_detects_and_repairs_nfc_lock_and_ai_ram_leaks() {
    let raven = DeviceProfile::pixel_6_pro();
    let mut state = MobileRuntimeState::compliant_for(&raven, AvbBootState::LinuxNativeLuks2);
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
            AndroidSandboxBackend::WaydroidLxc,
            telemetry.osmund_idle_ram_mb,
            0,
            90,
        );
        assert!(shell_json.contains("\"host_os\": \"native-linux\""));
        assert!(shell_json.contains("\"cpu_emulation\": false"));
        assert!(shell_json.contains("\"ai_ram_mb\": 0"));

        let bench = run_mobile_benchmarks(&device, track, 500);
        assert!(bench.all_budgets_pass);
        assert_eq!(bench.cases.len(), 9);
    }
}

#[test]
fn zero_emulation_apple_and_android_aot_sandboxes_wire_abi_core_cleanly() {
    let raven = DeviceProfile::pixel_6_pro();
    let host = MobileNativeAotHost::new();

    assert_eq!(MobileNativeAotHost::HOST_OS, OsKind::Linux);
    assert!(MobileNativeAotHost::supports_format(
        GuestBinaryFormat::MachO
    ));
    assert!(MobileNativeAotHost::supports_format(
        GuestBinaryFormat::Elf64
    ));
    assert!(!MobileNativeAotHost::supports_format(
        GuestBinaryFormat::Pe32Plus
    ));
    assert!(MobileNativeAotHost::verify_wx_policy());
    assert_eq!(
        host.surface().backend_name(),
        "osmund-mobile-wayland-vulkan13"
    );
    assert_eq!(host.audio().sample_rate_hz(), 48_000);
    assert!(host.audio().default_stream_spec().is_valid());

    let h = host
        .open_app_surface("uk.osmund.apple.demo", &raven)
        .unwrap();
    assert_eq!(host.surface().active_surfaces(), 1);
    host.surface().destroy_surface(h).unwrap();
    assert_eq!(host.surface().active_surfaces(), 0);

    // Core PR #35 abi-core shared WindowSurfaceOptions (LiquidGlass), TouchEvent & AppSandboxPolicy
    let surf_opts = host.surface_options_for(&raven, true, true);
    assert!(surf_opts.is_valid());
    assert_eq!(
        surf_opts.material,
        SurfaceMaterial::LiquidGlass {
            radius_px: 22,
            dark: true
        }
    );
    let touch = MobileNativeAotHost::touch_event(0, TouchPhase::Began, 240_000, 960_000, 512);
    assert!(matches!(touch, InputEvent::Touch(_)));

    for eco in AppEcosystem::ALL {
        assert!(
            !eco.uses_cpu_emulation(),
            "{} must use ZERO CPU emulation",
            eco.as_str()
        );
        let sb = PerAppSandboxSpec::hardened_default(eco, "uk.osmund.test");
        assert!(sb.is_zero_trust_compliant());
        assert!(sb.to_abi_sandbox_policy().is_ce_plus_compliant());
        let script = sb.render_bwrap_launch_profile(&raven);
        assert!(script.contains("bwrap"));
        assert!(script.contains("--unshare-all"));
        assert!(script.contains("--seccomp"));
    }

    // Core PR #35 osmund_core::glass halo-safety & shell.json parity
    let dark_glass = canonical_mobile_glass_spec(ThemeAppearance::Dark, false).unwrap();
    assert!(dark_glass.is_halo_safe());
    let shell_json = render_mobile_theme_shell_json(ThemeAppearance::Dark, false);
    assert!(shell_json.contains("\"glass\""));
    assert!(shell_json.contains("#040b1c"));
}

#[test]
fn unified_wallet_passes_google_wallet_honesty_and_liquid_glass_power_saver() {
    let raven = DeviceProfile::pixel_6_pro();

    // All pass formats (.pkpass, Google Wallet passes, UK Rail Aztec) work 100% natively on Linux
    for fmt in WalletPassFormat::ALL {
        assert!(fmt.works_natively_on_linux());
    }

    // Native Linux: passes work natively; Google Wallet EMV honestly requires OEM certification
    let w_linux = evaluate_google_and_apple_wallet(
        &raven,
        MobileTrack::NativeMainline,
        AvbBootState::LinuxNativeLuks2,
    );
    assert!(w_linux.apple_pkpass_native);
    assert!(w_linux.google_wallet_passes_native);
    assert!(!w_linux.google_wallet_emv_works_today);
    assert_eq!(
        w_linux.google_wallet_emv_status,
        GoogleWalletEmvStatus::BlockedRequiresOemCertification
    );
    assert!(w_linux.spoofing_strictly_forbidden);

    // Factory-locked Companion: Google Wallet EMV works natively without spoofing
    let w_locked = evaluate_google_and_apple_wallet(
        &raven,
        MobileTrack::CompanionLocked,
        AvbBootState::GreenFactoryLocked,
    );
    assert!(w_locked.google_wallet_emv_works_today);
    assert_eq!(
        w_locked.google_wallet_emv_status,
        GoogleWalletEmvStatus::NativeStrongIntegrityActive
    );

    // Liquid Glass matches desktop PR #25 radius 22 and cleanly drops to solid in Power Saver
    let active_glass = MobileLiquidGlassSpec::canonical_mobile(false);
    let saver_glass = MobileLiquidGlassSpec::canonical_mobile(true);
    assert!(active_glass.enabled && active_glass.radius_px == 22 && active_glass.blur_passes == 2);
    assert!(!saver_glass.enabled && saver_glass.blur_passes == 0);
}

#[test]
fn nfcd_isodep_apdu_router_and_mobiled_daemon_enforce_hardware_invariants() {
    let selftest = run_nfcd_selftest().expect("nfcd selftest must pass");
    assert!(selftest.contains("NFCD_SELFTEST_OK"));

    let mut router = NfcHceRouter {
        hardware_ese_present: true,
        ..Default::default()
    };
    let ppse = build_select_aid_apdu(AID_PPSE);
    // Locked screen still rejects even with hardware eSE present
    let (dec_locked, resp_locked) = router.handle_apdu(&ppse, 500);
    assert_eq!(dec_locked, NfcRouteDecision::BlockedLockedOrDisarmed);
    assert_eq!(resp_locked.sw, SW_CONDITIONS_NOT_SATISFIED);

    // Unlocked + armed delegates EMV PPSE to certified eSE and passes natively
    router.set_screen_locked(false);
    router.arm(500).unwrap();
    let (dec_ese, resp_ese) = router.handle_apdu(&ppse, 505);
    assert_eq!(dec_ese, NfcRouteDecision::HardwareEseEmv);
    assert_eq!(resp_ese.sw, SW_OK);

    let (dec_gt, _) = router.handle_apdu(&build_select_aid_apdu(AID_GOOGLE_SMART_TAP), 506);
    let (dec_av, _) = router.handle_apdu(&build_select_aid_apdu(AID_APPLE_VAS), 506);
    assert_eq!(dec_gt, NfcRouteDecision::NativeWalletPass);
    assert_eq!(dec_av, NfcRouteDecision::NativeWalletPass);

    // Unknown AID cleanly returns 6A82
    let (dec_unk, resp_unk) = router.handle_apdu(&build_select_aid_apdu(b"UNKNOWN"), 507);
    assert_eq!(dec_unk, NfcRouteDecision::UnknownAid);
    assert_eq!(resp_unk.sw, SW_FILE_NOT_FOUND);

    // Live daemon atomic state write + /proc/meminfo probe
    let tmp_state = std::env::temp_dir().join(format!(
        "osmund-mobile-daemon-test-{}.json",
        std::process::id()
    ));
    let raven = DeviceProfile::pixel_6_pro();
    let live = run_daemon_once(&raven, MobileTrack::NativeMainline, &tmp_state).unwrap();
    assert!(live.mem_total_mb > 0);
    let raw = std::fs::read_to_string(&tmp_state).unwrap();
    assert!(raw.contains("\"host_os\": \"native-linux\""));
    assert!(raw.contains("\"ai_ram_mb\": 0"));
    let _ = std::fs::remove_file(&tmp_state);

    // Validate /proc/meminfo parser on Linux
    if std::path::Path::new("/proc/meminfo").is_file() {
        let (tot, _used) = read_proc_meminfo("/proc/meminfo").unwrap();
        assert!(tot > 0);
    }
}

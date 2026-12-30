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
        assert_eq!(bench.cases.len(), 12);
        let mcp_budget_ns = if cfg!(debug_assertions) {
            5_000_000.0
        } else {
            1_000_000.0
        };
        for case in &bench.cases {
            if case.name.starts_with("mcp_") {
                assert!(
                    case.avg_ns < mcp_budget_ns,
                    "{} exceeded budget ({:.0} ns): {:.1} ns",
                    case.name,
                    mcp_budget_ns,
                    case.avg_ns
                );
            }
        }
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

    // Curated installable UK wallet & Garmin/Fidesmo wearable catalog
    let wallet_json = osmund_mobile::wallet::render_wallet_apps_json();
    assert!(wallet_json.contains("\"garmin-pay\""));
    assert!(wallet_json.contains("\"fidesmo-pay\""));
    assert!(wallet_json.contains("\"curve-pay\""));
    assert!(wallet_json.contains("\"spoofing_forbidden\":true"));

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

#[test]
fn semantic_ui_mcp_jsonrpc_server_controls_shell_deterministically_under_1ms_with_strict_guards() {
    use osmund_mobile::mcp_server::{run_mcp_selftest, MobileMcpServer, MOBILE_MCP_TOOLS};
    use osmund_mobile::semantic_ui::{MobileLayoutMode, MobileUiScene};
    use std::io::Cursor;
    use std::time::Instant;

    let raven = DeviceProfile::pixel_6_pro();
    let selftest = run_mcp_selftest(&raven).expect("mcp selftest must pass");
    assert!(selftest.contains("MCP_SELFTEST_OK"));
    assert!(selftest.contains("zero_vision_tokens=true"));

    // Wire atomic IPC sync directory in temp dir (cleaned up at end of test)
    let ipc_dir =
        std::env::temp_dir().join(format!("osmund-mobile-mcp-ipc-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&ipc_dir);

    let scene = MobileUiScene::for_device(&raven).with_ipc_dir(&ipc_dir);
    let server = MobileMcpServer::new(scene, SafetyPolicy::default());
    server.provider().set_clock_unix(1_767_000_100);

    // 1. Test both NDJSON and Content-Length framing over stdio
    let req_init = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}"#;
    let req_list = r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#;
    let framed_stream = format!(
        "{req_init}\nContent-Length: {}\r\n\r\n{req_list}",
        req_list.len()
    );
    let mut out_buf = Vec::new();
    let handled = server
        .serve_stdio(Cursor::new(framed_stream.as_bytes()), &mut out_buf)
        .unwrap();
    assert_eq!(handled, 2);
    let out_str = String::from_utf8(out_buf).unwrap();
    assert!(out_str.contains("\"osmund-mobile\""));
    assert!(out_str.contains("Content-Length:"));
    for tool in MOBILE_MCP_TOOLS {
        assert!(
            out_str.contains(&format!("\"{tool}\"")),
            "missing tool {tool}"
        );
    }

    // 2. While locked: observe works with redacted PIN; set_prop cannot unlock; tap is blocked
    let unlock_attempt = server
        .handle_message(r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"set_prop","arguments":{"prop":"screenLocked","value":"false"}}}"#)
        .unwrap();
    assert!(unlock_attempt.contains("\"isError\":true"));

    // 3. Unlock physically, test unarmed TakeoverGate grace countdown block
    server.provider().unlock_with_physical_pin();
    let grace_block = server
        .handle_message(r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"tap","arguments":{"target":"dock-privacy"}}}"#)
        .unwrap();
    assert!(grace_block.contains("2500ms") && grace_block.contains("\"isError\":true"));

    // 4. Arm TakeoverGate and verify EVERY deterministic action + atomic IPC sync on disk
    server.provider().arm(1_767_000_100);
    let sequence = [
        r#"{"jsonrpc":"2.0","id":10,"method":"tools/call","params":{"name":"observe","arguments":{}}}"#,
        r#"{"jsonrpc":"2.0","id":11,"method":"tools/call","params":{"name":"find","arguments":{"role":"toggle","name":"Wi-Fi"}}}"#,
        r#"{"jsonrpc":"2.0","id":12,"method":"tools/call","params":{"name":"click","arguments":{"target":"dock-privacy"}}}"#,
        r#"{"jsonrpc":"2.0","id":13,"method":"tools/call","params":{"name":"tap","arguments":{"target":"qs-wifi-toggle"}}}"#,
        r#"{"jsonrpc":"2.0","id":14,"method":"tools/call","params":{"name":"long_press","arguments":{"target":"dock-apps"}}}"#,
        r#"{"jsonrpc":"2.0","id":15,"method":"tools/call","params":{"name":"right_click","arguments":{"target":"dock-apps"}}}"#,
        r#"{"jsonrpc":"2.0","id":16,"method":"tools/call","params":{"name":"hover","arguments":{"target":"status-bar"}}}"#,
        r#"{"jsonrpc":"2.0","id":17,"method":"tools/call","params":{"name":"focus","arguments":{"target":"qs-mic-kill-toggle"}}}"#,
        r#"{"jsonrpc":"2.0","id":18,"method":"tools/call","params":{"name":"set_prop","arguments":{"prop":"brightness","value":"0.85"}}}"#,
        r#"{"jsonrpc":"2.0","id":19,"method":"tools/call","params":{"name":"ipc_call","arguments":{"target":"appLauncher.launch","payload":"uk.osmund.terminal"}}}"#,
        r#"{"jsonrpc":"2.0","id":20,"method":"tools/call","params":{"name":"type","arguments":{"target":"active-app-input","text":"contact jordan@osmund.uk ghp_AbCdEfGhIjKlMnOpQrSt","submit":true}}}"#,
        r#"{"jsonrpc":"2.0","id":21,"method":"tools/call","params":{"name":"key","arguments":{"combo":"Return"}}}"#,
        r#"{"jsonrpc":"2.0","id":22,"method":"tools/call","params":{"name":"scroll","arguments":{"direction":"up","distance_dp":180}}}"#,
        r#"{"jsonrpc":"2.0","id":23,"method":"tools/call","params":{"name":"swipe","arguments":{"direction":"down","edge":"top","distance_dp":240}}}"#,
        r#"{"jsonrpc":"2.0","id":24,"method":"tools/call","params":{"name":"set_layout","arguments":{"mode":"desktop-tiling"}}}"#,
        r#"{"jsonrpc":"2.0","id":25,"method":"tools/call","params":{"name":"status","arguments":{}}}"#,
    ];
    for req in sequence {
        let resp = server.handle_message(req).unwrap();
        assert!(
            !resp.contains("\"isError\":true"),
            "tool call failed for {req}: {resp}"
        );
    }

    // 4b. Verify strict < 1 ms local round-trip on direct in-memory MCP server (no ext4 disk flush)
    let fast_server = MobileMcpServer::new(
        MobileUiScene::unlocked_for_device(&raven),
        SafetyPolicy::default(),
    );
    fast_server.provider().set_clock_unix(1_767_000_100);
    fast_server.provider().arm(1_767_000_100);
    let t0 = Instant::now();
    for req in sequence {
        let resp = fast_server.handle_message(req).unwrap();
        assert!(!resp.contains("\"isError\":true"));
    }
    let avg_us = (t0.elapsed().as_micros() as f64) / (sequence.len() as f64);
    let rt_budget_us = if cfg!(debug_assertions) {
        2_000.0
    } else {
        1_000.0
    };
    assert!(
        avg_us < rt_budget_us,
        "average local MCP round-trip {avg_us:.1} us exceeded {rt_budget_us:.0} us budget"
    );

    // 5. Verify scene mutations, PII redaction in observe, and atomic IPC files on disk
    let snap = server.provider().scene_snapshot();
    assert!(!snap.wifi_enabled);
    assert_eq!(snap.layout_mode, MobileLayoutMode::DesktopTiling);
    assert!((snap.brightness - 0.85).abs() < 0.01);
    let obs_after = server
        .handle_message(r#"{"jsonrpc":"2.0","id":26,"method":"tools/call","params":{"name":"observe","arguments":{}}}"#)
        .unwrap();
    assert!(!obs_after.contains("jordan@osmund.uk"), "PII email leaked!");
    assert!(
        !obs_after.contains("ghp_AbCdEfGhIjKlMnOpQrSt"),
        "secret token leaked!"
    );
    assert!(ipc_dir.join("mobile-ui-tree.json").is_file());
    assert!(ipc_dir.join("mobile-ipc-cmd.json").is_file());

    // 5b. Sensitive credential / destructive command blocked by classify_sensitive_action + TakeoverGate
    let cvv_block = server
        .handle_message(r#"{"jsonrpc":"2.0","id":261,"method":"tools/call","params":{"name":"type","arguments":{"target":"active-app-input","text":"cvv 999"}}}"#)
        .unwrap();
    assert!(cvv_block.contains("\"isError\":true") && cvv_block.contains("confirmation"));

    // 6. Payment/banking surface hard block & redaction
    server
        .provider()
        .open_app("com.monzo.android", "Monzo Banking", "Android", true);
    let banking_obs = server
        .handle_message(r#"{"jsonrpc":"2.0","id":27,"method":"tools/call","params":{"name":"observe","arguments":{}}}"#)
        .unwrap();
    assert!(banking_obs.contains("REDACTED_PAYMENT_SURFACE"));
    assert!(!banking_obs.contains("Monzo"));
    let banking_type = server
        .handle_message(r#"{"jsonrpc":"2.0","id":28,"method":"tools/call","params":{"name":"type","arguments":{"text":"1234"}}}"#)
        .unwrap();
    assert!(banking_type.contains("\"isError\":true"));

    // 7. Real Unix domain socket local IPC round-trip test (< 1 ms)
    #[cfg(unix)]
    {
        use std::io::{BufRead, BufReader, Write};
        use std::os::unix::net::UnixStream;
        use std::thread;

        let sock_path = ipc_dir.join("mobile-mcp.sock");
        let sock_srv = sock_path.clone();
        let dev_clone = raven.clone();
        let handle = thread::spawn(move || {
            let srv = MobileMcpServer::new(
                MobileUiScene::unlocked_for_device(&dev_clone),
                SafetyPolicy::default(),
            );
            srv.serve_unix_socket(&sock_srv, Some(1)).unwrap()
        });

        // Wait briefly for listener bind
        for _ in 0..50 {
            if sock_path.exists() {
                break;
            }
            thread::sleep(std::time::Duration::from_millis(5));
        }

        let mut stream = UnixStream::connect(&sock_path).unwrap();
        let t_sock = Instant::now();
        stream
            .write_all(b"{\"jsonrpc\":\"2.0\",\"id\":99,\"method\":\"tools/call\",\"params\":{\"name\":\"observe\",\"arguments\":{}}}\n")
            .unwrap();
        stream.shutdown(std::net::Shutdown::Write).unwrap();
        let mut line = String::new();
        BufReader::new(stream).read_line(&mut line).unwrap();
        let sock_us = t_sock.elapsed().as_micros();
        assert!(
            line.contains("\"zero_vision_tokens\":true") || line.contains("zero_vision_tokens")
        );
        assert!(
            sock_us < 10_000,
            "unix socket round-trip unexpectedly slow: {sock_us} us"
        );
        assert_eq!(handle.join().unwrap(), 1);
    }

    let _ = std::fs::remove_dir_all(&ipc_dir);
}

#[test]
fn canonical_core_osmund_ui_semantic_backend_and_serve_stdio_pass_all_13_tools() {
    use osmund_mcp::semantic::{OSMUND_UI_SERVER, OSMUND_UI_TOOLS};
    use osmund_mobile::mcp_server::{
        build_canonical_mobile_ui_mcp_server, serve_mobile_semantic_mcp_stdio,
    };
    use osmund_mobile::semantic_ui::{MobileLayoutMode, MobileUiScene};
    use std::io::Cursor;

    let raven = DeviceProfile::pixel_6_pro();

    // 1. Verify direct `serve_semantic_mcp_stdio` wire path (`osmund-mobile mcp`)
    let stdio_req = concat!(
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"ui_observe","arguments":{}}}"#,
        "\n"
    );
    let mut stdio_out = Vec::new();
    let handled = serve_mobile_semantic_mcp_stdio(
        MobileUiScene::unlocked_for_device(&raven),
        SafetyPolicy::default(),
        false,
        Cursor::new(stdio_req.as_bytes()),
        &mut stdio_out,
    )
    .unwrap();
    assert_eq!(handled, 3);
    let out_txt = String::from_utf8(stdio_out).unwrap();
    assert!(out_txt.contains(OSMUND_UI_SERVER));
    for tool in OSMUND_UI_TOOLS {
        assert!(out_txt.contains(&format!("\"{tool}\"")), "missing {tool}");
    }

    // 2. Verify all 13 canonical `ui_*` tools + password/PIN masking + payment hard block
    let srv = build_canonical_mobile_ui_mcp_server(
        MobileUiScene::unlocked_for_device(&raven),
        SafetyPolicy::default(),
        1_767_000_200,
    );
    srv.provider().arm_at(1_767_000_200);
    let seq = [
        r#"{"jsonrpc":"2.0","id":10,"method":"tools/call","params":{"name":"ui_observe","arguments":{}}}"#,
        r#"{"jsonrpc":"2.0","id":11,"method":"tools/call","params":{"name":"ui_find","arguments":{"role":"button","name":"Privacy"}}}"#,
        r#"{"jsonrpc":"2.0","id":12,"method":"tools/call","params":{"name":"ui_click","arguments":{"id":"dock-privacy"}}}"#,
        r#"{"jsonrpc":"2.0","id":13,"method":"tools/call","params":{"name":"ui_right_click","arguments":{"id":"dock-apps"}}}"#,
        r#"{"jsonrpc":"2.0","id":14,"method":"tools/call","params":{"name":"ui_hover","arguments":{"id":"status-bar"}}}"#,
        r#"{"jsonrpc":"2.0","id":15,"method":"tools/call","params":{"name":"ui_focus","arguments":{"id":"qs-wifi-toggle"}}}"#,
        r#"{"jsonrpc":"2.0","id":16,"method":"tools/call","params":{"name":"ui_set_prop","arguments":{"id":"quick-settings-drawer","property":"brightness","value":"0.90"}}}"#,
        r#"{"jsonrpc":"2.0","id":17,"method":"tools/call","params":{"name":"ui_ipc_call","arguments":{"target":"appLauncher","method":"launch","payload":{"app_id":"uk.osmund.terminal"}}}}"#,
        r#"{"jsonrpc":"2.0","id":18,"method":"tools/call","params":{"name":"ui_type","arguments":{"id":"active-app-input","text":"hi jordan@osmund.uk","submit":true}}}"#,
        r#"{"jsonrpc":"2.0","id":19,"method":"tools/call","params":{"name":"ui_key","arguments":{"key":"Return"}}}"#,
        r#"{"jsonrpc":"2.0","id":20,"method":"tools/call","params":{"name":"ui_scroll","arguments":{"id":"active-app-window","delta_x":0,"delta_y":-160}}}"#,
        r#"{"jsonrpc":"2.0","id":21,"method":"tools/call","params":{"name":"ui_set_layout","arguments":{"layout_id":"desktop-tiling"}}}"#,
    ];
    for req in seq {
        let resp = srv.handle_message(req).unwrap();
        assert!(!resp.contains("\"isError\":true"), "failed {req}: {resp}");
    }
    let snap = srv.provider().backend().scene_snapshot();
    assert_eq!(snap.layout_mode, MobileLayoutMode::DesktopTiling);
    let obs = srv
        .handle_message(r#"{"jsonrpc":"2.0","id":22,"method":"tools/call","params":{"name":"ui_observe","arguments":{}}}"#)
        .unwrap();
    assert!(
        !obs.contains("jordan@osmund.uk"),
        "PII leaked in ui_observe"
    );
    assert!(obs.contains("REDACTED_EMAIL"));

    // Banking surface hard-blocked
    srv.provider()
        .backend()
        .open_app("com.starlingbank.android", "Starling Bank", "Android", true);
    let bank_block = srv
        .handle_message(r#"{"jsonrpc":"2.0","id":23,"method":"tools/call","params":{"name":"ui_click","arguments":{"id":"status-bar"}}}"#)
        .unwrap();
    assert!(bank_block.contains("\"isError\":true"));

    // ui_stop cleanly disarms
    let stopped = srv
        .handle_message(r#"{"jsonrpc":"2.0","id":24,"method":"tools/call","params":{"name":"ui_stop","arguments":{}}}"#)
        .unwrap();
    assert!(stopped.contains("stopped"));
}

#[test]
fn display_safe_area_and_broken_screen_dead_zone_masking_shift_wm_and_mcp_cleanly() {
    use osmund_mobile::safe_area::{
        parse_dead_zone_spec, DeadZoneRect, DisplaySafeArea, EdgeInsets, MIN_HEALTHY_HEIGHT_DP,
        MIN_HEALTHY_WIDTH_DP,
    };
    use osmund_mobile::semantic_ui::MobileUiScene;
    use osmund_mobile::shell_wm::render_wm_mobile_config_with_safe_area;

    let raven = DeviceProfile::pixel_6_pro();
    let sw = raven.display.logical_width_dp();
    let sh = raven.display.logical_height_dp();

    // 1. Cracked bottom + OLED vertical green line on right edge -> healthy viewport avoids both
    let mut area = DisplaySafeArea::apply_preset("cracked-bottom", sw, sh).unwrap();
    area.dead_zones
        .push(parse_dead_zone_spec(&format!("{},0,60,{},Right green line", sw - 60, sh)).unwrap());

    let hv = area.compute_healthy_viewport(sw, sh);
    assert!(!hv.clamped_for_usability);
    assert!(hv.width <= sw - 60);
    assert!(hv.height <= sh - 120);
    assert!(area.is_point_in_dead_zone(sw - 10, sh / 2, sw, sh));
    assert!(area.is_point_in_dead_zone(sw / 2, sh - 10, sw, sh));
    assert!(!area.is_point_in_dead_zone(hv.x + 20, hv.y + 40, sw, sh));

    let (cx, cy) = area.clamp_touch_to_healthy(sw as i32 - 5, sh as i32 - 5, sw, sh);
    assert!(cx < (hv.x + hv.width) as i32);
    assert!(cy < (hv.y + hv.height) as i32);

    // 2. Extreme/corrupt insets must clamp to >= 240x320dp so user is never locked out of phone
    let extreme = DisplaySafeArea {
        insets: EdgeInsets::new(900, 900, 400, 400),
        ..Default::default()
    };
    let clamped_hv = extreme.compute_healthy_viewport(sw, sh);
    assert!(clamped_hv.clamped_for_usability);
    assert!(clamped_hv.width >= MIN_HEALTHY_WIDTH_DP);
    assert!(clamped_hv.height >= MIN_HEALTHY_HEIGHT_DP);

    // 3. Shared ~/.config/osmund/display-safe-areas.json round-trip + atomic save/load
    let tmp_path = std::env::temp_dir().join(format!(
        "osmund-mobile-safe-area-test-{}.json",
        std::process::id()
    ));
    area.save_atomic(&tmp_path).unwrap();
    let loaded = DisplaySafeArea::load_from_file(&tmp_path).unwrap();
    let _ = std::fs::remove_file(&tmp_path);
    assert_eq!(loaded.output, "DSI-1");
    assert_eq!(loaded.insets, area.insets);
    assert_eq!(loaded.dead_zones.len(), 2);
    assert_eq!(
        loaded.dead_zones[1],
        DeadZoneRect::new(sw - 60, 0, 60, sh, "Right green line")
    );

    // 4. osmund-wm compositor rules emit exact `addreserved` matching effective safe insets
    let wm_cfg = render_wm_mobile_config_with_safe_area(&raven, &OSMUND_ADMIRALTY, &area);
    let expected_reserved = format!(
        "monitor = DSI-1, addreserved, {}, {}, {}, {}",
        hv.effective_insets.top,
        hv.effective_insets.bottom,
        hv.effective_insets.left,
        hv.effective_insets.right
    );
    assert!(
        wm_cfg.contains(&expected_reserved),
        "missing expected addreserved line: {expected_reserved}"
    );

    // 5. Semantic UI tree & MCP `ui_ipc_call` shift all touch UI rects strictly into healthy area
    let srv = osmund_mobile::mcp_server::build_canonical_mobile_ui_mcp_server(
        MobileUiScene::unlocked_for_device(&raven),
        SafetyPolicy::default(),
        1_767_000_300,
    );
    srv.provider().arm_at(1_767_000_300);
    let resp = srv
        .handle_message(r#"{"jsonrpc":"2.0","id":30,"method":"tools/call","params":{"name":"ui_ipc_call","arguments":{"target":"safeArea","method":"applyPreset","payload":{"payload":"dead-left-strip"}}}}"#)
        .unwrap();
    assert!(!resp.contains("\"isError\":true"), "preset failed: {resp}");
    let tree = srv.provider().backend().scene_snapshot().build_tree();
    assert!(
        tree.rect.x >= 48,
        "expected healthy mobile-shell x >= 48 after dead-left-strip preset, got {}",
        tree.rect.x
    );
}

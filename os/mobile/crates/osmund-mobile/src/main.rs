#![forbid(unsafe_code)]
//! `osmund-mobile` CLI — Native-Linux-first mobile OS controller for ANY smartphone
//! featuring zero-emulation Apple iOS & Android ARM64 AOT sandboxes (`osmund-abi-core`),
//! Apple `.pkpass` & Google Wallet support, and Apple-grade Liquid Glass UI configs.

use std::env;
use std::io::{self, BufReader};
use std::process::ExitCode;
use std::str::FromStr;
use std::thread;
use std::time::Duration;

use osmund_abi_core::{AudioBackend, GuestBinaryFormat, RuntimeHostAdapter, SurfaceBackend};
use osmund_core::{
    resolve_theme, AppPermission, AppPermissionEnforcer, LocationPrivacyMode, OsAdapter,
    SecurityAuditor, SystemPrivacyEnforcer, ThemeTarget,
};
use osmund_doctor_core::{DoctorEngine, DoctorProbe};
use osmund_mcp::SafetyPolicy;
use osmund_mobile::app_runtime::{AppEcosystem, MobileNativeAotHost, PerAppSandboxSpec};
use osmund_mobile::bench::{default_boot_state_for_track, run_mobile_benchmarks};
use osmund_mobile::daemon::run_daemon_once;
use osmund_mobile::device::{
    builtin_device_profiles, classify_any_phone, resolve_builtin_device,
    ArbitraryPhoneCapabilities, DeviceProfile, MobileTrack, SocFamily,
};
use osmund_mobile::doctor::{MobileDoctor, MobileRuntimeState};
use osmund_mobile::mcp_server::{
    run_mcp_selftest, serve_mobile_semantic_mcp_stdio, serve_mobile_semantic_mcp_unix_socket,
};
use osmund_mobile::nfcd::run_nfcd_selftest;
use osmund_mobile::ota::{render_ota_status_json, OtaStateSnapshot};
use osmund_mobile::payments::{evaluate_uk_payments, UK_BANK_COMPATIBILITY};
use osmund_mobile::privacy::MobilePrivacyEnforcer;
use osmund_mobile::safe_area::{parse_dead_zone_spec, DisplaySafeArea, EdgeInsets};
use osmund_mobile::sandbox::{
    assess_android_sandbox, render_sandbox_nftables_rules, render_sandbox_systemd_slice,
    AndroidSandboxBackend, AndroidSandboxPolicy,
};
use osmund_mobile::semantic_ui::MobileUiScene;
use osmund_mobile::shell_wm::{render_shell_state_json, render_wm_mobile_config};
use osmund_mobile::wallet::{
    evaluate_google_and_apple_wallet, render_wallet_apps_json, WalletPassFormat,
    INSTALLABLE_WALLET_APPS,
};
use osmund_mobile::wifi_qr::{
    encode_qr_matrix, encode_wifi_qr, parse_wifi_qr, render_qr_png, WifiNetworkQr, WifiSecurity,
};
use osmund_mobile::MobileAdapter;

fn main() -> ExitCode {
    match run(env::args().skip(1).collect()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(msg) => {
            eprintln!("osmund-mobile error: {msg}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: Vec<String>) -> Result<(), String> {
    if args.is_empty() || matches!(args[0].as_str(), "-h" | "--help" | "help") {
        print_usage();
        return Ok(());
    }

    let cmd = args[0].as_str();
    let rest = &args[1..];

    match cmd {
        "devices" => cmd_devices(),
        "status" => {
            let parsed = parse_device_args(rest)?;
            cmd_status(&parsed)
        }
        "runtimes" => {
            let parsed = parse_device_args(rest)?;
            cmd_runtimes(&parsed.device)
        }
        "app-sandbox" => cmd_app_sandbox(rest),
        "wallet" => {
            let parsed = parse_device_args(rest)?;
            cmd_wallet(&parsed.device, parsed.track)
        }
        "wallet-apps" => {
            let parsed = parse_device_args(rest)?;
            if parsed.json_mode {
                print!("{}", render_wallet_apps_json());
            } else {
                println!("OSmund Mobile Installable UK Wallet, Wearable EMV & Banking Apps:");
                for app in INSTALLABLE_WALLET_APPS {
                    let tap = if app.uk_contactless_on_native_linux {
                        "TAP-TO-PAY-OK"
                    } else {
                        "PASS/APP     "
                    };
                    println!(
                        "  [{tap}] {:<28} ({:<20}) — {}",
                        app.name,
                        app.kind.as_str(),
                        app.summary
                    );
                }
            }
            Ok(())
        }
        "ota" => {
            let state = OtaStateSnapshot::default();
            if rest.iter().any(|a| a == "--json") {
                print!("{}", render_ota_status_json(&state));
            } else {
                println!(
                    "OSmund Mobile OTA ({}, channel: {}, active slot: {})",
                    state.current_version,
                    state.channel,
                    state.active_slot.as_str()
                );
                println!(
                    "  Tier 1 (Live Hot-Swap): Shell, QML UI, all 33 themes, CLI — ZERO reboot"
                );
                println!(
                    "  Tier 2 (A/B Background): Kernel & rootfs staged to slot '{}' — zero forced reboots",
                    state.active_slot.inactive().as_str()
                );
            }
            Ok(())
        }
        "nfcd-selftest" => {
            let msg = run_nfcd_selftest()?;
            println!("{msg}");
            Ok(())
        }
        "mcp" => cmd_mcp(rest),
        "mcp-selftest" => {
            let parsed = parse_device_args(rest)?;
            let msg = run_mcp_selftest(&parsed.device)?;
            println!("{msg}");
            Ok(())
        }
        "safe-area" => cmd_safe_area(rest),
        "daemon" => cmd_daemon(rest),
        "audit" => {
            let parsed = parse_device_args(rest)?;
            cmd_audit(&parsed.device, parsed.track, parsed.sandbox_backend)
        }
        "payments" => {
            let parsed = parse_device_args(rest)?;
            cmd_payments(&parsed.device, parsed.track)
        }
        "sandbox" => {
            let parsed = parse_device_args(rest)?;
            cmd_sandbox(&parsed.device, parsed.track, parsed.sandbox_backend)
        }
        "render-sandbox-slice" => {
            let parsed = parse_device_args(rest)?;
            let policy = AndroidSandboxPolicy {
                backend: parsed.sandbox_backend,
                ..Default::default()
            };
            print!("{}", render_sandbox_systemd_slice(&parsed.device, &policy));
            Ok(())
        }
        "render-sandbox-nft" => {
            let parsed = parse_device_args(rest)?;
            let policy = AndroidSandboxPolicy {
                backend: parsed.sandbox_backend,
                ..Default::default()
            };
            print!("{}", render_sandbox_nftables_rules(&policy));
            Ok(())
        }
        "hardware-matrix" => {
            let parsed = parse_device_args(rest)?;
            cmd_hardware_matrix(&parsed.device)
        }
        "classify" => cmd_classify(rest),
        "render-config" => {
            let parsed = parse_device_args(rest)?;
            cmd_render_config(&parsed.device, parsed.theme_opt.as_deref())
        }
        "doctor" => {
            let parsed = parse_device_args(rest)?;
            cmd_doctor(&parsed.device, parsed.track)
        }
        "plan-flash" => {
            let parsed = parse_device_args(rest)?;
            cmd_plan_flash(&parsed.device, parsed.track)
        }
        "bench" => {
            let parsed = parse_device_args(rest)?;
            cmd_bench(&parsed.device, parsed.track, parsed.json_mode)
        }
        "wifi-qr" => cmd_wifi_qr(rest),
        "privacy" => cmd_privacy(rest),
        other => Err(format!(
            "unknown subcommand '{other}'. Run `osmund-mobile --help`."
        )),
    }
}

struct ParsedArgs {
    device: DeviceProfile,
    track: MobileTrack,
    theme_opt: Option<String>,
    sandbox_backend: AndroidSandboxBackend,
    json_mode: bool,
}

fn parse_device_args(args: &[String]) -> Result<ParsedArgs, String> {
    let mut device_name: Option<String> = None;
    let mut profile_path: Option<String> = None;
    let mut track_override: Option<MobileTrack> = None;
    let mut theme_opt: Option<String> = None;
    let mut sandbox_backend = AndroidSandboxBackend::WaydroidLxc;
    let mut json_mode = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--device" => {
                i += 1;
                device_name = Some(
                    args.get(i)
                        .ok_or_else(|| "--device requires a codename".to_string())?
                        .clone(),
                );
            }
            "--profile" => {
                i += 1;
                profile_path = Some(
                    args.get(i)
                        .ok_or_else(|| "--profile requires a TOML file path".to_string())?
                        .clone(),
                );
            }
            "--track" => {
                i += 1;
                let raw = args.get(i).ok_or_else(|| {
                    "--track requires one of: native-mainline, native-halium, transitional-avb, companion-locked".to_string()
                })?;
                track_override = Some(MobileTrack::from_str(raw)?);
            }
            "--theme" => {
                i += 1;
                theme_opt = Some(
                    args.get(i)
                        .ok_or_else(|| "--theme requires a theme id or dark/light".to_string())?
                        .clone(),
                );
            }
            "--sandbox" => {
                i += 1;
                let raw = args.get(i).ok_or_else(|| {
                    "--sandbox requires one of: waydroid-lxc, kvm-microvm, bubblewrap-pwa-only"
                        .to_string()
                })?;
                sandbox_backend = AndroidSandboxBackend::from_str(raw)?;
            }
            "--json" => json_mode = true,
            other => return Err(format!("unrecognized flag: {other}")),
        }
        i += 1;
    }

    let device = if let Some(path) = profile_path {
        DeviceProfile::from_toml_file(path)?
    } else if let Some(name) = device_name {
        resolve_builtin_device(&name).ok_or_else(|| {
            format!(
                "unknown device '{name}'. Run `osmund-mobile devices` or pass `--profile <file.toml>`."
            )
        })?
    } else {
        DeviceProfile::pixel_6_pro()
    };

    let track = track_override.unwrap_or(device.default_track);
    Ok(ParsedArgs {
        device,
        track,
        theme_opt,
        sandbox_backend,
        json_mode,
    })
}

fn cmd_devices() -> Result<(), String> {
    println!(
        "OSmund Mobile Built-In Device Profiles (Native Linux Primary — pass --profile <file.toml> for ANY phone):"
    );
    println!(
        "{:<26} {:<17} {:<10} {:<8} DEVICE",
        "CODENAME", "DEFAULT TRACK", "AVB-LOCK", "KVM/AVF"
    );
    for d in builtin_device_profiles() {
        println!(
            "{:<26} {:<17} {:<10} {:<8} {}",
            d.codename,
            d.default_track.as_str(),
            if d.supports_custom_avb_relock {
                "yes"
            } else {
                "no"
            },
            if d.supports_pkvm_avf { "yes" } else { "no" },
            d.display_name
        );
    }
    Ok(())
}

fn cmd_runtimes(device: &DeviceProfile) -> Result<(), String> {
    let host = MobileNativeAotHost::new();
    let caps = host.capabilities();
    println!(
        "OSmund Mobile Zero-Emulation App Runtimes — {} ({})",
        device.display_name, device.codename
    );
    println!(
        "  CPU Emulation   : FALSE (direct native ARM64 execution + bwrap/seccomp/W^X sandbox)"
    );
    println!(
        "  Host ABI Bridge : osmund-abi-core (Surface={}, Audio={} @ {} Hz, Graphics={:?}, W^X={})",
        host.surface().backend_name(),
        host.audio().backend_name(),
        host.audio().sample_rate_hz(),
        caps.graphics_api,
        MobileNativeAotHost::verify_wx_policy()
    );
    println!(
        "  Binary Formats  : Mach-O (Apple iOS AOT)={}, ELF64 (Android ART-AOT & Linux)={}",
        MobileNativeAotHost::supports_format(GuestBinaryFormat::MachO),
        MobileNativeAotHost::supports_format(GuestBinaryFormat::Elf64)
    );
    println!("\nSupported Ecosystems (Zero CPU Emulation, Per-App Zero-Trust Sandbox):");
    for eco in AppEcosystem::ALL {
        println!(
            "  - {:<18} [{:?}] (emulation={}) — {}",
            eco.as_str(),
            eco.guest_format(),
            eco.uses_cpu_emulation(),
            eco.abi_bridge_description()
        );
    }
    Ok(())
}

fn cmd_app_sandbox(args: &[String]) -> Result<(), String> {
    let mut eco = AppEcosystem::AppleIosAot;
    let mut app_id = "uk.osmund.sample".to_string();
    let mut device = DeviceProfile::pixel_6_pro();

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--ecosystem" => {
                i += 1;
                let raw = args
                    .get(i)
                    .ok_or_else(|| "--ecosystem requires apple|android|linux".to_string())?;
                eco = AppEcosystem::from_str(raw)?;
            }
            "--app" => {
                i += 1;
                app_id = args
                    .get(i)
                    .ok_or_else(|| "--app requires a bundle/package id".to_string())?
                    .clone();
            }
            "--device" => {
                i += 1;
                let name = args
                    .get(i)
                    .ok_or_else(|| "--device requires a codename".to_string())?;
                device = resolve_builtin_device(name)
                    .ok_or_else(|| format!("unknown device '{name}'"))?;
            }
            other => return Err(format!("unrecognized app-sandbox flag: {other}")),
        }
        i += 1;
    }

    let spec = PerAppSandboxSpec::hardened_default(eco, app_id);
    print!("{}", spec.render_bwrap_launch_profile(&device));
    Ok(())
}

fn cmd_wallet(device: &DeviceProfile, track: MobileTrack) -> Result<(), String> {
    let boot = default_boot_state_for_track(device, track);
    let report = evaluate_google_and_apple_wallet(device, track, boot);
    println!(
        "OSmund Unified Wallet (`osmund-wallet`) — {} [{}]",
        report.device_codename,
        report.track.as_str()
    );
    println!(
        "  Boot State                 : {}",
        report.boot_state.label()
    );
    println!(
        "  Play Integrity Attestation : {}",
        report.play_integrity.as_str()
    );
    println!(
        "  Apple Wallet (.pkpass)     : NATIVE ON LINUX (works={})",
        report.apple_pkpass_native
    );
    println!(
        "  Google Wallet Passes       : NATIVE ON LINUX (works={}; rail/flight/event/loyalty)",
        report.google_wallet_passes_native
    );
    println!(
        "  Supported Native Formats   : {}",
        WalletPassFormat::ALL
            .iter()
            .map(|f| f.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    );
    println!(
        "  Google Wallet EMV NFC      : {} (works_today={}, spoofing_forbidden={})",
        report.google_wallet_emv_status.as_str(),
        report.google_wallet_emv_works_today,
        report.spoofing_strictly_forbidden
    );
    println!(
        "  Native Linux UK EMV Today  : {}",
        report.native_linux_uk_emv_solution
    );
    println!(
        "  Official Hardware Roadmap  : {}",
        report.official_certification_roadmap
    );
    Ok(())
}

fn cmd_status(parsed: &ParsedArgs) -> Result<(), String> {
    let device = &parsed.device;
    let track = parsed.track;
    let boot = default_boot_state_for_track(device, track);
    let policy = AndroidSandboxPolicy {
        backend: parsed.sandbox_backend,
        ..Default::default()
    };
    let adapter =
        MobileAdapter::new(device.clone(), track, boot).with_android_sandbox_policy(policy);
    if let Some(theme) = parsed.theme_opt.as_deref() {
        let palette = resolve_theme(theme)
            .ok_or_else(|| format!("unknown OSmund theme '{theme}' (use dark/light)"))?;
        adapter.apply_theme(palette)?;
    }
    let health = adapter.health_snapshot()?;
    let pay = adapter.evaluate_payments();
    let power = adapter.evaluate_power();
    let sb = adapter.evaluate_android_sandbox();

    if parsed.json_mode {
        print!(
            "{}",
            render_shell_state_json(
                device,
                track,
                boot,
                pay.primary_recommendation,
                sb.recommended_backend,
                health.idle_ram_mb,
                0,
                92,
            )
        );
        return Ok(());
    }

    println!(
        "OSmund Mobile Status — {} ({})",
        device.display_name, device.codename
    );
    println!(
        "  Host OS         : Native Linux ARM64 (is_native_host={})",
        track.is_native_linux_host()
    );
    println!("  SoC / RAM       : {} ({} MiB)", device.soc, device.ram_mb);
    println!("  Active Track    : {}", track.label());
    println!("  Boot State      : {}", boot.label());
    println!("  App Runtimes    : Zero-emulation Apple iOS AOT (Mach-O) + Android ART-AOT (ELF64) + Native Linux");
    println!(
        "  App Sandbox     : bwrap + seccomp + W^X + {} (cgroup v2 freezer -> 0% idle CPU)",
        sb.recommended_backend.as_str()
    );
    println!(
        "  Visual System   : {} + Apple-grade Liquid Glass ({})",
        health.active_theme_id,
        if adapter.liquid_glass_enabled() {
            "active, auto-solid <= 20% battery"
        } else {
            "solid power-saver"
        }
    );
    println!(
        "  Idle RAM        : {} MiB (budget <= {} MiB, AI idle = 0 MiB)",
        health.idle_ram_mb, device.budgets.osmund_idle_ram_mb
    );
    println!(
        "  Est. Battery    : {:.1} hours mixed use ({} mAh)",
        power.estimated_mixed_battery_hours, device.battery_mah
    );
    println!("  Wallet Passes   : Apple .pkpass + Google Wallet Passes (native on Linux)");
    println!(
        "  UK Tap-to-Pay   : {}",
        pay.primary_recommendation.display_name()
    );
    println!("  Telemetry       : disabled={}", health.telemetry_disabled);
    Ok(())
}

fn cmd_audit(
    device: &DeviceProfile,
    track: MobileTrack,
    sandbox_backend: AndroidSandboxBackend,
) -> Result<(), String> {
    let boot = default_boot_state_for_track(device, track);
    let policy = AndroidSandboxPolicy {
        backend: sandbox_backend,
        ..Default::default()
    };
    let adapter =
        MobileAdapter::new(device.clone(), track, boot).with_android_sandbox_policy(policy);
    let report = adapter.audit_ce_plus()?;
    println!(
        "CE+ Audit ({}) — {} [{}]",
        report.standard,
        device.codename,
        track.as_str()
    );
    for f in &report.findings {
        println!("  [{:?}] {:<14} — {}", f.status, f.control.id(), f.evidence);
    }
    println!(
        "Summary: passed={}, warnings={}, failures={}",
        report.passed(),
        report.has_warnings(),
        report.has_failures()
    );
    Ok(())
}

fn cmd_payments(device: &DeviceProfile, track: MobileTrack) -> Result<(), String> {
    let boot = default_boot_state_for_track(device, track);
    let eval = evaluate_uk_payments(device, track, boot);
    println!(
        "UK Contactless Tap-to-Pay Feasibility (Native Linux First) — {} ({})",
        eval.device_codename,
        eval.track.as_str()
    );
    println!("  NFC Controller  : {}", device.nfc_controller);
    println!("  Boot State      : {}", eval.boot_state.label());
    println!("  Play Integrity  : {}", eval.play_integrity.as_str());
    println!(
        "  Primary Rail    : {}",
        eval.primary_recommendation.display_name()
    );
    println!("\nRails:");
    for a in &eval.assessments {
        let icon = if a.works { "WORKS" } else { "NO   " };
        println!("  [{icon}] {} — {}", a.rail.display_name(), a.reason);
    }
    println!("\nUK Banking Access on Native Linux (+ Bubblewrap Web PWA / Sandboxed App):");
    for bank in UK_BANK_COMPATIBILITY {
        let web = if bank.linux_web_pwa_works {
            "WEB-OK"
        } else {
            "APP   "
        };
        println!(
            "  [{web}] {:<34} | Sandbox={:<20} | GarminDirect={} | {}",
            bank.bank, bank.sandbox_app_viability, bank.direct_garmin_pay, bank.notes
        );
    }
    Ok(())
}

fn cmd_sandbox(
    device: &DeviceProfile,
    track: MobileTrack,
    backend: AndroidSandboxBackend,
) -> Result<(), String> {
    let policy = AndroidSandboxPolicy {
        backend,
        ..Default::default()
    };
    let report = assess_android_sandbox(device, track, &policy);
    println!(
        "OSmund Native-Linux App Sandbox (`osmund-android-sandbox`) — {} [{}]",
        report.device_codename,
        report.track.as_str()
    );
    println!("  Host OS               : Native Linux ARM64 (NEVER base Android)");
    println!("  Zero CPU Emulation    : Apple iOS Mach-O AOT + Android ART-AOT ELF64 run natively on ARM64");
    println!(
        "  Sandbox Backend       : {} (active overhead ~{} MiB, frozen CPU {}%)",
        report.recommended_backend.as_str(),
        report.recommended_backend.active_ram_overhead_mb(),
        report.recommended_backend.frozen_cpu_pct()
    );
    println!(
        "  Zero-Trust Isolation  : compliant={} (host /home=false, netns=true, freezer=true, gms=false)",
        policy.is_zero_trust_compliant()
    );
    println!(
        "  Everyday Android Apps : {}",
        report.everyday_android_apps_work
    );
    println!(
        "  UK Bank Web/PWA       : {} (Bubblewrap native browser)",
        report.uk_bank_web_pwa_works
    );
    println!(
        "  Google Wallet EMV Box : {} (passes work natively; EMV requires OEM STRONG_INTEGRITY)",
        report.google_wallet_in_sandbox_works
    );
    println!(
        "  Curve HCE in Box      : {}",
        report.curve_hce_in_sandbox_status
    );
    println!(
        "  UK Tap-to-Pay Today   : {}",
        report.reliable_uk_tap_to_pay_today
    );
    Ok(())
}

fn cmd_hardware_matrix(device: &DeviceProfile) -> Result<(), String> {
    println!(
        "Hardware Support Matrix — {} ({})",
        device.display_name, device.codename
    );
    println!(
        "  Vendor EOL: {} ({})",
        device.vendor_eol_date, device.eol_advisory
    );
    println!("  Mainline Kernel: {}", device.mainline_kernel_package);
    println!(
        "\n  {:<18} {:<20} {:<20}",
        "SUBSYSTEM", "MAINLINE LINUX", "HALIUM / VENDOR HAL"
    );
    let b_rows = device.track_b_mainline_hw.rows();
    let a_rows = device.track_a_hw.rows();
    for i in 0..b_rows.len() {
        println!(
            "  {:<18} {:<20} {:<20}",
            b_rows[i].0,
            b_rows[i].1.as_str(),
            a_rows[i].1.as_str()
        );
    }
    println!(
        "\n  Native Mainline Daily-Driver Ready: {}",
        device.track_b_mainline_hw.is_daily_driver_viable()
    );
    Ok(())
}

fn cmd_classify(args: &[String]) -> Result<(), String> {
    let mut cap = ArbitraryPhoneCapabilities {
        soc_family: SocFamily::GenericArm64,
        bootloader_unlockable: true,
        supports_custom_avb_relock: false,
        supports_pkvm_avf: false,
        mainline_daily_driver_ready: false,
        halium_port_available: false,
        requires_google_wallet: false,
    };

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--soc" => {
                i += 1;
                let raw = args.get(i).ok_or_else(|| {
                    "--soc requires a family (tensor/qualcomm/rockchip/exynos/mediatek/generic)"
                        .to_string()
                })?;
                cap.soc_family = SocFamily::from_str(raw)?;
            }
            "--locked-bootloader" => cap.bootloader_unlockable = false,
            "--relockable-avb" => cap.supports_custom_avb_relock = true,
            "--avf" => cap.supports_pkvm_avf = true,
            "--mainline-ready" | "--mainline-gpu" => cap.mainline_daily_driver_ready = true,
            "--halium" => cap.halium_port_available = true,
            "--require-google-wallet" => cap.requires_google_wallet = true,
            other => return Err(format!("unrecognized classify flag: {other}")),
        }
        i += 1;
    }

    let out = classify_any_phone(&cap);
    println!("OSmund Mobile Universal Device Classification (Native Linux Primary):");
    println!("  SoC Family        : {}", cap.soc_family.as_str());
    println!("  Recommended Track : {}", out.recommended_track.label());
    if let Some(fb) = out.fallback_track {
        println!("  Fallback Track    : {}", fb.label());
    }
    println!("  Rationale         : {}", out.rationale);
    Ok(())
}

fn cmd_render_config(device: &DeviceProfile, theme_opt: Option<&str>) -> Result<(), String> {
    let palette = match theme_opt {
        Some(t) => resolve_theme(t).ok_or_else(|| format!("unknown theme: {t}"))?,
        None => resolve_theme("dark").unwrap(),
    };
    print!("{}", render_wm_mobile_config(device, palette));
    Ok(())
}

fn cmd_doctor(device: &DeviceProfile, track: MobileTrack) -> Result<(), String> {
    let boot = default_boot_state_for_track(device, track);
    let state = MobileRuntimeState::compliant_for(device, boot);
    let doctor = MobileDoctor::new(device.clone(), state);
    let findings = doctor.run();
    let mut engine = DoctorEngine::new();
    engine.add_probe(Box::new(doctor));
    let _ = engine.diagnose();
    println!(
        "OSmund Mobile Doctor — {} ({}): {} finding(s)",
        device.codename,
        track.as_str(),
        findings.len()
    );
    for f in findings {
        println!(
            "  [{:?}] {} (auto_fix={}): {}",
            f.severity, f.code, f.auto_fixable, f.summary
        );
    }
    Ok(())
}

fn cmd_plan_flash(device: &DeviceProfile, track: MobileTrack) -> Result<(), String> {
    println!(
        "Reproducible Flash & Provisioning Plan — {} ({}) [{}]",
        device.display_name,
        device.codename,
        track.as_str()
    );
    match track {
        MobileTrack::NativeMainline => {
            println!(
                "  1. Build Native OSmund Mobile ARM64 rootfs with mainline kernel '{}'.",
                device.mainline_kernel_package
            );
            println!("  2. Encrypt rootfs with LUKS2 (Argon2id) + Btrfs rollback subvolumes.");
            println!("  3. Flash boot + rootfs via fastboot or Tow-Boot/u-boot.");
            println!("  4. Enable zero-emulation Apple iOS AOT & Android ART-AOT Bubblewrap/seccomp sandboxes.");
            println!("  5. Import Apple .pkpass / Google Wallet passes into osmund-wallet; pair Garmin Pay / Fidesmo for UK contactless EMV.");
        }
        MobileTrack::NativeHalium => {
            println!(
                "  1. Flash thin Halium vendor-kernel boot/dtbo + containerized Android HAL stub."
            );
            println!("  2. Boot Native OSmund ARM64 Linux userspace (systemd, Liquid Glass osmund-wm/osmund-shell, LUKS2, 0 MiB idle AI).");
            println!("  3. Run Apple iOS AOT & Android ART-AOT apps inside isolated bwrap/seccomp/cgroup-freezer sandboxes.");
            println!("  4. Pair Garmin Pay / Fidesmo for reliable UK contactless EMV.");
        }
        MobileTrack::TransitionalAvb => {
            if !device.supports_custom_avb_relock {
                return Err(format!(
                    "{} does not support custom AVB relocking; use native-mainline, native-halium, or companion-locked.",
                    device.codename
                ));
            }
            println!("  [TRANSITIONAL BRIDGE ONLY]");
            println!(
                "  1. Flash hardened relocked AOSP base + custom key: fastboot flash {} osmund-avb-pkmd.bin",
                device.avb_key_partition
            );
            println!(
                "  2. fastboot flashing lock (Hardware Verified Boot via {}).",
                device.hardware_security_module
            );
            println!("  3. Boot OSmund ARM64 Linux inside pKVM/AVF.");
        }
        MobileTrack::CompanionLocked => {
            println!(
                "  [LOCKED-BOOTLOADER FALLBACK — PRESERVES GOOGLE WALLET EMV STRONG_INTEGRITY]"
            );
            println!("  1. Keep OEM factory-locked bootloader untouched (Google Wallet EMV tap-to-pay active).");
            println!(
                "  2. Deploy OSmund ARM64 Linux inside AVF Linux Terminal / sandboxed userland."
            );
        }
    }
    Ok(())
}

fn cmd_safe_area(args: &[String]) -> Result<(), String> {
    let sub = args.first().map(String::as_str).unwrap_or("show");
    let rest = if args.is_empty() { &[][..] } else { &args[1..] };
    if sub == "cut" || sub == "whole" {
        let wm = osmund_mobile::good_part::sockets().ok_or("osmund-wm isn't running here")?;
        return match (sub, rest) {
            ("cut", []) => osmund_mobile::good_part::tell(&wm, false, &mut std::io::stdout()),
            ("cut", [watch]) if watch == "--watch" => {
                osmund_mobile::good_part::tell(&wm, true, &mut std::io::stdout())
            }
            ("whole", [screen]) if !screen.contains(char::is_whitespace) => {
                let said = osmund_mobile::good_part::ask(
                    &wm,
                    &format!("dispatch safearea whole {screen}"),
                )?;
                if said.trim() == "ok" {
                    Ok(())
                } else {
                    Err(format!("osmund-wm: {}", said.trim()))
                }
            }
            _ => Err("usage: osmund-mobile safe-area cut [--watch] | whole SCREEN".into()),
        };
    }

    let mut device = DeviceProfile::pixel_6_pro();
    let mut file_path: Option<String> = None;
    let mut write_path: Option<String> = None;
    let mut preset: Option<String> = None;
    let mut top: Option<u32> = None;
    let mut bottom: Option<u32> = None;
    let mut left: Option<u32> = None;
    let mut right: Option<u32> = None;
    let mut dead_zones = Vec::new();
    let mut json_mode = false;

    let mut i = 0;
    while i < rest.len() {
        match rest[i].as_str() {
            "--device" => {
                i += 1;
                let name = rest
                    .get(i)
                    .ok_or_else(|| "--device requires a codename".to_string())?;
                device = resolve_builtin_device(name)
                    .ok_or_else(|| format!("unknown device '{name}'"))?;
            }
            "--file" => {
                i += 1;
                file_path = Some(
                    rest.get(i)
                        .ok_or_else(|| "--file requires a JSON file path".to_string())?
                        .clone(),
                );
            }
            "--write" => {
                i += 1;
                write_path = Some(
                    rest.get(i)
                        .ok_or_else(|| "--write requires an output JSON path".to_string())?
                        .clone(),
                );
            }
            "--preset" => {
                i += 1;
                preset = Some(
                    rest.get(i)
                        .ok_or_else(|| "--preset requires a preset name".to_string())?
                        .clone(),
                );
            }
            "--top" => {
                i += 1;
                top = Some(
                    rest.get(i)
                        .ok_or_else(|| "--top requires an integer dp".to_string())?
                        .parse::<u32>()
                        .map_err(|_| "invalid --top integer".to_string())?,
                );
            }
            "--bottom" => {
                i += 1;
                bottom = Some(
                    rest.get(i)
                        .ok_or_else(|| "--bottom requires an integer dp".to_string())?
                        .parse::<u32>()
                        .map_err(|_| "invalid --bottom integer".to_string())?,
                );
            }
            "--left" => {
                i += 1;
                left = Some(
                    rest.get(i)
                        .ok_or_else(|| "--left requires an integer dp".to_string())?
                        .parse::<u32>()
                        .map_err(|_| "invalid --left integer".to_string())?,
                );
            }
            "--right" => {
                i += 1;
                right = Some(
                    rest.get(i)
                        .ok_or_else(|| "--right requires an integer dp".to_string())?
                        .parse::<u32>()
                        .map_err(|_| "invalid --right integer".to_string())?,
                );
            }
            "--dead-zone" => {
                i += 1;
                let spec = rest
                    .get(i)
                    .ok_or_else(|| "--dead-zone requires x,y,w,h[,label]".to_string())?;
                dead_zones.push(parse_dead_zone_spec(spec)?);
            }
            "--json" => json_mode = true,
            other => return Err(format!("unrecognized safe-area flag: {other}")),
        }
        i += 1;
    }

    let sw = device.display.logical_width_dp();
    let sh = device.display.logical_height_dp();

    let mut area = if sub == "reset" {
        DisplaySafeArea::for_device(&device)
    } else if let Some(ref p) = preset {
        DisplaySafeArea::apply_preset(p, sw, sh)?
    } else if let Some(ref path) = file_path {
        DisplaySafeArea::load_from_file(path)?
    } else {
        DisplaySafeArea::for_device(&device)
    };

    if top.is_some() || bottom.is_some() || left.is_some() || right.is_some() {
        area.insets = EdgeInsets::new(
            top.unwrap_or(area.insets.top),
            bottom.unwrap_or(area.insets.bottom),
            left.unwrap_or(area.insets.left),
            right.unwrap_or(area.insets.right),
        );
    }
    area.dead_zones.extend(dead_zones);

    if let Some(dest) = write_path {
        area.save_atomic(&dest)?;
    }

    match sub {
        "render-wm" => {
            print!("{}", area.render_wm_safe_area_rules(&device));
            Ok(())
        }
        "show" | "set" | "reset" => {
            if json_mode {
                print!("{}", area.render_json());
                return Ok(());
            }
            let hv = area.compute_healthy_viewport(sw, sh);
            println!(
                "OSmund Mobile Display Safe Area — {} ({}x{} dp)",
                device.codename, sw, sh
            );
            println!(
                "  Output           : {} (enabled={})",
                area.output, area.enabled
            );
            println!(
                "  Edge Insets (dp) : top={} bottom={} left={} right={}",
                area.insets.top, area.insets.bottom, area.insets.left, area.insets.right
            );
            println!("  Dead Zones       : {}", area.dead_zones.len());
            for dz in &area.dead_zones {
                println!(
                    "    - {} ({},{} {}x{} dp, mask_black={})",
                    dz.label, dz.x, dz.y, dz.width, dz.height, dz.mask_black
                );
            }
            println!(
                "  Healthy Viewport : {}x{} dp @ ({},{}) [effective: T={} B={} L={} R={}, clamped={}]",
                hv.width,
                hv.height,
                hv.x,
                hv.y,
                hv.effective_insets.top,
                hv.effective_insets.bottom,
                hv.effective_insets.left,
                hv.effective_insets.right,
                hv.clamped_for_usability
            );
            Ok(())
        }
        other => Err(format!(
            "unknown safe-area action '{other}' (expected: show, set, reset, render-wm, cut, whole)"
        )),
    }
}

fn cmd_mcp(args: &[String]) -> Result<(), String> {
    let mut device = DeviceProfile::pixel_6_pro();
    let mut unlocked = false;
    let mut arm_now = false;
    let mut ipc_dir: Option<String> = None;
    let mut socket_path: Option<String> = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--device" => {
                i += 1;
                let name = args
                    .get(i)
                    .ok_or_else(|| "--device requires a codename".to_string())?;
                device = resolve_builtin_device(name)
                    .ok_or_else(|| format!("unknown device '{name}'"))?;
            }
            "--profile" => {
                i += 1;
                let path = args
                    .get(i)
                    .ok_or_else(|| "--profile requires a TOML file path".to_string())?;
                device = DeviceProfile::from_toml_file(path)?;
            }
            "--unlocked" => unlocked = true,
            "--arm-now" => arm_now = true,
            "--ipc-dir" => {
                i += 1;
                ipc_dir = Some(
                    args.get(i)
                        .ok_or_else(|| "--ipc-dir requires a directory path".to_string())?
                        .clone(),
                );
            }
            "--socket" => {
                i += 1;
                socket_path = Some(
                    args.get(i)
                        .ok_or_else(|| "--socket requires a Unix socket path".to_string())?
                        .clone(),
                );
            }
            other => return Err(format!("unrecognized mcp flag: {other}")),
        }
        i += 1;
    }

    let mut scene = if unlocked {
        MobileUiScene::unlocked_for_device(&device)
    } else {
        MobileUiScene::for_device(&device)
    };
    if let Some(dir) = ipc_dir {
        scene = scene.with_ipc_dir(dir);
    }

    if let Some(sock) = socket_path {
        #[cfg(unix)]
        {
            serve_mobile_semantic_mcp_unix_socket(
                scene,
                SafetyPolicy::default(),
                arm_now,
                &sock,
                None,
            )?;
            return Ok(());
        }
        #[cfg(not(unix))]
        {
            let _ = sock;
            return Err("Unix domain socket transport is only available on Unix hosts".into());
        }
    }

    let stdin = io::stdin();
    let stdout = io::stdout();
    let reader = BufReader::new(stdin.lock());
    let writer = stdout.lock();
    serve_mobile_semantic_mcp_stdio(scene, SafetyPolicy::default(), arm_now, reader, writer)?;
    Ok(())
}

fn cmd_daemon(args: &[String]) -> Result<(), String> {
    let mut device = DeviceProfile::pixel_6_pro();
    let mut track_override: Option<MobileTrack> = None;
    let mut state_out =
        osmund_core::OsPaths::resolve(osmund_core::OsKind::Linux, "/root", None, None, None)
            .mobile_state_json()
            .to_string_lossy()
            .into_owned();
    let mut once = false;
    let mut interval_secs = 5u64;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--device" => {
                i += 1;
                let name = args
                    .get(i)
                    .ok_or_else(|| "--device requires a codename".to_string())?;
                device = resolve_builtin_device(name)
                    .ok_or_else(|| format!("unknown device '{name}'"))?;
            }
            "--track" => {
                i += 1;
                let raw = args
                    .get(i)
                    .ok_or_else(|| "--track requires a value".to_string())?;
                track_override = Some(MobileTrack::from_str(raw)?);
            }
            "--state-out" => {
                i += 1;
                state_out = args
                    .get(i)
                    .ok_or_else(|| "--state-out requires a file path".to_string())?
                    .clone();
            }
            "--interval-secs" => {
                i += 1;
                interval_secs = args
                    .get(i)
                    .ok_or_else(|| "--interval-secs requires an integer".to_string())?
                    .parse::<u64>()
                    .map_err(|_| "invalid --interval-secs value".to_string())?
                    .max(1);
            }
            "--once" => once = true,
            other => return Err(format!("unrecognized daemon flag: {other}")),
        }
        i += 1;
    }

    let track = track_override.unwrap_or(device.default_track);
    loop {
        let live = run_daemon_once(&device, track, &state_out)?;
        if once {
            println!(
                "osmund-mobiled: arch={} kernel={} mem={}/{}MiB batt={}% temp={}C state={}",
                live.arch,
                live.kernel_release,
                live.mem_used_mb,
                live.mem_total_mb,
                live.battery_pct,
                live.skin_temp_c,
                state_out
            );
            break;
        }
        thread::sleep(Duration::from_secs(interval_secs));
    }
    Ok(())
}

fn cmd_bench(device: &DeviceProfile, track: MobileTrack, json_mode: bool) -> Result<(), String> {
    let suite = run_mobile_benchmarks(device, track, 2_000);
    if json_mode {
        println!("{{");
        println!("  \"device_codename\": \"{}\",", suite.device_codename);
        println!("  \"track\": \"{}\",", suite.track.as_str());
        println!("  \"idle_ram_budget_mb\": {},", suite.idle_ram_budget_mb);
        println!("  \"ai_idle_ram_mb\": {},", suite.ai_idle_ram_mb);
        println!("  \"frame_budget_ms\": {:.2},", suite.frame_budget_ms);
        println!("  \"cold_boot_target_ms\": {},", suite.cold_boot_target_ms);
        println!(
            "  \"warm_vm_resume_target_ms\": {},",
            suite.warm_vm_resume_target_ms
        );
        println!(
            "  \"estimated_mixed_battery_hours\": {:.1},",
            suite.estimated_mixed_battery_hours
        );
        println!("  \"all_budgets_pass\": {},", suite.all_budgets_pass);
        println!("  \"benchmarks\": [");
        for (idx, c) in suite.cases.iter().enumerate() {
            let comma = if idx + 1 == suite.cases.len() {
                ""
            } else {
                ","
            };
            println!(
                "    {{\"name\": \"{}\", \"iterations\": {}, \"avg_ns\": {:.1}, \"ops_per_sec\": {:.0}}}{}",
                c.name, c.iterations, c.avg_ns, c.ops_per_sec, comma
            );
        }
        println!("  ]");
        println!("}}");
        return Ok(());
    }

    println!(
        "OSmund Mobile Benchmarks — {} [{}]",
        suite.device_codename,
        suite.track.as_str()
    );
    println!(
        "  Budgets: idle_ram<={} MiB | ai_idle={} MiB | frame<={:.2} ms | cold_boot<={} ms | est_battery={:.1} h | pass={}",
        suite.idle_ram_budget_mb,
        suite.ai_idle_ram_mb,
        suite.frame_budget_ms,
        suite.cold_boot_target_ms,
        suite.estimated_mixed_battery_hours,
        suite.all_budgets_pass
    );
    for c in &suite.cases {
        println!(
            "  {:<26} {:>9.1} ns/op  ({:>10.0} ops/s, {} iters)",
            c.name, c.avg_ns, c.ops_per_sec, c.iterations
        );
    }
    Ok(())
}

fn json_escape_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

fn cmd_wifi_qr(args: &[String]) -> Result<(), String> {
    if args.is_empty() {
        return Err("usage: osmund-mobile wifi-qr encode|parse [...]".into());
    }
    match args[0].as_str() {
        "parse" => {
            let mut payload = String::new();
            let mut from_stdin = false;
            let mut i = 1;
            while i < args.len() {
                match args[i].as_str() {
                    "--payload" => {
                        i += 1;
                        payload = args.get(i).ok_or("--payload requires a value")?.clone();
                    }
                    "--payload-stdin" => from_stdin = true,
                    other => return Err(format!("unknown wifi-qr parse flag: {other}")),
                }
                i += 1;
            }
            if from_stdin {
                use std::io::Read;
                io::stdin()
                    .read_to_string(&mut payload)
                    .map_err(|e| format!("failed to read stdin: {e}"))?;
            }
            let net = parse_wifi_qr(&payload)?;
            println!(
                "{{\"ok\":true,\"ssid\":\"{}\",\"security\":\"{}\",\"password\":\"{}\",\"hidden\":{}}}",
                json_escape_str(&net.ssid),
                net.security.as_qr_token(),
                json_escape_str(&net.password),
                net.hidden
            );
            Ok(())
        }
        "encode" => {
            let mut ssid = String::new();
            let mut security = WifiSecurity::Wpa;
            let mut password = String::new();
            let mut password_stdin = false;
            let mut hidden = false;
            let mut png_path: Option<String> = None;
            let mut scale: usize = 10;
            let mut i = 1;
            while i < args.len() {
                match args[i].as_str() {
                    "--ssid" => {
                        i += 1;
                        ssid = args.get(i).ok_or("--ssid requires a value")?.clone();
                    }
                    "--security" => {
                        i += 1;
                        let s = args.get(i).ok_or("--security requires a value")?;
                        security = WifiSecurity::from_qr_token(s);
                    }
                    "--password" => {
                        i += 1;
                        password = args.get(i).ok_or("--password requires a value")?.clone();
                    }
                    "--password-stdin" => password_stdin = true,
                    "--hidden" => hidden = true,
                    "--png" => {
                        i += 1;
                        png_path = Some(args.get(i).ok_or("--png requires a path")?.clone());
                    }
                    "--scale" => {
                        i += 1;
                        scale = args
                            .get(i)
                            .ok_or("--scale requires a number")?
                            .parse::<usize>()
                            .map_err(|_| "--scale must be a positive integer")?;
                    }
                    other => return Err(format!("unknown wifi-qr encode flag: {other}")),
                }
                i += 1;
            }
            if password_stdin {
                use std::io::Read;
                let mut buf = String::new();
                io::stdin()
                    .read_to_string(&mut buf)
                    .map_err(|e| format!("failed to read password from stdin: {e}"))?;
                password = buf.trim_end_matches(&['\r', '\n'][..]).to_string();
            }
            let net = WifiNetworkQr {
                ssid,
                security,
                password,
                hidden,
            };
            let payload = encode_wifi_qr(&net)?;
            let matrix = encode_qr_matrix(payload.as_bytes())?;
            let qr_size = matrix.len();
            if let Some(ref p) = png_path {
                let png = render_qr_png(&matrix, scale, 4);
                std::fs::write(p, png).map_err(|e| format!("failed to write {p}: {e}"))?;
            }
            let png_json = png_path
                .as_deref()
                .map(|p| format!("\"{}\"", json_escape_str(p)))
                .unwrap_or_else(|| "null".to_string());
            println!(
                "{{\"ok\":true,\"ssid\":\"{}\",\"security\":\"{}\",\"hidden\":{},\"qr_modules\":{},\"png_path\":{}}}",
                json_escape_str(&net.ssid),
                net.security.as_qr_token(),
                net.hidden,
                qr_size,
                png_json
            );
            Ok(())
        }
        other => Err(format!(
            "unknown wifi-qr action '{other}' (expected encode|parse)"
        )),
    }
}

fn cmd_privacy(args: &[String]) -> Result<(), String> {
    let enforcer = MobilePrivacyEnforcer::from_env();
    let sub = args.first().map(String::as_str).unwrap_or("status");
    match sub {
        "status" => {
            if args.iter().any(|a| a == "--json") {
                println!("{}", enforcer.render_status_json()?);
            } else {
                let sys = enforcer.active_system_policy()?;
                println!(
                    "OSmund Mobile Privacy: camera={}, mic={}, sensors={}, location={}, wifi-idle={}m, bt-idle={}m",
                    sys.camera_allowed,
                    sys.microphone_allowed,
                    sys.sensors_allowed,
                    sys.location_mode,
                    sys.idle_radio.wifi_idle_minutes(),
                    sys.idle_radio.bluetooth_idle_minutes()
                );
            }
            Ok(())
        }
        "app-get" => {
            let app_id = args
                .get(1)
                .ok_or_else(|| "usage: osmund-mobile privacy app-get <app-id>".to_string())?;
            let pol = enforcer.active_policy(app_id)?;
            println!("{}", pol.to_json());
            Ok(())
        }
        "app-set" => {
            let (Some(app_id), Some(perm_raw), Some(val_raw)) =
                (args.get(1), args.get(2), args.get(3))
            else {
                return Err(
                    "usage: osmund-mobile privacy app-set <app-id> <network|camera|microphone|sensors|location|clipboard> <on|off>"
                        .into(),
                );
            };
            let perm = AppPermission::from_str(perm_raw)?;
            let allowed = parse_bool_switch(val_raw)?;
            let pol = enforcer.set_app_permission(app_id, perm, allowed)?;
            println!("{}", pol.to_json());
            Ok(())
        }
        "idle-radio" => {
            let (Some(radio), Some(mins_raw)) = (args.get(1), args.get(2)) else {
                return Err(
                    "usage: osmund-mobile privacy idle-radio <wifi|bluetooth> <minutes>".into(),
                );
            };
            let mins = mins_raw
                .parse::<u32>()
                .map_err(|_| format!("invalid minutes value: {mins_raw}"))?;
            let sys = enforcer.set_idle_radio_minutes(radio, mins)?;
            println!("{}", sys.to_json());
            Ok(())
        }
        "location" => {
            let mode_raw = args.get(1).ok_or_else(|| {
                "usage: osmund-mobile privacy location <block|coarse|precise>".to_string()
            })?;
            let mode = LocationPrivacyMode::from_str(mode_raw)?;
            let sys = enforcer.set_location_mode(mode)?;
            println!("{}", sys.to_json());
            Ok(())
        }
        other => Err(format!(
            "unknown privacy subcommand '{other}' (expected status|app-get|app-set|idle-radio|location)"
        )),
    }
}

fn parse_bool_switch(raw: &str) -> Result<bool, String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "on" | "true" | "1" | "allow" => Ok(true),
        "off" | "false" | "0" | "deny" | "block" => Ok(false),
        other => Err(format!("invalid switch value '{other}' (expected on|off)")),
    }
}

fn print_usage() {
    println!(
        "osmund-mobile — Native-Linux-First Hardware-Agnostic OSmund Mobile CLI\n\
\n\
USAGE:\n\
  osmund-mobile devices\n\
  osmund-mobile status [--device <codename> | --profile <toml>] [--track ...] [--sandbox ...] [--theme dark|light] [--json]\n\
  osmund-mobile runtimes [--device <codename> | --profile <toml>]\n\
  osmund-mobile app-sandbox --ecosystem apple|android|linux --app <bundle-id> [--device <codename>]\n\
  osmund-mobile wallet [--device <codename> | --profile <toml>] [--track ...]\n\
  osmund-mobile sandbox [--device <codename> | --profile <toml>] [--sandbox ...]\n\
  osmund-mobile render-sandbox-slice [--device <codename> | --profile <toml>] [--sandbox ...]\n\
  osmund-mobile render-sandbox-nft [--device <codename> | --profile <toml>] [--sandbox ...]\n\
  osmund-mobile audit [--device <codename> | --profile <toml>] [--track ...]\n\
  osmund-mobile payments [--device <codename> | --profile <toml>] [--track ...]\n\
  osmund-mobile hardware-matrix [--device <codename> | --profile <toml>]\n\
  osmund-mobile classify --soc <family> [--mainline-ready] [--halium] [--relockable-avb] [--locked-bootloader] [--require-google-wallet]\n\
  osmund-mobile render-config [--device <codename> | --profile <toml>] [--theme dark|light]\n\
  osmund-mobile doctor [--device <codename> | --profile <toml>] [--track ...]\n\
  osmund-mobile plan-flash [--device <codename> | --profile <toml>] [--track ...]\n\
  osmund-mobile mcp [--device <codename> | --profile <toml>] [--unlocked] [--arm-now] [--ipc-dir <dir>] [--socket <path>]\n\
  osmund-mobile mcp-selftest [--device <codename> | --profile <toml>]\n\
  osmund-mobile safe-area cut [--watch] | whole SCREEN    (what osmund-wm cut off a damaged screen, and the whole of it for five seconds)\n\
  osmund-mobile safe-area show|set|reset|render-wm [--device <codename>] [--top N] [--bottom N] [--left N] [--right N] [--dead-zone x,y,w,h[,label]] [--preset <name>] [--write <path>] [--json]\n\
  osmund-mobile wifi-qr encode|parse [--ssid <S>] [--security wpa|sae|wep|open] [--password-stdin] [--hidden] [--png <OUT.png>] [--payload-stdin]\n\
  osmund-mobile privacy status|app-get|app-set|idle-radio|location [...]\n\
  osmund-mobile nfcd-selftest\n\
  osmund-mobile daemon [--device <codename>] [--track ...] [--state-out <path>] [--once]\n\
  osmund-mobile bench [--device <codename> | --profile <toml>] [--track ...] [--json]"
    );
}

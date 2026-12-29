#![forbid(unsafe_code)]
//! `osmund-mobile` CLI — inspect, classify, audit, render configs, benchmark, and generate
//! safe flash plans for Google Pixel 6 Pro (`google-raven`) and ANY other smartphone.

use std::env;
use std::process::ExitCode;
use std::str::FromStr;

use osmund_core::{resolve_theme, OsAdapter, SecurityAuditor, ThemeTarget};
use osmund_doctor_core::{DoctorEngine, DoctorProbe};
use osmund_mobile::bench::{default_boot_state_for_track, run_mobile_benchmarks};
use osmund_mobile::device::{
    builtin_device_profiles, classify_any_phone, resolve_builtin_device,
    ArbitraryPhoneCapabilities, DeviceProfile, MobileTrack, SocFamily,
};
use osmund_mobile::doctor::{MobileDoctor, MobileRuntimeState};
use osmund_mobile::payments::{evaluate_uk_payments, UK_BANK_COMPATIBILITY};
use osmund_mobile::shell_wm::{render_shell_state_json, render_wm_mobile_config};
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
            let (device, track, theme_opt, json_mode) = parse_device_args(rest)?;
            cmd_status(&device, track, theme_opt.as_deref(), json_mode)
        }
        "audit" => {
            let (device, track, _, _) = parse_device_args(rest)?;
            cmd_audit(&device, track)
        }
        "payments" => {
            let (device, track, _, _) = parse_device_args(rest)?;
            cmd_payments(&device, track)
        }
        "hardware-matrix" => {
            let (device, _, _, _) = parse_device_args(rest)?;
            cmd_hardware_matrix(&device)
        }
        "classify" => cmd_classify(rest),
        "render-config" => {
            let (device, track, theme_opt, _) = parse_device_args(rest)?;
            cmd_render_config(&device, track, theme_opt.as_deref())
        }
        "doctor" => {
            let (device, track, _, _) = parse_device_args(rest)?;
            cmd_doctor(&device, track)
        }
        "plan-flash" => {
            let (device, track, _, _) = parse_device_args(rest)?;
            cmd_plan_flash(&device, track)
        }
        "bench" => {
            let (device, track, _, json_mode) = parse_device_args(rest)?;
            cmd_bench(&device, track, json_mode)
        }
        other => Err(format!(
            "unknown subcommand '{other}'. Run `osmund-mobile --help`."
        )),
    }
}

fn parse_device_args(
    args: &[String],
) -> Result<(DeviceProfile, MobileTrack, Option<String>, bool), String> {
    let mut device_name: Option<String> = None;
    let mut profile_path: Option<String> = None;
    let mut track_override: Option<MobileTrack> = None;
    let mut theme_opt: Option<String> = None;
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
                let raw = args
                    .get(i)
                    .ok_or_else(|| "--track requires one of: a, b, c, d".to_string())?;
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
    Ok((device, track, theme_opt, json_mode))
}

fn cmd_devices() -> Result<(), String> {
    println!(
        "OSmund Mobile Built-In Device Profiles (pass --profile <file.toml> for ANY other phone):"
    );
    println!(
        "{:<26} {:<10} {:<10} {:<8} DEVICE",
        "CODENAME", "DEFAULT", "AVB-LOCK", "AVF"
    );
    for d in builtin_device_profiles() {
        println!(
            "{:<26} {:<10} {:<10} {:<8} {}",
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

fn cmd_status(
    device: &DeviceProfile,
    track: MobileTrack,
    theme_opt: Option<&str>,
    json_mode: bool,
) -> Result<(), String> {
    let boot = default_boot_state_for_track(device, track);
    let adapter = MobileAdapter::new(device.clone(), track, boot);
    if let Some(theme) = theme_opt {
        let palette = resolve_theme(theme)
            .ok_or_else(|| format!("unknown OSmund theme '{theme}' (use dark/light)"))?;
        adapter.apply_theme(palette)?;
    }
    let health = adapter.health_snapshot()?;
    let pay = adapter.evaluate_payments();
    let power = adapter.evaluate_power();

    if json_mode {
        print!(
            "{}",
            render_shell_state_json(
                device,
                track,
                boot,
                pay.primary_recommendation,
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
    println!("  SoC / RAM       : {} ({} MiB)", device.soc, device.ram_mb);
    println!("  Active Track    : {}", track.label());
    println!("  Boot State      : {}", boot.label());
    println!("  Theme           : {}", health.active_theme_id);
    println!(
        "  Idle RAM        : {} MiB (budget <= {} MiB, AI idle = 0 MiB)",
        health.idle_ram_mb, device.budgets.osmund_idle_ram_mb
    );
    println!(
        "  Est. Battery    : {:.1} hours mixed use ({} mAh)",
        power.estimated_mixed_battery_hours, device.battery_mah
    );
    println!(
        "  UK Tap-to-Pay   : {}",
        pay.primary_recommendation.display_name()
    );
    println!(
        "  Max-Privacy Pay : {}",
        pay.privacy_max_recommendation.display_name()
    );
    println!("  Telemetry       : disabled={}", health.telemetry_disabled);
    Ok(())
}

fn cmd_audit(device: &DeviceProfile, track: MobileTrack) -> Result<(), String> {
    let boot = default_boot_state_for_track(device, track);
    let adapter = MobileAdapter::new(device.clone(), track, boot);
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
        "UK Contactless Tap-to-Pay Feasibility — {} ({})",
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
    println!(
        "  Max-Privacy Rail: {}",
        eval.privacy_max_recommendation.display_name()
    );
    println!("\nRails:");
    for a in &eval.assessments {
        let icon = if a.works { "WORKS" } else { "NO   " };
        println!("  [{icon}] {} — {}", a.rail.display_name(), a.reason);
    }
    println!("\nUK Banking Apps on Track A (Hardened Relocked-AVB + Sandboxed Play):");
    for bank in UK_BANK_COMPATIBILITY {
        let st = if bank.track_a_works { "OK  " } else { "WARN" };
        println!(
            "  [{st}] {:<34} | GarminDirect={} | {}",
            bank.bank, bank.direct_garmin_pay, bank.notes
        );
    }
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
        "\n  {:<18} {:<16} {:<16}",
        "SUBSYSTEM", "TRACK-A (AVB)", "TRACK-B (MAINLINE)"
    );
    let a_rows = device.track_a_hw.rows();
    let b_rows = device.track_b_mainline_hw.rows();
    for i in 0..a_rows.len() {
        println!(
            "  {:<18} {:<16} {:<16}",
            a_rows[i].0,
            a_rows[i].1.as_str(),
            b_rows[i].1.as_str()
        );
    }
    println!(
        "\n  Daily-Driver Viable: Track A = {}, Track B Mainline = {}",
        device.track_a_hw.is_daily_driver_viable(),
        device.track_b_mainline_hw.is_daily_driver_viable()
    );
    Ok(())
}

fn cmd_classify(args: &[String]) -> Result<(), String> {
    let mut cap = ArbitraryPhoneCapabilities {
        soc_family: SocFamily::GenericArm64,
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
    println!("OSmund Mobile Universal Device Classification:");
    println!("  SoC Family        : {}", cap.soc_family.as_str());
    println!("  Recommended Track : {}", out.recommended_track.label());
    if let Some(fb) = out.fallback_track {
        println!("  Fallback Track    : {}", fb.label());
    }
    println!("  Rationale         : {}", out.rationale);
    Ok(())
}

fn cmd_render_config(
    device: &DeviceProfile,
    _track: MobileTrack,
    theme_opt: Option<&str>,
) -> Result<(), String> {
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
        MobileTrack::TrackA => {
            if !device.supports_custom_avb_relock {
                return Err(format!(
                    "{} does not support custom AVB relocking; use Track B or Track D instead.",
                    device.codename
                ));
            }
            println!("  1. Verify SHA-256 of signed hardened AOSP base & OSmund ARM64 AVF rootfs.");
            println!("  2. fastboot flashing unlock (temporary, wipes userdata).");
            println!("  3. Flash verified system/boot/vendor images.");
            println!(
                "  4. fastboot flash {} osmund-avb-pkmd.bin",
                device.avb_key_partition
            );
            println!(
                "  5. fastboot flashing lock  # Re-anchors Hardware Verified Boot ({})",
                device.hardware_security_module
            );
            println!("  6. Enable AVF/pKVM Linux Terminal & import osmund-mobile-arm64.tar.zst.");
            println!("  7. Configure isolated osmund-payments profile (Curve Pay HCE or Garmin/Fidesmo).");
        }
        MobileTrack::TrackB => {
            println!(
                "  1. Build OSmund Mobile ARM64 mainline image with kernel '{}'.",
                device.mainline_kernel_package
            );
            println!("  2. Encrypt rootfs with LUKS2 (Argon2id).");
            println!("  3. Flash boot + rootfs via fastboot or Tow-Boot/u-boot SD/eMMC.");
            println!("  4. Use decoupled EMV wearable (Garmin Pay / Fidesmo) or physical card for UK contactless.");
        }
        MobileTrack::TrackC => {
            println!("  1. Flash vendor Halium base boot/dtbo images.");
            println!("  2. Deploy OSmund Mobile ARM64 Halium userspace + osmund-wm/osmund-shell.");
        }
        MobileTrack::TrackD => {
            println!("  1. Keep stock OEM factory-locked bootloader untouched (preserves STRONG_INTEGRITY & Google Wallet).");
            println!("  2. Enable Android AVF Linux Development Environment (or unprivileged sandboxed Linux userland).");
            println!("  3. Install OSmund Mobile CLI, local AI (0 MiB idle), hardened DNS/Tailscale, and Doctor probes.");
        }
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
        "  Budgets: idle_ram<={} MiB | ai_idle={} MiB | frame<={:.2} ms | cold_boot<={} ms | warm_vm<={} ms | est_battery={:.1} h | pass={}",
        suite.idle_ram_budget_mb,
        suite.ai_idle_ram_mb,
        suite.frame_budget_ms,
        suite.cold_boot_target_ms,
        suite.warm_vm_resume_target_ms,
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

fn print_usage() {
    println!(
        "osmund-mobile — Hardware-Agnostic OSmund Mobile CLI\n\
\n\
USAGE:\n\
  osmund-mobile devices\n\
  osmund-mobile status [--device <codename> | --profile <toml>] [--track a|b|c|d] [--theme dark|light] [--json]\n\
  osmund-mobile audit [--device <codename> | --profile <toml>] [--track a|b|c|d]\n\
  osmund-mobile payments [--device <codename> | --profile <toml>] [--track a|b|c|d]\n\
  osmund-mobile hardware-matrix [--device <codename> | --profile <toml>]\n\
  osmund-mobile classify --soc <family> [--relockable-avb] [--avf] [--mainline-ready] [--halium] [--require-google-wallet]\n\
  osmund-mobile render-config [--device <codename> | --profile <toml>] [--theme dark|light]\n\
  osmund-mobile doctor [--device <codename> | --profile <toml>] [--track a|b|c|d]\n\
  osmund-mobile plan-flash [--device <codename> | --profile <toml>] [--track a|b|c|d]\n\
  osmund-mobile bench [--device <codename> | --profile <toml>] [--track a|b|c|d] [--json]"
    );
}

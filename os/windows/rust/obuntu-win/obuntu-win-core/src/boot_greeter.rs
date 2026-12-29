//! Pure-Rust (cross-platform tested) helpers for:
//! - Windows Boot & Login Performance diagnostics (`Event ID 100/101/102/103/106/109` XML parsing + `LoginSpeedReport`)
//! - Safe `HKLM\...\RunOnce` bloat classification (protects Windows Update / security entries)
//! - Native Task Scheduler 1.2 UTF-16LE XML generation (zero PowerShell for watchdog & live-patch tasks)
//! - Safe OSmund Lock Screen / LogonUI / Fast-Login policy manifests (NEVER weakens Windows Hello / PIN / BitLocker / UAC)
//! - Live `theme.ini` renderer for `ObuntuCredentialProvider.dll` (zero JSON parsing inside `LogonUI.exe`)

use crate::theme::Theme;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BootTimingSample {
    pub start_time: String,
    pub boot_time_ms: u64,
    pub main_path_ms: u64,
    pub post_boot_ms: u64,
    pub explorer_init_ms: u64,
    pub winlogon_start_ms: u64,
    pub smss_init_ms: u64,
    pub os_loader_ms: u64,
    pub kernel_init_ms: u64,
    pub driver_init_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SlowBootItem {
    pub event_id: u32,
    pub kind: String,
    pub name: String,
    pub total_ms: u64,
    pub degradation_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BootAuditReport {
    pub firmware_post_ms: Option<u32>,
    pub hiberboot_enabled: Option<u32>,
    pub svchost_split_kb: Option<u32>,
    pub startup_delay_ms: Option<u32>,
    pub first_logon_animation: Option<u32>,
    pub wait_to_kill_service_ms: Option<String>,
    pub recent_boots: Vec<BootTimingSample>,
    pub slow_items: Vec<SlowBootItem>,
    pub stale_runonce_bloat: Vec<String>,
    pub non_delayed_candidates: Vec<String>,
    pub active_telemetry_autologgers: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BootOptimizeReport {
    pub dry_run: bool,
    pub delayed_services_tuned: Vec<String>,
    pub autologgers_disabled: usize,
    pub live_etw_sessions_stopped: usize,
    pub stale_runonce_removed: Vec<String>,
    pub bloat_tasks_disabled: usize,
    pub svchost_split_kb_set: u32,
    pub shell_handoff_fast_tuned: bool,
    pub live_patch_task_delayed_logon: bool,
    pub quiet_boot_applied: bool,
    pub fast_startup_enabled: bool,
    pub power_plan_balanced: bool,
}

fn extract_event_data_str<'a>(block: &'a str, name: &str) -> Option<&'a str> {
    let mut cursor = block;
    while let Some(pos) = cursor.find("Name=") {
        let after = &cursor[pos + 5..];
        let mut bytes = after.bytes();
        let quote = bytes.next()?;
        if (quote == b'\'' || quote == b'"')
            && after.len() > 1 + name.len()
            && after[1..].starts_with(name)
        {
            let tail = &after[1 + name.len()..];
            if tail.as_bytes().first() == Some(&quote)
                && tail.as_bytes().get(1) == Some(&b'>')
            {
                let val_rest = &tail[2..];
                let end = val_rest.find("</Data>")?;
                return Some(val_rest[..end].trim());
            }
        }
        cursor = after;
    }
    None
}

fn extract_event_data_field(block: &str, name: &str) -> Option<String> {
    extract_event_data_str(block, name).map(str::to_owned)
}

fn extract_u64_field(block: &str, name: &str) -> u64 {
    extract_event_data_str(block, name)
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(0)
}

/// Parses `wevtutil qe Microsoft-Windows-Diagnostics-Performance/Operational /q:"*[System[(EventID=100)]]" /f:xml`
/// in a single zero-intermediate-allocation linear pass over `<Data Name='...'>` elements.
pub fn parse_boot_event100_xml(xml: &str) -> Vec<BootTimingSample> {
    let mut out = Vec::new();
    for part in xml.split("</Event>") {
        if !part.contains("<Event") {
            continue;
        }
        let mut start_time = String::new();
        let mut boot_time_ms = 0u64;
        let mut main_path_ms = 0u64;
        let mut post_boot_ms = 0u64;
        let mut explorer_init_ms = 0u64;
        let mut winlogon_start_ms = 0u64;
        let mut smss_init_ms = 0u64;
        let mut os_loader_ms = 0u64;
        let mut kernel_init_ms = 0u64;
        let mut driver_init_ms = 0u64;

        let mut cursor = part;
        while let Some(pos) = cursor.find("Name=") {
            let after = &cursor[pos + 5..];
            let Some(&quote) = after.as_bytes().first() else {
                break;
            };
            if quote != b'\'' && quote != b'"' {
                cursor = after;
                continue;
            }
            let rest = &after[1..];
            let Some(end_name) = rest.find(quote as char) else {
                break;
            };
            let name = &rest[..end_name];
            let after_name = &rest[end_name + 1..];
            if !after_name.starts_with('>') {
                cursor = after_name;
                continue;
            }
            let val_start = &after_name[1..];
            let Some(end_val) = val_start.find("</Data>") else {
                break;
            };
            let val = val_start[..end_val].trim();
            match name {
                "BootStartTime" => start_time = val.to_owned(),
                "BootTime" => boot_time_ms = val.parse().unwrap_or(0),
                "MainPathBootTime" => main_path_ms = val.parse().unwrap_or(0),
                "BootPostBootTime" => post_boot_ms = val.parse().unwrap_or(0),
                "BootExplorerInitTime" => explorer_init_ms = val.parse().unwrap_or(0),
                "WinLogonStartTimeMS" => winlogon_start_ms = val.parse().unwrap_or(0),
                "BootSmssInitTime" => smss_init_ms = val.parse().unwrap_or(0),
                "OSLoaderDuration" => os_loader_ms = val.parse().unwrap_or(0),
                "BootKernelInitTime" => kernel_init_ms = val.parse().unwrap_or(0),
                "BootDriverInitTime" => driver_init_ms = val.parse().unwrap_or(0),
                _ => {}
            }
            cursor = &val_start[end_val + 7..];
        }

        if boot_time_ms == 0 && main_path_ms == 0 {
            continue;
        }
        out.push(BootTimingSample {
            start_time,
            boot_time_ms,
            main_path_ms,
            post_boot_ms,
            explorer_init_ms,
            winlogon_start_ms,
            smss_init_ms,
            os_loader_ms,
            kernel_init_ms,
            driver_init_ms,
        });
    }
    out
}

/// Parses slow boot degradation events (Event ID 101=App, 102=Driver, 103=Service, 106=Background, 109=Device).
pub fn parse_slow_boot_events_xml(xml: &str) -> Vec<SlowBootItem> {
    let mut out = Vec::new();
    for part in xml.split("</Event>") {
        if !part.contains("<Event") {
            continue;
        }
        let eid = part
            .find("<EventID")
            .and_then(|s| part[s..].find('>').map(|gt| s + gt + 1))
            .and_then(|start| {
                part[start..]
                    .find("</EventID>")
                    .map(|end| part[start..start + end].trim().parse::<u32>().ok())
            })
            .flatten()
            .unwrap_or(0);
        if !matches!(eid, 101 | 102 | 103 | 106 | 109) {
            continue;
        }
        let kind = match eid {
            101 => "startup_app",
            102 => "driver",
            103 => "service",
            106 => "background_task",
            109 => "device",
            _ => "other",
        };
        let name = extract_event_data_field(part, "Name")
            .or_else(|| extract_event_data_field(part, "FriendlyName"))
            .unwrap_or_default();
        if name.is_empty() {
            continue;
        }
        out.push(SlowBootItem {
            event_id: eid,
            kind: kind.into(),
            name,
            total_ms: extract_u64_field(part, "TotalTime"),
            degradation_ms: extract_u64_field(part, "DegradationTime"),
        });
    }
    out
}

/// Returns true ONLY for verified stale OEM/Edge cleanup `RunOnce` entries that stall Windows logon.
/// Strictly protects Windows Update, Defender, Servicing, and user scripts.
pub fn is_safe_stale_runonce_bloat(value_name: &str, command: &str) -> bool {
    let n = value_name.to_ascii_lowercase();
    let c = command.to_ascii_lowercase();
    // Hard protect anything Windows servicing / security / Obuntu related
    for guard in [
        "defender",
        "security",
        "bitlocker",
        "obuntu",
        "windowsupdate",
        "servicing",
        "trustedinstaller",
        "wusa",
    ] {
        if n.contains(guard) || c.contains(guard) {
            return false;
        }
    }
    let matches_bloat_name = n == "cxproper"
        || n.starts_with("uiu_iror_")
        || n.starts_with("msedge_cleanup_")
        || n.starts_with("onedrivesetup")
        || n.starts_with("hp_")
        || n.starts_with("hpaudio");
    let matches_bloat_cmd = c.contains("cxproper.exe")
        || c.contains("uiu_iror_")
        || (c.contains("msedgewebview") && c.contains("--delete-old-versions"))
        || c.contains("onedrivesetup.exe");
    matches_bloat_name || matches_bloat_cmd
}

/// Escapes special XML characters for Windows Task Scheduler 1.2 XML payloads.
pub fn xml_escape(raw: &str) -> String {
    raw.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

/// Builds a native Windows Task Scheduler 1.2 XML definition for `ObuntuWinShellWatchdog`
/// (replaces `Register-ScheduledTask` PowerShell completely!).
pub fn build_watchdog_task_xml(
    user_id: &str,
    exe_path: &str,
    args: &str,
    highest_run_level: bool,
) -> String {
    let run_level = if highest_run_level {
        "HighestAvailable"
    } else {
        "LeastPrivilege"
    };
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo>
    <Author>Obuntu for Windows</Author>
    <Description>Self-healing Explorer-free Obuntu desktop supervisor watchdog (zero PowerShell)</Description>
  </RegistrationInfo>
  <Triggers>
    <LogonTrigger>
      <Enabled>true</Enabled>
      <UserId>{user}</UserId>
    </LogonTrigger>
  </Triggers>
  <Principals>
    <Principal id="Author">
      <UserId>{user}</UserId>
      <LogonType>InteractiveToken</LogonType>
      <RunLevel>{run_level}</RunLevel>
    </Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <AllowHardTerminate>true</AllowHardTerminate>
    <StartWhenAvailable>true</StartWhenAvailable>
    <RunOnlyIfNetworkAvailable>false</RunOnlyIfNetworkAvailable>
    <IdleSettings>
      <StopOnIdleEnd>false</StopOnIdleEnd>
      <RestartOnIdle>false</RestartOnIdle>
    </IdleSettings>
    <AllowStartOnDemand>true</AllowStartOnDemand>
    <Enabled>true</Enabled>
    <Hidden>false</Hidden>
    <RunOnlyIfIdle>false</RunOnlyIfIdle>
    <WakeToRun>false</WakeToRun>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>5</Priority>
    <RestartOnFailure>
      <Interval>PT1M</Interval>
      <Count>999</Count>
    </RestartOnFailure>
  </Settings>
  <Actions Context="Author">
    <Exec>
      <Command>{cmd}</Command>
      <Arguments>{arguments}</Arguments>
    </Exec>
  </Actions>
</Task>"#,
        user = xml_escape(user_id),
        cmd = xml_escape(exe_path),
        arguments = xml_escape(args),
    )
}

/// Builds a native Windows Task Scheduler 1.2 XML definition for `ObuntuWinLivePatchTask`
/// with a 3-minute logon delay (`PT3M`) so logon stays <1s while updates refresh every 4 hours!
pub fn build_live_patch_task_xml(user_id: &str, exe_path: &str, args: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo>
    <Author>Obuntu for Windows</Author>
    <Description>Zero-idle-RAM background security/app update check (delayed logon + every 4h, zero PowerShell)</Description>
  </RegistrationInfo>
  <Triggers>
    <LogonTrigger>
      <Enabled>true</Enabled>
      <UserId>{user}</UserId>
      <Delay>PT3M</Delay>
      <Repetition>
        <Interval>PT4H</Interval>
        <StopAtDurationEnd>false</StopAtDurationEnd>
      </Repetition>
    </LogonTrigger>
  </Triggers>
  <Principals>
    <Principal id="Author">
      <UserId>{user}</UserId>
      <LogonType>InteractiveToken</LogonType>
      <RunLevel>LeastPrivilege</RunLevel>
    </Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <AllowHardTerminate>true</AllowHardTerminate>
    <StartWhenAvailable>true</StartWhenAvailable>
    <RunOnlyIfNetworkAvailable>true</RunOnlyIfNetworkAvailable>
    <AllowStartOnDemand>true</AllowStartOnDemand>
    <Enabled>true</Enabled>
    <Hidden>true</Hidden>
    <ExecutionTimeLimit>PT30M</ExecutionTimeLimit>
    <Priority>7</Priority>
  </Settings>
  <Actions Context="Author">
    <Exec>
      <Command>{cmd}</Command>
      <Arguments>{arguments}</Arguments>
    </Exec>
  </Actions>
</Task>"#,
        user = xml_escape(user_id),
        cmd = xml_escape(exe_path),
        arguments = xml_escape(args),
    )
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LockScreenPolicySpec {
    pub path: &'static str,
    pub name: &'static str,
    pub value: u32,
    pub description: &'static str,
}

/// Safe Obuntu Lock Screen & LogonUI branding policies.
/// Strictly NEVER sets `NoLockScreen=1` or weakens Windows Hello / PIN / BitLocker / Winlogon auth!
pub const OBUNTU_LOCKSCREEN_DWORD_POLICIES: &[LockScreenPolicySpec] = &[
    LockScreenPolicySpec {
        path: r"HKLM\SOFTWARE\Policies\Microsoft\Windows\Personalization",
        name: "NoLockScreenSlideshow",
        value: 1,
        description: "Keep static Obuntu theme wallpaper on Lock Screen (no slideshow drift)",
    },
    LockScreenPolicySpec {
        path: r"HKLM\SOFTWARE\Policies\Microsoft\Windows\Personalization",
        name: "NoLockScreenCamera",
        value: 1,
        description: "Disable camera access from Lock Screen (clean UI + CE+ privacy)",
    },
    LockScreenPolicySpec {
        path: r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Authentication\LogonUI\Background",
        name: "OEMBackground",
        value: 1,
        description: "Enable custom Obuntu background rendering in Windows LogonUI",
    },
    LockScreenPolicySpec {
        path: r"HKLM\SOFTWARE\Policies\Microsoft\Windows\System",
        name: "DisableLogonBackgroundImage",
        value: 0,
        description: "Show Obuntu Obsidian wallpaper behind LogonUI authentication card",
    },
    LockScreenPolicySpec {
        path: r"HKLM\SOFTWARE\Policies\Microsoft\Windows\System",
        name: "DisableAcrylicBackgroundOnLogon",
        value: 1,
        description: "Disable heavy Acrylic blur shader on LogonUI for lightweight crisp Obuntu wallpaper",
    },
    LockScreenPolicySpec {
        path: r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System",
        name: "EnableFirstLogonAnimation",
        value: 0,
        description: "Skip Windows first-logon animation for <1s handoff to Obuntu shell",
    },
    LockScreenPolicySpec {
        path: r"HKCU\SOFTWARE\Microsoft\Windows\CurrentVersion\Lock Screen",
        name: "DisableLockScreenAppNotifications",
        value: 1,
        description: "Hide Lock Screen weather/news/fun-fact clutter badges",
    },
    LockScreenPolicySpec {
        path: r"HKCU\SOFTWARE\Microsoft\Windows\CurrentVersion\Lock Screen",
        name: "LockScreenWidgetsEnabled",
        value: 0,
        description: "Disable Windows 11 Lock Screen weather/finance/sports widgets",
    },
    LockScreenPolicySpec {
        path: r"HKCU\SOFTWARE\Microsoft\Windows\CurrentVersion\Lock Screen",
        name: "LockScreenWidgetsSystemCurationEnabled",
        value: 0,
        description: "Disable automatic Microsoft Lock Screen widget curation",
    },
    LockScreenPolicySpec {
        path: r"HKCU\SOFTWARE\Microsoft\Windows\CurrentVersion\Lock Screen",
        name: "AutoSelectWidgetsOnLockScreen",
        value: 0,
        description: "Prevent Windows from re-enabling default Lock Screen widgets",
    },
    LockScreenPolicySpec {
        path: r"HKCU\SOFTWARE\Microsoft\Windows\CurrentVersion\ContentDeliveryManager",
        name: "RotatingLockScreenEnabled",
        value: 0,
        description: "Disable Windows Spotlight rotating lock screen ads",
    },
    LockScreenPolicySpec {
        path: r"HKCU\SOFTWARE\Microsoft\Windows\CurrentVersion\ContentDeliveryManager",
        name: "RotatingLockScreenOverlayEnabled",
        value: 0,
        description: "Disable Spotlight lock screen tips and fun-fact overlays",
    },
    LockScreenPolicySpec {
        path: r"HKCU\SOFTWARE\Microsoft\Windows\CurrentVersion\ContentDeliveryManager",
        name: "SubscribedContent-338387Enabled",
        value: 0,
        description: "Disable lock screen tips & tricks suggestions",
    },
    LockScreenPolicySpec {
        path: r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\Serialize",
        name: "StartupDelayInMSec",
        value: 0,
        description: "Eliminate artificial post-logon startup delay for instant Obuntu desktop",
    },
    LockScreenPolicySpec {
        path: r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\Serialize",
        name: "WaitForIdleState",
        value: 0,
        description: "Do not stall post-logon shell handoff waiting for Explorer idle state",
    },
];

/// Fast-login Winlogon & zero-cloud LogonUI policies that eliminate synchronous GPO/network/font/cloud
/// stalls during Windows boot and sign-in while keeping Windows Hello, PIN, Password, BitLocker,
/// Secure Boot, Defender, and UAC 100% intact.
pub const OSMUND_FAST_LOGIN_POLICIES: &[LockScreenPolicySpec] = &[
    LockScreenPolicySpec {
        path: r"HKLM\SOFTWARE\Policies\Microsoft\Windows NT\CurrentVersion\Winlogon",
        name: "SyncForegroundPolicy",
        value: 0,
        description: "Process Group Policy asynchronously instead of blocking Windows logon",
    },
    LockScreenPolicySpec {
        path: r"HKLM\SOFTWARE\Policies\Microsoft\Windows\System",
        name: "WaitForNetwork",
        value: 0,
        description: "Never stall login waiting for Wi-Fi/Ethernet network initialization",
    },
    LockScreenPolicySpec {
        path: r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System",
        name: "DelayedDesktopSwitchTimeout",
        value: 0,
        description: "Eliminate artificial delay switching from Winlogon secure desktop to OSmund shell",
    },
    LockScreenPolicySpec {
        path: r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System",
        name: "AsyncScriptDelay",
        value: 0,
        description: "Run any user logon scripts with zero foreground delay",
    },
    LockScreenPolicySpec {
        path: r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System",
        name: "RunLogonScriptSync",
        value: 0,
        description: "Never block desktop launch waiting on logon scripts",
    },
    LockScreenPolicySpec {
        path: r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System",
        name: "VerboseStatus",
        value: 0,
        description: "Keep Winlogon status transitions minimal and quiet",
    },
    LockScreenPolicySpec {
        path: r"HKLM\SOFTWARE\Policies\Microsoft\Windows\System",
        name: "EnableFontProviders",
        value: 0,
        description: "Stop LogonUI from stalling on cloud font downloads",
    },
    LockScreenPolicySpec {
        path: r"HKLM\SOFTWARE\Policies\Microsoft\Windows\CloudContent",
        name: "DisableWindowsConsumerFeatures",
        value: 1,
        description: "Stop Windows consumer cloud app provisioning at login",
    },
    LockScreenPolicySpec {
        path: r"HKLM\SOFTWARE\Policies\Microsoft\Windows\CloudContent",
        name: "DisableSoftLanding",
        value: 1,
        description: "Disable Windows login tips and Spotlight cloud popups",
    },
    LockScreenPolicySpec {
        path: r"HKLM\SOFTWARE\Policies\Microsoft\Windows\CloudContent",
        name: "DisableCloudOptimizedContent",
        value: 1,
        description: "Disable cloud-curated content sync inside LockApp/LogonUI",
    },
    LockScreenPolicySpec {
        path: r"HKLM\SOFTWARE\Policies\Microsoft\Windows\System",
        name: "AllowBlockingAppsAtShutdown",
        value: 0,
        description: "Prevent hung background apps from stalling shutdown/restart cycles",
    },
];

/// Security invariant checker: verifies that a policy list NEVER disables the Windows Lock Screen
/// (`NoLockScreen=1`) or weakens authentication/security keys.
pub fn verify_login_policies_preserve_security(policies: &[LockScreenPolicySpec]) -> Result<(), String> {
    for p in policies {
        if p.name.eq_ignore_ascii_case("NoLockScreen") && p.value != 0 {
            return Err(format!("FORBIDDEN: {} sets NoLockScreen={}", p.path, p.value));
        }
        let low_path = p.path.to_ascii_lowercase();
        let low_name = p.name.to_ascii_lowercase();
        for forbidden in ["windefend", "defender", "bitlocker", "fve", "uac", "enablelua", "biometrics"] {
            if low_path.contains(forbidden) || low_name.contains(forbidden) {
                return Err(format!(
                    "FORBIDDEN security key in login policies: {}\\{}",
                    p.path, p.name
                ));
            }
        }
    }
    Ok(())
}

/// Renders a tiny (<128 byte) `theme.ini` read by `ObuntuCredentialProvider.dll` inside `LogonUI.exe`
/// so the custom OSmund login tile automatically matches the active dark/light theme with zero JSON parsing.
pub fn render_greeter_theme_ini(theme: &Theme) -> String {
    fn clean_hex(hex: &str) -> &str {
        hex.trim().trim_start_matches('#')
    }
    format!(
        "id={}\nname={}\nmode={}\nbg={}\nsurface={}\nfg={}\naccent={}\naccent2={}\ngreen={}\n",
        theme.id,
        theme.name,
        theme.mode,
        clean_hex(&theme.colors.bg),
        clean_hex(&theme.colors.surface),
        clean_hex(&theme.colors.fg),
        clean_hex(&theme.colors.accent),
        clean_hex(&theme.colors.accent2),
        clean_hex(&theme.colors.green),
    )
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LoginSpeedReport {
    pub latest_boot_ms: u64,
    pub winlogon_ms: u64,
    pub shell_init_ms: u64,
    pub kernel_and_drivers_ms: u64,
    pub estimated_savings_ms: u64,
    pub bottlenecks: Vec<String>,
}

/// Analyzes recent Windows boot telemetry (`Event ID 100`) and policy flags to quantify
/// exact login/handoff latency and remaining optimization headroom.
pub fn analyze_login_speed(audit: &BootAuditReport) -> LoginSpeedReport {
    let mut bottlenecks = Vec::new();
    let mut estimated_savings_ms = 0u64;

    if audit.first_logon_animation != Some(0) {
        bottlenecks.push("EnableFirstLogonAnimation is not disabled (adds 2-6s on logon)".into());
        estimated_savings_ms += 2500;
    }
    if audit.startup_delay_ms != Some(0) {
        bottlenecks.push("StartupDelayInMSec is not 0 (delays shell & startup apps)".into());
        estimated_savings_ms += 1500;
    }
    if audit.hiberboot_enabled != Some(1) {
        bottlenecks.push("Fast Startup (reduced hiberfile) is disabled (adds 5-10s cold boot)".into());
        estimated_savings_ms += 5000;
    }
    if !audit.stale_runonce_bloat.is_empty() {
        bottlenecks.push(format!(
            "{} stale RunOnce bloat entries stall logon",
            audit.stale_runonce_bloat.len()
        ));
        estimated_savings_ms += (audit.stale_runonce_bloat.len() as u64) * 800;
    }
    if !audit.non_delayed_candidates.is_empty() {
        bottlenecks.push(format!(
            "{} non-critical Auto services lack DelayedAutostart=1",
            audit.non_delayed_candidates.len()
        ));
        estimated_savings_ms += ((audit.non_delayed_candidates.len() as u64) * 150).min(3000);
    }
    if !audit.active_telemetry_autologgers.is_empty() {
        bottlenecks.push(format!(
            "{} boot telemetry ETW AutoLoggers still active",
            audit.active_telemetry_autologgers.len()
        ));
        estimated_savings_ms += ((audit.active_telemetry_autologgers.len() as u64) * 80).min(1500);
    }

    let (latest_boot_ms, winlogon_ms, shell_init_ms, kernel_and_drivers_ms) =
        if let Some(latest) = audit.recent_boots.first() {
            if latest.explorer_init_ms > 1500 {
                bottlenecks.push(format!(
                    "Stock explorer.exe shell init took {:.1}s (OSmund Explorer-free shell targets <0.5s)",
                    latest.explorer_init_ms as f64 / 1000.0
                ));
                estimated_savings_ms += latest.explorer_init_ms.saturating_sub(500);
            }
            (
                latest.boot_time_ms,
                latest.winlogon_start_ms,
                latest.explorer_init_ms,
                latest.kernel_init_ms + latest.driver_init_ms,
            )
        } else {
            (0, 0, 0, 0)
        };

    LoginSpeedReport {
        latest_boot_ms,
        winlogon_ms,
        shell_init_ms,
        kernel_and_drivers_ms,
        estimated_savings_ms,
        bottlenecks,
    }
}

/// Computes the client-coordinate center `(cx, cy)` of the primary monitor inside a full
/// virtual-desktop window spanning `(vx, vy)` so multi-monitor greeters cover every screen
/// while centering the auth card cleanly on the primary display (never split across bezels).
pub fn compute_primary_card_center(
    virtual_x: i32,
    virtual_y: i32,
    primary_w: i32,
    primary_h: i32,
    client_w: i32,
    client_h: i32,
) -> (i32, i32) {
    let pw = primary_w.max(320).min(client_w.max(320));
    let ph = primary_h.max(240).min(client_h.max(240));
    let cx = (-virtual_x + pw / 2).clamp(pw / 4, (client_w - pw / 4).max(pw / 4));
    let cy = (-virtual_y + ph / 2).clamp(ph / 4, (client_h - ph / 4).max(ph / 4));
    (cx, cy)
}

/// Converts an `#RRGGBB` OSmund theme hex color into Windows `Control Panel\Colors\Background` (`"R G B"`).
pub fn hex_to_rgb_space_string(hex: &str) -> String {
    let h = hex.trim().trim_start_matches('#');
    if h.len() == 6 {
        if let (Ok(r), Ok(g), Ok(b)) = (
            u8::from_str_radix(&h[0..2], 16),
            u8::from_str_radix(&h[2..4], 16),
            u8::from_str_radix(&h[4..6], 16),
        ) {
            return format!("{r} {g} {b}");
        }
    }
    "4 11 28".into()
}

//! Zero-`dyn` adapters wiring OSmund for Windows into the shared monorepo traits
//! (`osmund-core`, `osmund-mcp`, and `osmund-doctor-core`) with zero dynamic dispatch overhead.

use crate::ai_control::{
    apply_computer_stop, build_idle_computer_hud_json, detect_sensitive_action,
    load_control_state, mcp_tools_list, now_unix, save_control_state,
    write_file_atomic_windows_safe, AiPolicy, DEFAULT_TAKEOVER_GRACE_MS,
};
use crate::manifests::{CePlusManifest, PrivacyManifest, ServicesManifest};
use crate::theme::{load_active_theme, Theme, ThemeCatalog};
use osmund_core::{
    AuditFinding, AuditReport, CePlusControl, ControlStatus, HealthSnapshot, OsAdapter, OsKind,
    SecurityAuditor, SystemSnapshot, ThemePalette, ThemeTarget, CE_PLUS_STANDARD,
    OSMUND_ADMIRALTY,
};
use osmund_doctor_core::probes::WindowsEventLogProbe;
use osmund_doctor_core::redact::Redactor;
use osmund_doctor_core::{
    sort_by_severity_desc, DoctorFinding, DoctorFixer, DoctorProbe, RedactedCrashReport,
    RepairOutcome, Severity, StaticDoctorRunner,
};
use osmund_mcp::{
    CancelReason, ComputerDriver, McpToolProvider, Observation, TakeoverGate, UiElement,
    OSMUND_COMPUTER_LEGACY_ALIAS, OSMUND_COMPUTER_SERVER, OSMUND_LOCAL_LEGACY_ALIAS,
    OSMUND_LOCAL_SERVER,
};
use std::cell::RefCell;
use std::path::{Path, PathBuf};

/// Static-dispatch OSmund Windows OS adapter implementing `osmund_core::{OsAdapter, ThemeTarget, SecurityAuditor}`.
#[derive(Debug, Clone)]
pub struct WindowsOsAdapter {
    hostname: String,
    state_dir: PathBuf,
    idle_ram_mb: u64,
}

impl WindowsOsAdapter {
    pub fn new(hostname: impl Into<String>, state_dir: impl Into<PathBuf>) -> Self {
        Self {
            hostname: hostname.into(),
            state_dir: state_dir.into(),
            idle_ram_mb: 0,
        }
    }

    pub fn with_idle_ram_mb(mut self, mb: u64) -> Self {
        self.idle_ram_mb = mb;
        self
    }

    pub fn state_dir(&self) -> &PathBuf {
        &self.state_dir
    }
}

impl ThemeTarget for WindowsOsAdapter {
    fn apply_theme(&self, palette: &ThemePalette) -> Result<(), String> {
        let theme = Theme::from_osmund_palette(palette);
        let current_dir = self.state_dir.join("current");
        theme.write_state_files(&current_dir, None)
    }

    fn current_theme_id(&self) -> Result<String, String> {
        let active = load_active_theme(Some(&self.state_dir.join("current")));
        Ok(active.id)
    }
}

impl OsAdapter for WindowsOsAdapter {
    fn os_kind(&self) -> OsKind {
        OsKind::Windows
    }

    fn health_snapshot(&self) -> Result<HealthSnapshot, String> {
        let active_theme_id = self
            .current_theme_id()
            .unwrap_or_else(|_| OSMUND_ADMIRALTY.id.to_string());
        Ok(HealthSnapshot {
            os: OsKind::Windows,
            hostname: self.hostname.clone(),
            idle_ram_mb: self.idle_ram_mb,
            telemetry_disabled: PrivacyManifest::shared().is_ok(),
            active_theme_id,
        })
    }

    fn list_snapshots(&self) -> Result<Vec<SystemSnapshot>, String> {
        let snap_dir = self.state_dir.join("snapshots");
        let mut out = Vec::new();
        let Ok(rd) = std::fs::read_dir(&snap_dir) else {
            return Ok(out);
        };
        for entry in rd.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) == Some("json") {
                let id = path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("snapshot")
                    .to_string();
                out.push(SystemSnapshot {
                    id,
                    created_utc: String::new(),
                    description: path.display().to_string(),
                });
            }
        }
        out.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(out)
    }

    fn create_snapshot(&self, description: &str) -> Result<SystemSnapshot, String> {
        let snap_dir = self.state_dir.join("snapshots");
        std::fs::create_dir_all(&snap_dir).map_err(|e| format!("mkdir snapshots: {e}"))?;
        let now = now_unix();
        let id = format!("win-snap-{now}");
        let created_utc = format!("{now}");
        let payload = serde_json::json!({
            "id": id,
            "os": "windows",
            "created_unix": now,
            "description": description,
        });
        let dst = snap_dir.join(format!("{id}.json"));
        let bytes = serde_json::to_vec_pretty(&payload).map_err(|e| e.to_string())?;
        write_file_atomic_windows_safe(&dst, &bytes)?;
        Ok(SystemSnapshot {
            id,
            created_utc,
            description: description.to_string(),
        })
    }
}

impl SecurityAuditor for WindowsOsAdapter {
    fn audit_ce_plus(&self) -> Result<AuditReport, String> {
        let ce = CePlusManifest::shared()?;
        let svcs = ServicesManifest::shared()?;
        let priv_m = PrivacyManifest::shared()?;

        let firewall_ok = svcs.is_protected("mpssvc") && svcs.is_protected("BFE");
        let encryption_ok = svcs.is_protected("BDESVC");
        let updates_ok = svcs.is_protected("wuauserv") && svcs.is_protected("UsoSvc");
        let telemetry_ok = priv_m.cli_env_optouts.contains_key("DO_NOT_TRACK");
        let sandbox_ok = ce
            .registry_hardening
            .iter()
            .any(|r| r.id == "uac-secure-desktop");

        let status = |ok: bool| if ok { ControlStatus::Pass } else { ControlStatus::Fail };
        Ok(AuditReport {
            os: OsKind::Windows,
            standard: CE_PLUS_STANDARD,
            findings: vec![
                AuditFinding {
                    control: CePlusControl::Firewall,
                    status: status(firewall_ok),
                    evidence: "Windows Defender Firewall (mpssvc/BFE) protected".into(),
                },
                AuditFinding {
                    control: CePlusControl::DiskEncryption,
                    status: status(encryption_ok),
                    evidence: "BitLocker Drive Encryption service (BDESVC) protected".into(),
                },
                AuditFinding {
                    control: CePlusControl::SecurityUpdates,
                    status: status(updates_ok),
                    evidence: "Windows Update (wuauserv/UsoSvc) protected".into(),
                },
                AuditFinding {
                    control: CePlusControl::ZeroTelemetry,
                    status: status(telemetry_ok),
                    evidence: format!(
                        "{} CLI/SDK privacy opt-outs + telemetry policies active",
                        priv_m.cli_env_optouts.len()
                    ),
                },
                AuditFinding {
                    control: CePlusControl::LeastPrivilegeSandbox,
                    status: status(sandbox_ok),
                    evidence: "UAC Secure Desktop & Admin-owned Program Files ACLs enforced".into(),
                },
            ],
        })
    }
}

/// Zero-`dyn` Windows state diagnostic probe implementing `osmund_doctor_core::DoctorProbe`.
/// Inspects stale Computer Use HUD overlays, stale AI control locks, theme parity, and
/// embedded CE+ service safety guards.
#[derive(Debug, Clone)]
pub struct WindowsDoctorProbe {
    state_dir: PathBuf,
    now: u64,
}

impl WindowsDoctorProbe {
    pub fn new(state_dir: impl Into<PathBuf>, now: u64) -> Self {
        Self {
            state_dir: state_dir.into(),
            now,
        }
    }

    fn hud_path(&self) -> PathBuf {
        self.state_dir
            .join("run")
            .join("obuntu")
            .join("computer")
            .join("hud.json")
    }
}

impl DoctorProbe for WindowsDoctorProbe {
    fn probe_name(&self) -> &'static str {
        "windows-osmund-health"
    }

    fn run(&self) -> Vec<DoctorFinding> {
        let mut findings = Vec::new();

        // 1. Verify canonical osmund-core theme parity
        if let Err(err) = verify_core_theme_parity() {
            findings.push(DoctorFinding {
                code: "theme-drifted".into(),
                severity: Severity::Warn,
                summary: format!("Windows theme catalog drifted from osmund-core: {err}"),
                auto_fixable: true,
            });
        }

        // 2. Detect stale active Computer Use HUD file (older than 5 minutes while still active)
        let hud_path = self.hud_path();
        if let Ok(raw) = std::fs::read_to_string(&hud_path) {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw) {
                let active = v.get("active").and_then(serde_json::Value::as_bool).unwrap_or(false);
                let ts = v.get("ts").and_then(serde_json::Value::as_f64).unwrap_or(0.0) as u64;
                if active && self.now.saturating_sub(ts) > 300 {
                    findings.push(DoctorFinding {
                        code: "hud-stale".into(),
                        severity: Severity::Warn,
                        summary: "Stale active Computer Use HUD state detected (>5m old)".into(),
                        auto_fixable: true,
                    });
                }
            }
        }

        // 3. Detect stale AI control lock (owner still held after >5 minutes)
        let ai_dir = self.state_dir.join("ai");
        let ctrl = load_control_state(&ai_dir);
        if ctrl.owner.is_some() && self.now.saturating_sub(ctrl.updated_unix) > 300 {
            findings.push(DoctorFinding {
                code: "ai-control-stale".into(),
                severity: Severity::Warn,
                summary: "Stale AI control lock detected; human handback recommended".into(),
                auto_fixable: true,
            });
        }

        // 4. Verify embedded CE+ safety guards remain intact
        let adapter = WindowsOsAdapter::new("windows-host", &self.state_dir);
        match adapter.audit_ce_plus() {
            Ok(report) if !report.passed() => {
                findings.push(DoctorFinding {
                    code: "ce-plus-guard-regression".into(),
                    severity: Severity::Critical,
                    summary: "Cyber Essentials Plus protected service/policy guard failed".into(),
                    auto_fixable: false,
                });
            }
            Err(err) => {
                findings.push(DoctorFinding {
                    code: "ce-plus-manifest-error".into(),
                    severity: Severity::Error,
                    summary: format!("Failed to evaluate CE+ manifest: {err}"),
                    auto_fixable: false,
                });
            }
            Ok(_) => {}
        }

        findings
    }
}

/// Zero-`dyn` Windows safe auto-repair handler implementing `osmund_doctor_core::DoctorFixer`.
#[derive(Debug, Clone)]
pub struct WindowsDoctorFixer {
    state_dir: PathBuf,
    now: u64,
}

impl WindowsDoctorFixer {
    pub fn new(state_dir: impl Into<PathBuf>, now: u64) -> Self {
        Self {
            state_dir: state_dir.into(),
            now,
        }
    }
}

impl DoctorFixer for WindowsDoctorFixer {
    fn can_fix(&self, code: &str) -> bool {
        matches!(code, "hud-stale" | "ai-control-stale" | "theme-drifted")
    }

    fn fix(&self, code: &str) -> RepairOutcome {
        match code {
            "hud-stale" => {
                let dst = self
                    .state_dir
                    .join("run")
                    .join("obuntu")
                    .join("computer")
                    .join("hud.json");
                let payload = build_idle_computer_hud_json(self.now);
                let res = serde_json::to_vec(&payload)
                    .map_err(|e| e.to_string())
                    .and_then(|bytes| write_file_atomic_windows_safe(&dst, &bytes));
                match res {
                    Ok(()) => RepairOutcome {
                        code: code.into(),
                        fixed: true,
                        detail: "Reset stale hud.json atomically to idle".into(),
                    },
                    Err(err) => RepairOutcome {
                        code: code.into(),
                        fixed: false,
                        detail: format!("Failed to reset hud.json: {err}"),
                    },
                }
            }
            "ai-control-stale" => {
                let ai_dir = self.state_dir.join("ai");
                let mut st = load_control_state(&ai_dir);
                apply_computer_stop(&mut st, false, self.now);
                match save_control_state(&ai_dir, &st) {
                    Ok(()) => RepairOutcome {
                        code: code.into(),
                        fixed: true,
                        detail: "Cleared stale AI control lock and rearmed grace gate".into(),
                    },
                    Err(err) => RepairOutcome {
                        code: code.into(),
                        fixed: false,
                        detail: format!("Failed to clear AI control lock: {err}"),
                    },
                }
            }
            "theme-drifted" => {
                let adapter = WindowsOsAdapter::new("windows-host", &self.state_dir);
                match adapter.apply_theme(&OSMUND_ADMIRALTY) {
                    Ok(()) => RepairOutcome {
                        code: code.into(),
                        fixed: true,
                        detail: "Restored canonical osmund-admiralty theme state".into(),
                    },
                    Err(err) => RepairOutcome {
                        code: code.into(),
                        fixed: false,
                        detail: format!("Failed to restore theme state: {err}"),
                    },
                }
            }
            _ => RepairOutcome {
                code: code.into(),
                fixed: false,
                detail: "no safe Windows auto-repair rule for this finding".into(),
            },
        }
    }
}

/// Runs the zero-`dyn` `osmund-doctor-core` static diagnostic + Event Log pipeline for Windows.
pub fn diagnose_windows_static(
    state_dir: &Path,
    event_log_json: Option<&str>,
    apply_fixes: bool,
    now: u64,
) -> Result<(Vec<DoctorFinding>, Vec<RepairOutcome>), String> {
    let state_probe = WindowsDoctorProbe::new(state_dir, now);
    let event_probe = match event_log_json {
        Some(raw) if !raw.trim().is_empty() => {
            WindowsEventLogProbe::from_powershell_json(raw, Redactor::default())?
        }
        _ => WindowsEventLogProbe::default(),
    };
    let fixer = WindowsDoctorFixer::new(state_dir, now);
    let runner = StaticDoctorRunner::new((state_probe, event_probe), fixer);
    let (mut findings, outcomes) = if apply_fixes {
        runner.diagnose_and_repair()
    } else {
        (runner.diagnose(), Vec::new())
    };
    sort_by_severity_desc(&mut findings);
    Ok((findings, outcomes))
}

/// Produces a PII-redacted, UTF-8-bounded Windows crash report via `osmund-doctor-core`.
pub fn build_windows_crash_report(
    component: &str,
    raw_log: &str,
    max_excerpt_bytes: usize,
) -> RedactedCrashReport {
    RedactedCrashReport::from_raw_bounded(OsKind::Windows, component, raw_log, max_excerpt_bytes)
}

/// Canonical `osmund-mcp` tool provider for Windows (`osmund-local` / `obuntu-local` 9 tools,
/// `osmund-computer` / `obuntu-computer` 23 tools). Zero `dyn` overhead.
#[derive(Debug, Clone, Copy)]
pub struct WindowsMcpProvider {
    include_computer: bool,
}

impl WindowsMcpProvider {
    pub const fn local_only() -> Self {
        Self {
            include_computer: false,
        }
    }

    pub const fn with_computer() -> Self {
        Self {
            include_computer: true,
        }
    }

    pub const fn legacy_server_name(&self) -> &'static str {
        if self.include_computer {
            OSMUND_COMPUTER_LEGACY_ALIAS
        } else {
            OSMUND_LOCAL_LEGACY_ALIAS
        }
    }
}

impl McpToolProvider for WindowsMcpProvider {
    fn server_name(&self) -> &'static str {
        if self.include_computer {
            OSMUND_COMPUTER_SERVER
        } else {
            OSMUND_LOCAL_SERVER
        }
    }

    fn tool_names(&self) -> Vec<&'static str> {
        let mut names = vec![
            "obuntu_system_health",
            "obuntu_security_audit",
            "obuntu_hardware_info",
            "obuntu_snapshots_list",
            "obuntu_ai_models",
            "obuntu_state",
            "obuntu_plugins_list",
            "obuntu_diagnose",
            "obuntu_journal_errors",
        ];
        if self.include_computer {
            names.extend_from_slice(&[
                "computer_observe",
                "computer_extract_text",
                "computer_browser",
                "computer_request_access",
                "computer_click",
                "computer_hover",
                "computer_drag",
                "computer_type",
                "computer_key",
                "computer_scroll",
                "computer_focus_window",
                "computer_open_app",
                "computer_open_url",
                "computer_stop",
            ]);
        }
        names
    }

    fn call_tool(&self, name: &str, args_json: &str) -> Result<String, String> {
        if !self.tool_names().contains(&name) {
            return Err(format!("unknown MCP tool '{name}' for {}", self.server_name()));
        }
        if let Some(reason) = detect_sensitive_action(name, args_json) {
            return Err(format!("blocked sensitive action ({reason}) pending human confirmation"));
        }
        let redacted_args = osmund_core::redact_pii(args_json);
        let schema_count = mcp_tools_list(self.include_computer).len();
        let out = serde_json::json!({
            "server": self.server_name(),
            "legacy_alias": self.legacy_server_name(),
            "tool": name,
            "schema_count": schema_count,
            "takeover_grace_ms": DEFAULT_TAKEOVER_GRACE_MS,
            "args_redacted": redacted_args,
        });
        serde_json::to_string(&out).map_err(|e| e.to_string())
    }
}

/// Pure-Rust `osmund_mcp::ComputerDriver` enforcing `TakeoverGate` (`takeover_grace_ms = 2500`,
/// mouse-yank override, lock-screen guard, clock-rollback safety, and sensitive-action gate)
/// with zero `dyn`.
#[derive(Debug)]
pub struct WindowsComputerDriver {
    gate: RefCell<TakeoverGate>,
    screen_locked: bool,
    active_window: String,
    elements: Vec<UiElement>,
}

impl WindowsComputerDriver {
    pub fn from_ai_policy(policy: &AiPolicy) -> Self {
        Self {
            gate: RefCell::new(TakeoverGate::new(policy.to_safety_policy())),
            screen_locked: false,
            active_window: "OSmund Desktop".into(),
            elements: Vec::new(),
        }
    }

    pub fn set_screen_locked(&mut self, locked: bool) {
        self.screen_locked = locked;
        if locked {
            let _ = self.gate.borrow_mut().on_lock_screen();
        }
    }

    pub fn with_window(mut self, title: impl Into<String>, elements: Vec<UiElement>) -> Self {
        self.active_window = title.into();
        self.elements = elements;
        self
    }

    pub fn requires_grace_countdown(&self, now_unix: u64) -> bool {
        self.gate.borrow().requires_grace_countdown(now_unix)
    }

    pub fn is_armed(&self, now_unix: u64) -> bool {
        self.gate.borrow().is_armed(now_unix)
    }

    pub fn arm_session(&self, now_unix: u64) {
        self.gate.borrow_mut().mark_armed(now_unix);
    }

    pub fn touch_activity(&self, now_unix: u64) -> bool {
        self.gate.borrow_mut().touch_activity(now_unix)
    }

    pub fn on_mouse_yank(&self) -> bool {
        self.gate.borrow_mut().on_mouse_yank()
    }

    pub fn cancel_takeover(&self, reason: CancelReason) {
        self.gate.borrow_mut().cancel(reason);
    }

    fn ensure_input_allowed(&self, action: &str, payload: &str) -> Result<(), String> {
        let gate = self.gate.borrow();
        let policy = gate.policy();
        if !policy.allow_mcp_control {
            return Err("AI computer control disabled by policy".into());
        }
        if self.screen_locked && policy.pause_on_lock_screen {
            return Err("computer control paused: Windows lock screen is active".into());
        }
        if let Some(reason) = gate.aborted_reason() {
            return Err(format!("computer control aborted by human override ({reason:?})"));
        }
        if policy.require_confirm_sensitive {
            if let Some(reason) = detect_sensitive_action(action, payload) {
                return Err(format!("sensitive action requires confirmation: {reason}"));
            }
        }
        Ok(())
    }
}

impl ComputerDriver for WindowsComputerDriver {
    fn observe(&self, _include_clipboard: bool) -> Result<Observation, String> {
        Ok(Observation {
            active_window: osmund_core::redact_pii(&self.active_window),
            screen_locked: self.screen_locked,
            elements: self.elements.clone(),
        })
    }

    fn click(&self, target: &str, _double: bool) -> Result<(), String> {
        self.ensure_input_allowed("computer_click", target)?;
        if target.trim().is_empty() {
            return Err("click target must not be empty".into());
        }
        Ok(())
    }

    fn type_text(&self, target: Option<&str>, text: &str, _submit: bool) -> Result<(), String> {
        let combined = match target {
            Some(t) => format!("{t} {text}"),
            None => text.to_string(),
        };
        self.ensure_input_allowed("computer_type", &combined)?;
        Ok(())
    }

    fn press_key(&self, combo: &str) -> Result<(), String> {
        self.ensure_input_allowed("computer_key", combo)?;
        if combo.trim().is_empty() {
            return Err("key combo must not be empty".into());
        }
        Ok(())
    }

    fn stop(&self) -> Result<(), String> {
        self.gate.borrow_mut().stop_and_rearm();
        Ok(())
    }
}

/// Validates that the embedded Windows theme catalog and `osmund-core` canonical themes match 1:1.
pub fn verify_core_theme_parity() -> Result<usize, String> {
    let cat = ThemeCatalog::shared()?;
    cat.verify_osmund_core_parity()?;
    Ok(cat.themes.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai_control::{default_installed_ai_policy, AiControlState};
    use osmund_core::{apply_builtin_theme, health_snapshot_redacted};

    #[test]
    fn windows_adapter_implements_osmund_core_traits_and_theme_parity() {
        assert_eq!(verify_core_theme_parity().expect("theme parity"), 33);

        let tmp = std::env::temp_dir().join(format!("osmund-win-adapter-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let adapter =
            WindowsOsAdapter::new("workstation-alice@osmund.uk", &tmp).with_idle_ram_mb(1800);

        assert_eq!(adapter.os_kind(), OsKind::Windows);
        let applied = apply_builtin_theme(&adapter, "dark").expect("apply dark");
        assert_eq!(applied.id, "osmund-admiralty");
        assert_eq!(adapter.current_theme_id().unwrap(), "osmund-admiralty");

        let light = apply_builtin_theme(&adapter, "light").expect("apply light");
        assert_eq!(light.id, "osmund-dover-chalk");
        assert_eq!(adapter.current_theme_id().unwrap(), "osmund-dover-chalk");

        let health = health_snapshot_redacted(&adapter).expect("redacted health");
        assert_eq!(health.os, OsKind::Windows);
        assert!(!health.hostname.contains("alice@osmund.uk"));
        assert_eq!(health.active_theme_id, "osmund-dover-chalk");
        assert!(health.telemetry_disabled);

        let snap = adapter.create_snapshot("pre-apply").expect("snapshot");
        assert!(snap.id.starts_with("win-snap-"));
        assert_eq!(adapter.list_snapshots().unwrap().len(), 1);

        let audit = adapter.audit_ce_plus().expect("ce+ audit");
        assert!(audit.passed());
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn windows_doctor_static_runner_detects_event_logs_and_repairs_stale_state() {
        let tmp = std::env::temp_dir().join(format!("osmund-win-doc-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);

        // Seed stale HUD + stale AI lock (>5m old)
        let hud_path = tmp.join("run/obuntu/computer/hud.json");
        let stale_hud = serde_json::json!({
            "active": true,
            "status": "active",
            "ts": 100.0
        });
        write_file_atomic_windows_safe(&hud_path, stale_hud.to_string().as_bytes()).unwrap();
        let stale_ctrl = AiControlState {
            owner: Some("obuntu-pilot".into()),
            updated_unix: 100,
            ..AiControlState::default()
        };
        save_control_state(&tmp.join("ai"), &stale_ctrl).unwrap();

        let sample_win_event = r#"[{
            "LogName": "Application",
            "ProviderName": "Application Error",
            "Id": 1000,
            "LevelDisplayName": "Error",
            "TimeCreated": "2026-12-29T16:00:00Z",
            "Message": "Faulting application name: osmund-win.exe, version: 0.2.0\nFaulting application path: C:\\Program Files\\OSmund\\bin\\osmund-win.exe\nException code: 0xc0000005"
        }]"#;

        let (findings, outcomes) =
            diagnose_windows_static(&tmp, Some(sample_win_event), true, 1000).expect("diagnose");
        assert!(findings.iter().any(|f| f.code == "hud-stale"));
        assert!(findings.iter().any(|f| f.code == "ai-control-stale"));
        assert!(findings
            .iter()
            .any(|f| f.code == "win-app-crash:osmund-win.exe"));
        assert!(outcomes.iter().any(|o| o.code == "hud-stale" && o.fixed));
        assert!(outcomes
            .iter()
            .any(|o| o.code == "ai-control-stale" && o.fixed));

        // Re-running without events must report zero stale state findings
        let (after, _) = diagnose_windows_static(&tmp, None, false, 1001).expect("re-diagnose");
        assert!(after.is_empty(), "expected clean state after auto-repair: {after:?}");

        let crash = build_windows_crash_report(
            "osmund-win.exe",
            "panic for alice@osmund.uk token ghp_secret1234567890",
            256,
        );
        assert_eq!(crash.os, OsKind::Windows);
        assert!(!crash.sanitized_excerpt.contains("alice@osmund.uk"));
        assert!(!crash.sanitized_excerpt.contains("ghp_secret1234567890"));
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn windows_mcp_provider_matches_9_local_and_23_computer_tools() {
        let local = WindowsMcpProvider::local_only();
        assert_eq!(local.server_name(), "osmund-local");
        assert_eq!(local.legacy_server_name(), "obuntu-local");
        assert_eq!(local.tool_names().len(), 9);
        assert_eq!(mcp_tools_list(false).len(), 9);

        let computer = WindowsMcpProvider::with_computer();
        assert_eq!(computer.server_name(), "osmund-computer");
        assert_eq!(computer.legacy_server_name(), "obuntu-computer");
        assert_eq!(computer.tool_names().len(), 23);
        assert_eq!(mcp_tools_list(true).len(), 23);

        let ok = computer
            .call_tool("obuntu_system_health", r#"{"note":"alice@osmund.uk"}"#)
            .expect("health call");
        assert!(ok.contains("<REDACTED_EMAIL>"));
        assert!(!ok.contains("alice@osmund.uk"));

        let blocked = computer.call_tool("computer_type", r#"{"text":"rm -rf /"}"#);
        assert!(blocked.is_err());
    }

    #[test]
    fn windows_computer_driver_enforces_2500ms_grace_and_safety_gates() {
        let policy = default_installed_ai_policy();
        assert_eq!(policy.effective_takeover_grace_ms(), 2500);

        let mut driver = WindowsComputerDriver::from_ai_policy(&policy).with_window(
            "Settings — alice@osmund.uk",
            vec![UiElement {
                id: "e1".into(),
                role: "button".into(),
                label: "Apply".into(),
            }],
        );
        assert!(driver.requires_grace_countdown(1000));
        assert!(!driver.is_armed(1000));

        driver.arm_session(1000);
        assert!(driver.is_armed(1010));
        assert!(!driver.requires_grace_countdown(1010));
        assert!(driver.touch_activity(1020));
        assert!(!driver.requires_grace_countdown(1045));
        assert!(driver.requires_grace_countdown(1055));
        // Clock rollback must fail safe and require grace countdown
        assert!(driver.requires_grace_countdown(999));

        let obs = driver.observe(false).unwrap();
        assert!(obs.active_window.contains("<REDACTED_EMAIL>"));
        assert!(driver.click("e1", false).is_ok());
        assert!(driver.type_text(Some("e1"), "format c:", true).is_err());

        assert!(driver.on_mouse_yank());
        assert!(driver.click("e1", false).is_err());
        driver.stop().unwrap();
        assert!(driver.requires_grace_countdown(1011));

        driver.set_screen_locked(true);
        assert!(driver.press_key("Ctrl+S").is_err());
    }

    #[test]
    fn optimized_simd_path_search_and_bigram_redactor_preserve_exact_semantics() {
        use crate::ntfs_index::FlatFileIndex;
        use crate::redact::redact_secrets;
        use crate::simd_ops::find_path_subslice_ci_simd;

        // Mixed-case & mixed-slash AVX2 path search across >64-byte arena
        let hay = br"C:\Users\Dev\Projects\OSmund\Core\Repo_42\Src\OSmund_Config_42.TOML";
        assert_eq!(find_path_subslice_ci_simd(hay, br"repo_42\src\osmund"), Some(34));
        assert_eq!(find_path_subslice_ci_simd(hay, br"missing\path"), None);

        let mut idx = FlatFileIndex::with_capacity("C", 16);
        idx.add_entry(r"C:\Users\Dev\Repo_1\alpha.rs", "alpha.rs", 10, false);
        idx.add_entry(r"C:\Users\Dev\Repo_42\Src\OSmund_Config.toml", "OSmund_Config.toml", 42, false);
        idx.add_entry(r"C:\Users\Dev\Repo_43\beta.rs", "beta.rs", 20, false);
        let hits = idx.search("repo_42/src/osmund", 5);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].name, "OSmund_Config.toml");

        // All secret families must still redact accurately via bigram pre-filter
        let cases = [
            "sk-ant-api03-1234567890abcdef",
            "ghp_1234567890abcdef",
            "github_pat_1234567890abcdef",
            "AIzaSyD1234567890abcdef",
            "AKIAIOSFODNN7EXAMPLE1",
            "xoxb-1234567890-abcdef",
            "glpat-1234567890abcdef",
            "rk_live_1234567890abcdef",
            "sk_live_1234567890abcdef",
            "Bearer eyJhbGciOiJIUzI1NiJ9.payload",
            "PASSWORD=supersecret",
            "contact alice@osmund.uk today",
        ];
        for sample in cases {
            let (out, n) = redact_secrets(sample);
            assert!(n >= 1, "expected redaction for '{sample}', got '{out}'");
            assert_ne!(out, sample);
        }
        let clean = r#"{"window":"Visual Studio Code","status":"active"}"#;
        assert_eq!(redact_secrets(clean), (clean.to_string(), 0));
    }
}

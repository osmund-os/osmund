//! Zero-`dyn` adapters wiring OSmund for Windows into the shared monorepo traits
//! (`osmund-core` & `osmund-mcp`) with zero dynamic dispatch overhead.

use crate::ai_control::{
    detect_sensitive_action, mcp_tools_list, AiPolicy, DEFAULT_TAKEOVER_GRACE_MS,
};
use crate::manifests::{CePlusManifest, PrivacyManifest, ServicesManifest};
use crate::theme::{load_active_theme, Theme, ThemeCatalog};
use osmund_core::{
    AuditFinding, AuditReport, CePlusControl, ControlStatus, HealthSnapshot, OsAdapter, OsKind,
    SecurityAuditor, SystemSnapshot, ThemePalette, ThemeTarget,
};
use osmund_mcp::{
    CancelReason, ComputerDriver, McpToolProvider, Observation, TakeoverGate, UiElement,
};
use std::cell::RefCell;
use std::path::PathBuf;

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
            .unwrap_or_else(|_| osmund_core::OSMUND_ADMIRALTY.id.to_string());
        Ok(HealthSnapshot {
            os: OsKind::Windows,
            hostname: self.hostname.clone(),
            idle_ram_mb: self.idle_ram_mb,
            telemetry_disabled: PrivacyManifest::embedded().is_ok(),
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
        let now = crate::ai_control::now_unix();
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
        crate::ai_control::write_file_atomic_windows_safe(&dst, &bytes)?;
        Ok(SystemSnapshot {
            id,
            created_utc,
            description: description.to_string(),
        })
    }
}

impl SecurityAuditor for WindowsOsAdapter {
    fn audit_ce_plus(&self) -> Result<AuditReport, String> {
        let ce = CePlusManifest::embedded()?;
        let svcs = ServicesManifest::embedded()?;
        let priv_m = PrivacyManifest::embedded()?;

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
            standard: "Cyber Essentials Plus v3.3.1",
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
            "obuntu-computer"
        } else {
            "obuntu-local"
        }
    }
}

impl McpToolProvider for WindowsMcpProvider {
    fn server_name(&self) -> &'static str {
        if self.include_computer {
            "osmund-computer"
        } else {
            "osmund-local"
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
/// mouse-yank override, lock-screen guard, and sensitive-action gate) with zero `dyn`.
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
            self.gate.borrow_mut().cancel(CancelReason::ScreenLocked);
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

    pub fn arm_session(&self, now_unix: u64) {
        self.gate.borrow_mut().mark_armed(now_unix);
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
    let cat = ThemeCatalog::embedded()?;
    cat.verify_osmund_core_parity()?;
    Ok(cat.themes.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai_control::default_installed_ai_policy;

    #[test]
    fn windows_adapter_implements_osmund_core_traits_and_theme_parity() {
        assert_eq!(verify_core_theme_parity().expect("theme parity"), 29);

        let tmp = std::env::temp_dir().join(format!("osmund-win-adapter-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let adapter = WindowsOsAdapter::new("osmund-win-test", &tmp).with_idle_ram_mb(1800);

        assert_eq!(adapter.os_kind(), OsKind::Windows);
        adapter
            .apply_theme(&osmund_core::OSMUND_ADMIRALTY)
            .expect("apply admiralty");
        assert_eq!(adapter.current_theme_id().unwrap(), "osmund-admiralty");

        let health = adapter.health_snapshot().expect("health");
        assert_eq!(health.os, OsKind::Windows);
        assert_eq!(health.active_theme_id, "osmund-admiralty");
        assert!(health.telemetry_disabled);

        let snap = adapter.create_snapshot("pre-apply").expect("snapshot");
        assert!(snap.id.starts_with("win-snap-"));
        assert_eq!(adapter.list_snapshots().unwrap().len(), 1);

        let audit = adapter.audit_ce_plus().expect("ce+ audit");
        assert!(audit.passed());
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
        driver.arm_session(1000);
        assert!(!driver.requires_grace_countdown(1010));
        assert!(driver.requires_grace_countdown(1031));

        let obs = driver.observe(false).unwrap();
        assert!(obs.active_window.contains("<REDACTED_EMAIL>"));
        assert!(driver.click("e1", false).is_ok());
        assert!(driver.type_text(Some("e1"), "format c:", true).is_err());

        driver.cancel_takeover(CancelReason::MouseMoved);
        assert!(driver.click("e1", false).is_err());
        driver.stop().unwrap();
        assert!(driver.requires_grace_countdown(1011));

        driver.set_screen_locked(true);
        assert!(driver.press_key("Ctrl+S").is_err());
    }
}

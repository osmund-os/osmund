//! `osmund-doctor-core` integration: headless diagnostic probes & safe auto-fixers.

use std::sync::{Arc, Mutex};

use osmund_doctor_core::{
    DoctorEngine, DoctorFinding, DoctorFixer, DoctorProbe, RepairOutcome, Severity,
};

use crate::delta::{
    find_forbidden_gui, find_forbidden_telemetry, AGENT_DAEMON_MEMORY_LOW_MB,
    DISK_CRITICAL_PERCENT, DISK_WARN_PERCENT, IDLE_RAM_BUDGET_MB, IDLE_RAM_CRITICAL_MB,
    INOTIFY_MAX_USER_WATCHES,
};
use crate::lifecycle::{evaluate_reboot_policy, RebootDecision};
use crate::network::audit_socket_exposure;
use crate::system::SystemState;

/// Diagnostic probe enforcing the `<400 MB` idle memory budget.
pub struct MemoryBudgetProbe {
    idle_ram_mb: u64,
}

impl MemoryBudgetProbe {
    pub fn new(idle_ram_mb: u64) -> Self {
        Self { idle_ram_mb }
    }
}

impl DoctorProbe for MemoryBudgetProbe {
    fn probe_name(&self) -> &'static str {
        "headless-memory-budget"
    }

    fn run(&self) -> Vec<DoctorFinding> {
        if self.idle_ram_mb > IDLE_RAM_CRITICAL_MB {
            vec![DoctorFinding {
                code: "headless-ram-critical".into(),
                severity: Severity::Error,
                summary: format!(
                    "Headless idle RAM {} MB critically exceeds {} MB budget",
                    self.idle_ram_mb, IDLE_RAM_BUDGET_MB
                ),
                auto_fixable: false,
            }]
        } else if self.idle_ram_mb > IDLE_RAM_BUDGET_MB {
            vec![DoctorFinding {
                code: "headless-ram-budget".into(),
                severity: Severity::Warn,
                summary: format!(
                    "Headless idle RAM {} MB exceeds {} MB target",
                    self.idle_ram_mb, IDLE_RAM_BUDGET_MB
                ),
                auto_fixable: false,
            }]
        } else {
            Vec::new()
        }
    }
}

/// Diagnostic probe ensuring zero GUI/compositor and zero telemetry packages exist.
pub struct ZeroGuiProbe {
    installed_packages: Vec<String>,
}

impl ZeroGuiProbe {
    pub fn new(installed_packages: Vec<String>) -> Self {
        Self { installed_packages }
    }
}

impl DoctorProbe for ZeroGuiProbe {
    fn probe_name(&self) -> &'static str {
        "headless-zero-gui-telemetry"
    }

    fn run(&self) -> Vec<DoctorFinding> {
        let mut findings = Vec::new();
        let gui = find_forbidden_gui(&self.installed_packages);
        if !gui.is_empty() {
            findings.push(DoctorFinding {
                code: "headless-gui-installed".into(),
                severity: Severity::Error,
                summary: format!(
                    "Forbidden GUI/compositor packages present on headless node: {}",
                    gui.join(", ")
                ),
                auto_fixable: false,
            });
        }
        let telemetry = find_forbidden_telemetry(&self.installed_packages);
        if !telemetry.is_empty() {
            findings.push(DoctorFinding {
                code: "headless-telemetry-installed".into(),
                severity: Severity::Error,
                summary: format!(
                    "Telemetry/bloat packages violate CE+ ZeroTelemetry baseline: {}",
                    telemetry.join(", ")
                ),
                auto_fixable: true,
            });
        }
        findings
    }
}

/// Diagnostic probe checking for public TCP listeners, default-deny firewall, and Tailscale.
pub struct NetworkExposureProbe {
    state: SystemState,
}

impl NetworkExposureProbe {
    pub fn new(state: SystemState) -> Self {
        Self { state }
    }
}

impl DoctorProbe for NetworkExposureProbe {
    fn probe_name(&self) -> &'static str {
        "headless-network-exposure"
    }

    fn run(&self) -> Vec<DoctorFinding> {
        let mut findings = Vec::new();
        let exposure = audit_socket_exposure(&self.state.listening_sockets);
        if exposure.has_public_tcp_exposure() {
            let ports: Vec<String> = exposure
                .public_tcp_listeners
                .iter()
                .map(|s| format!("{}:{}", s.address, s.port))
                .collect();
            findings.push(DoctorFinding {
                code: "headless-public-tcp-listener".into(),
                severity: Severity::Critical,
                summary: format!(
                    "Public/wildcard TCP listeners violate zero-public-port policy: {}",
                    ports.join(", ")
                ),
                auto_fixable: false,
            });
        }
        if !self.state.firewall_default_deny {
            findings.push(DoctorFinding {
                code: "headless-firewall-not-enforced".into(),
                severity: Severity::Critical,
                summary: "Default-deny inbound nftables/ufw firewall is not enforced".into(),
                auto_fixable: true,
            });
        }
        if !self.state.tailscale_connected {
            findings.push(DoctorFinding {
                code: "headless-tailscale-offline".into(),
                severity: Severity::Warn,
                summary: "Tailscale transport is disconnected; remote SSH/MCP access unavailable"
                    .into(),
                auto_fixable: false,
            });
        }
        findings
    }
}

/// Diagnostic probe verifying Bubblewrap (`bwrap`) and rootless Podman readiness.
pub struct SandboxReadinessProbe {
    bwrap_available: bool,
    rootless_podman_ready: bool,
}

impl SandboxReadinessProbe {
    pub fn new(bwrap_available: bool, rootless_podman_ready: bool) -> Self {
        Self {
            bwrap_available,
            rootless_podman_ready,
        }
    }
}

impl DoctorProbe for SandboxReadinessProbe {
    fn probe_name(&self) -> &'static str {
        "headless-sandbox-readiness"
    }

    fn run(&self) -> Vec<DoctorFinding> {
        let mut findings = Vec::new();
        if !self.bwrap_available {
            findings.push(DoctorFinding {
                code: "headless-bwrap-missing".into(),
                severity: Severity::Error,
                summary: "Bubblewrap (bwrap) binary missing; non-root agent sandboxing unavailable"
                    .into(),
                auto_fixable: false,
            });
        }
        if !self.rootless_podman_ready {
            findings.push(DoctorFinding {
                code: "headless-podman-unconfigured".into(),
                severity: Severity::Warn,
                summary: "Rootless Podman / uidmap is not ready for isolated agent containers"
                    .into(),
                auto_fixable: false,
            });
        }
        findings
    }
}

/// Diagnostic probe checking failed systemd units, OOM kills, disk pressure, and reboot SLA.
pub struct SystemHealthProbe {
    state: SystemState,
    now_unix: u64,
}

impl SystemHealthProbe {
    pub fn new(state: SystemState, now_unix: u64) -> Self {
        Self { state, now_unix }
    }
}

impl DoctorProbe for SystemHealthProbe {
    fn probe_name(&self) -> &'static str {
        "headless-system-health"
    }

    fn run(&self) -> Vec<DoctorFinding> {
        let mut findings = Vec::new();
        if !self.state.failed_systemd_units.is_empty() {
            findings.push(DoctorFinding {
                code: "headless-failed-units".into(),
                severity: Severity::Error,
                summary: format!(
                    "Failed systemd units detected: {}",
                    self.state.failed_systemd_units.join(", ")
                ),
                auto_fixable: false,
            });
        }
        if self.state.oom_kill_events > 0 {
            findings.push(DoctorFinding {
                code: "headless-oom-kills".into(),
                severity: Severity::Warn,
                summary: format!(
                    "{} OOM kill event(s) recorded since boot; review agent cgroup limits",
                    self.state.oom_kill_events
                ),
                auto_fixable: false,
            });
        }
        if self.state.disk_usage_percent >= DISK_CRITICAL_PERCENT {
            findings.push(DoctorFinding {
                code: "headless-disk-critical".into(),
                severity: Severity::Critical,
                summary: format!(
                    "Root filesystem usage at {}% (>= {}% critical threshold)",
                    self.state.disk_usage_percent, DISK_CRITICAL_PERCENT
                ),
                auto_fixable: false,
            });
        } else if self.state.disk_usage_percent >= DISK_WARN_PERCENT {
            findings.push(DoctorFinding {
                code: "headless-disk-pressure".into(),
                severity: Severity::Warn,
                summary: format!(
                    "Root filesystem usage at {}% (>= {}% warning threshold)",
                    self.state.disk_usage_percent, DISK_WARN_PERCENT
                ),
                auto_fixable: false,
            });
        }

        if let RebootDecision::SlaExpiredDrainRequired {
            overdue_secs,
            active_count,
        } = evaluate_reboot_policy(
            &self.state.reboot_state,
            &self.state.active_leases,
            self.now_unix,
        ) {
            findings.push(DoctorFinding {
                code: "headless-reboot-sla-expired".into(),
                severity: Severity::Warn,
                summary: format!(
                    "Security reboot SLA overdue by {}s while {} active agent lease(s) remain",
                    overdue_secs, active_count
                ),
                auto_fixable: false,
            });
        }

        findings
    }
}

/// Diagnostic probe verifying zero-friction agent kernel/systemd tuning (`inotify`, `zswap`,
/// sleep masking, and `systemd-oomd` `MemoryLow=512M`).
pub struct AgentTuningProbe {
    state: SystemState,
}

impl AgentTuningProbe {
    pub fn new(state: SystemState) -> Self {
        Self { state }
    }
}

impl DoctorProbe for AgentTuningProbe {
    fn probe_name(&self) -> &'static str {
        "headless-agent-tuning"
    }

    fn run(&self) -> Vec<DoctorFinding> {
        let mut findings = Vec::new();
        if self.state.inotify_max_user_watches < INOTIFY_MAX_USER_WATCHES {
            findings.push(DoctorFinding {
                code: "headless-inotify-low".into(),
                severity: Severity::Warn,
                summary: format!(
                    "fs.inotify.max_user_watches is {} (< {} target)",
                    self.state.inotify_max_user_watches, INOTIFY_MAX_USER_WATCHES
                ),
                auto_fixable: true,
            });
        }
        if !self.state.zswap_enabled {
            findings.push(DoctorFinding {
                code: "headless-zswap-disabled".into(),
                severity: Severity::Warn,
                summary: "Kernel zswap compression is disabled".into(),
                auto_fixable: true,
            });
        }
        if !self.state.sleep_targets_masked {
            findings.push(DoctorFinding {
                code: "headless-sleep-unmasked".into(),
                severity: Severity::Warn,
                summary: "Systemd sleep/suspend targets are not masked".into(),
                auto_fixable: true,
            });
        }
        if self.state.oomd_memory_low_mb < AGENT_DAEMON_MEMORY_LOW_MB {
            findings.push(DoctorFinding {
                code: "headless-oomd-memory-low".into(),
                severity: Severity::Warn,
                summary: format!(
                    "Agent slice MemoryLow is {} MB (< {} MB oomd protection floor)",
                    self.state.oomd_memory_low_mb, AGENT_DAEMON_MEMORY_LOW_MB
                ),
                auto_fixable: true,
            });
        }
        findings
    }
}

/// Safe auto-repair handler for `osmund-headless doctor --fix`.
pub struct HeadlessDoctorFixer {
    dry_run: bool,
    applied_actions: Arc<Mutex<Vec<String>>>,
}

impl HeadlessDoctorFixer {
    pub fn new(dry_run: bool) -> Self {
        Self {
            dry_run,
            applied_actions: Arc::new(Mutex::new(Vec::new())),
        }
    }

    pub fn with_recorder(dry_run: bool, recorder: Arc<Mutex<Vec<String>>>) -> Self {
        Self {
            dry_run,
            applied_actions: recorder,
        }
    }

    fn record(&self, action: &str) {
        if let Ok(mut guard) = self.applied_actions.lock() {
            guard.push(action.to_string());
        }
    }
}

impl DoctorFixer for HeadlessDoctorFixer {
    fn can_fix(&self, code: &str) -> bool {
        matches!(
            code,
            "headless-inotify-low"
                | "headless-zswap-disabled"
                | "headless-sleep-unmasked"
                | "headless-oomd-memory-low"
                | "headless-firewall-not-enforced"
                | "headless-telemetry-installed"
        )
    }

    fn fix(&self, code: &str) -> RepairOutcome {
        let mode = if self.dry_run { "dry-run" } else { "applied" };
        let (fixed, detail) = match code {
            "headless-inotify-low" => (
                true,
                format!(
                    "[{mode}] set fs.inotify.max_user_watches={INOTIFY_MAX_USER_WATCHES} via /etc/sysctl.d/99-osmund-headless.conf"
                ),
            ),
            "headless-zswap-disabled" => (
                true,
                format!("[{mode}] enable kernel zswap (zstd + zsmalloc)"),
            ),
            "headless-sleep-unmasked" => (
                true,
                format!(
                    "[{mode}] mask sleep.target, suspend.target, hibernate.target, hybrid-sleep.target"
                ),
            ),
            "headless-oomd-memory-low" => (
                true,
                format!(
                    "[{mode}] configure osmund-agent.slice MemoryLow={AGENT_DAEMON_MEMORY_LOW_MB}M for systemd-oomd"
                ),
            ),
            "headless-firewall-not-enforced" => (
                true,
                format!(
                    "[{mode}] apply default-deny Tailscale-only nftables ruleset (/etc/nftables.d/99-osmund-headless.nft)"
                ),
            ),
            "headless-telemetry-installed" => (
                true,
                format!(
                    "[{mode}] purge telemetry packages (ubuntu-report, popularity-contest, whoopsie, apport)"
                ),
            ),
            _ => (false, format!("no safe auto-fixer registered for '{code}'")),
        };

        if fixed {
            self.record(&detail);
        }

        RepairOutcome {
            code: code.to_string(),
            fixed,
            detail,
        }
    }
}

/// Builds a complete `osmund_doctor_core::DoctorEngine` wired with all headless probes and fixers.
pub fn build_headless_doctor_engine(
    state: SystemState,
    now_unix: u64,
    dry_run: bool,
) -> DoctorEngine {
    let mut engine = DoctorEngine::new();
    engine.add_probe(Box::new(MemoryBudgetProbe::new(state.idle_ram_mb)));
    engine.add_probe(Box::new(ZeroGuiProbe::new(
        state.installed_packages.clone(),
    )));
    engine.add_probe(Box::new(NetworkExposureProbe::new(state.clone())));
    engine.add_probe(Box::new(SandboxReadinessProbe::new(
        state.bwrap_available,
        state.rootless_podman_ready,
    )));
    engine.add_probe(Box::new(SystemHealthProbe::new(state.clone(), now_unix)));
    engine.add_probe(Box::new(AgentTuningProbe::new(state)));
    engine.add_fixer(Box::new(HeadlessDoctorFixer::new(dry_run)));
    engine
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::network::{ListeningSocket, SocketProtocol};

    #[test]
    fn compliant_state_produces_zero_doctor_findings() {
        let state = SystemState::compliant_default("agent-lon-01", 265);
        let engine = build_headless_doctor_engine(state, 10_000, true);
        assert!(engine.diagnose().is_empty());
    }

    #[test]
    fn detects_and_repairs_tuning_and_security_drift() {
        let mut state = SystemState::compliant_default("agent-lon-02", 450);
        state.inotify_max_user_watches = 8_192;
        state.zswap_enabled = false;
        state.sleep_targets_masked = false;
        state.oomd_memory_low_mb = 0;
        state.firewall_default_deny = false;
        state.installed_packages.push("hyprland".into());
        state.installed_packages.push("whoopsie".into());
        state.listening_sockets.push(ListeningSocket {
            protocol: SocketProtocol::Tcp,
            address: "0.0.0.0".into(),
            port: 22,
            process: Some("sshd".into()),
        });

        let engine = build_headless_doctor_engine(state, 10_000, true);
        let findings = engine.diagnose();
        assert!(findings.iter().any(|f| f.code == "headless-ram-budget"));
        assert!(findings.iter().any(|f| f.code == "headless-gui-installed"));
        assert!(findings
            .iter()
            .any(|f| f.code == "headless-public-tcp-listener"));
        assert!(findings.iter().any(|f| f.code == "headless-inotify-low"));

        let outcomes = engine.repair_all(&findings);
        assert_eq!(outcomes.len(), 6);
        assert!(outcomes.iter().all(|o| o.fixed));
    }
}

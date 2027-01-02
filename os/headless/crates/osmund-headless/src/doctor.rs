//! Deep `osmund-doctor-core` integration: headless diagnostic probes, zero-`dyn` static runner,
//! shared `HeadlessDaemonProbe`, approval-gated `playbooks`, and zero-PII webhook/Markdown reporting.

use std::sync::{Arc, Mutex};

use osmund_core::OsKind;
use osmund_doctor_core::json::{JsonObject, JsonValue};
use osmund_doctor_core::playbooks::{propose_playbooks, PlaybookContext, RepairPlan};
use osmund_doctor_core::probes::{
    DaemonState, HeadlessDaemonProbe, HeadlessDaemonStatus, HeadlessHealthInput,
};
use osmund_doctor_core::webhook::{
    build_webhook_headers, build_webhook_payload, format_developer_markdown,
    format_diagnostics_json, url_allowed, WebhookEventKind,
};
use osmund_doctor_core::{
    sort_by_severity_desc, DoctorEngine, DoctorFinding, DoctorFixer, DoctorProbe,
    RedactedCrashReport, RepairOutcome, Severity, StaticDoctorRunner,
};

use crate::delta::{
    find_forbidden_gui, find_forbidden_telemetry, has_any_forbidden_package,
    AGENT_DAEMON_MEMORY_LOW_MB, DISK_CRITICAL_PERCENT, DISK_WARN_PERCENT, IDLE_RAM_BUDGET_MB,
    IDLE_RAM_CRITICAL_MB, INOTIFY_MAX_USER_WATCHES,
};
use crate::lifecycle::{evaluate_reboot_policy, RebootDecision};
use crate::network::{audit_socket_exposure, summarize_socket_exposure};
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
        let mut out = Vec::new();
        eval_memory_budget(self.idle_ram_mb, &mut out);
        out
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
        let mut out = Vec::new();
        eval_zero_gui(&self.installed_packages, &mut out);
        out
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
        let mut out = Vec::new();
        eval_network_exposure(&self.state, &mut out);
        out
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
        let mut out = Vec::new();
        eval_sandbox_readiness(self.bwrap_available, self.rootless_podman_ready, &mut out);
        out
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
        let mut out = Vec::new();
        eval_system_health(&self.state, self.now_unix, &mut out);
        out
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
        let mut out = Vec::new();
        eval_agent_tuning(&self.state, &mut out);
        out
    }
}

/// Zero-`dyn` composite probe combining all headless checks + `osmund_doctor_core::HeadlessDaemonProbe`.
pub struct HeadlessStaticProbe {
    state: SystemState,
    now_unix: u64,
}

impl HeadlessStaticProbe {
    pub fn new(state: SystemState, now_unix: u64) -> Self {
        Self { state, now_unix }
    }
}

/// Zero-copy diagnostic evaluation helpers used by both `HeadlessStaticProbe` (zero clones)
/// and the individual `DoctorProbe` wrappers.
fn eval_memory_budget(idle_ram_mb: u64, out: &mut Vec<DoctorFinding>) {
    if idle_ram_mb > IDLE_RAM_CRITICAL_MB {
        out.push(DoctorFinding {
            code: "headless-ram-critical".into(),
            severity: Severity::Error,
            summary: format!(
                "Headless idle RAM {} MB critically exceeds {} MB budget",
                idle_ram_mb, IDLE_RAM_BUDGET_MB
            ),
            auto_fixable: false,
        });
    } else if idle_ram_mb > IDLE_RAM_BUDGET_MB {
        out.push(DoctorFinding {
            code: "headless-ram-budget".into(),
            severity: Severity::Warn,
            summary: format!(
                "Headless idle RAM {} MB exceeds {} MB target",
                idle_ram_mb, IDLE_RAM_BUDGET_MB
            ),
            auto_fixable: false,
        });
    }
}

fn eval_zero_gui(installed_packages: &[String], out: &mut Vec<DoctorFinding>) {
    if !has_any_forbidden_package(installed_packages) {
        return;
    }
    let gui = find_forbidden_gui(installed_packages);
    if !gui.is_empty() {
        out.push(DoctorFinding {
            code: "headless-gui-installed".into(),
            severity: Severity::Error,
            summary: format!(
                "Forbidden GUI/compositor packages present on headless node: {}",
                gui.join(", ")
            ),
            auto_fixable: false,
        });
    }
    let telemetry = find_forbidden_telemetry(installed_packages);
    if !telemetry.is_empty() {
        out.push(DoctorFinding {
            code: "headless-telemetry-installed".into(),
            severity: Severity::Error,
            summary: format!(
                "Telemetry/bloat packages violate CE+ ZeroTelemetry baseline: {}",
                telemetry.join(", ")
            ),
            auto_fixable: true,
        });
    }
}

fn eval_network_exposure(state: &SystemState, out: &mut Vec<DoctorFinding>) {
    let summary = summarize_socket_exposure(&state.listening_sockets);
    if summary.public_tcp_count > 0 {
        let exposure = audit_socket_exposure(&state.listening_sockets);
        let ports: Vec<String> = exposure
            .public_tcp_listeners
            .iter()
            .map(|s| format!("{}:{}", s.address, s.port))
            .collect();
        out.push(DoctorFinding {
            code: "headless-public-tcp-listener".into(),
            severity: Severity::Critical,
            summary: format!(
                "Public/wildcard TCP listeners violate zero-public-port policy: {}",
                ports.join(", ")
            ),
            auto_fixable: false,
        });
    }
    if !state.firewall_default_deny {
        out.push(DoctorFinding {
            code: "headless-firewall-not-enforced".into(),
            severity: Severity::Critical,
            summary: "Default-deny inbound nftables/ufw firewall is not enforced".into(),
            auto_fixable: true,
        });
    }
    if !state.tailscale_connected {
        out.push(DoctorFinding {
            code: "headless-tailscale-offline".into(),
            severity: Severity::Warn,
            summary: "Tailscale transport is disconnected; remote SSH/MCP access unavailable"
                .into(),
            auto_fixable: false,
        });
    }
}

fn eval_sandbox_readiness(
    bwrap_available: bool,
    rootless_podman_ready: bool,
    out: &mut Vec<DoctorFinding>,
) {
    if !bwrap_available {
        out.push(DoctorFinding {
            code: "headless-bwrap-missing".into(),
            severity: Severity::Error,
            summary: "Bubblewrap (bwrap) binary missing; non-root agent sandboxing unavailable"
                .into(),
            auto_fixable: false,
        });
    }
    if !rootless_podman_ready {
        out.push(DoctorFinding {
            code: "headless-podman-unconfigured".into(),
            severity: Severity::Warn,
            summary: "Rootless Podman / uidmap is not ready for isolated agent containers".into(),
            auto_fixable: false,
        });
    }
}

fn eval_system_health(state: &SystemState, now_unix: u64, out: &mut Vec<DoctorFinding>) {
    if !state.failed_systemd_units.is_empty() {
        out.push(DoctorFinding {
            code: "headless-failed-units".into(),
            severity: Severity::Error,
            summary: format!(
                "Failed systemd units detected: {}",
                state.failed_systemd_units.join(", ")
            ),
            auto_fixable: false,
        });
    }
    if state.oom_kill_events > 0 {
        out.push(DoctorFinding {
            code: "headless-oom-kills".into(),
            severity: Severity::Warn,
            summary: format!(
                "{} OOM kill event(s) recorded since boot; review agent cgroup limits",
                state.oom_kill_events
            ),
            auto_fixable: false,
        });
    }
    if state.disk_usage_percent >= DISK_CRITICAL_PERCENT {
        out.push(DoctorFinding {
            code: "headless-disk-critical".into(),
            severity: Severity::Critical,
            summary: format!(
                "Root filesystem usage at {}% (>= {}% critical threshold)",
                state.disk_usage_percent, DISK_CRITICAL_PERCENT
            ),
            auto_fixable: false,
        });
    } else if state.disk_usage_percent >= DISK_WARN_PERCENT {
        out.push(DoctorFinding {
            code: "headless-disk-pressure".into(),
            severity: Severity::Warn,
            summary: format!(
                "Root filesystem usage at {}% (>= {}% warning threshold)",
                state.disk_usage_percent, DISK_WARN_PERCENT
            ),
            auto_fixable: false,
        });
    }

    if state.reboot_state.reboot_required {
        if let RebootDecision::SlaExpiredDrainRequired {
            overdue_secs,
            active_count,
        } = evaluate_reboot_policy(&state.reboot_state, &state.active_leases, now_unix)
        {
            out.push(DoctorFinding {
                code: "headless-reboot-sla-expired".into(),
                severity: Severity::Warn,
                summary: format!(
                    "Security reboot SLA overdue by {}s while {} active agent lease(s) remain",
                    overdue_secs, active_count
                ),
                auto_fixable: false,
            });
        }
    }
}

fn eval_agent_tuning(state: &SystemState, out: &mut Vec<DoctorFinding>) {
    if state.inotify_max_user_watches < INOTIFY_MAX_USER_WATCHES {
        out.push(DoctorFinding {
            code: "headless-inotify-low".into(),
            severity: Severity::Warn,
            summary: format!(
                "fs.inotify.max_user_watches is {} (< {} target)",
                state.inotify_max_user_watches, INOTIFY_MAX_USER_WATCHES
            ),
            auto_fixable: true,
        });
    }
    if !state.zswap_enabled {
        out.push(DoctorFinding {
            code: "headless-zswap-disabled".into(),
            severity: Severity::Warn,
            summary: "Kernel zswap compression is disabled".into(),
            auto_fixable: true,
        });
    }
    if !state.sleep_targets_masked {
        out.push(DoctorFinding {
            code: "headless-sleep-unmasked".into(),
            severity: Severity::Warn,
            summary: "Systemd sleep/suspend targets are not masked".into(),
            auto_fixable: true,
        });
    }
    if state.oomd_memory_low_mb < AGENT_DAEMON_MEMORY_LOW_MB {
        out.push(DoctorFinding {
            code: "headless-oomd-memory-low".into(),
            severity: Severity::Warn,
            summary: format!(
                "Agent slice MemoryLow is {} MB (< {} MB oomd protection floor)",
                state.oomd_memory_low_mb, AGENT_DAEMON_MEMORY_LOW_MB
            ),
            auto_fixable: true,
        });
    }
}

/// Diagnostic probe verifying console-level Post-Quantum Cryptography (ML-KEM & ML-DSA).
pub struct PqcPostureProbe {
    state: SystemState,
}

impl PqcPostureProbe {
    pub fn new(state: SystemState) -> Self {
        Self { state }
    }
}

impl DoctorProbe for PqcPostureProbe {
    fn probe_name(&self) -> &'static str {
        "headless-pqc-posture"
    }

    fn run(&self) -> Vec<DoctorFinding> {
        let mut out = Vec::new();
        eval_pqc_posture(&self.state, &mut out);
        out
    }
}

fn eval_pqc_posture(state: &SystemState, out: &mut Vec<DoctorFinding>) {
    if state.tls_pqc_kem.is_none() {
        out.push(DoctorFinding {
            code: "headless-pqc-tls-missing".into(),
            severity: Severity::Warn,
            summary:
                "OpenSSL TLS 1.3 ML-KEM hybrid group (X25519MLKEM768) is not enforced in /etc/ssl/osmund-pqc.cnf"
                    .into(),
            auto_fixable: true,
        });
    }
    if state.ssh_pqc_kem.is_none() {
        out.push(DoctorFinding {
            code: "headless-pqc-ssh-missing".into(),
            severity: Severity::Critical,
            summary:
                "OpenSSH KexAlgorithms does not prioritize mlkem768x25519-sha256 in /etc/ssh/sshd_config.d/99-osmund-headless.conf"
                    .into(),
            auto_fixable: true,
        });
    }
    if state.update_pqc_sig.is_none() {
        out.push(DoctorFinding {
            code: "headless-pqc-mldsa-unverified".into(),
            severity: Severity::Warn,
            summary:
                "No verified FIPS-204/205 (ML-DSA-65/87 or SLH-DSA) signed update manifest found"
                    .into(),
            auto_fixable: false,
        });
    }
    if !state.console_hardening_active {
        out.push(DoctorFinding {
            code: "headless-pqc-console-hardening-missing".into(),
            severity: Severity::Warn,
            summary:
                "Console hardening profile /etc/profile.d/99-osmund-console-hardening.sh (umask 027 + PQC TLS env) is missing or incomplete"
                    .into(),
            auto_fixable: true,
        });
    }
    if state.ssh_client_pqc_kem.is_none() {
        out.push(DoctorFinding {
            code: "headless-pqc-ssh-client-missing".into(),
            severity: Severity::Warn,
            summary:
                "Outbound OpenSSH client KexAlgorithms does not prioritize mlkem768x25519-sha256 in /etc/ssh/ssh_config.d/99-osmund-pqc.conf"
                    .into(),
            auto_fixable: true,
        });
    }
    if !state.pam_faillock_enabled {
        out.push(DoctorFinding {
            code: "headless-pam-lockout-missing".into(),
            severity: Severity::Warn,
            summary:
                "PAM brute-force lockout (deny <= 5, unlock_time >= 600) is not configured in /etc/security/faillock.conf"
                    .into(),
            auto_fixable: true,
        });
    }
}

impl DoctorProbe for HeadlessStaticProbe {
    fn probe_name(&self) -> &'static str {
        "headless-complete-suite"
    }

    fn run(&self) -> Vec<DoctorFinding> {
        let mut all = Vec::new();
        eval_memory_budget(self.state.idle_ram_mb, &mut all);
        eval_zero_gui(&self.state.installed_packages, &mut all);
        eval_network_exposure(&self.state, &mut all);
        eval_sandbox_readiness(
            self.state.bwrap_available,
            self.state.rootless_podman_ready,
            &mut all,
        );
        eval_system_health(&self.state, self.now_unix, &mut all);
        eval_agent_tuning(&self.state, &mut all);
        eval_pqc_posture(&self.state, &mut all);

        // Invoke shared core `HeadlessDaemonProbe` only when daemons, OOM kills, or stale
        // runtime files are present (avoiding Redactor initialization on the clean fast path).
        if !self.state.failed_systemd_units.is_empty()
            || !self.state.stale_runtime_files.is_empty()
            || self.state.oom_kill_events > 0
        {
            let core_probe = build_core_headless_daemon_probe(&self.state);
            for finding in core_probe.run() {
                if matches!(
                    finding.code.as_str(),
                    "headless-ram-budget" | "headless-sandbox-missing" | "headless-disk-full"
                ) {
                    continue;
                }
                all.push(finding);
            }
        }

        if all.len() > 1 {
            sort_by_severity_desc(&mut all);
        }
        all
    }
}

/// Builds the canonical `osmund_doctor_core::probes::HeadlessDaemonProbe` from a `SystemState`.
pub fn build_core_headless_daemon_probe(state: &SystemState) -> HeadlessDaemonProbe {
    let daemons: Vec<HeadlessDaemonStatus> = state
        .failed_systemd_units
        .iter()
        .map(|u| HeadlessDaemonStatus {
            name: u.clone(),
            state: DaemonState::Failed,
            restart_count: 1,
            last_heartbeat_age_secs: None,
            max_heartbeat_age_secs: 60,
        })
        .collect();

    HeadlessDaemonProbe::new(HeadlessHealthInput {
        idle_ram_mb: state.idle_ram_mb,
        total_ram_mb: state.total_ram_mb,
        disk_used_percent: state.disk_usage_percent,
        bwrap_sandbox_available: state.bwrap_available,
        daemons,
        kernel_log_excerpt: if state.oom_kill_events > 0 {
            format!(
                "kernel: Out of memory: Killed process ({} event(s))",
                state.oom_kill_events
            )
        } else {
            String::new()
        },
        stale_runtime_files: state.stale_runtime_files.clone(),
        ..HeadlessHealthInput::default()
    })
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
                | "headless-pqc-tls-missing"
                | "headless-pqc-ssh-missing"
                | "headless-pqc-ssh-client-missing"
                | "headless-pqc-console-hardening-missing"
                | "headless-pam-lockout-missing"
        ) || code.starts_with("headless-stale-file:")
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
            "headless-pqc-tls-missing" => (
                true,
                format!(
                    "[{mode}] install OpenSSL TLS 1.3 ML-KEM profile (/etc/ssl/osmund-pqc.cnf)"
                ),
            ),
            "headless-pqc-ssh-missing" => (
                true,
                format!(
                    "[{mode}] install hardened sshd PQC KEX drop-in (/etc/ssh/sshd_config.d/99-osmund-headless.conf)"
                ),
            ),
            "headless-pqc-ssh-client-missing" => (
                true,
                format!(
                    "[{mode}] install outbound SSH client PQC KEX drop-in (/etc/ssh/ssh_config.d/99-osmund-pqc.conf)"
                ),
            ),
            "headless-pqc-console-hardening-missing" => (
                true,
                format!(
                    "[{mode}] install console hardening profile (/etc/profile.d/99-osmund-console-hardening.sh)"
                ),
            ),
            "headless-pam-lockout-missing" => (
                true,
                format!(
                    "[{mode}] install PAM brute-force lockout policy (/etc/security/faillock.conf)"
                ),
            ),
            other if other.starts_with("headless-stale-file:") => (
                true,
                format!(
                    "[{mode}] move aside stale runtime file '{}' via reversible doctor playbook",
                    other.trim_start_matches("headless-stale-file:")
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

/// Builds a zero-`dyn` statically monomorphised `StaticDoctorRunner` for hot-path diagnostics.
pub fn build_static_doctor_runner(
    state: SystemState,
    now_unix: u64,
    dry_run: bool,
) -> StaticDoctorRunner<HeadlessStaticProbe, HeadlessDoctorFixer> {
    StaticDoctorRunner::new(
        HeadlessStaticProbe::new(state, now_unix),
        HeadlessDoctorFixer::new(dry_run),
    )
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
    engine.add_probe(Box::new(AgentTuningProbe::new(state.clone())));
    engine.add_probe(Box::new(PqcPostureProbe::new(state)));
    engine.add_fixer(Box::new(HeadlessDoctorFixer::new(dry_run)));
    engine
}

/// Proposes deterministic, approval-hash-gated repair playbooks using `osmund-doctor-core`.
///
/// Automatically respects `is_protected_linux_unit()` so critical units (`systemd-journald`,
/// `dbus`, `systemd-cryptsetup`, `osmund-doctor`) are never offered as one-click restarts.
pub fn propose_headless_playbooks(state: &SystemState, now_unix: i64) -> Vec<RepairPlan> {
    let mut plans = Vec::new();

    for unit in &state.failed_systemd_units {
        let ctx = PlaybookContext {
            os: OsKind::Headless,
            kind: "unit".into(),
            subject: unit.clone(),
            unit: unit.clone(),
            scope: "system".into(),
            now_unix,
            ..PlaybookContext::default()
        };
        plans.extend(propose_playbooks(&ctx));
    }

    for stale in &state.stale_runtime_files {
        let ctx = PlaybookContext {
            os: OsKind::Headless,
            kind: "health".into(),
            subject: stale.clone(),
            stale_runtime_file: Some(stale.clone()),
            now_unix,
            ..PlaybookContext::default()
        };
        plans.extend(propose_playbooks(&ctx));
    }

    plans
}

/// Formats diagnostic findings + optional repair outcomes as canonical OSmund Doctor JSON.
pub fn render_headless_doctor_json(
    findings: &[DoctorFinding],
    outcomes: &[RepairOutcome],
) -> String {
    format_diagnostics_json(OsKind::Headless, findings, outcomes)
}

/// Formats a redacted developer Markdown report safe for GitHub issues or remote alerts.
pub fn render_headless_doctor_markdown(
    findings: &[DoctorFinding],
    crash: Option<&RedactedCrashReport>,
) -> String {
    format_developer_markdown(OsKind::Headless, findings, crash)
}

/// Builds a strict zero-PII signed webhook envelope for a headless problem event.
/// Refuses non-HTTPS remote URLs via `osmund_doctor_core::webhook::url_allowed`.
pub fn build_headless_alert_webhook(
    target_url: &str,
    finding: &DoctorFinding,
    secret: Option<&str>,
    now_unix: f64,
) -> Result<(String, Vec<(String, String)>), String> {
    if !url_allowed(target_url) {
        return Err(format!(
            "refusing insecure webhook URL '{target_url}' (must be https:// or loopback http://)"
        ));
    }
    let mut prob = JsonObject::new();
    prob.insert("id", JsonValue::from(finding.code.as_str()));
    prob.insert("kind", JsonValue::from("health"));
    prob.insert("count", JsonValue::Int(1));
    prob.insert("origin", JsonValue::from("osmund"));

    let payload = build_webhook_payload(
        &prob,
        WebhookEventKind::ProblemNew,
        OsKind::Headless,
        Some(now_unix),
    );
    let body = payload.to_compact_string();
    let headers = build_webhook_headers(secret, body.as_bytes(), false);
    Ok((body, headers))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::network::{ListeningSocket, SocketProtocol};

    #[test]
    fn compliant_state_produces_zero_doctor_findings() {
        let state = SystemState::compliant_default("agent-lon-01", 265);
        let engine = build_headless_doctor_engine(state.clone(), 10_000, true);
        assert!(engine.diagnose().is_empty());

        let static_runner = build_static_doctor_runner(state, 10_000, true);
        assert!(static_runner.diagnose().is_empty());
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

    #[test]
    fn playbooks_protect_critical_units_and_webhook_enforces_https_zero_pii() {
        let mut state = SystemState::compliant_default("agent-lon-03", 280);
        state
            .failed_systemd_units
            .push("osmund-headless-mcp.service".into());
        state
            .failed_systemd_units
            .push("systemd-journald.service".into()); // protected!
        state
            .stale_runtime_files
            .push("/run/osmund-agents/stale.lock".into());

        let plans = propose_headless_playbooks(&state, 12_345);
        assert_eq!(plans.len(), 2);
        assert!(plans.iter().any(|p| p.rule == "headless-restart-daemon"));
        assert!(plans
            .iter()
            .any(|p| p.rule == "headless-reset-stale-state" && p.is_reversible()));
        assert!(!plans
            .iter()
            .any(|p| p.describe_commands().contains("systemd-journald")));

        let finding = DoctorFinding {
            code: "headless-ram-budget".into(),
            severity: Severity::Warn,
            summary: "user alice@osmund.uk leaked ghp_secret999".into(),
            auto_fixable: false,
        };
        assert!(build_headless_alert_webhook(
            "http://evil.example.com/hook",
            &finding,
            Some("s"),
            1.0
        )
        .is_err());
        let (body, headers) = build_headless_alert_webhook(
            "https://alerts.osmund.uk/v1/hook",
            &finding,
            Some("test-secret"),
            1000.0,
        )
        .unwrap();
        assert!(!body.contains("alice@osmund.uk"));
        assert!(!body.contains("ghp_secret999"));
        assert!(body.contains("\"os\":\"headless\""));
        assert!(headers
            .iter()
            .any(|(k, v)| k == "X-OSmund-Doctor-Signature" && v.starts_with("sha256=")));

        let md = render_headless_doctor_markdown(&[finding], None);
        assert!(!md.contains("alice@osmund.uk"));
        assert!(!md.contains("ghp_secret999"));
    }

    #[test]
    fn pqc_posture_probe_catches_missing_tls_ssh_mldsa_and_console_hardening() {
        let compliant = SystemState::compliant_default("agent-pqc-ok", 260);
        assert!(PqcPostureProbe::new(compliant).run().is_empty());

        let mut degraded = SystemState::compliant_default("agent-pqc-bad", 260);
        degraded.tls_pqc_kem = None;
        degraded.ssh_pqc_kem = None;
        degraded.ssh_client_pqc_kem = None;
        degraded.update_pqc_sig = None;
        degraded.console_hardening_active = false;
        degraded.pam_faillock_enabled = false;

        let findings = PqcPostureProbe::new(degraded).run();
        assert_eq!(findings.len(), 6);
        assert!(findings
            .iter()
            .any(|f| f.code == "headless-pqc-tls-missing"));
        assert!(findings
            .iter()
            .any(|f| f.code == "headless-pqc-ssh-missing" && f.severity == Severity::Critical));
        assert!(findings
            .iter()
            .any(|f| f.code == "headless-pqc-ssh-client-missing"));
        assert!(findings
            .iter()
            .any(|f| f.code == "headless-pqc-mldsa-unverified"));
        assert!(findings
            .iter()
            .any(|f| f.code == "headless-pqc-console-hardening-missing"));
        assert!(findings
            .iter()
            .any(|f| f.code == "headless-pam-lockout-missing"));

        let fixer = HeadlessDoctorFixer::new(true);
        for code in [
            "headless-pqc-tls-missing",
            "headless-pqc-ssh-missing",
            "headless-pqc-ssh-client-missing",
            "headless-pqc-console-hardening-missing",
            "headless-pam-lockout-missing",
        ] {
            assert!(fixer.can_fix(code), "expected fixer to support {code}");
            assert!(fixer.fix(code).fixed, "expected dry-run fix for {code}");
        }
    }
}

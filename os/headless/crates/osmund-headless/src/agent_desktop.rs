//! Daemon-free Bubblewrap `osmund-headless dev` — isolated, PQC-secured "agents' own desktop"
//! and headless development workspace with zero Docker daemon and strict host isolation.
//!
//! Combines:
//! - Zero-Docker Bubblewrap sandbox (`--unshare-all`, `--clearenv`, read-only OS root)
//! - Per-agent transient systemd cgroup v2 resource limits (`osmund-agent-<id>.scope`)
//! - Optional Btrfs copy-on-write reflink ephemeral workspace (`cp --reflink=auto -a`)
//! - Isolated per-agent headless virtual Wayland (`WLR_BACKENDS=headless`), zero-display
//!   Headless GPUI (`headless_app_context` + `BgraImage`), and pooled incognito `BrowserContext`
//! - Dedicated `AF_UNIX` Zero-Vision Semantic MCP socket (`/run/osmund-agents/<id>/mcp.sock`)
//! - Post-Quantum Cryptography (FIPS-203 ML-KEM-768 hybrid TLS 1.3 + OpenSSH KEX) transport
//! - SSRF-safe domain-allowlisted egress policy (zero host `~/.ssh`, cloud creds, or LAN access).

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

use osmund_core::PqcKemAlgorithm;

use crate::egress::{validate_egress_static, EgressPolicy};
use crate::mcp::push_json_escaped;
use crate::sandbox::{
    build_headless_gpui_plan, build_reflink_workspace_cmd, build_scoped_bwrap_plan,
    build_virtual_wayland_plan, validate_agent_id, validate_safe_abs_path, AgentCgroupScopeSpec,
    AgentVirtualSession, HeadlessGpuiPlan, SandboxConfig, SandboxNetworkMode, SandboxPlan,
    VirtualSessionAllocator, VirtualWaylandPlan,
};

/// Configuration for a daemon-free Bubblewrap `osmund-headless dev` agent desktop/workspace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DevDesktopConfig {
    pub agent_id: String,
    pub workspace_dir: String,
    pub base_template_dir: Option<String>,
    pub command: Vec<String>,
    pub allow_domains: Vec<String>,
    pub scope: AgentCgroupScopeSpec,
    pub viewport_width: u32,
    pub viewport_height: u32,
    pub enable_browser_context: bool,
    pub enable_gpui_headless: bool,
    pub enforce_pqc_transport: bool,
}

impl DevDesktopConfig {
    /// Creates a hardened default zero-Docker agent desktop configuration.
    pub fn minimal(
        agent_id: impl Into<String>,
        workspace_dir: impl Into<String>,
        command: Vec<String>,
    ) -> Self {
        Self {
            agent_id: agent_id.into(),
            workspace_dir: workspace_dir.into(),
            base_template_dir: None,
            command,
            allow_domains: Vec::new(),
            scope: AgentCgroupScopeSpec {
                memory_max_mb: 1024,
                cpu_quota_percent: 200,
                tasks_max: 256,
                slice: "osmund-agent.slice".into(),
            },
            viewport_width: 1280,
            viewport_height: 720,
            enable_browser_context: true,
            enable_gpui_headless: true,
            enforce_pqc_transport: true,
        }
    }
}

/// Complete, deterministic, zero-Docker launch & isolation plan for `osmund-headless dev`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DevDesktopPlan {
    pub agent_id: String,
    pub workspace_dir: String,
    pub mcp_unix_socket: String,
    pub cdp_endpoint: Option<String>,
    pub reflink_setup: Option<SandboxPlan>,
    pub scoped_sandbox: SandboxPlan,
    pub wayland: VirtualWaylandPlan,
    pub gpui: Option<HeadlessGpuiPlan>,
    pub pqc_env: Vec<(String, String)>,
    pub allowed_domains: Vec<String>,
    pub isolation_guarantees: Vec<String>,
}

impl DevDesktopPlan {
    pub fn to_json(&self) -> String {
        let mut out = String::with_capacity(1024);
        out.push_str(
            "{\"mode\":\"daemon-free-bwrap-dev-desktop\",\"docker_required\":false,\"agent_id\":\"",
        );
        push_json_escaped(&mut out, &self.agent_id);
        out.push_str("\",\"workspace_dir\":\"");
        push_json_escaped(&mut out, &self.workspace_dir);
        out.push_str("\",\"mcp_unix_socket\":\"");
        push_json_escaped(&mut out, &self.mcp_unix_socket);
        out.push_str("\",\"wayland_display\":\"");
        push_json_escaped(&mut out, &self.wayland.wayland_display);
        out.push('"');
        if let Some(cdp) = &self.cdp_endpoint {
            out.push_str(",\"cdp_endpoint\":\"");
            push_json_escaped(&mut out, cdp);
            out.push('"');
        }
        out.push_str(",\"program\":\"");
        push_json_escaped(&mut out, &self.scoped_sandbox.program);
        out.push_str("\",\"args\":[");
        for (idx, arg) in self.scoped_sandbox.args.iter().enumerate() {
            if idx > 0 {
                out.push(',');
            }
            out.push('"');
            push_json_escaped(&mut out, arg);
            out.push('"');
        }
        out.push_str("],\"pqc_env\":{");
        for (idx, (k, v)) in self.pqc_env.iter().enumerate() {
            if idx > 0 {
                out.push(',');
            }
            out.push('"');
            push_json_escaped(&mut out, k);
            out.push_str("\":\"");
            push_json_escaped(&mut out, v);
            out.push('"');
        }
        out.push_str("},\"isolation_guarantees\":[");
        for (idx, g) in self.isolation_guarantees.iter().enumerate() {
            if idx > 0 {
                out.push(',');
            }
            out.push('"');
            push_json_escaped(&mut out, g);
            out.push('"');
        }
        out.push_str("]}");
        out
    }
}

/// Builds a deterministic, daemon-free Bubblewrap `osmund-headless dev` desktop plan.
/// Rejects host `$HOME` / root binds, invalid agent IDs, and unsafe allowlist entries.
pub fn build_dev_desktop_plan(cfg: &DevDesktopConfig) -> Result<DevDesktopPlan, String> {
    validate_agent_id(&cfg.agent_id)?;
    validate_safe_abs_path(&cfg.workspace_dir, "workspace_dir")?;

    // Never allow mounting `/` or `/root` or `/etc` as an agent dev workspace
    if matches!(
        cfg.workspace_dir.as_str(),
        "/" | "/root" | "/etc" | "/home" | "/var" | "/usr"
    ) {
        return Err(format!(
            "refusing to bind sensitive host path '{}' as an agent dev workspace",
            cfg.workspace_dir
        ));
    }

    // Validate every allowlisted domain against SSRF/internal hostname rules
    for domain in &cfg.allow_domains {
        let probe_host = domain.trim().trim_start_matches("*.");
        let probe_url = format!("https://{probe_host}/");
        let egress_policy = EgressPolicy {
            allowed_domains: vec![probe_host.to_string()],
            ..EgressPolicy::default()
        };
        let dec = validate_egress_static(&probe_url, &egress_policy);
        if !dec.allowed {
            return Err(format!(
                "refusing unsafe dev egress allow_domain '{domain}': {}",
                dec.reason
            ));
        }
    }

    let reflink_setup = match &cfg.base_template_dir {
        Some(base) => Some(build_reflink_workspace_cmd(base, &cfg.workspace_dir)?),
        None => None,
    };

    let mut alloc = VirtualSessionAllocator::new();
    let session: AgentVirtualSession = alloc.allocate(&cfg.agent_id)?;
    let wayland = build_virtual_wayland_plan(
        &session,
        cfg.viewport_width.clamp(640, 3840),
        cfg.viewport_height.clamp(480, 2160),
    );
    let gpui = if cfg.enable_gpui_headless {
        Some(build_headless_gpui_plan(
            &session,
            wayland.width,
            wayland.height,
        ))
    } else {
        None
    };

    let mcp_unix_socket = format!("{}/mcp.sock", session.xdg_runtime_dir);
    let mut pqc_env = Vec::new();
    if cfg.enforce_pqc_transport {
        pqc_env.push(("OPENSSL_CONF".into(), "/etc/ssl/osmund-pqc.cnf".into()));
        pqc_env.push((
            "OSMUND_PQC_TLS_GROUPS".into(),
            format!(
                "{}:SecP256r1MLKEM768:X25519:P-256",
                PqcKemAlgorithm::MlKem768X25519.tls_group_name()
            ),
        ));
        pqc_env.push(("OSMUND_PQC_TLS_MIN".into(), "TLSv1.3".into()));
        pqc_env.push((
            "OSMUND_PQC_SSH_KEX".into(),
            format!(
                "{},sntrup761x25519-sha512@openssh.com",
                PqcKemAlgorithm::MlKem768X25519.ssh_kex_name()
            ),
        ));
    }

    let mut sandbox_cfg = SandboxConfig::minimal(
        cfg.agent_id.clone(),
        cfg.workspace_dir.clone(),
        cfg.command.clone(),
    );
    // Keep network isolated by default; even with allow_domains, traffic goes via local egress proxy
    sandbox_cfg.network = SandboxNetworkMode::Isolated;

    let scoped_sandbox = build_scoped_bwrap_plan(&sandbox_cfg, &cfg.scope)?;

    let mut guarantees = vec![
        "zero-docker-daemon".into(),
        "bwrap-userns-pidns-netns".into(),
        format!("cgroup-v2-memory-max-{}m", cfg.scope.memory_max_mb),
        "no-host-ssh-or-cloud-creds".into(),
        "af-unix-zero-vision-mcp".into(),
        "ssrf-egress-guarded".into(),
    ];
    if cfg.enforce_pqc_transport {
        guarantees.push("pqc-mlkem768-ssh-and-tls13".into());
    }
    if reflink_setup.is_some() {
        guarantees.push("btrfs-reflink-ephemeral-workspace".into());
    }
    if gpui.is_some() {
        guarantees.push("zero-display-headless-gpui".into());
    }

    Ok(DevDesktopPlan {
        agent_id: cfg.agent_id.clone(),
        workspace_dir: cfg.workspace_dir.clone(),
        mcp_unix_socket,
        cdp_endpoint: if cfg.enable_browser_context {
            Some(format!(
                "http://{}:{}",
                session.cdp_bind_addr, session.cdp_port
            ))
        } else {
            None
        },
        reflink_setup,
        scoped_sandbox,
        wayland,
        gpui,
        pqc_env,
        allowed_domains: cfg.allow_domains.clone(),
        isolation_guarantees: guarantees,
    })
}

/// Persisted record of an active `osmund-headless dev` isolated desktop workspace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DevDesktopRecord {
    pub agent_id: String,
    pub workspace_dir: String,
    pub wayland_display: String,
    pub mcp_unix_socket: String,
    pub created_unix: u64,
}

/// Lightweight zero-dependency TSV registry for active `osmund-headless dev` workspaces.
#[derive(Debug, Clone)]
pub struct DevDesktopStore {
    file_path: PathBuf,
}

impl DevDesktopStore {
    pub fn new(state_dir: impl AsRef<Path>) -> Self {
        Self {
            file_path: state_dir.as_ref().join("dev-desktops.tsv"),
        }
    }

    pub fn list(&self) -> Result<Vec<DevDesktopRecord>, String> {
        let Ok(raw) = fs::read_to_string(&self.file_path) else {
            return Ok(Vec::new());
        };
        let mut out = Vec::new();
        for line in raw.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let parts: Vec<&str> = trimmed.split('\t').collect();
            if parts.len() != 5 {
                continue;
            }
            let Ok(created_unix) = parts[4].parse::<u64>() else {
                continue;
            };
            out.push(DevDesktopRecord {
                agent_id: parts[0].into(),
                workspace_dir: parts[1].into(),
                wayland_display: parts[2].into(),
                mcp_unix_socket: parts[3].into(),
                created_unix,
            });
        }
        Ok(out)
    }

    pub fn register(
        &self,
        plan: &DevDesktopPlan,
        now_unix: u64,
    ) -> Result<DevDesktopRecord, String> {
        let mut items = self.list()?;
        items.retain(|r| r.agent_id != plan.agent_id);
        let rec = DevDesktopRecord {
            agent_id: plan.agent_id.clone(),
            workspace_dir: plan.workspace_dir.clone(),
            wayland_display: plan.wayland.wayland_display.clone(),
            mcp_unix_socket: plan.mcp_unix_socket.clone(),
            created_unix: now_unix,
        };
        items.push(rec.clone());
        self.save(&items)?;
        Ok(rec)
    }

    pub fn remove(&self, agent_id: &str) -> Result<bool, String> {
        let mut items = self.list()?;
        let before = items.len();
        items.retain(|r| r.agent_id != agent_id);
        self.save(&items)?;
        Ok(items.len() < before)
    }

    fn save(&self, items: &[DevDesktopRecord]) -> Result<(), String> {
        if let Some(parent) = self.file_path.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("failed to create dev store dir {}: {e}", parent.display()))?;
        }
        let mut buf = String::with_capacity(items.len() * 128);
        for r in items {
            let _ = writeln!(
                buf,
                "{}\t{}\t{}\t{}\t{}",
                r.agent_id, r.workspace_dir, r.wayland_display, r.mcp_unix_socket, r.created_unix
            );
        }
        let tmp = self.file_path.with_extension("tsv.tmp");
        fs::write(&tmp, buf.as_bytes()).map_err(|e| format!("write dev store failed: {e}"))?;
        fs::rename(&tmp, &self.file_path).map_err(|e| format!("commit dev store failed: {e}"))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dev_desktop_plan_is_zero_docker_pqc_enforced_and_host_isolated() {
        let mut cfg = DevDesktopConfig::minimal(
            "agent-dev-01",
            "/var/lib/osmund-agents/agent-dev-01/workspace",
            vec!["cargo".into(), "test".into()],
        );
        cfg.base_template_dir = Some("/var/lib/osmund-agents/templates/rust-base".into());
        cfg.allow_domains = vec!["docs.rs".into(), "*.github.com".into()];

        let plan = build_dev_desktop_plan(&cfg).unwrap();
        assert_eq!(plan.scoped_sandbox.program, "systemd-run");
        assert!(plan.scoped_sandbox.args.contains(&"bwrap".to_string()));
        assert!(plan
            .scoped_sandbox
            .args
            .contains(&"--unshare-net".to_string()));
        assert!(plan.reflink_setup.is_some());
        assert!(plan.gpui.is_some());
        assert!(plan
            .cdp_endpoint
            .as_deref()
            .unwrap()
            .starts_with("http://127.0.0.1:"));
        assert!(plan
            .isolation_guarantees
            .contains(&"zero-docker-daemon".to_string()));
        assert!(plan
            .isolation_guarantees
            .contains(&"pqc-mlkem768-ssh-and-tls13".to_string()));

        let json = plan.to_json();
        assert!(json.contains("\"docker_required\":false"));
        assert!(json.contains("X25519MLKEM768"));
        assert!(json.contains("mlkem768x25519-sha256"));
    }

    #[test]
    fn dev_desktop_rejects_sensitive_host_paths_and_ssrf_allow_domains() {
        let bad_root = DevDesktopConfig::minimal("a1", "/", vec!["bash".into()]);
        assert!(build_dev_desktop_plan(&bad_root).is_err());

        let mut bad_ssrf = DevDesktopConfig::minimal(
            "a1",
            "/var/lib/osmund-agents/a1/workspace",
            vec!["bash".into()],
        );
        bad_ssrf.allow_domains = vec!["169.254.169.254".into()];
        assert!(build_dev_desktop_plan(&bad_ssrf).is_err());
    }

    #[test]
    fn dev_desktop_store_registers_lists_and_removes_workspaces() {
        let dir = std::env::temp_dir().join(format!("osmund-dev-store-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let store = DevDesktopStore::new(&dir);

        let cfg = DevDesktopConfig::minimal(
            "agent-dev-02",
            "/var/lib/osmund-agents/agent-dev-02/workspace",
            vec!["bash".into()],
        );
        let plan = build_dev_desktop_plan(&cfg).unwrap();
        let rec = store.register(&plan, 12_000).unwrap();
        assert_eq!(rec.agent_id, "agent-dev-02");
        assert_eq!(store.list().unwrap().len(), 1);
        assert!(store.remove("agent-dev-02").unwrap());
        assert!(store.list().unwrap().is_empty());

        let _ = fs::remove_dir_all(&dir);
    }
}

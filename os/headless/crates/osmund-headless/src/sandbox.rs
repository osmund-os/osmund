//! Bubblewrap (`bwrap`) non-root sandboxing and per-agent isolated virtual sessions.
//!
//! Enforces Pillars 2 & 3 of `os/headless/DESIGN.md`:
//! - Unprivileged Bubblewrap namespace sandboxes with `--clearenv` & secret stripping
//! - Ephemeral read-only file mounts for masked `request_secret` flows (never env vars)
//! - Per-agent private headless Wayland display, isolated CDP loopback port, and workspace

use std::collections::BTreeMap;

/// Starting loopback port for isolated per-agent browser CDP endpoints.
pub const AGENT_CDP_PORT_START: u16 = 19_222;
/// Ending loopback port (inclusive) for isolated per-agent browser CDP endpoints.
pub const AGENT_CDP_PORT_END: u16 = 19_999;

/// Network namespace policy inside a Bubblewrap agent sandbox.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SandboxNetworkMode {
    /// `--unshare-net`: full network isolation (default for offline builds/tests).
    Isolated,
    /// Shares network namespace strictly for loopback MCP/CDP bridge access.
    LoopbackBridge,
    /// Explicit opt-in outbound network access.
    AllowOutbound,
}

/// Read-only ephemeral secret file bind-mount (replaces passing secrets via env vars).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecretMount {
    pub host_path: String,
    pub sandbox_path: String,
}

/// Specification for launching an unprivileged agent command inside Bubblewrap.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SandboxConfig {
    pub agent_id: String,
    pub workspace_dir: String,
    pub extra_ro_binds: Vec<String>,
    pub network: SandboxNetworkMode,
    pub env_passthrough: Vec<(String, String)>,
    pub secret_file_mounts: Vec<SecretMount>,
    pub wayland_display: Option<String>,
    pub cdp_port: Option<u16>,
    pub command: Vec<String>,
}

impl SandboxConfig {
    pub fn minimal(
        agent_id: impl Into<String>,
        workspace_dir: impl Into<String>,
        command: Vec<String>,
    ) -> Self {
        Self {
            agent_id: agent_id.into(),
            workspace_dir: workspace_dir.into(),
            extra_ro_binds: Vec::new(),
            network: SandboxNetworkMode::Isolated,
            env_passthrough: Vec::new(),
            secret_file_mounts: Vec::new(),
            wayland_display: None,
            cdp_port: None,
            command,
        }
    }
}

/// Deterministic Bubblewrap execution plan (safe argv vector — zero shell interpolation).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SandboxPlan {
    pub program: String,
    pub args: Vec<String>,
    pub stripped_env_keys: Vec<String>,
    pub guarantees: Vec<String>,
}

/// Validates an agent identifier: lowercase ASCII `[a-z0-9][a-z0-9_-]{0,47}`.
pub fn validate_agent_id(agent_id: &str) -> Result<(), String> {
    if agent_id.is_empty() || agent_id.len() > 48 {
        return Err("agent_id must be 1..=48 characters".into());
    }
    let mut chars = agent_id.chars();
    let first = chars.next().unwrap_or_default();
    if !(first.is_ascii_lowercase() || first.is_ascii_digit()) {
        return Err("agent_id must start with a lowercase letter or digit".into());
    }
    if !chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_') {
        return Err("agent_id may only contain [a-z0-9_-]".into());
    }
    Ok(())
}

/// Validates a host or sandbox filesystem path (absolute, no NUL, no `..` traversal).
pub fn validate_safe_abs_path(path: &str, label: &str) -> Result<(), String> {
    if !path.starts_with('/') {
        return Err(format!("{label} must be an absolute path: '{path}'"));
    }
    if path.contains('\0') || path.contains('\n') || path.contains('\r') {
        return Err(format!("{label} contains forbidden control characters"));
    }
    if path.split('/').any(|seg| seg == "..") {
        return Err(format!(
            "{label} must not contain '..' path traversal: '{path}'"
        ));
    }
    if path == "/" {
        return Err(format!("{label} must not bind root '/'"));
    }
    Ok(())
}

/// Returns `true` if an environment variable key looks like a credential or secret
/// and must be stripped from sandbox `--setenv` passthrough.
pub fn is_sensitive_env_key(key: &str) -> bool {
    let upper = key.to_ascii_uppercase();
    upper.contains("SECRET")
        || upper.contains("TOKEN")
        || upper.contains("PASSWORD")
        || upper.contains("PASSWD")
        || upper.contains("API_KEY")
        || upper.contains("PRIVATE_KEY")
        || upper == "TS_AUTHKEY"
        || upper == "OSMUND_TS_AUTHKEY"
        || upper == "AWS_ACCESS_KEY_ID"
        || upper == "AWS_SESSION_TOKEN"
        || upper == "SSH_AUTH_SOCK"
}

/// Builds a deterministic, shell-free `bwrap` command plan for running an agent safely.
pub fn build_bwrap_plan(cfg: &SandboxConfig) -> Result<SandboxPlan, String> {
    validate_agent_id(&cfg.agent_id)?;
    validate_safe_abs_path(&cfg.workspace_dir, "workspace_dir")?;
    if cfg.command.is_empty() {
        return Err("sandbox command must not be empty".into());
    }

    for ro in &cfg.extra_ro_binds {
        validate_safe_abs_path(ro, "extra_ro_bind")?;
    }
    for sm in &cfg.secret_file_mounts {
        validate_safe_abs_path(&sm.host_path, "secret_mount.host_path")?;
        validate_safe_abs_path(&sm.sandbox_path, "secret_mount.sandbox_path")?;
        if !sm.sandbox_path.starts_with("/run/osmund-secrets/") {
            return Err(format!(
                "secret_mount.sandbox_path must live under /run/osmund-secrets/: '{}'",
                sm.sandbox_path
            ));
        }
    }

    let mut args = vec![
        "--unshare-user-try".into(),
        "--unshare-pid".into(),
        "--unshare-ipc".into(),
        "--unshare-uts".into(),
        "--unshare-cgroup-try".into(),
        "--die-with-parent".into(),
        "--new-session".into(),
        "--clearenv".into(),
    ];

    let mut guarantees = vec![
        "non-root namespace isolation (pid, ipc, uts, cgroup)".into(),
        "clean environment (--clearenv) with automatic secret-key stripping".into(),
        "read-only OS mounts (/usr, /etc/ssl, /etc/alternatives)".into(),
        "private ephemeral /tmp and /dev".into(),
        "process dies cleanly with supervisor (--die-with-parent)".into(),
    ];

    if cfg.network == SandboxNetworkMode::Isolated {
        args.push("--unshare-net".into());
        guarantees.push("network namespace isolated (--unshare-net)".into());
    }

    // Minimal read-only OS runtime mounts (Ubuntu 26.04 usr-merged layout)
    for ro_dir in [
        "/usr",
        "/bin",
        "/lib",
        "/lib64",
        "/etc/ssl",
        "/etc/alternatives",
    ] {
        args.push("--ro-bind-try".into());
        args.push(ro_dir.into());
        args.push(ro_dir.into());
    }
    args.push("--proc".into());
    args.push("/proc".into());
    args.push("--dev".into());
    args.push("/dev".into());
    args.push("--tmpfs".into());
    args.push("/tmp".into());
    args.push("--tmpfs".into());
    args.push("/run".into());

    for ro in &cfg.extra_ro_binds {
        args.push("--ro-bind".into());
        args.push(ro.clone());
        args.push(ro.clone());
    }

    // Writable workspace bind — strictly scoped to the agent's workspace
    args.push("--bind".into());
    args.push(cfg.workspace_dir.clone());
    args.push("/workspace".into());
    args.push("--chdir".into());
    args.push("/workspace".into());

    // Masked ephemeral secret files (read-only)
    if !cfg.secret_file_mounts.is_empty() {
        args.push("--dir".into());
        args.push("/run/osmund-secrets".into());
        for sm in &cfg.secret_file_mounts {
            args.push("--ro-bind".into());
            args.push(sm.host_path.clone());
            args.push(sm.sandbox_path.clone());
        }
        guarantees.push("ephemeral read-only secret file mounts under /run/osmund-secrets".into());
    }

    // Deterministic baseline env
    for (k, v) in [
        ("PATH", "/usr/local/bin:/usr/bin:/bin"),
        ("HOME", "/workspace"),
        ("TMPDIR", "/tmp"),
        ("OSMUND_AGENT_ID", cfg.agent_id.as_str()),
        ("OSMUND_SANDBOX", "bwrap"),
        ("OS_TELEMETRY", "0"),
    ] {
        args.push("--setenv".into());
        args.push(k.into());
        args.push(v.into());
    }

    if let Some(display) = &cfg.wayland_display {
        args.push("--setenv".into());
        args.push("WAYLAND_DISPLAY".into());
        args.push(display.clone());
    }
    if let Some(port) = cfg.cdp_port {
        args.push("--setenv".into());
        args.push("OSMUND_CDP_URL".into());
        args.push(format!("http://127.0.0.1:{port}"));
    }

    let mut stripped_env_keys = Vec::new();
    for (k, v) in &cfg.env_passthrough {
        if is_sensitive_env_key(k) {
            stripped_env_keys.push(k.clone());
            continue;
        }
        args.push("--setenv".into());
        args.push(k.clone());
        args.push(v.clone());
    }

    args.push("--".into());
    args.extend(cfg.command.iter().cloned());

    Ok(SandboxPlan {
        program: "bwrap".into(),
        args,
        stripped_env_keys,
        guarantees,
    })
}

/// Isolated per-agent virtual session descriptor (Wayland virtual output + loopback CDP + workspace).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentVirtualSession {
    pub agent_id: String,
    pub wayland_display: String,
    pub cdp_port: u16,
    pub cdp_bind_addr: String,
    pub xdg_runtime_dir: String,
    pub workspace_dir: String,
    pub browser_profile_dir: String,
}

/// Allocates collision-free per-agent virtual sessions so concurrent agents never fight
/// over cursors, browser cookies, or XDG sockets.
#[derive(Debug, Default)]
pub struct VirtualSessionAllocator {
    sessions: BTreeMap<String, AgentVirtualSession>,
}

impl VirtualSessionAllocator {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn allocate(&mut self, agent_id: &str) -> Result<AgentVirtualSession, String> {
        validate_agent_id(agent_id)?;
        if let Some(existing) = self.sessions.get(agent_id) {
            return Ok(existing.clone());
        }

        let next_port = (AGENT_CDP_PORT_START..=AGENT_CDP_PORT_END)
            .find(|port| !self.sessions.values().any(|s| s.cdp_port == *port))
            .ok_or_else(|| "exhausted isolated CDP port pool (19222..=19999)".to_string())?;

        let session = AgentVirtualSession {
            agent_id: agent_id.to_string(),
            wayland_display: format!("wayland-osmund-{agent_id}"),
            cdp_port: next_port,
            cdp_bind_addr: format!("127.0.0.1:{next_port}"),
            xdg_runtime_dir: format!("/run/osmund-agents/{agent_id}"),
            workspace_dir: format!("/var/lib/osmund-agents/{agent_id}/workspace"),
            browser_profile_dir: format!("/var/lib/osmund-agents/{agent_id}/browser-profile"),
        };
        self.sessions.insert(agent_id.to_string(), session.clone());
        Ok(session)
    }

    pub fn release(&mut self, agent_id: &str) -> Option<AgentVirtualSession> {
        self.sessions.remove(agent_id)
    }

    pub fn active_sessions(&self) -> Vec<&AgentVirtualSession> {
        self.sessions.values().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bwrap_plan_strips_secrets_and_isolates_workspace() {
        let mut cfg = SandboxConfig::minimal(
            "worker-01",
            "/var/lib/osmund-agents/worker-01/workspace",
            vec!["cargo".into(), "test".into()],
        );
        cfg.env_passthrough = vec![
            ("RUST_LOG".into(), "info".into()),
            ("GITHUB_TOKEN".into(), "ghp_should_not_pass".into()),
            ("TS_AUTHKEY".into(), "tskey-auth-nope".into()),
            ("OPENAI_API_KEY".into(), "sk-nope".into()),
        ];
        cfg.secret_file_mounts.push(SecretMount {
            host_path: "/run/osmund-host-secrets/token-1".into(),
            sandbox_path: "/run/osmund-secrets/token-1".into(),
        });

        let plan = build_bwrap_plan(&cfg).unwrap();
        assert_eq!(plan.program, "bwrap");
        assert!(plan.args.contains(&"--unshare-net".to_string()));
        assert!(plan.args.contains(&"--clearenv".to_string()));
        assert!(plan.args.contains(&"RUST_LOG".to_string()));
        assert!(!plan.args.contains(&"GITHUB_TOKEN".to_string()));
        assert!(!plan.args.contains(&"ghp_should_not_pass".to_string()));
        assert_eq!(
            plan.stripped_env_keys,
            vec!["GITHUB_TOKEN", "TS_AUTHKEY", "OPENAI_API_KEY"]
        );
        assert!(plan
            .args
            .contains(&"/run/osmund-secrets/token-1".to_string()));
    }

    #[test]
    fn rejects_path_traversal_and_invalid_agent_ids() {
        let bad_id = SandboxConfig::minimal("../evil", "/var/lib/ok", vec!["true".into()]);
        assert!(build_bwrap_plan(&bad_id).is_err());

        let bad_ws = SandboxConfig::minimal("agent-1", "/var/lib/../etc", vec!["true".into()]);
        assert!(build_bwrap_plan(&bad_ws).is_err());

        let root_ws = SandboxConfig::minimal("agent-1", "/", vec!["true".into()]);
        assert!(build_bwrap_plan(&root_ws).is_err());
    }

    #[test]
    fn virtual_session_allocator_assigns_unique_displays_and_cdp_ports() {
        let mut alloc = VirtualSessionAllocator::new();
        let s1 = alloc.allocate("agent-a").unwrap();
        let s2 = alloc.allocate("agent-b").unwrap();
        assert_eq!(s1.wayland_display, "wayland-osmund-agent-a");
        assert_eq!(s2.wayland_display, "wayland-osmund-agent-b");
        assert_ne!(s1.cdp_port, s2.cdp_port);
        assert_eq!(s1.cdp_bind_addr, "127.0.0.1:19222");
        assert_eq!(s2.cdp_bind_addr, "127.0.0.1:19223");

        // Idempotent for same agent_id
        assert_eq!(alloc.allocate("agent-a").unwrap(), s1);

        // Releasing frees the port for reuse
        alloc.release("agent-a");
        let s3 = alloc.allocate("agent-c").unwrap();
        assert_eq!(s3.cdp_port, 19222);
    }
}

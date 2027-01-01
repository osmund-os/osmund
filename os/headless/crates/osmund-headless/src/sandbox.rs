//! Bubblewrap (`bwrap`) non-root sandboxing, per-agent isolated virtual sessions
//! (headless Wayland virtual outputs + loopback-only Chromium/Brave CDP), persistent session
//! registry, and `GuardedComputerDriver<HeadlessVirtualComputerDriver>` integration.
//!
//! Enforces Pillars 2 & 3 of `os/headless/DESIGN.md`:
//! - Unprivileged Bubblewrap namespace sandboxes with `--clearenv` & secret stripping
//! - Ephemeral read-only file mounts for masked `request_secret` flows (never env vars)
//! - Per-agent private headless Wayland display, isolated loopback CDP port, and workspace

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use osmund_core::redact_pii;
use osmund_mcp::{
    is_loopback_cdp_endpoint, ComputerDriver, GuardedComputerDriver, Observation, SafetyPolicy,
    UiElement,
};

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

/// Result of executing (or dry-running) a Bubblewrap sandbox plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SandboxExecResult {
    pub executed: bool,
    pub exit_code: i32,
    pub stdout: String,
    pub stderr: String,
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

/// Validates a host or sandbox filesystem path (absolute, no NUL/CR/LF, no `..` traversal)
/// in a single byte pass.
#[inline]
pub fn validate_safe_abs_path(path: &str, label: &str) -> Result<(), String> {
    let bytes = path.as_bytes();
    if bytes.is_empty() || bytes[0] != b'/' {
        return Err(format!("{label} must be an absolute path: '{path}'"));
    }
    if bytes.len() == 1 {
        return Err(format!("{label} must not bind root '/'"));
    }
    let mut seg_start = 1;
    for (i, &b) in bytes.iter().enumerate().skip(1) {
        if matches!(b, b'\0' | b'\n' | b'\r') {
            return Err(format!("{label} contains forbidden control characters"));
        }
        if b == b'/' {
            if i - seg_start == 2 && bytes[seg_start] == b'.' && bytes[seg_start + 1] == b'.' {
                return Err(format!(
                    "{label} must not contain '..' path traversal: '{path}'"
                ));
            }
            seg_start = i + 1;
        }
    }
    if bytes.len() - seg_start == 2 && bytes[seg_start] == b'.' && bytes[seg_start + 1] == b'.' {
        return Err(format!(
            "{label} must not contain '..' path traversal: '{path}'"
        ));
    }
    Ok(())
}

/// Zero-allocation ASCII case-insensitive substring check.
#[inline]
fn contains_ignore_ascii_case(haystack: &str, needle: &str) -> bool {
    let h = haystack.as_bytes();
    let n = needle.as_bytes();
    if n.is_empty() || n.len() > h.len() {
        return n.is_empty();
    }
    h.windows(n.len()).any(|w| w.eq_ignore_ascii_case(n))
}

/// Returns `true` if an environment variable key looks like a credential or secret
/// and must be stripped from sandbox `--setenv` passthrough.
#[inline]
pub fn is_sensitive_env_key(key: &str) -> bool {
    contains_ignore_ascii_case(key, "SECRET")
        || contains_ignore_ascii_case(key, "TOKEN")
        || contains_ignore_ascii_case(key, "PASSWORD")
        || contains_ignore_ascii_case(key, "PASSWD")
        || contains_ignore_ascii_case(key, "API_KEY")
        || contains_ignore_ascii_case(key, "PRIVATE_KEY")
        || key.eq_ignore_ascii_case("TS_AUTHKEY")
        || key.eq_ignore_ascii_case("OSMUND_TS_AUTHKEY")
        || key.eq_ignore_ascii_case("AWS_ACCESS_KEY_ID")
        || key.eq_ignore_ascii_case("AWS_SESSION_TOKEN")
        || key.eq_ignore_ascii_case("SSH_AUTH_SOCK")
}

/// Builds a deterministic, shell-free `bwrap` command plan for running an agent safely.
pub fn build_bwrap_plan(cfg: &SandboxConfig) -> Result<SandboxPlan, String> {
    validate_agent_id(&cfg.agent_id)?;
    validate_safe_abs_path(&cfg.workspace_dir, "workspace_dir")?;
    if cfg.command.is_empty() || cfg.command.iter().any(|c| c.is_empty() || c.contains('\0')) {
        return Err("sandbox command must be non-empty and free of NUL bytes".into());
    }

    if let Some(display) = &cfg.wayland_display {
        if display.is_empty()
            || display.len() > 64
            || display.contains("..")
            || !display
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        {
            return Err(format!("invalid wayland_display '{display}'"));
        }
    }

    for (k, v) in &cfg.env_passthrough {
        let kb = k.as_bytes();
        let key_ok = !kb.is_empty()
            && kb.len() <= 128
            && (kb[0].is_ascii_alphabetic() || kb[0] == b'_')
            && kb[1..]
                .iter()
                .all(|b| b.is_ascii_alphanumeric() || *b == b'_');
        if !key_ok || v.contains('\0') {
            return Err(format!("invalid sandbox env variable '{k}'"));
        }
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

    let est_args = 58
        + cfg.extra_ro_binds.len() * 3
        + cfg.secret_file_mounts.len() * 3
        + cfg.env_passthrough.len() * 3
        + cfg.command.len();
    let mut args = Vec::with_capacity(est_args);
    args.extend(
        [
            "--unshare-user-try",
            "--unshare-pid",
            "--unshare-ipc",
            "--unshare-uts",
            "--unshare-cgroup-try",
            "--die-with-parent",
            "--new-session",
            "--clearenv",
        ]
        .into_iter()
        .map(String::from),
    );

    let mut guarantees = Vec::with_capacity(7);
    guarantees.extend(
        [
            "non-root namespace isolation (pid, ipc, uts, cgroup)",
            "clean environment (--clearenv) with automatic secret-key stripping",
            "read-only OS mounts (/usr, /etc/ssl, /etc/alternatives)",
            "private ephemeral /tmp and /dev",
            "process dies cleanly with supervisor (--die-with-parent)",
        ]
        .into_iter()
        .map(String::from),
    );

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
        let endpoint = format!("http://127.0.0.1:{port}");
        if !is_loopback_cdp_endpoint(&endpoint) {
            return Err(format!("invalid loopback CDP endpoint '{endpoint}'"));
        }
        args.push("--setenv".into());
        args.push("OSMUND_CDP_URL".into());
        args.push(endpoint);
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

/// Executes a `SandboxPlan` via `std::process::Command` without shell interpolation.
/// When `dry_run` is `true`, validates and returns without spawning `bwrap`.
pub fn execute_bwrap_plan(plan: &SandboxPlan, dry_run: bool) -> Result<SandboxExecResult, String> {
    if plan.program != "bwrap" {
        return Err(format!(
            "refusing unexpected sandbox program '{}'",
            plan.program
        ));
    }
    if dry_run {
        return Ok(SandboxExecResult {
            executed: false,
            exit_code: 0,
            stdout: format!("{} {}", plan.program, plan.args.join(" ")),
            stderr: String::new(),
        });
    }
    // bwrap stays in the sandbox as process 1, and `--clearenv` leaves its own environment readable
    // there in /proc/1/environ. So it gets none of ours.
    let output = Command::new(&plan.program)
        .args(&plan.args)
        .env_clear()
        .env("PATH", "/usr/local/bin:/usr/bin:/bin")
        .output()
        .map_err(|e| format!("failed to launch bwrap: {e}"))?;
    Ok(SandboxExecResult {
        executed: true,
        exit_code: output.status.code().unwrap_or(1),
        stdout: redact_pii(&String::from_utf8_lossy(&output.stdout)),
        stderr: redact_pii(&String::from_utf8_lossy(&output.stderr)),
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

impl AgentVirtualSession {
    /// Returns the validated loopback-only Chrome DevTools Protocol HTTP endpoint.
    pub fn cdp_http_url(&self) -> String {
        format!("http://{}", self.cdp_bind_addr)
    }

    /// Verifies that the session's CDP endpoint strictly satisfies `osmund_mcp::is_loopback_cdp_endpoint`.
    pub fn has_valid_loopback_cdp(&self) -> bool {
        is_loopback_cdp_endpoint(&self.cdp_http_url())
    }
}

/// Launch specification for a per-agent headless wlroots Wayland virtual output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VirtualWaylandPlan {
    pub wayland_display: String,
    pub env: Vec<(String, String)>,
    pub width: u32,
    pub height: u32,
}

/// Builds deterministic environment variables for an isolated headless Wayland virtual output
/// (`WLR_BACKENDS=headless`, zero physical GPU/input grab, isolated `XDG_RUNTIME_DIR`).
pub fn build_virtual_wayland_plan(
    session: &AgentVirtualSession,
    width: u32,
    height: u32,
) -> VirtualWaylandPlan {
    VirtualWaylandPlan {
        wayland_display: session.wayland_display.clone(),
        env: vec![
            ("WLR_BACKENDS".into(), "headless".into()),
            ("WLR_LIBINPUT_NO_DEVICES".into(), "1".into()),
            ("WAYLAND_DISPLAY".into(), session.wayland_display.clone()),
            ("XDG_RUNTIME_DIR".into(), session.xdg_runtime_dir.clone()),
            (
                "OSMUND_VIRTUAL_OUTPUT_SIZE".into(),
                format!("{width}x{height}"),
            ),
            ("OS_TELEMETRY".into(), "0".into()),
        ],
        width,
        height,
    }
}

/// Zero-display headless GPUI visual-verification environment plan (compatible with
/// `headless_app_context`, `BgraImage` readback, and `scene_snapshot` with zero GPU/compositor).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeadlessGpuiPlan {
    pub agent_id: String,
    pub snapshot_dir: String,
    pub env: Vec<(String, String)>,
}

/// Builds a deterministic zero-display headless GPUI environment for running GUI/GPUI apps
/// and automated visual readback (`BgraImage` / `scene_snapshot`) with zero compositor overhead.
pub fn build_headless_gpui_plan(
    session: &AgentVirtualSession,
    width: u32,
    height: u32,
) -> HeadlessGpuiPlan {
    let snapshot_dir = format!("/var/lib/osmund-agents/{}/gpui-snapshots", session.agent_id);
    HeadlessGpuiPlan {
        agent_id: session.agent_id.clone(),
        snapshot_dir: snapshot_dir.clone(),
        env: vec![
            ("OSMUND_GPUI_HEADLESS".into(), "1".into()),
            ("OSMUND_GPUI_BACKEND".into(), "zero-display".into()),
            ("OSMUND_GPUI_VIEWPORT".into(), format!("{width}x{height}")),
            ("OSMUND_GPUI_SNAPSHOT_DIR".into(), snapshot_dir),
            ("XDG_RUNTIME_DIR".into(), session.xdg_runtime_dir.clone()),
            ("OS_TELEMETRY".into(), "0".into()),
        ],
    }
}

/// Per-agent transient systemd cgroup v2 resource limits (`osmund-agent-<id>.scope`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentCgroupScopeSpec {
    pub memory_max_mb: u64,
    pub cpu_quota_percent: u32,
    pub tasks_max: u32,
    pub slice: String,
}

impl Default for AgentCgroupScopeSpec {
    fn default() -> Self {
        Self {
            memory_max_mb: 512,
            cpu_quota_percent: 100,
            tasks_max: 128,
            slice: "osmund-agent.slice".into(),
        }
    }
}

/// Wraps a `SandboxConfig` inside a per-agent transient systemd cgroup v2 scope (`systemd-run --scope`)
/// so a runaway browser tab or scraper is OOM-isolated without impacting sibling agents or the host.
pub fn build_scoped_bwrap_plan(
    cfg: &SandboxConfig,
    scope: &AgentCgroupScopeSpec,
) -> Result<SandboxPlan, String> {
    let inner = build_bwrap_plan(cfg)?;
    let unit_name = format!("osmund-agent-{}.scope", cfg.agent_id);
    let mut args = vec![
        "--scope".to_string(),
        "--quiet".to_string(),
        format!("--unit={unit_name}"),
        format!("--slice={}", scope.slice),
        "-p".to_string(),
        format!("MemoryMax={}M", scope.memory_max_mb.clamp(64, 65_536)),
        "-p".to_string(),
        format!("CPUQuota={}%", scope.cpu_quota_percent.clamp(10, 1600)),
        "-p".to_string(),
        format!("TasksMax={}", scope.tasks_max.clamp(16, 4096)),
        "--".to_string(),
        inner.program,
    ];
    args.extend(inner.args);
    let mut guarantees = inner.guarantees;
    guarantees.push(format!("cgroup-scope:{unit_name}"));
    Ok(SandboxPlan {
        program: "systemd-run".into(),
        args,
        stripped_env_keys: inner.stripped_env_keys,
        guarantees,
    })
}

/// Builds a shell-free copy-on-write reflink ephemeral workspace command (`cp --reflink=auto -a`)
/// so agents get instant (<1 ms, 0 extra disk on Btrfs) clean-room workspaces per task.
pub fn build_reflink_workspace_cmd(
    base_dir: &str,
    ephemeral_dir: &str,
) -> Result<SandboxPlan, String> {
    validate_safe_abs_path(base_dir, "base_dir")?;
    validate_safe_abs_path(ephemeral_dir, "ephemeral_dir")?;
    if base_dir == ephemeral_dir {
        return Err("ephemeral workspace path must differ from base_dir".into());
    }
    Ok(SandboxPlan {
        program: "cp".into(),
        args: vec![
            "--reflink=auto".into(),
            "-a".into(),
            "--".into(),
            base_dir.into(),
            ephemeral_dir.into(),
        ],
        stripped_env_keys: Vec::new(),
        guarantees: vec!["copy-on-write-reflink".into()],
    })
}

/// Launch specification for an isolated per-agent Chromium/Brave browser bound strictly to loopback CDP.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IsolatedBrowserPlan {
    pub binary: String,
    pub args: Vec<String>,
    pub cdp_endpoint: String,
}

/// Builds a shell-free argv plan for launching an isolated Chromium/Brave headless browser
/// for `session` with telemetry disabled and CDP bound strictly to `127.0.0.1:<cdp_port>`.
pub fn build_isolated_browser_plan(
    session: &AgentVirtualSession,
    binary: &str,
) -> Result<IsolatedBrowserPlan, String> {
    let allowed_bins = [
        "chromium",
        "chromium-browser",
        "brave-browser",
        "google-chrome",
    ];
    let base = binary.rsplit('/').next().unwrap_or(binary);
    if !allowed_bins.contains(&base) {
        return Err(format!(
            "unsupported browser binary '{binary}' (allowed: {})",
            allowed_bins.join(", ")
        ));
    }
    let cdp_endpoint = session.cdp_http_url();
    if !is_loopback_cdp_endpoint(&cdp_endpoint) {
        return Err(format!(
            "refusing non-loopback CDP endpoint '{cdp_endpoint}'"
        ));
    }
    let args = vec![
        "--headless=new".into(),
        "--remote-debugging-address=127.0.0.1".into(),
        format!("--remote-debugging-port={}", session.cdp_port),
        format!("--user-data-dir={}", session.browser_profile_dir),
        "--ozone-platform=wayland".into(),
        "--no-first-run".into(),
        "--no-default-browser-check".into(),
        "--disable-background-networking".into(),
        "--disable-component-update".into(),
        "--disable-default-apps".into(),
        "--disable-sync".into(),
        "--disable-crash-reporter".into(),
        "--disable-breakpad".into(),
    ];
    Ok(IsolatedBrowserPlan {
        binary: binary.to_string(),
        args,
        cdp_endpoint,
    })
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

    pub fn from_existing(sessions: Vec<AgentVirtualSession>) -> Self {
        let mut map = BTreeMap::new();
        for s in sessions {
            map.insert(s.agent_id.clone(), s);
        }
        Self { sessions: map }
    }
}

/// Persistent file-backed session registry (`<state_dir>/sessions.tsv`) so concurrent CLI/MCP
/// processes share collision-free Wayland display & loopback CDP port allocations.
#[derive(Debug, Clone)]
pub struct SessionStore {
    path: PathBuf,
}

impl SessionStore {
    pub fn new(state_dir: impl AsRef<Path>) -> Self {
        Self {
            path: state_dir.as_ref().join("sessions.tsv"),
        }
    }

    pub fn load_allocator(&self) -> Result<VirtualSessionAllocator, String> {
        if !self.path.exists() {
            return Ok(VirtualSessionAllocator::new());
        }
        let raw = fs::read_to_string(&self.path)
            .map_err(|e| format!("failed to read '{}': {e}", self.path.display()))?;
        let mut list = Vec::new();
        for line in raw.lines() {
            if line.trim().is_empty() {
                continue;
            }
            let cols: Vec<&str> = line.split('\t').collect();
            if cols.len() < 7 {
                continue;
            }
            if validate_agent_id(cols[0]).is_err() {
                continue;
            }
            let Ok(port) = cols[2].parse::<u16>() else {
                continue;
            };
            list.push(AgentVirtualSession {
                agent_id: cols[0].to_string(),
                wayland_display: cols[1].to_string(),
                cdp_port: port,
                cdp_bind_addr: cols[3].to_string(),
                xdg_runtime_dir: cols[4].to_string(),
                workspace_dir: cols[5].to_string(),
                browser_profile_dir: cols[6].to_string(),
            });
        }
        Ok(VirtualSessionAllocator::from_existing(list))
    }

    pub fn save_allocator(&self, alloc: &VirtualSessionAllocator) -> Result<(), String> {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("failed to create '{}': {e}", parent.display()))?;
        }
        let mut buf = String::new();
        for s in alloc.active_sessions() {
            buf.push_str(&format!(
                "{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
                s.agent_id,
                s.wayland_display,
                s.cdp_port,
                s.cdp_bind_addr,
                s.xdg_runtime_dir,
                s.workspace_dir,
                s.browser_profile_dir
            ));
        }
        fs::write(&self.path, buf)
            .map_err(|e| format!("failed to write '{}': {e}", self.path.display()))
    }

    pub fn allocate(&self, agent_id: &str) -> Result<AgentVirtualSession, String> {
        let mut alloc = self.load_allocator()?;
        let session = alloc.allocate(agent_id)?;
        self.save_allocator(&alloc)?;
        Ok(session)
    }

    pub fn release(&self, agent_id: &str) -> Result<Option<AgentVirtualSession>, String> {
        let mut alloc = self.load_allocator()?;
        let removed = alloc.release(agent_id);
        self.save_allocator(&alloc)?;
        Ok(removed)
    }

    pub fn list(&self) -> Result<Vec<AgentVirtualSession>, String> {
        let alloc = self.load_allocator()?;
        Ok(alloc.active_sessions().into_iter().cloned().collect())
    }
}

/// Per-agent headless Wayland virtual-output driver implementing `osmund_mcp::ComputerDriver`.
///
/// Designed to be wrapped in `osmund_mcp::GuardedComputerDriver` so headless virtual displays
/// enforce the exact same `TakeoverGate`, clipboard-denial, and PII-redaction contracts as desktop OSes.
pub struct HeadlessVirtualComputerDriver {
    session: AgentVirtualSession,
    recorded_actions: RefCell<Vec<String>>,
    elements: RefCell<Vec<UiElement>>,
}

impl HeadlessVirtualComputerDriver {
    pub fn new(session: AgentVirtualSession) -> Self {
        Self {
            session,
            recorded_actions: RefCell::new(Vec::new()),
            elements: RefCell::new(Vec::new()),
        }
    }

    pub fn session(&self) -> &AgentVirtualSession {
        &self.session
    }

    pub fn set_virtual_elements(&self, elements: Vec<UiElement>) {
        *self.elements.borrow_mut() = elements;
    }

    pub fn recorded_actions(&self) -> Vec<String> {
        self.recorded_actions.borrow().clone()
    }
}

impl ComputerDriver for HeadlessVirtualComputerDriver {
    fn observe(&self, include_clipboard: bool) -> Result<Observation, String> {
        self.recorded_actions
            .borrow_mut()
            .push(format!("observe(clipboard={include_clipboard})"));
        Ok(Observation {
            active_window: format!("virtual-output:{}", self.session.wayland_display),
            screen_locked: false,
            elements: self.elements.borrow().clone(),
        })
    }

    fn click(&self, target: &str, double: bool) -> Result<(), String> {
        if target.trim().is_empty() {
            return Err("click target must not be empty".into());
        }
        self.recorded_actions
            .borrow_mut()
            .push(format!("click(target={target},double={double})"));
        Ok(())
    }

    fn type_text(&self, target: Option<&str>, text: &str, submit: bool) -> Result<(), String> {
        self.recorded_actions.borrow_mut().push(format!(
            "type_text(target={},len={},submit={submit})",
            target.unwrap_or("<focused>"),
            text.len()
        ));
        Ok(())
    }

    fn press_key(&self, combo: &str) -> Result<(), String> {
        if combo.trim().is_empty() {
            return Err("key combo must not be empty".into());
        }
        self.recorded_actions
            .borrow_mut()
            .push(format!("press_key({combo})"));
        Ok(())
    }

    fn stop(&self) -> Result<(), String> {
        self.recorded_actions.borrow_mut().push("stop".into());
        Ok(())
    }
}

/// Wraps a per-agent headless virtual-output driver in `osmund_mcp::GuardedComputerDriver`
/// (zero-`dyn` static dispatch with `TakeoverGate` and PII redaction enabled).
pub fn guarded_virtual_driver(
    session: AgentVirtualSession,
    policy: SafetyPolicy,
) -> GuardedComputerDriver<HeadlessVirtualComputerDriver> {
    GuardedComputerDriver::new(HeadlessVirtualComputerDriver::new(session), policy)
}

#[cfg(test)]
mod tests {
    use super::*;
    use osmund_mcp::{BlockReason, GuardError};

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

        let dry = execute_bwrap_plan(&plan, true).unwrap();
        assert!(!dry.executed);
        assert_eq!(dry.exit_code, 0);
        assert!(dry.stdout.starts_with("bwrap "));
    }

    #[test]
    fn rejects_path_traversal_and_invalid_agent_ids() {
        let bad_id = SandboxConfig::minimal("../evil", "/var/lib/ok", vec!["true".into()]);
        assert!(build_bwrap_plan(&bad_id).is_err());

        let bad_ws = SandboxConfig::minimal("agent-1", "/var/lib/../etc", vec!["true".into()]);
        assert!(build_bwrap_plan(&bad_ws).is_err());

        let root_ws = SandboxConfig::minimal("agent-1", "/", vec!["true".into()]);
        assert!(build_bwrap_plan(&root_ws).is_err());

        let mut bad_wl = SandboxConfig::minimal("agent-1", "/var/lib/ok", vec!["true".into()]);
        bad_wl.wayland_display = Some("../etc/passwd".into());
        assert!(build_bwrap_plan(&bad_wl).is_err());

        let mut bad_env = SandboxConfig::minimal("agent-1", "/var/lib/ok", vec!["true".into()]);
        bad_env.env_passthrough.push(("BAD=KEY".into(), "1".into()));
        assert!(build_bwrap_plan(&bad_env).is_err());
    }

    #[test]
    fn virtual_session_allocator_and_persistent_store_manage_unique_loopback_cdp() {
        let dir =
            std::env::temp_dir().join(format!("osmund-session-store-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);

        let store = SessionStore::new(&dir);
        let s1 = store.allocate("agent-a").unwrap();
        let s2 = store.allocate("agent-b").unwrap();
        assert_eq!(s1.wayland_display, "wayland-osmund-agent-a");
        assert_eq!(s2.wayland_display, "wayland-osmund-agent-b");
        assert!(s1.has_valid_loopback_cdp());
        assert!(s2.has_valid_loopback_cdp());
        assert_ne!(s1.cdp_port, s2.cdp_port);
        assert_eq!(store.list().unwrap().len(), 2);

        let wl = build_virtual_wayland_plan(&s1, 1920, 1080);
        assert!(wl
            .env
            .iter()
            .any(|(k, v)| k == "WLR_BACKENDS" && v == "headless"));

        let gpui = build_headless_gpui_plan(&s1, 1280, 720);
        assert!(gpui
            .env
            .iter()
            .any(|(k, v)| k == "OSMUND_GPUI_BACKEND" && v == "zero-display"));
        assert!(gpui.snapshot_dir.ends_with("/agent-a/gpui-snapshots"));

        let browser = build_isolated_browser_plan(&s1, "chromium").unwrap();
        assert!(is_loopback_cdp_endpoint(&browser.cdp_endpoint));
        assert!(browser.args.contains(&"--disable-sync".to_string()));
        assert!(build_isolated_browser_plan(&s1, "/bin/sh").is_err());

        store.release("agent-a").unwrap();
        let s3 = store.allocate("agent-c").unwrap();
        assert_eq!(s3.cdp_port, AGENT_CDP_PORT_START);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn guarded_virtual_driver_enforces_takeover_gate_and_pii_redaction() {
        let mut alloc = VirtualSessionAllocator::new();
        let s1 = alloc.allocate("ui-worker").unwrap();
        let mut guarded = guarded_virtual_driver(s1, SafetyPolicy::default());
        guarded.inner().set_virtual_elements(vec![UiElement {
            id: "e1".into(),
            role: "textbox".into(),
            label: "Token ghp_secret999 for alice@osmund.uk".into(),
        }]);

        let obs = guarded.observe(true).unwrap();
        assert_eq!(obs.active_window, "virtual-output:wayland-osmund-ui-worker");
        assert!(!obs.elements[0].label.contains("ghp_secret999"));
        assert!(!obs.elements[0].label.contains("alice@osmund.uk"));

        // Must enforce 2500ms grace countdown before clicking
        assert!(matches!(
            guarded.click(1000, "e1", false, false),
            Err(GuardError::Blocked(
                BlockReason::GraceCountdownRequired { .. }
            ))
        ));

        guarded.gate_mut().mark_armed(1000);
        assert!(guarded.click(1001, "e1", false, false).is_ok());
        assert!(guarded.stop().is_ok());
    }

    #[test]
    fn scoped_bwrap_and_reflink_workspace_plans_enforce_cgroup_limits() {
        let cfg = SandboxConfig::minimal(
            "scraper-07",
            "/var/lib/osmund-agents/scraper-07/workspace",
            vec!["chromium".into()],
        );
        let plan = build_scoped_bwrap_plan(&cfg, &AgentCgroupScopeSpec::default()).unwrap();
        assert_eq!(plan.program, "systemd-run");
        assert!(plan
            .args
            .iter()
            .any(|a| a == "--unit=osmund-agent-scraper-07.scope"));
        assert!(plan.args.iter().any(|a| a == "MemoryMax=512M"));
        assert!(plan.args.iter().any(|a| a == "bwrap"));

        let reflink = build_reflink_workspace_cmd(
            "/var/lib/osmund-agents/base",
            "/var/lib/osmund-agents/scraper-07/ephemeral",
        )
        .unwrap();
        assert_eq!(reflink.program, "cp");
        assert!(reflink.args.contains(&"--reflink=auto".to_string()));
        assert!(build_reflink_workspace_cmd("/var/lib/a", "/var/lib/a").is_err());
    }
}

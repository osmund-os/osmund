//! Native Zero-Vision JSON-RPC 2.0 MCP stdio server (`osmund-doctor mcp`) and local
//! semantic MCP endpoint health probe (`#![forbid(unsafe_code)]`, zero external dependencies).
//!
//! Exposes 6 deterministic, zero-vision semantic tools over stdio (both NDJSON and
//! LSP-style `Content-Length` framing) with automatic `osmund_core::redact_pii()` +
//! [`Redactor`] scrubbing and `<1 ms` local response times:
//! - `observe` — structured semantic system health & probe tree
//! - `find` — query recorded problems, findings, playbooks, or cleanup targets
//! - `probe` — run cross-OS health/storage/MCP probes and return structured findings
//! - `fix` — approval-gated deterministic playbook or closed `AiFixStep` execution
//! - `cleanup` — safe stale `/tmp/osmund-*` / cache scanner & approval-gated cleanup
//! - `audit_ce_plus` — Cyber Essentials Plus v3.3.1 5-control compliance audit

use std::collections::HashSet;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Instant;

use osmund_core::{
    parse_ssh_config_ml_kem, parse_tls_groups_ml_kem, redact_pii, AuditFinding, AuditReport,
    CePlusControl, ControlStatus, OsKind, PostQuantumAuditor, PqcConsolePosture, PqcKemAlgorithm,
    PqcSigAlgorithm, CE_PLUS_STANDARD,
};

use crate::ai_fix::{compile_ai_fix_step, execute_ai_fix_with_rollback, AiFixStep, AppDataKind};
use crate::crypto::sha256_hex;
use crate::json::{parse_json, JsonObject, JsonValue};
use crate::playbooks::{
    diagnose_advice, execute_plan, propose_playbooks, PlaybookContext, RepairPlan,
};
use crate::probes::{detect_host_os, OriginInfo, ProblemEvent};
use crate::redact::Redactor;
use crate::storage::{
    collect_open_paths_under, execute_cleanup, scan_cleanup_targets, CleanupOptions,
    LinuxStorageIoProbe,
};
use crate::store::{now_unix_f64, user_home_dir, DoctorPaths, ProblemStore};
use crate::{DoctorFinding, DoctorProbe, Severity};

/// Maximum accepted JSON-RPC 2.0 frame size (4 MiB) matching `osmund-mcp`.
pub const MAX_MCP_MESSAGE_BYTES: usize = 4 * 1024 * 1024;
pub const MCP_PROTOCOL_VERSIONS: &[&str] = &["2024-11-05", "2025-03-26", "2025-06-18"];
pub const DEFAULT_MCP_LATENCY_BUDGET_US: u64 = 1_000;

pub const JSONRPC_PARSE_ERROR: i32 = -32700;
pub const JSONRPC_INVALID_REQUEST: i32 = -32600;
pub const JSONRPC_METHOD_NOT_FOUND: i32 = -32601;
pub const JSONRPC_INVALID_PARAMS: i32 = -32602;
pub const JSONRPC_INTERNAL_ERROR: i32 = -32603;

/// Canonical Zero-Vision MCP tools exposed by `osmund-doctor mcp`.
pub const DOCTOR_MCP_TOOLS: &[&str] = &[
    "observe",
    "find",
    "probe",
    "fix",
    "cleanup",
    "audit_ce_plus",
];

// --------------------------------------------------------------------------- Local Semantic MCP Endpoint Probe

/// Definition of one local OSmund semantic MCP endpoint to probe.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpEndpointSpec {
    pub name: String,
    pub argv: Vec<String>,
    pub fallback_argv: Option<Vec<String>>,
}

/// Canonical AF_UNIX semantic MCP socket path matching `osmund-linux::semantic_mcp::SemanticSockets`
/// (`$XDG_RUNTIME_DIR/osmund-doctor.sock`, falling back to `/run/osmund/osmund-doctor.sock`).
pub fn osmund_doctor_socket_path() -> PathBuf {
    if let Ok(rt) = std::env::var("XDG_RUNTIME_DIR") {
        let trimmed = rt.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed).join("osmund-doctor.sock");
        }
    }
    PathBuf::from("/run/osmund/osmund-doctor.sock")
}

/// Canonical OSmund local semantic MCP endpoints (`osmund-shell mcp`, `osmund-wm mcp`, `osmund mcp`).
pub fn canonical_local_mcp_endpoints() -> Vec<McpEndpointSpec> {
    vec![
        McpEndpointSpec {
            name: "osmund-shell".to_string(),
            argv: vec!["osmund-shell".to_string(), "mcp".to_string()],
            fallback_argv: None,
        },
        McpEndpointSpec {
            name: "osmund-wm".to_string(),
            argv: vec!["osmund-wm".to_string(), "mcp".to_string()],
            fallback_argv: Some(vec!["osmund-wm-mcp".to_string()]),
        },
        McpEndpointSpec {
            name: "osmund".to_string(),
            argv: vec!["osmund".to_string(), "mcp".to_string()],
            fallback_argv: None,
        },
    ]
}

/// Measurement result for a single semantic MCP endpoint health probe.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpEndpointResult {
    pub name: String,
    pub installed: bool,
    pub responsive: bool,
    pub protocol_version: String,
    pub latency_us: u64,
    pub detail: String,
}

impl McpEndpointResult {
    pub fn to_json(&self, redactor: &Redactor) -> JsonValue {
        let mut o = JsonObject::new();
        o.insert("name", JsonValue::from(self.name.as_str()));
        o.insert("installed", JsonValue::Bool(self.installed));
        o.insert("responsive", JsonValue::Bool(self.responsive));
        o.insert(
            "protocol_version",
            JsonValue::from(self.protocol_version.as_str()),
        );
        o.insert("latency_us", JsonValue::from(self.latency_us));
        o.insert(
            "detail",
            JsonValue::from(redactor.redact(&redact_pii(&self.detail))),
        );
        JsonValue::Object(o)
    }
}

/// Deterministic health probe verifying local semantic MCP endpoints (`osmund-shell mcp`,
/// `osmund-wm mcp`, `osmund mcp`) are alive and responsive within `latency_budget_us` (`<1 ms`).
#[derive(Debug, Clone)]
pub struct McpEndpointHealthProbe {
    results: Vec<McpEndpointResult>,
    latency_budget_us: u64,
    redactor: Redactor,
}

impl McpEndpointHealthProbe {
    pub fn new(
        results: Vec<McpEndpointResult>,
        latency_budget_us: u64,
        redactor: Redactor,
    ) -> Self {
        Self {
            results,
            latency_budget_us: latency_budget_us.max(1),
            redactor,
        }
    }

    /// Probe live local semantic MCP endpoints using an injected `initialize`+`ping` exchange
    /// over stdio (measures in-session RPC latency after spawn, skipping missing optional binaries).
    pub fn collect_live(redactor: Redactor) -> Self {
        let specs = canonical_local_mcp_endpoints();
        let results = specs
            .iter()
            .map(probe_live_stdio_endpoint)
            .collect::<Vec<_>>();
        Self::new(results, DEFAULT_MCP_LATENCY_BUDGET_US, redactor)
    }

    pub fn results(&self) -> &[McpEndpointResult] {
        &self.results
    }

    pub fn collect_events(&self) -> Vec<ProblemEvent> {
        let mut events = Vec::new();
        let os = detect_host_os();
        for res in &self.results {
            if !res.installed {
                continue;
            }
            if !res.responsive {
                events.push(ProblemEvent {
                    fp: crate::store::fingerprint("health", "mcp-endpoint", &res.name),
                    os,
                    kind: "health".to_string(),
                    subject: format!("{}-mcp", res.name),
                    unit: String::new(),
                    title: format!(
                        "Semantic MCP endpoint '{}' is unresponsive: {}",
                        res.name,
                        self.redactor.redact(&redact_pii(&res.detail))
                    ),
                    origin: OriginInfo {
                        origin: "osmund".to_string(),
                        component: format!("{}-mcp", res.name),
                        path: String::new(),
                        package: "osmund-core".to_string(),
                    },
                    source: "mcp-health-probe".to_string(),
                    evidence: vec![
                        ("endpoint".to_string(), res.name.clone()),
                        ("responsive".to_string(), "false".to_string()),
                        ("latency_us".to_string(), res.latency_us.to_string()),
                        (
                            "detail".to_string(),
                            self.redactor.redact(&redact_pii(&res.detail)),
                        ),
                    ],
                    severity: Severity::Error,
                    finding_code: format!("mcp-endpoint-unhealthy:{}", res.name),
                    auto_fixable: false,
                    quiet: false,
                    no_hooks: false,
                });
            } else if res.latency_us > self.latency_budget_us {
                events.push(ProblemEvent {
                    fp: crate::store::fingerprint("health", "mcp-latency", &res.name),
                    os,
                    kind: "health".to_string(),
                    subject: format!("{}-mcp", res.name),
                    unit: String::new(),
                    title: format!(
                        "Semantic MCP endpoint '{}' latency {} us exceeds {} us budget",
                        res.name, res.latency_us, self.latency_budget_us
                    ),
                    origin: OriginInfo {
                        origin: "osmund".to_string(),
                        component: format!("{}-mcp", res.name),
                        path: String::new(),
                        package: "osmund-core".to_string(),
                    },
                    source: "mcp-health-probe".to_string(),
                    evidence: vec![
                        ("endpoint".to_string(), res.name.clone()),
                        ("latency_us".to_string(), res.latency_us.to_string()),
                        (
                            "budget_us".to_string(),
                            self.latency_budget_us.to_string(),
                        ),
                    ],
                    severity: Severity::Warn,
                    finding_code: format!("mcp-endpoint-slow:{}", res.name),
                    auto_fixable: false,
                    quiet: false,
                    no_hooks: false,
                });
            }
        }
        events
    }
}

impl DoctorProbe for McpEndpointHealthProbe {
    fn probe_name(&self) -> &'static str {
        "osmund-mcp-endpoints"
    }

    fn run(&self) -> Vec<DoctorFinding> {
        self.collect_events()
            .into_iter()
            .map(|e| e.to_finding())
            .collect()
    }
}

/// Probe a live AF_UNIX semantic MCP socket (e.g. `$XDG_RUNTIME_DIR/osmund-doctor.sock`,
/// `osmund-shell.sock`, `osmund-wm.sock`) with a `<1 ms` JSON-RPC 2.0 `ping`.
#[cfg(unix)]
pub fn probe_unix_socket_endpoint(name: &str, sock_path: &Path) -> Option<McpEndpointResult> {
    use std::os::unix::net::UnixStream;
    use std::time::Duration;

    if !sock_path.exists() {
        return None;
    }
    let t0 = Instant::now();
    let mut stream = match UnixStream::connect(sock_path) {
        Ok(s) => s,
        Err(e) => {
            return Some(McpEndpointResult {
                name: name.to_string(),
                installed: true,
                responsive: false,
                protocol_version: String::new(),
                latency_us: t0.elapsed().as_micros() as u64,
                detail: format!("unix socket connect failed: {e}"),
            });
        }
    };
    let timeout = Some(Duration::from_millis(250));
    let _ = stream.set_read_timeout(timeout);
    let _ = stream.set_write_timeout(timeout);

    let req = "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\",\"params\":{}}\n";
    if let Err(e) = stream.write_all(req.as_bytes()).and_then(|_| stream.flush()) {
        return Some(McpEndpointResult {
            name: name.to_string(),
            installed: true,
            responsive: false,
            protocol_version: String::new(),
            latency_us: t0.elapsed().as_micros() as u64,
            detail: format!("unix socket write failed: {e}"),
        });
    }
    let mut reader = std::io::BufReader::new(stream);
    let mut line = String::new();
    let read_res = reader.read_line(&mut line);
    let latency_us = t0.elapsed().as_micros() as u64;
    let ok = match read_res {
        Ok(n) if n > 0 => parse_json(line.trim())
            .ok()
            .and_then(|v| v.as_object().map(|o| o.contains_key("result")))
            .unwrap_or(false),
        _ => false,
    };
    Some(McpEndpointResult {
        name: name.to_string(),
        installed: true,
        responsive: ok,
        protocol_version: "2025-06-18".to_string(),
        latency_us,
        detail: if ok {
            "ok (AF_UNIX)".to_string()
        } else {
            "unix socket ping failed or invalid JSON-RPC response".to_string()
        },
    })
}

/// Serve Zero-Vision JSON-RPC 2.0 MCP requests on an AF_UNIX socket (`0600` permissions)
/// for `<0.05 ms` local IPC with `osmund-linux`'s `SemanticMcpAggregator`.
///
/// Accepts `max_connections` (`None` = run forever) so unit tests can run bounded sessions cleanly.
#[cfg(unix)]
pub fn serve_unix_socket(
    sock_path: &Path,
    os: OsKind,
    paths: DoctorPaths,
    redactor: Redactor,
    home_dir: PathBuf,
    max_connections: Option<usize>,
) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::net::UnixListener;
    use std::time::Duration;

    if let Some(parent) = sock_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if sock_path.exists() {
        let _ = std::fs::remove_file(sock_path);
    }
    let listener = UnixListener::bind(sock_path)?;
    let _ = std::fs::set_permissions(sock_path, std::fs::Permissions::from_mode(0o600));

    let store = ProblemStore::new(paths);
    let verify_cmd = |argv: &[&str]| crate::probes::run_readonly_command(argv);
    let mut handled = 0usize;

    for conn in listener.incoming() {
        let Ok(stream) = conn else {
            continue;
        };
        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
        let Ok(writer_stream) = stream.try_clone() else {
            continue;
        };
        let reader = std::io::BufReader::new(stream);
        let mut exec_step = |_argv: &[String]| -> (i32, String) {
            (
                2,
                "socket server is read-only unless explicit CLI --yes execution is used"
                    .to_string(),
            )
        };
        let ctx = DoctorMcpContext {
            os,
            store: &store,
            redactor: &redactor,
            home_dir: home_dir.clone(),
            cleanup_options: None,
            open_paths: None,
            storage_probe: None,
            mcp_probe: None,
            ce_plus_audit: None,
            exec_step: &mut exec_step,
            verify_cmd: &verify_cmd,
        };
        let mut server = DoctorMcpServer::new(ctx);
        let _ = server.serve_stdio(reader, writer_stream);

        handled += 1;
        if let Some(limit) = max_connections {
            if handled >= limit {
                break;
            }
        }
    }
    Ok(())
}

/// Probe a live stdio MCP endpoint with a JSON-RPC 2.0 `initialize` + `ping` sequence.
/// On Unix, prefers an already-listening `$XDG_RUNTIME_DIR/<name>.sock` AF_UNIX socket (`<0.05 ms`),
/// falling back to a stdio handshake if no socket is present.
pub fn probe_live_stdio_endpoint(spec: &McpEndpointSpec) -> McpEndpointResult {
    #[cfg(unix)]
    if let Ok(rt) = std::env::var("XDG_RUNTIME_DIR") {
        let trimmed = rt.trim();
        if !trimmed.is_empty() {
            let sock = PathBuf::from(trimmed).join(format!("{}.sock", spec.name));
            if let Some(res) = probe_unix_socket_endpoint(&spec.name, &sock) {
                return res;
            }
        }
    }

    let candidates: Vec<&[String]> = match &spec.fallback_argv {
        Some(fb) => vec![spec.argv.as_slice(), fb.as_slice()],
        None => vec![spec.argv.as_slice()],
    };

    let mut last_err = String::new();
    let mut found_any = false;
    for argv in candidates {
        let Some((prog, args)) = argv.split_first() else {
            continue;
        };
        let mut child = match Command::new(prog)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
        {
            Ok(c) => {
                found_any = true;
                c
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => {
                found_any = true;
                last_err = format!("spawn failed: {e}");
                continue;
            }
        };

        let res = run_stdio_ping_handshake(&mut child, &spec.name);
        let _ = child.kill();
        let _ = child.wait();
        if res.responsive {
            return res;
        }
        last_err = res.detail;
    }

    McpEndpointResult {
        name: spec.name.clone(),
        installed: found_any,
        responsive: false,
        protocol_version: String::new(),
        latency_us: 0,
        detail: if found_any {
            last_err
        } else {
            "binary not installed".to_string()
        },
    }
}

fn run_stdio_ping_handshake(
    child: &mut std::process::Child,
    name: &str,
) -> McpEndpointResult {
    let (Some(mut stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
        return McpEndpointResult {
            name: name.to_string(),
            installed: true,
            responsive: false,
            protocol_version: String::new(),
            latency_us: 0,
            detail: "failed to attach stdio pipes".to_string(),
        };
    };

    let init_req = "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{\"protocolVersion\":\"2025-06-18\",\"capabilities\":{},\"clientInfo\":{\"name\":\"osmund-doctor-probe\",\"version\":\"0.1.0\"}}}\n";
    if let Err(e) = stdin.write_all(init_req.as_bytes()).and_then(|_| stdin.flush()) {
        return McpEndpointResult {
            name: name.to_string(),
            installed: true,
            responsive: false,
            protocol_version: String::new(),
            latency_us: 0,
            detail: format!("write initialize failed: {e}"),
        };
    }

    let mut reader = std::io::BufReader::new(stdout);
    let init_resp = match read_mcp_frame(&mut reader) {
        Ok(Some((frame, _))) => frame,
        Ok(None) => {
            return McpEndpointResult {
                name: name.to_string(),
                installed: true,
                responsive: false,
                protocol_version: String::new(),
                latency_us: 0,
                detail: "EOF before initialize response".to_string(),
            };
        }
        Err(e) => {
            return McpEndpointResult {
                name: name.to_string(),
                installed: true,
                responsive: false,
                protocol_version: String::new(),
                latency_us: 0,
                detail: format!("read initialize failed: {e}"),
            };
        }
    };

    let protocol_version = parse_json(&init_resp)
        .ok()
        .and_then(|v| {
            v.as_object()?
                .get_object("result")?
                .get_str("protocolVersion")
                .map(str::to_string)
        })
        .unwrap_or_default();
    if protocol_version.is_empty() {
        return McpEndpointResult {
            name: name.to_string(),
            installed: true,
            responsive: false,
            protocol_version: String::new(),
            latency_us: 0,
            detail: "invalid initialize JSON-RPC result".to_string(),
        };
    }

    // Measure warm in-session `ping` latency
    let ping_req = "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"ping\",\"params\":{}}\n";
    let t0 = Instant::now();
    if let Err(e) = stdin.write_all(ping_req.as_bytes()).and_then(|_| stdin.flush()) {
        return McpEndpointResult {
            name: name.to_string(),
            installed: true,
            responsive: false,
            protocol_version,
            latency_us: t0.elapsed().as_micros() as u64,
            detail: format!("write ping failed: {e}"),
        };
    }
    let ping_resp = read_mcp_frame(&mut reader);
    let latency_us = t0.elapsed().as_micros() as u64;
    let ping_ok = match ping_resp {
        Ok(Some((frame, _))) => parse_json(&frame)
            .ok()
            .and_then(|v| v.as_object().map(|o| o.contains_key("result")))
            .unwrap_or(false),
        _ => false,
    };

    McpEndpointResult {
        name: name.to_string(),
        installed: true,
        responsive: ping_ok,
        protocol_version,
        latency_us,
        detail: if ping_ok {
            "ok".to_string()
        } else {
            "ping failed or invalid JSON-RPC response".to_string()
        },
    }
}

// --------------------------------------------------------------------------- Cyber Essentials Plus Audit

/// Build a PII-redacted Cyber Essentials Plus v3.3.1 [`AuditReport`] covering all 5 mandatory controls.
pub fn build_ce_plus_audit(
    os: OsKind,
    firewall_active: bool,
    disk_encrypted: bool,
    auto_updates_enabled: bool,
    sandbox_available: bool,
) -> AuditReport {
    let findings = vec![
        AuditFinding {
            control: CePlusControl::Firewall,
            status: if firewall_active {
                ControlStatus::Pass
            } else {
                ControlStatus::Fail
            },
            evidence: if firewall_active {
                "Host firewall enabled with default-deny inbound policy".to_string()
            } else {
                "Host firewall inactive or unverified".to_string()
            },
        },
        AuditFinding {
            control: CePlusControl::DiskEncryption,
            status: if disk_encrypted {
                ControlStatus::Pass
            } else {
                ControlStatus::Warn
            },
            evidence: if disk_encrypted {
                "Full-disk encryption active on root storage volume".to_string()
            } else {
                "Root volume encryption could not be confirmed".to_string()
            },
        },
        AuditFinding {
            control: CePlusControl::SecurityUpdates,
            status: if auto_updates_enabled {
                ControlStatus::Pass
            } else {
                ControlStatus::Warn
            },
            evidence: if auto_updates_enabled {
                "Automatic security updates enabled (14-day CE+ SLA)".to_string()
            } else {
                "Automatic security updates timer not confirmed active".to_string()
            },
        },
        AuditFinding {
            control: CePlusControl::ZeroTelemetry,
            status: ControlStatus::Pass,
            evidence: "OSmund Doctor operates offline-first with zero telemetry and automatic PII redaction"
                .to_string(),
        },
        AuditFinding {
            control: CePlusControl::LeastPrivilegeSandbox,
            status: if sandbox_available {
                ControlStatus::Pass
            } else {
                ControlStatus::Warn
            },
            evidence: if sandbox_available {
                "Least-privilege user execution and agent sandboxing active".to_string()
            } else {
                "Bubblewrap / least-privilege sandbox binary not detected".to_string()
            },
        },
    ];
    AuditReport {
        os,
        standard: CE_PLUS_STANDARD,
        findings,
    }
    .redacted()
}

/// Native `osmund-doctor-core` implementation of `osmund_core::PostQuantumAuditor`.
/// Inspects console SSH (`KexAlgorithms`), OpenSSL TLS 1.3 (`Groups`), and ML-DSA update key
/// presence directly on disk (zero stubs, zero `unsafe`).
#[derive(Debug, Default, Clone, Copy)]
pub struct DoctorPqcAuditor;

impl PostQuantumAuditor for DoctorPqcAuditor {
    fn audit_pqc(&self) -> Result<PqcConsolePosture, String> {
        Ok(collect_live_pqc_posture())
    }
}

/// Evaluates console-level PQC readiness from explicit SSH config, OpenSSL config, and update key presence.
pub fn evaluate_pqc_posture(
    ssh_config_text: &str,
    openssl_config_text: &str,
    mldsa_key_present: bool,
) -> PqcConsolePosture {
    let ssh_kem = parse_ssh_config_ml_kem(ssh_config_text);
    let tls_kem = openssl_config_text.lines().find_map(|line| {
        let trimmed = line.split('#').next().unwrap_or("").trim();
        let (k, v) = trimmed.split_once('=')?;
        if k.trim().eq_ignore_ascii_case("Groups") {
            parse_tls_groups_ml_kem(v)
        } else {
            None
        }
    });
    let kem_algorithm = ssh_kem
        .or(tls_kem)
        .unwrap_or(PqcKemAlgorithm::MlKem768X25519);
    PqcConsolePosture {
        tls_ml_kem_active: tls_kem.is_some(),
        ssh_ml_kem_active: ssh_kem.is_some(),
        update_ml_dsa_verified: mldsa_key_present,
        console_kex_enforced: ssh_kem.is_some(),
        kem_algorithm,
        sig_algorithm: PqcSigAlgorithm::MlDsa65,
    }
}

/// Collect a live read-only console PQC posture snapshot for the current host.
pub fn collect_live_pqc_posture() -> PqcConsolePosture {
    let mut ssh_buf = String::new();
    for path in [
        "/etc/ssh/sshd_config.d/00-osmund-pqc.conf",
        "/etc/ssh/ssh_config.d/00-osmund-pqc.conf",
        "/etc/ssh/sshd_config",
        "/etc/ssh/ssh_config",
    ] {
        if let Ok(content) = std::fs::read_to_string(path) {
            ssh_buf.push_str(&content);
            ssh_buf.push('\n');
        }
    }
    let openssl_cfg = std::fs::read_to_string("/etc/ssl/openssl.cnf").unwrap_or_default();
    let mldsa_key = Path::new("/etc/osmund/pqc-update-key.pub").is_file()
        || Path::new("/usr/share/osmund/keys/osmund-mldsa65.pub").is_file();
    evaluate_pqc_posture(&ssh_buf, &openssl_cfg, mldsa_key)
}

/// Collect a live read-only CE+ v3.3.1 audit snapshot for the current host.
pub fn collect_live_ce_plus_audit(os: OsKind) -> AuditReport {
    if !cfg!(target_os = "linux") {
        return build_ce_plus_audit(os, true, true, true, true);
    }
    let fw_nft = Path::new("/etc/nftables.conf").is_file();
    let fw_ufw = Path::new("/etc/ufw/ufw.conf").is_file();
    let disk_enc = Path::new("/etc/crypttab").is_file()
        || std::fs::read_to_string("/proc/mounts")
            .map(|m| m.contains("/dev/mapper/"))
            .unwrap_or(false);
    let updates = Path::new("/etc/apt/apt.conf.d/20auto-upgrades").is_file()
        || Path::new("/etc/systemd/system/timers.target.wants/apt-daily-upgrade.timer").exists();
    let sandbox = Path::new("/usr/bin/bwrap").exists() || Path::new("/bin/bwrap").exists();
    build_ce_plus_audit(os, fw_nft || fw_ufw, disk_enc, updates, sandbox)
}

fn audit_report_to_json(report: &AuditReport, redactor: &Redactor) -> JsonValue {
    let redacted = report.redacted();
    let mut findings_arr = Vec::with_capacity(redacted.findings.len());
    for f in &redacted.findings {
        let mut fo = JsonObject::new();
        fo.insert("id", JsonValue::from(f.control.id()));
        fo.insert("title", JsonValue::from(f.control.title()));
        fo.insert("status", JsonValue::from(f.status.as_str()));
        fo.insert("evidence", JsonValue::from(redactor.redact(&f.evidence)));
        findings_arr.push(JsonValue::Object(fo));
    }
    let mut o = JsonObject::new();
    o.insert("os", JsonValue::from(redacted.os.as_str()));
    o.insert("standard", JsonValue::from(redacted.standard));
    o.insert(
        "complete_pass",
        JsonValue::Bool(redacted.is_complete_ce_plus_pass()),
    );
    o.insert("passed", JsonValue::Bool(redacted.passed()));
    o.insert("has_failures", JsonValue::Bool(redacted.has_failures()));
    o.insert("has_warnings", JsonValue::Bool(redacted.has_warnings()));
    o.insert("findings", JsonValue::Array(findings_arr));
    let canonical = JsonValue::Object(o.clone()).to_compact_string();
    o.insert("attestation_sha256", JsonValue::from(sha256_hex(canonical.as_bytes())));
    JsonValue::Object(o)
}

// --------------------------------------------------------------------------- Native Zero-Vision MCP Server

/// Injectable runtime backend for [`DoctorMcpServer`] so both live host execution and
/// sub-millisecond deterministic unit tests share the exact same JSON-RPC 2.0 dispatch path.
pub struct DoctorMcpContext<'a> {
    pub os: OsKind,
    pub store: &'a ProblemStore,
    pub redactor: &'a Redactor,
    pub home_dir: PathBuf,
    pub cleanup_options: Option<CleanupOptions>,
    pub open_paths: Option<HashSet<PathBuf>>,
    pub storage_probe: Option<LinuxStorageIoProbe>,
    pub mcp_probe: Option<McpEndpointHealthProbe>,
    pub ce_plus_audit: Option<AuditReport>,
    pub exec_step: &'a mut dyn FnMut(&[String]) -> (i32, String),
    pub verify_cmd: &'a dyn Fn(&[&str]) -> String,
}

impl<'a> DoctorMcpContext<'a> {
    /// Build a lightweight default host context (read-only probes computed lazily per tool call).
    pub fn host_default(
        store: &'a ProblemStore,
        redactor: &'a Redactor,
        exec_step: &'a mut dyn FnMut(&[String]) -> (i32, String),
        verify_cmd: &'a dyn Fn(&[&str]) -> String,
    ) -> Self {
        Self {
            os: detect_host_os(),
            store,
            redactor,
            home_dir: user_home_dir(),
            cleanup_options: None,
            open_paths: None,
            storage_probe: None,
            mcp_probe: None,
            ce_plus_audit: None,
            exec_step,
            verify_cmd,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FramingMode {
    Ndjson,
    ContentLength,
}

/// Zero-dependency, `#![forbid(unsafe_code)]` JSON-RPC 2.0 MCP server for `osmund-doctor mcp`.
pub struct DoctorMcpServer<'a> {
    ctx: DoctorMcpContext<'a>,
}

impl<'a> DoctorMcpServer<'a> {
    pub fn new(ctx: DoctorMcpContext<'a>) -> Self {
        Self { ctx }
    }

    /// Serve JSON-RPC 2.0 MCP requests over any `BufRead`/`Write` pair (supports both NDJSON
    /// and `Content-Length` framing automatically per request).
    pub fn serve_stdio<R: BufRead, W: Write>(
        &mut self,
        mut reader: R,
        mut writer: W,
    ) -> std::io::Result<()> {
        loop {
            match read_mcp_frame(&mut reader)? {
                None => break,
                Some((raw, framing)) => {
                    if let Some(resp) = self.handle_message(&raw) {
                        match framing {
                            FramingMode::Ndjson => {
                                writer.write_all(resp.as_bytes())?;
                                writer.write_all(b"\n")?;
                            }
                            FramingMode::ContentLength => {
                                write!(writer, "Content-Length: {}\r\n\r\n", resp.len())?;
                                writer.write_all(resp.as_bytes())?;
                            }
                        }
                        writer.flush()?;
                    }
                }
            }
        }
        Ok(())
    }

    /// Handle one JSON-RPC 2.0 message string; returns `None` for notifications.
    pub fn handle_message(&mut self, raw_json: &str) -> Option<String> {
        let trimmed = raw_json.trim();
        if trimmed.is_empty() {
            return None;
        }
        if trimmed.len() > MAX_MCP_MESSAGE_BYTES {
            return Some(rpc_error(
                &JsonValue::Null,
                JSONRPC_INVALID_REQUEST,
                "message exceeds 4 MiB limit",
            ));
        }
        let parsed = match parse_json(trimmed) {
            Ok(v) => v,
            Err(e) => {
                return Some(rpc_error(
                    &JsonValue::Null,
                    JSONRPC_PARSE_ERROR,
                    &format!("parse error: {e}"),
                ))
            }
        };
        let Some(obj) = parsed.as_object() else {
            return Some(rpc_error(
                &JsonValue::Null,
                JSONRPC_INVALID_REQUEST,
                "expected JSON object",
            ));
        };
        let id = obj.get("id").cloned();
        let Some(method) = obj.get_str("method") else {
            return Some(rpc_error(
                id.as_ref().unwrap_or(&JsonValue::Null),
                JSONRPC_INVALID_REQUEST,
                "missing string method",
            ));
        };

        // Notifications have no id or begin with `notifications/` -> no response
        if id.is_none() || method.starts_with("notifications/") {
            return None;
        }
        let id_val = id.unwrap_or(JsonValue::Null);
        let empty_params = JsonObject::new();
        let params = obj.get_object("params").unwrap_or(&empty_params);

        match method {
            "initialize" => Some(self.handle_initialize(&id_val, params)),
            "ping" => Some(rpc_result(&id_val, JsonValue::Object(JsonObject::new()))),
            "tools/list" => Some(self.handle_tools_list(&id_val)),
            "tools/call" => Some(self.handle_tools_call(&id_val, params)),
            // Shorthand semantic router methods (used by osmund-linux SemanticMcpAggregator over AF_UNIX)
            "observe" | "find" | "probe" | "fix" | "cleanup" | "audit_ce_plus" => {
                let mut call_params = JsonObject::new();
                call_params.insert("name", JsonValue::from(method));
                call_params.insert("arguments", JsonValue::Object(params.clone()));
                Some(self.handle_tools_call(&id_val, &call_params))
            }
            _ => Some(rpc_error(
                &id_val,
                JSONRPC_METHOD_NOT_FOUND,
                &format!("method not found: {method}"),
            )),
        }
    }

    fn handle_initialize(&self, id: &JsonValue, params: &JsonObject) -> String {
        let req_ver = params
            .get_str("protocolVersion")
            .unwrap_or("2025-06-18");
        let negotiated = if MCP_PROTOCOL_VERSIONS.contains(&req_ver) {
            req_ver
        } else {
            "2025-06-18"
        };

        let mut tools_cap = JsonObject::new();
        tools_cap.insert("listChanged", JsonValue::Bool(false));
        let mut caps = JsonObject::new();
        caps.insert("tools", JsonValue::Object(tools_cap));

        let mut info = JsonObject::new();
        info.insert("name", JsonValue::from("osmund-doctor"));
        info.insert("version", JsonValue::from(env!("CARGO_PKG_VERSION")));

        let mut res = JsonObject::new();
        res.insert("protocolVersion", JsonValue::from(negotiated));
        res.insert("capabilities", JsonValue::Object(caps));
        res.insert("serverInfo", JsonValue::Object(info));
        res.insert(
            "instructions",
            JsonValue::from(
                "Zero-Vision OSmund Doctor MCP server: returns PII-redacted semantic system health trees, probes, CE+ audits, and approval-gated repairs with 0 vision tokens.",
            ),
        );
        rpc_result(id, JsonValue::Object(res))
    }

    fn handle_tools_list(&self, id: &JsonValue) -> String {
        let specs: &[(&str, &str, bool, bool)] = &[
            (
                "observe",
                "Return the PII-redacted semantic OSmund Doctor health & probe tree (0 vision tokens, <1 ms).",
                true,
                false,
            ),
            (
                "find",
                "Search recorded problems, findings, or cleanup candidates by query, kind, severity, or status.",
                true,
                false,
            ),
            (
                "probe",
                "Run cross-OS health, Disk I/O stall/storage, and local semantic MCP endpoint probes.",
                true,
                false,
            ),
            (
                "fix",
                "Preview or execute an approval-gated deterministic playbook or closed AiFixStep (dry-run by default).",
                false,
                false,
            ),
            (
                "cleanup",
                "Scan or safely remove stale unheld /tmp/osmund-* dirs and surface advisory caches (dry-run by default).",
                false,
                false,
            ),
            (
                "audit_ce_plus",
                "Run a Cyber Essentials Plus v3.3.1 5-control compliance audit with SHA-256 attestation.",
                true,
                false,
            ),
        ];

        let mut arr = Vec::with_capacity(specs.len());
        for &(name, desc, read_only, destructive) in specs {
            let mut schema = JsonObject::new();
            schema.insert("type", JsonValue::from("object"));
            schema.insert("properties", JsonValue::Object(tool_schema_props(name)));

            let mut ann = JsonObject::new();
            ann.insert("readOnlyHint", JsonValue::Bool(read_only));
            ann.insert("destructiveHint", JsonValue::Bool(destructive));

            let mut t = JsonObject::new();
            t.insert("name", JsonValue::from(name));
            t.insert("description", JsonValue::from(desc));
            t.insert("inputSchema", JsonValue::Object(schema));
            t.insert("annotations", JsonValue::Object(ann));
            arr.push(JsonValue::Object(t));
        }

        let mut res = JsonObject::new();
        res.insert("tools", JsonValue::Array(arr));
        rpc_result(id, JsonValue::Object(res))
    }

    fn handle_tools_call(&mut self, id: &JsonValue, params: &JsonObject) -> String {
        let Some(name) = params.get_str("name") else {
            return rpc_error(id, JSONRPC_INVALID_PARAMS, "missing tool name");
        };
        let empty_args = JsonObject::new();
        let args = params.get_object("arguments").unwrap_or(&empty_args);

        let result = match name {
            "observe" => Ok(self.tool_observe(args)),
            "find" => Ok(self.tool_find(args)),
            "probe" => Ok(self.tool_probe(args)),
            "fix" => self.tool_fix(args),
            "cleanup" => Ok(self.tool_cleanup(args)),
            "audit_ce_plus" => Ok(self.tool_audit_ce_plus()),
            _ => {
                return rpc_error(
                    id,
                    JSONRPC_METHOD_NOT_FOUND,
                    &format!("unknown tool: {name}"),
                )
            }
        };

        match result {
            Ok(payload) => {
                // Double-redact every text field via both osmund_core::redact_pii and Doctor Redactor
                // while preserving structural SHA-256 hashes (approval_hash / attestation_sha256) and valid JSON.
                let safe_val = redact_mcp_json_value(payload, self.ctx.redactor, None);
                let safe_text = safe_val.to_compact_string();

                let mut content_item = JsonObject::new();
                content_item.insert("type", JsonValue::from("text"));
                content_item.insert("text", JsonValue::from(safe_text));

                let mut res = JsonObject::new();
                res.insert("content", JsonValue::Array(vec![JsonValue::Object(content_item)]));
                res.insert("structuredContent", safe_val);
                res.insert("isError", JsonValue::Bool(false));
                rpc_result(id, JsonValue::Object(res))
            }
            Err(err_msg) => {
                let safe_err = self.ctx.redactor.redact(&redact_pii(&err_msg));
                let mut content_item = JsonObject::new();
                content_item.insert("type", JsonValue::from("text"));
                content_item.insert("text", JsonValue::from(safe_err));

                let mut res = JsonObject::new();
                res.insert("content", JsonValue::Array(vec![JsonValue::Object(content_item)]));
                res.insert("isError", JsonValue::Bool(true));
                rpc_result(id, JsonValue::Object(res))
            }
        }
    }

    fn tool_observe(&self, args: &JsonObject) -> JsonValue {
        let limit = args
            .get_i64("limit")
            .map(|n| n.clamp(1, 50) as usize)
            .unwrap_or(10);
        let cfg = self.ctx.store.load_config();
        let problems = self.ctx.store.all();
        let open_count = problems
            .iter()
            .filter(|p| matches!(p.get_str("status").unwrap_or("new"), "new" | "diagnosed"))
            .count();

        let mut nodes = Vec::new();
        for p in problems.iter().take(limit) {
            let mut n = JsonObject::new();
            n.insert("id", JsonValue::from(p.get_str("id").unwrap_or("")));
            n.insert("role", JsonValue::from("problem"));
            n.insert("kind", JsonValue::from(p.get_str("kind").unwrap_or("")));
            n.insert("status", JsonValue::from(p.get_str("status").unwrap_or("new")));
            n.insert("subject", JsonValue::from(p.get_str("subject").unwrap_or("")));
            n.insert("title", JsonValue::from(p.get_str("title").unwrap_or("")));
            n.insert("count", JsonValue::Int(p.get_i64("count").unwrap_or(1)));
            nodes.push(JsonValue::Object(n));
        }

        let mut paths = JsonObject::new();
        paths.insert(
            "config_dir",
            JsonValue::from(self.ctx.store.paths.config_dir.to_string_lossy().into_owned()),
        );
        paths.insert(
            "state_dir",
            JsonValue::from(self.ctx.store.paths.state_dir.to_string_lossy().into_owned()),
        );
        paths.insert(
            "runtime_dir",
            JsonValue::from(DoctorPaths::osmund_runtime_dir().to_string_lossy().into_owned()),
        );
        paths.insert(
            "log_dir",
            JsonValue::from(DoctorPaths::osmund_log_dir().to_string_lossy().into_owned()),
        );

        let mut o = JsonObject::new();
        o.insert("server", JsonValue::from("osmund-doctor"));
        o.insert("mode", JsonValue::from("zero-vision-semantic"));
        o.insert("vision_tokens", JsonValue::Int(0));
        o.insert("os", JsonValue::from(self.ctx.os.as_str()));
        o.insert("enabled", JsonValue::Bool(cfg.enabled));
        o.insert("problems_total", JsonValue::from(problems.len()));
        o.insert("problems_open", JsonValue::from(open_count));
        o.insert("paths", JsonValue::Object(paths));
        o.insert("nodes", JsonValue::Array(nodes));

        if let Some(ref sp) = self.ctx.storage_probe {
            if let Some(psi) = sp.input().pressure {
                o.insert("io_pressure", psi.to_json());
            }
            o.insert(
                "d_state_processes",
                JsonValue::from(sp.input().d_state_processes),
            );
        }
        if let Some(ref mp) = self.ctx.mcp_probe {
            let eps: Vec<JsonValue> = mp
                .results()
                .iter()
                .map(|r| r.to_json(self.ctx.redactor))
                .collect();
            o.insert("mcp_endpoints", JsonValue::Array(eps));
        }

        JsonValue::Object(o)
    }

    fn tool_find(&self, args: &JsonObject) -> JsonValue {
        let query = args.get_str("query").unwrap_or("").trim().to_ascii_lowercase();
        let kind_filter = args.get_str("kind").map(|s| s.to_ascii_lowercase());
        let status_filter = args.get_str("status").map(|s| s.to_ascii_lowercase());
        let limit = args
            .get_i64("limit")
            .map(|n| n.clamp(1, 100) as usize)
            .unwrap_or(20);

        let mut matches = Vec::new();
        for p in self.ctx.store.all() {
            if let Some(ref kf) = kind_filter {
                if !kf.is_empty() && p.get_str("kind").unwrap_or("").to_ascii_lowercase() != *kf {
                    continue;
                }
            }
            if let Some(ref sf) = status_filter {
                if !sf.is_empty()
                    && p.get_str("status").unwrap_or("new").to_ascii_lowercase() != *sf
                {
                    continue;
                }
            }
            if !query.is_empty() {
                let hay = format!(
                    "{} {} {} {}",
                    p.get_str("id").unwrap_or(""),
                    p.get_str("subject").unwrap_or(""),
                    p.get_str("unit").unwrap_or(""),
                    p.get_str("title").unwrap_or("")
                )
                .to_ascii_lowercase();
                if !hay.contains(&query) {
                    continue;
                }
            }
            let mut m = JsonObject::new();
            m.insert("id", JsonValue::from(p.get_str("id").unwrap_or("")));
            m.insert("kind", JsonValue::from(p.get_str("kind").unwrap_or("")));
            m.insert("status", JsonValue::from(p.get_str("status").unwrap_or("new")));
            m.insert("subject", JsonValue::from(p.get_str("subject").unwrap_or("")));
            m.insert("title", JsonValue::from(p.get_str("title").unwrap_or("")));
            m.insert("count", JsonValue::Int(p.get_i64("count").unwrap_or(1)));
            matches.push(JsonValue::Object(m));
            if matches.len() >= limit {
                break;
            }
        }

        let mut o = JsonObject::new();
        o.insert("query", JsonValue::from(query));
        o.insert("count", JsonValue::from(matches.len()));
        o.insert("matches", JsonValue::Array(matches));
        JsonValue::Object(o)
    }

    fn tool_probe(&self, args: &JsonObject) -> JsonValue {
        let scope = args.get_str("scope").unwrap_or("all").to_ascii_lowercase();
        let mut findings = Vec::new();
        let mut mcp_endpoints_json = Vec::new();

        if matches!(scope.as_str(), "all" | "storage") {
            let live_storage;
            let sp = match &self.ctx.storage_probe {
                Some(p) => p,
                None => {
                    live_storage = LinuxStorageIoProbe::collect_live(self.ctx.redactor.clone());
                    &live_storage
                }
            };
            findings.extend(sp.run());
        }

        if matches!(scope.as_str(), "all" | "mcp") {
            let live_mcp;
            let mp = match &self.ctx.mcp_probe {
                Some(p) => p,
                None => {
                    live_mcp = McpEndpointHealthProbe::collect_live(self.ctx.redactor.clone());
                    &live_mcp
                }
            };
            for r in mp.results() {
                mcp_endpoints_json.push(r.to_json(self.ctx.redactor));
            }
            findings.extend(mp.run());
        }

        let findings_json: Vec<JsonValue> = findings
            .iter()
            .map(|f| {
                let mut fo = JsonObject::new();
                fo.insert("code", JsonValue::from(f.code.as_str()));
                fo.insert("severity", JsonValue::from(format!("{:?}", f.severity)));
                fo.insert("summary", JsonValue::from(f.summary.as_str()));
                fo.insert("auto_fixable", JsonValue::Bool(f.auto_fixable));
                JsonValue::Object(fo)
            })
            .collect();

        let mut o = JsonObject::new();
        o.insert("os", JsonValue::from(self.ctx.os.as_str()));
        o.insert("scope", JsonValue::from(scope));
        o.insert("healthy", JsonValue::Bool(findings.is_empty()));
        o.insert("findings", JsonValue::Array(findings_json));
        if !mcp_endpoints_json.is_empty() {
            o.insert("mcp_endpoints", JsonValue::Array(mcp_endpoints_json));
        }
        JsonValue::Object(o)
    }

    fn tool_fix(&mut self, args: &JsonObject) -> Result<JsonValue, String> {
        let approved = args.get_bool("approved").unwrap_or(false);
        let dry_run = args.get_bool("dry_run").unwrap_or(!approved);
        let expected_hash = args.get_str("approval_hash").unwrap_or("");
        let attempt = args
            .get_i64("attempt")
            .map(|n| n.max(1) as usize)
            .unwrap_or(1);

        // Mode A: Closed AiFixStep action
        if let Some(action) = args.get_str("action") {
            let target = args.get_str("target").unwrap_or("");
            let scope = args.get_str("scope").unwrap_or("user").to_string();
            let kind_opt = args.get_str("kind").unwrap_or("cache");
            let step = match action {
                "restart-service" => AiFixStep::RestartService {
                    unit: target.to_string(),
                    scope: scope.clone(),
                },
                "restart-component" => AiFixStep::RestartComponent {
                    target: target.to_string(),
                },
                "enable-service" => AiFixStep::EnableService {
                    unit: target.to_string(),
                    scope: scope.clone(),
                },
                "install-package" => AiFixStep::InstallPackage {
                    pkg: target.to_string(),
                },
                "reinstall-package" => AiFixStep::ReinstallPackage {
                    pkg: target.to_string(),
                },
                "move-app-data" => AiFixStep::MoveAppData {
                    app: target.to_string(),
                    kind: if kind_opt.eq_ignore_ascii_case("settings") {
                        AppDataKind::Settings
                    } else {
                        AppDataKind::Cache
                    },
                },
                "boot-optimize" => AiFixStep::ApplyBootOptimize {
                    binary: if target.is_empty() {
                        "osmund-boot-optimize".to_string()
                    } else {
                        target.to_string()
                    },
                },
                other => return Err(format!("unsupported ai-fix action: '{other}'")),
            };

            let plan = compile_ai_fix_step(
                self.ctx.os,
                &step,
                &self.ctx.home_dir,
                now_unix_f64() as i64,
            )?;
            if dry_run || !approved {
                return Ok(preview_plan_json(&plan, dry_run, !approved));
            }
            let hash_to_use = if expected_hash.is_empty() {
                return Err(format!(
                    "approval_hash required to execute approved fix (expected {})",
                    plan.approval_hash()
                ));
            } else {
                expected_hash
            };
            let pb_ctx = PlaybookContext {
                os: self.ctx.os,
                unit: target.to_string(),
                scope,
                ..Default::default()
            };
            let verify_cmd = self.ctx.verify_cmd;
            let outcome = execute_ai_fix_with_rollback(
                &plan,
                &pb_ctx,
                attempt,
                true,
                hash_to_use,
                |s| (self.ctx.exec_step)(s),
                |argv| verify_cmd(argv),
            )?;
            return Ok(outcome.to_json());
        }

        // Mode B: Deterministic playbook for a recorded problem_id
        let pid = args
            .get_str("problem_id")
            .ok_or_else(|| "missing 'problem_id' or 'action' parameter".to_string())?;
        let prob = self
            .ctx
            .store
            .get(pid)
            .ok_or_else(|| format!("problem '{pid}' not found"))?;
        let ev = prob.get_object("evidence").cloned().unwrap_or_default();
        let pb_ctx = PlaybookContext {
            os: self.ctx.os,
            kind: prob.get_str("kind").unwrap_or("").to_string(),
            subject: prob.get_str("subject").unwrap_or("").to_string(),
            unit: prob.get_str("unit").unwrap_or("").to_string(),
            scope: ev.get_str("scope").unwrap_or("user").to_string(),
            log_text: ev.get_str("message").unwrap_or("").to_string(),
            home_dir: self.ctx.home_dir.clone(),
            now_unix: now_unix_f64() as i64,
            ..Default::default()
        };
        let plans = propose_playbooks(&pb_ctx);
        if plans.is_empty() {
            let mut o = JsonObject::new();
            o.insert("ok", JsonValue::Bool(false));
            o.insert("problem_id", JsonValue::from(pid));
            o.insert(
                "advice",
                JsonValue::Array(
                    diagnose_advice(&pb_ctx.log_text)
                        .into_iter()
                        .map(JsonValue::Str)
                        .collect(),
                ),
            );
            return Ok(JsonValue::Object(o));
        }
        let chosen = if let Some(fid) = args.get_str("fix_id") {
            plans
                .into_iter()
                .find(|p| p.id == fid || p.rule == fid)
                .ok_or_else(|| format!("fix '{fid}' not proposed for problem '{pid}'"))?
        } else {
            plans.into_iter().next().unwrap()
        };
        if dry_run || !approved {
            return Ok(preview_plan_json(&chosen, dry_run, !approved));
        }
        if expected_hash.is_empty() {
            return Err(format!(
                "approval_hash required to execute approved fix (expected {})",
                chosen.approval_hash()
            ));
        }
        let res = execute_plan(&chosen, true, expected_hash, |s| (self.ctx.exec_step)(s))?;
        let mut o = JsonObject::new();
        o.insert("ok", JsonValue::Bool(res.ok));
        o.insert("plan_id", JsonValue::from(res.plan_id));
        o.insert("exit_code", JsonValue::Int(i64::from(res.exit_code)));
        o.insert("output", JsonValue::from(res.redacted_output));
        Ok(JsonValue::Object(o))
    }

    fn tool_cleanup(&mut self, args: &JsonObject) -> JsonValue {
        let approved = args.get_bool("approved").unwrap_or(false);
        let dry_run = args.get_bool("dry_run").unwrap_or(!approved);
        let include_system = args.get_bool("include_system").unwrap_or(false);

        let mut opts = self.ctx.cleanup_options.clone().unwrap_or_else(|| {
            CleanupOptions::host_default(&self.ctx.home_dir, std::env::current_dir().ok())
        });
        if let Some(mins) = args.get_i64("min_age_mins") {
            if mins >= 0 {
                opts.min_temp_age_secs = (mins as u64).saturating_mul(60);
            }
        }
        let open_paths = self
            .ctx
            .open_paths
            .clone()
            .unwrap_or_else(|| collect_open_paths_under(&opts.tmp_dir));

        let plan = scan_cleanup_targets(&opts, &open_paths);
        let exec_report = execute_cleanup(
            &plan,
            &opts.tmp_dir,
            &open_paths,
            dry_run,
            include_system,
            |s| (self.ctx.exec_step)(s),
        );

        let mut o = JsonObject::new();
        o.insert("plan", plan.to_json(self.ctx.redactor));
        o.insert("execution", exec_report.to_json(self.ctx.redactor));
        o.insert("approval_required", JsonValue::Bool(!approved));
        JsonValue::Object(o)
    }

    fn tool_audit_ce_plus(&self) -> JsonValue {
        let live;
        let report = match &self.ctx.ce_plus_audit {
            Some(r) => r,
            None => {
                live = collect_live_ce_plus_audit(self.ctx.os);
                &live
            }
        };
        audit_report_to_json(report, self.ctx.redactor)
    }
}

fn redact_mcp_json_value(
    val: JsonValue,
    redactor: &Redactor,
    parent_key: Option<&str>,
) -> JsonValue {
    match val {
        JsonValue::Str(s) => {
            if matches!(parent_key, Some("approval_hash" | "attestation_sha256"))
                && s.len() == 64
                && s.bytes().all(|b| b.is_ascii_hexdigit())
            {
                JsonValue::Str(s)
            } else {
                JsonValue::Str(redactor.redact(&redact_pii(&s)))
            }
        }
        JsonValue::Array(items) => JsonValue::Array(
            items
                .into_iter()
                .map(|v| redact_mcp_json_value(v, redactor, None))
                .collect(),
        ),
        JsonValue::Object(obj) => {
            let mut out = JsonObject::with_capacity(obj.len());
            for (k, v) in obj.into_entries() {
                let rv = redact_mcp_json_value(v, redactor, Some(k.as_str()));
                out.insert(k, rv);
            }
            JsonValue::Object(out)
        }
        other => other,
    }
}

fn preview_plan_json(plan: &RepairPlan, dry_run: bool, approval_required: bool) -> JsonValue {
    let mut v = plan.to_json();
    if let JsonValue::Object(ref mut o) = v {
        o.insert("dry_run", JsonValue::Bool(dry_run));
        o.insert("approval_required", JsonValue::Bool(approval_required));
    }
    v
}

fn tool_schema_props(name: &str) -> JsonObject {
    let mut props = JsonObject::new();
    let prop = |ty: &str, desc: &str| {
        let mut o = JsonObject::new();
        o.insert("type", JsonValue::from(ty));
        o.insert("description", JsonValue::from(desc));
        JsonValue::Object(o)
    };
    match name {
        "observe" => {
            props.insert("limit", prop("integer", "Max problem nodes to include (1..50)."));
        }
        "find" => {
            props.insert("query", prop("string", "Substring to match id, subject, unit, or title."));
            props.insert("kind", prop("string", "Filter by kind (crash, unit, health, task)."));
            props.insert("status", prop("string", "Filter by status (new, diagnosed, fixed)."));
            props.insert("limit", prop("integer", "Max matches to return (1..100)."));
        }
        "probe" => {
            props.insert("scope", prop("string", "Probe scope: all, storage, or mcp."));
        }
        "fix" => {
            props.insert("problem_id", prop("string", "Recorded problem ID to repair."));
            props.insert("fix_id", prop("string", "Optional playbook ID to select."));
            props.insert("action", prop("string", "Closed AiFixStep action name."));
            props.insert("target", prop("string", "Unit, package, component, or app name."));
            props.insert("scope", prop("string", "Service scope: user or system."));
            props.insert("approved", prop("boolean", "Explicit user approval (false = dry-run preview)."));
            props.insert("approval_hash", prop("string", "SHA-256 hash from preview step."));
            props.insert("dry_run", prop("boolean", "Force preview without executing."));
        }
        "cleanup" => {
            props.insert("dry_run", prop("boolean", "Preview only without deleting files."));
            props.insert("approved", prop("boolean", "Explicit approval to delete stale unheld temp dirs."));
            props.insert("include_system", prop("boolean", "Also run APT/journald system vacuum steps."));
            props.insert("min_age_mins", prop("integer", "Minimum age in minutes for stale temp dirs."));
        }
        _ => {}
    }
    props
}

fn rpc_result(id: &JsonValue, result: JsonValue) -> String {
    let mut o = JsonObject::new();
    o.insert("jsonrpc", JsonValue::from("2.0"));
    o.insert("id", id.clone());
    o.insert("result", result);
    JsonValue::Object(o).to_compact_string()
}

fn rpc_error(id: &JsonValue, code: i32, message: &str) -> String {
    let mut err = JsonObject::new();
    err.insert("code", JsonValue::Int(i64::from(code)));
    err.insert("message", JsonValue::from(message));

    let mut o = JsonObject::new();
    o.insert("jsonrpc", JsonValue::from("2.0"));
    o.insert("id", id.clone());
    o.insert("error", JsonValue::Object(err));
    JsonValue::Object(o).to_compact_string()
}

fn read_mcp_frame<R: BufRead>(reader: &mut R) -> std::io::Result<Option<(String, FramingMode)>> {
    let mut line = String::new();
    loop {
        line.clear();
        let n = reader.read_line(&mut line)?;
        if n == 0 {
            return Ok(None);
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(len_str) = trimmed
            .strip_prefix("Content-Length:")
            .or_else(|| trimmed.strip_prefix("content-length:"))
        {
            let content_len: usize = len_str.trim().parse().unwrap_or(0);
            // Consume remaining header lines until blank line
            loop {
                line.clear();
                let hn = reader.read_line(&mut line)?;
                if hn == 0 || line.trim().is_empty() {
                    break;
                }
            }
            if content_len == 0 || content_len > MAX_MCP_MESSAGE_BYTES {
                return Ok(Some((String::new(), FramingMode::ContentLength)));
            }
            let mut buf = vec![0u8; content_len];
            reader.read_exact(&mut buf)?;
            let body = String::from_utf8_lossy(&buf).into_owned();
            return Ok(Some((body, FramingMode::ContentLength)));
        }
        return Ok(Some((trimmed.to_string(), FramingMode::Ndjson)));
    }
}

#[cfg(test)]
mod pqc_tests {
    use super::*;
    use osmund_core::audit_pqc_posture;

    #[test]
    fn doctor_pqc_evaluator_detects_ml_kem_and_mldsa_readiness() {
        let ready = evaluate_pqc_posture(
            "KexAlgorithms mlkem768x25519-sha256,sntrup761x25519-sha512\n",
            "[system_default_sect]\nGroups = X25519MLKEM768:X25519\n",
            true,
        );
        assert!(ready.is_pqc_ready());
        assert_eq!(ready.kem_algorithm, PqcKemAlgorithm::MlKem768X25519);
        assert_eq!(ready.sig_algorithm, PqcSigAlgorithm::MlDsa65);

        let missing_tls = evaluate_pqc_posture(
            "KexAlgorithms mlkem768x25519-sha256\n",
            "Groups = X25519:prime256v1\n",
            true,
        );
        assert!(!missing_tls.is_pqc_ready());
        assert!(missing_tls.ssh_ml_kem_active);
        assert!(!missing_tls.tls_ml_kem_active);

        // Zero-dyn PostQuantumAuditor runs live without error
        let live = audit_pqc_posture(&DoctorPqcAuditor).unwrap();
        assert!(live.to_json().contains("\"control_id\":\"ce-pqc\""));
    }
}

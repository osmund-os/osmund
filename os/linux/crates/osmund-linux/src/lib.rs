//! `osmund-linux`: Ubuntu 26.04 LTS platform delta implementing shared traits from
//! `osmund-core`, `osmund-mcp`, and `osmund-doctor-core`.
//!
//! Consumes canonical themes (`OSMUND_ADMIRALTY`, `OSMUND_WHITE_CLIFFS`) and shared
//! `TakeoverGate` safety invariants without duplicating `core/` assets.

pub mod doctor;
pub mod driver;
pub mod mcp;
pub mod morphglass;
pub mod morphglass_serve;
pub mod privacy;
pub mod sched;
pub mod screen_damage;
pub mod semantic_mcp;
pub mod system;

use std::cell::RefCell;
use std::fs;
use std::path::PathBuf;

use osmund_core::{
    builtin_layouts, builtin_osmund_themes, is_safe_path_segment, parse_ssh_config_ml_kem,
    parse_tls_groups_ml_kem, validate_pqc_update_manifest, AuditFinding, AuditReport,
    CePlusControl, ControlStatus, HealthSnapshot, LayoutSpec, OsAdapter, OsKind,
    PostQuantumAuditor, PqcConsolePosture, PqcKemAlgorithm, PqcSigAlgorithm, SecurityAuditor,
    ShellLayoutAdapter, SystemSnapshot, ThemePalette, ThemeTarget, CE_PLUS_STANDARD,
    DEFAULT_LAYOUT_ID, OSMUND_ADMIRALTY,
};

pub use doctor::LinuxDoctor;
pub use driver::WaypilotDriver;
pub use mcp::{LinuxComputerMcpServer, LinuxLocalMcpServer};
pub use semantic_mcp::{
    LinuxSemanticMcpServer, LinuxSemanticUiBackend, SemanticSockets, OSMUND_SEMANTIC_SERVER,
    OSMUND_SEMANTIC_TOOLS,
};
pub use system::{HostProbe, LinuxPaths, OsReleaseInfo};

/// Canonical APT origin URI for OSmund Linux (Ubuntu 26.04 LTS).
pub const OSMUND_APT_URI: &str = "https://osmund.uk";

/// Legacy APT origin URI auto-migrated on upgrade via `migrate-apt-domain.sh`.
pub const LEGACY_OBUNTU_APT_URI: &str = "https://obuntu.dev";

/// Transitional mapping from legacy `obuntu-*` packages to `osmund-*`.
pub const PACKAGE_MIGRATION_MAP: [(&str, &str); 6] = [
    ("obuntu-core", "osmund-core"),
    ("obuntu-desktop", "osmund-desktop"),
    ("obuntu-security", "osmund-security"),
    ("obuntu-ai", "osmund-ai"),
    ("obuntu-phone", "osmund-phone"),
    ("obuntu-workstation", "osmund-workstation"),
];

/// Ubuntu 26.04 LTS adapter (Hyprland + Quickshell + Btrfs/Snapper + CE+ v3.3.1).
pub struct LinuxAdapter {
    hostname: String,
    idle_ram_mb: u64,
    paths: LinuxPaths,
    snapshots: RefCell<Vec<SystemSnapshot>>,
}

impl LinuxAdapter {
    pub fn new(hostname: impl Into<String>, idle_ram_mb: u64, paths: LinuxPaths) -> Self {
        let existing = system::read_snapper_snapshots(&paths.snapshots_dir);
        Self {
            hostname: hostname.into(),
            idle_ram_mb,
            paths,
            snapshots: RefCell::new(existing),
        }
    }

    /// Probes the live Linux host directly using `LinuxPaths::system()`.
    pub fn from_linux_host() -> Self {
        Self::from_paths(LinuxPaths::system())
    }

    /// Probes a rooted Linux filesystem (live host or synthetic fixture).
    pub fn from_paths(paths: LinuxPaths) -> Self {
        let probe = HostProbe::inspect(&paths);
        Self::new(probe.hostname, probe.used_ram_mb, paths)
    }

    pub fn paths(&self) -> &LinuxPaths {
        &self.paths
    }

    pub fn host_probe(&self) -> HostProbe {
        HostProbe::inspect(&self.paths)
    }

    fn current_theme_file(&self) -> PathBuf {
        self.paths.state_dir.join("current-theme")
    }

    fn current_layout_file(&self) -> PathBuf {
        self.paths.state_dir.join("current/layout.json")
    }

    fn addon_layouts_dir(&self) -> PathBuf {
        self.paths.state_dir.join("layouts")
    }
}

impl ShellLayoutAdapter for LinuxAdapter {
    fn apply_layout(&self, spec: &LayoutSpec) -> Result<(), String> {
        if !spec.is_valid() {
            return Err(format!("invalid layout spec '{}'", spec.id));
        }
        let target = self.current_layout_file();
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("failed to create layout dir: {e}"))?;
        }
        let json = spec.to_layout_json();
        if fs::read_to_string(&target).ok().as_deref() == Some(json.as_str()) {
            return Ok(());
        }
        let tmp = target.with_extension("json.tmp");
        fs::write(&tmp, json).map_err(|e| format!("failed to write temp layout: {e}"))?;
        fs::rename(&tmp, &target).map_err(|e| format!("failed to replace layout.json: {e}"))?;
        Ok(())
    }

    fn current_layout_id(&self) -> Result<String, String> {
        match fs::read_to_string(self.current_layout_file()) {
            Ok(raw) => match LayoutSpec::from_layout_json(&raw) {
                Ok(spec) => Ok(spec.id),
                Err(_) => Ok(DEFAULT_LAYOUT_ID.to_string()),
            },
            Err(_) => Ok(DEFAULT_LAYOUT_ID.to_string()),
        }
    }

    fn list_layouts(&self) -> Result<Vec<LayoutSpec>, String> {
        let mut all = builtin_layouts();
        let dir = self.addon_layouts_dir();
        if let Ok(entries) = fs::read_dir(&dir) {
            let mut paths: Vec<PathBuf> = entries
                .filter_map(|e| e.ok().map(|ent| ent.path()))
                .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("json"))
                .collect();
            paths.sort();
            for p in paths {
                if let Ok(raw) = fs::read_to_string(&p) {
                    if let Ok(spec) = LayoutSpec::from_layout_json(&raw) {
                        if spec.id != DEFAULT_LAYOUT_ID && !all.iter().any(|b| b.id == spec.id) {
                            all.push(spec);
                        }
                    }
                }
            }
        }
        Ok(all)
    }

    fn install_addon_layout(&self, spec: &LayoutSpec) -> Result<(), String> {
        if !spec.is_valid() {
            return Err(format!("invalid add-on layout '{}'", spec.id));
        }
        if spec.id == DEFAULT_LAYOUT_ID {
            return Err("cannot overwrite default 'osmund' layout".into());
        }
        let dir = self.addon_layouts_dir();
        fs::create_dir_all(&dir).map_err(|e| format!("failed to create layouts dir: {e}"))?;
        let dst = dir.join(format!("{}.json", spec.id));
        fs::write(&dst, spec.to_layout_json())
            .map_err(|e| format!("failed to save add-on layout: {e}"))?;
        Ok(())
    }

    fn remove_addon_layout(&self, id: &str) -> Result<(), String> {
        if !is_safe_path_segment(id) {
            return Err(format!("invalid layout id '{id}'"));
        }
        if id == DEFAULT_LAYOUT_ID {
            return Err("cannot remove default 'osmund' layout".into());
        }
        let dst = self.addon_layouts_dir().join(format!("{id}.json"));
        if dst.is_file() {
            fs::remove_file(&dst).map_err(|e| format!("failed to remove add-on layout: {e}"))?;
        }
        Ok(())
    }
}

impl ThemeTarget for LinuxAdapter {
    fn apply_theme(&self, palette: &ThemePalette) -> Result<(), String> {
        fs::create_dir_all(&self.paths.state_dir)
            .map_err(|e| format!("failed to create state dir: {e}"))?;
        fs::write(self.current_theme_file(), format!("{}\n", palette.id))
            .map_err(|e| format!("failed to persist theme id: {e}"))?;
        Ok(())
    }

    fn current_theme_id(&self) -> Result<String, String> {
        match fs::read_to_string(self.current_theme_file()) {
            Ok(raw) => {
                let id = raw.trim();
                if id.is_empty() {
                    Ok(OSMUND_ADMIRALTY.id.to_string())
                } else {
                    Ok(id.to_string())
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                Ok(OSMUND_ADMIRALTY.id.to_string())
            }
            Err(e) => Err(format!("failed to read current theme: {e}")),
        }
    }
}

impl OsAdapter for LinuxAdapter {
    fn os_kind(&self) -> OsKind {
        OsKind::Linux
    }

    fn health_snapshot(&self) -> Result<HealthSnapshot, String> {
        let active_theme_id = self.current_theme_id()?;
        let probe = self.host_probe();
        Ok(HealthSnapshot {
            os: OsKind::Linux,
            hostname: self.hostname.clone(),
            idle_ram_mb: self.idle_ram_mb,
            telemetry_disabled: probe.telemetry_pinned_out,
            active_theme_id,
        })
    }

    fn list_snapshots(&self) -> Result<Vec<SystemSnapshot>, String> {
        Ok(self.snapshots.borrow().clone())
    }

    fn create_snapshot(&self, description: &str) -> Result<SystemSnapshot, String> {
        let mut snaps = self.snapshots.borrow_mut();
        let next_id = snaps.len() + 1;
        let snap = SystemSnapshot {
            id: format!("btrfs-snap-{next_id:04}"),
            created_utc: "2026-12-29T00:00:00Z".into(),
            description: description.to_string(),
        };
        snaps.push(snap.clone());
        Ok(snap)
    }
}

impl SecurityAuditor for LinuxAdapter {
    fn audit_ce_plus(&self) -> Result<AuditReport, String> {
        let probe = self.host_probe();

        Ok(AuditReport {
            os: OsKind::Linux,
            standard: CE_PLUS_STANDARD,
            findings: vec![
                AuditFinding {
                    control: CePlusControl::Firewall,
                    status: if probe.firewall_enabled {
                        ControlStatus::Pass
                    } else {
                        ControlStatus::Warn
                    },
                    evidence: "ufw/nftables + CE+ kernel sysctl baseline".into(),
                },
                AuditFinding {
                    control: CePlusControl::DiskEncryption,
                    status: if probe.luks_configured {
                        ControlStatus::Pass
                    } else {
                        ControlStatus::Warn
                    },
                    evidence: "LUKS2 + TPM2 unlock via Ubuntu 26.04 LTS Btrfs installer".into(),
                },
                AuditFinding {
                    control: CePlusControl::SecurityUpdates,
                    status: if probe.unattended_upgrades_osmund {
                        ControlStatus::Pass
                    } else {
                        ControlStatus::Fail
                    },
                    evidence: "unattended-upgrades configured for Ubuntu + osmund.uk".into(),
                },
                AuditFinding {
                    control: CePlusControl::ZeroTelemetry,
                    status: if probe.telemetry_pinned_out {
                        ControlStatus::Pass
                    } else {
                        ControlStatus::Fail
                    },
                    evidence: "APT telemetry pins + browser privacy policies present".into(),
                },
                AuditFinding {
                    control: CePlusControl::LeastPrivilegeSandbox,
                    status: if probe.audit_rules_present || probe.apparmor_enabled {
                        ControlStatus::Pass
                    } else {
                        ControlStatus::Warn
                    },
                    evidence: "AppArmor decoder profiles + Bubblewrap + auditd CE+ rules".into(),
                },
            ],
        })
    }
}

impl PostQuantumAuditor for LinuxAdapter {
    fn audit_pqc(&self) -> Result<PqcConsolePosture, String> {
        let etc = &self.paths.etc_dir;

        // 1. OpenSSL 3.5+ TLS 1.3 ML-KEM policy (/etc/ssl/obuntu-pqc.cnf)
        let tls_kem = fs::read_to_string(etc.join("ssl/obuntu-pqc.cnf"))
            .ok()
            .and_then(|txt| {
                txt.lines().find_map(|raw| {
                    let line = raw.split('#').next().unwrap_or("").trim();
                    let (k, v) = line.split_once('=')?;
                    if !k.trim().eq_ignore_ascii_case("Groups") {
                        return None;
                    }
                    let cleaned = v.replace('*', "");
                    parse_tls_groups_ml_kem(&cleaned)
                })
            });

        // 2. OpenSSH 10.2+ client & server console ML-KEM KEX
        let ssh_client_kem = fs::read_to_string(etc.join("ssh/ssh_config.d/99-obuntu-pqc.conf"))
            .ok()
            .and_then(|txt| parse_ssh_config_ml_kem(&txt));
        let sshd_path = etc.join("ssh/sshd_config.d/99-obuntu-pqc.conf");
        let ssh_server_kem = fs::read_to_string(&sshd_path)
            .ok()
            .and_then(|txt| parse_ssh_config_ml_kem(&txt));
        let sshd_present = etc.join("ssh/sshd_config").exists() || sshd_path.exists();
        let ssh_ml_kem_active = ssh_client_kem.is_some();
        let console_kex_enforced =
            ssh_client_kem.is_some() && (!sshd_present || ssh_server_kem.is_some());

        // 3. ML-DSA update manifest verification (fail closed unless a valid PQC manifest verifies)
        let manifest_sig = fs::read_to_string(etc.join("osmund/update-manifest.pqc"))
            .ok()
            .and_then(|txt| validate_pqc_update_manifest(&txt).ok());

        Ok(PqcConsolePosture {
            tls_ml_kem_active: tls_kem.is_some(),
            ssh_ml_kem_active,
            update_ml_dsa_verified: manifest_sig.is_some(),
            console_kex_enforced,
            kem_algorithm: tls_kem
                .or(ssh_client_kem)
                .or(ssh_server_kem)
                .unwrap_or(PqcKemAlgorithm::MlKem768X25519),
            sig_algorithm: manifest_sig.unwrap_or(PqcSigAlgorithm::MlDsa65),
        })
    }
}

/// Returns the canonical built-in OSmund themes directly from `osmund-core`.
pub fn canonical_linux_themes() -> [&'static ThemePalette; 2] {
    builtin_osmund_themes()
}

#[cfg(test)]
mod tests {
    use super::*;
    use osmund_core::{apply_builtin_theme, health_snapshot_redacted, OSMUND_WHITE_CLIFFS};
    use osmund_doctor_core::DoctorEngine;
    use osmund_mcp::{McpToolProvider, SafetyPolicy};
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "osmund-linux-test-{label}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn seed_compliant_root(root: &std::path::Path) -> LinuxPaths {
        let paths = LinuxPaths::rooted(root);
        let files = [
            ("etc/hostname", "osmund-uk-01\n"),
            ("etc/os-release", "ID=ubuntu\nVERSION_ID=\"26.04\"\nPRETTY_NAME=\"Ubuntu 26.04.1 LTS\"\n"),
            ("etc/ufw/ufw.conf", "ENABLED=yes\n"),
            ("etc/crypttab", "dm_crypt-0 UUID=0000-0000 none luks,discard\n"),
            ("etc/apt/preferences.d/99-obuntu-no-telemetry", "Package: ubuntu-report\nPin-Priority: -1\n"),
            ("etc/apt/apt.conf.d/51obuntu-instant-upgrades", "\"site=osmund.uk\";\n"),
            ("etc/sysctl.d/99-obuntu-ceplus.conf", "kernel.kptr_restrict=2\n"),
            ("etc/audit/rules.d/99-obuntu-ceplus.rules", "-w /etc/passwd -p wa\n"),
            ("etc/grub.d/41_obuntu_snapshots", "#!/bin/sh\n"),
            ("proc/meminfo", "MemTotal: 16384000 kB\nMemAvailable: 15749120 kB\n"),
            ("sys/module/apparmor/parameters/enabled", "Y\n"),
            (
                ".snapshots/1/info.xml",
                "<snapshot><num>1</num><date>2026-12-29 10:00:00</date><description>initial</description></snapshot>",
            ),
        ];
        for (rel, body) in files {
            let p = root.join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, body).unwrap();
        }
        paths
    }

    #[test]
    fn linux_adapter_implements_core_traits_and_ce_plus_audit() {
        let root = temp_dir("adapter");
        let paths = seed_compliant_root(&root);
        let adapter = LinuxAdapter::from_paths(paths);

        assert_eq!(adapter.os_kind(), OsKind::Linux);
        assert_eq!(adapter.current_theme_id().unwrap(), OSMUND_ADMIRALTY.id);
        let applied = apply_builtin_theme(&adapter, "light").unwrap();
        assert_eq!(applied.id, OSMUND_WHITE_CLIFFS.id);
        assert_eq!(adapter.current_theme_id().unwrap(), OSMUND_WHITE_CLIFFS.id);

        let health = health_snapshot_redacted(&adapter).unwrap();
        assert!(health.telemetry_disabled);
        assert_eq!(health.active_theme_id, "osmund-dover-chalk");
        assert_eq!(health.hostname, "osmund-uk-01");
        assert_eq!(health.idle_ram_mb, 620);

        // Existing Snapper snapshot loaded + new snapshot appended
        assert_eq!(adapter.list_snapshots().unwrap().len(), 1);
        let snap = adapter.create_snapshot("pre-apt-upgrade").unwrap();
        assert_eq!(snap.id, "btrfs-snap-0002");
        assert_eq!(adapter.list_snapshots().unwrap().len(), 2);

        let audit = adapter.audit_ce_plus().unwrap();
        assert!(audit.passed());
        assert_eq!(canonical_linux_themes().len(), 2);

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn linux_doctor_detects_and_migrates_legacy_apt_domain() {
        let root = temp_dir("doctor");
        let sources = root.join("sources.list.d");
        fs::create_dir_all(&sources).unwrap();
        let src = sources.join("obuntu.sources");
        fs::write(
            &src,
            "Types: deb\nURIs: https://obuntu.dev\nSuites: resolute\nComponents: main\n",
        )
        .unwrap();
        let hud = root.join("hud.json");
        fs::write(&hud, "{\"active\":true}\n").unwrap();

        let mut engine = DoctorEngine::new();
        engine.add_probe(Box::new(LinuxDoctor::new(&sources, &hud)));
        engine.add_fixer(Box::new(LinuxDoctor::new(&sources, &hud)));

        let findings = engine.diagnose();
        assert_eq!(findings.len(), 2);

        let outcomes = engine.repair_all(&findings);
        assert_eq!(outcomes.len(), 2);
        assert!(outcomes.iter().all(|o| o.fixed));

        let updated = fs::read_to_string(&src).unwrap();
        assert!(updated.contains("https://osmund.uk"));
        assert!(!updated.contains("https://obuntu.dev"));
        assert!(engine.diagnose().is_empty());

        let report = LinuxDoctor::redact_crash_report(
            "osmund-linux",
            "panic for alice@osmund.uk token ghp_secret12345",
            256,
        );
        assert!(!report.sanitized_excerpt.contains("alice@osmund.uk"));
        assert!(!report.sanitized_excerpt.contains("ghp_secret12345"));

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn mcp_servers_expose_all_canonical_tools_over_jsonrpc() {
        let root = temp_dir("mcp");
        let paths = seed_compliant_root(&root);
        let local = LinuxLocalMcpServer::new(LinuxAdapter::from_paths(paths));
        assert_eq!(local.server_name(), "osmund-local");
        assert_eq!(local.tool_names().len(), 10);

        let init = local.handle_jsonrpc_line(
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}"#,
        );
        assert!(init.contains("\"protocolVersion\":\"2025-06-18\""));
        assert!(init.contains("\"name\":\"osmund-local\""));

        let audit_res = local.handle_jsonrpc_line(
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"obuntu_security_audit","arguments":{}}}"#,
        );
        assert!(audit_res.contains("\"isError\":false"));
        assert!(audit_res.contains("passed\\\":true"));

        let comp = LinuxComputerMcpServer::new(WaypilotDriver::new(SafetyPolicy::default()));
        assert_eq!(comp.server_name(), "osmund-computer");
        assert_eq!(comp.tool_names().len(), 21);
        // Unarmed click fails safe; non-loopback CDP rejected
        let cdp_bad = comp.handle_jsonrpc_line(
            r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"computer_browser","arguments":{"endpoint":"http://10.0.0.5:9222"}}}"#,
        );
        assert!(cdp_bad.contains("\"isError\":true"));

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn package_migration_map_covers_all_six_packages() {
        assert_eq!(PACKAGE_MIGRATION_MAP.len(), 6);
        for (old, new) in PACKAGE_MIGRATION_MAP {
            assert!(old.starts_with("obuntu-"));
            assert!(new.starts_with("osmund-"));
            assert_eq!(old.strip_prefix("obuntu-"), new.strip_prefix("osmund-"));
        }
    }

    #[test]
    fn pqc_auditor_verifies_shipped_configs_and_fails_closed_when_missing() {
        let empty_root = temp_dir("pqc-empty");
        let empty_adapter = LinuxAdapter::from_paths(LinuxPaths::rooted(&empty_root));
        let empty_posture = osmund_core::audit_pqc_posture(&empty_adapter).expect("audit");
        assert!(!empty_posture.is_pqc_ready());
        assert!(!empty_posture.tls_ml_kem_active);
        assert!(!empty_posture.ssh_ml_kem_active);
        assert!(!empty_posture.update_ml_dsa_verified);
        let _ = fs::remove_dir_all(&empty_root);

        let full_root = temp_dir("pqc-full");
        let overlay = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../overlay");
        for rel in [
            "etc/ssl/obuntu-pqc.cnf",
            "etc/ssh/ssh_config.d/99-obuntu-pqc.conf",
            "etc/ssh/sshd_config.d/99-obuntu-pqc.conf",
        ] {
            let dst = full_root.join(rel);
            fs::create_dir_all(dst.parent().unwrap()).unwrap();
            fs::copy(overlay.join(rel), &dst).unwrap();
        }
        let manifest_path = full_root.join("etc/osmund/update-manifest.pqc");
        fs::create_dir_all(manifest_path.parent().unwrap()).unwrap();
        fs::write(
            &manifest_path,
            "Signature-Algorithm: ML-DSA-65\nPayload-SHA256: 0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef\nSignature: AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA\n",
        )
        .unwrap();

        let full_adapter = LinuxAdapter::from_paths(LinuxPaths::rooted(&full_root));
        let posture = osmund_core::audit_pqc_posture(&full_adapter).expect("audit");
        assert!(posture.is_pqc_ready(), "{}", posture.to_json());
        assert_eq!(posture.kem_algorithm, PqcKemAlgorithm::MlKem768X25519);
        assert_eq!(posture.sig_algorithm, PqcSigAlgorithm::MlDsa65);
        assert!(posture.to_json().contains("\"pqc_ready\":true"));
        let _ = fs::remove_dir_all(&full_root);
    }
}

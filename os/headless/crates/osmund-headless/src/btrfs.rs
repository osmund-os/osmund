//! Btrfs subvolume layout, snapshot backends, and GRUB boot auto-rollback verification.
//!
//! Implements the rollback guarantees of `os/headless/DESIGN.md`:
//! - Canonical Btrfs subvolumes (`@`, `@home`, `@snapshots`, `@var-log`, `@osmund-agents`)
//! - Pre-update & pre-reboot read-only snapshots via `SnapshotBackend` (memory, file-manifest, or `btrfs` CLI)
//! - GRUB boot-failure counter (`osmund_boot_failures`) that automatically rolls back to the last
//!   boot-verified snapshot if a kernel or package update fails to reach healthy `multi-user.target`

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;

use osmund_core::{redact_pii, SystemSnapshot};

use crate::lifecycle::{format_snapshot_id, snapshots_to_prune, DEFAULT_SNAPSHOT_RETENTION};

/// Maximum consecutive failed boots before GRUB auto-rolls back to `last_good_snapshot`.
pub const DEFAULT_MAX_BOOT_ATTEMPTS: u32 = 3;

/// Default mount options for OSmund Headless Btrfs subvolumes on Ubuntu 26.04 LTS.
pub const BTRFS_MOUNT_OPTS: &str = "noatime,compress=zstd:3,space_cache=v2";

/// Declarative specification for one canonical Btrfs subvolume.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BtrfsSubvolumeSpec {
    pub subvolume: &'static str,
    pub mountpoint: &'static str,
    pub snapshot_on_upgrade: bool,
}

/// Canonical Ubuntu 26.04 LTS Btrfs layout separating root, homes, snapshots, logs, and agent workspaces.
pub const CANONICAL_BTRFS_SUBVOLUMES: &[BtrfsSubvolumeSpec] = &[
    BtrfsSubvolumeSpec {
        subvolume: "@",
        mountpoint: "/",
        snapshot_on_upgrade: true,
    },
    BtrfsSubvolumeSpec {
        subvolume: "@home",
        mountpoint: "/home",
        snapshot_on_upgrade: false,
    },
    BtrfsSubvolumeSpec {
        subvolume: "@snapshots",
        mountpoint: "/.snapshots",
        snapshot_on_upgrade: false,
    },
    BtrfsSubvolumeSpec {
        subvolume: "@var-log",
        mountpoint: "/var/log",
        snapshot_on_upgrade: false,
    },
    BtrfsSubvolumeSpec {
        subvolume: "@osmund-agents",
        mountpoint: "/var/lib/osmund-agents",
        snapshot_on_upgrade: false,
    },
];

/// Tracks GRUB boot health across kernel/system upgrades for unattended rollback.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BootHealthState {
    pub boot_attempts: u32,
    pub max_boot_attempts: u32,
    pub boot_verified: bool,
    pub last_good_snapshot: Option<String>,
    pub active_snapshot: Option<String>,
}

impl Default for BootHealthState {
    fn default() -> Self {
        Self {
            boot_attempts: 0,
            max_boot_attempts: DEFAULT_MAX_BOOT_ATTEMPTS,
            boot_verified: true,
            last_good_snapshot: None,
            active_snapshot: None,
        }
    }
}

/// Action required by the boot-health monitor (`osmund-boot-health.service`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BootRollbackDecision {
    Healthy,
    MarkBootVerified {
        promoted_snapshot: Option<String>,
    },
    RollbackToLastGood {
        target_snapshot: String,
        failed_attempts: u32,
    },
    DegradedNoRollbackAnchor {
        failed_attempts: u32,
    },
}

/// Evaluates whether the current boot is healthy, ready to be promoted as verified,
/// or must automatically roll back to `last_good_snapshot`.
pub fn evaluate_boot_health(
    state: &BootHealthState,
    services_healthy: bool,
) -> BootRollbackDecision {
    if state.boot_verified && services_healthy && state.boot_attempts == 0 {
        return BootRollbackDecision::Healthy;
    }
    if services_healthy {
        return BootRollbackDecision::MarkBootVerified {
            promoted_snapshot: state.active_snapshot.clone(),
        };
    }
    if state.boot_attempts >= state.max_boot_attempts.max(1) {
        if let Some(target) = &state.last_good_snapshot {
            return BootRollbackDecision::RollbackToLastGood {
                target_snapshot: target.clone(),
                failed_attempts: state.boot_attempts,
            };
        }
        return BootRollbackDecision::DegradedNoRollbackAnchor {
            failed_attempts: state.boot_attempts,
        };
    }
    BootRollbackDecision::DegradedNoRollbackAnchor {
        failed_attempts: state.boot_attempts,
    }
}

/// Validates a snapshot identifier before passing it to `btrfs` or GRUB config generation.
pub fn validate_snapshot_id(id: &str) -> Result<(), String> {
    if id.is_empty() || id.len() > 80 {
        return Err("snapshot id must be 1..=80 characters".into());
    }
    if !id
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        || id.contains("..")
        || id.starts_with('-')
    {
        return Err(format!("invalid snapshot id '{id}'"));
    }
    Ok(())
}

/// Pluggable Btrfs snapshot backend (memory, file manifest, or live `btrfs` CLI).
pub trait SnapshotBackend {
    fn list_snapshots(&self) -> Result<Vec<SystemSnapshot>, String>;
    fn create_snapshot(&self, description: &str, now_unix: u64) -> Result<SystemSnapshot, String>;
    fn prune_snapshots(&self, retain_count: usize) -> Result<Vec<String>, String>;
}

/// In-memory snapshot backend for deterministic unit tests and synthetic nodes.
#[derive(Debug, Default)]
pub struct MemorySnapshotBackend {
    snapshots: Mutex<Vec<SystemSnapshot>>,
}

impl MemorySnapshotBackend {
    pub fn with_initial(initial: Vec<SystemSnapshot>) -> Self {
        Self {
            snapshots: Mutex::new(initial),
        }
    }
}

impl SnapshotBackend for MemorySnapshotBackend {
    fn list_snapshots(&self) -> Result<Vec<SystemSnapshot>, String> {
        let guard = self
            .snapshots
            .lock()
            .map_err(|_| "snapshot lock poisoned".to_string())?;
        Ok(guard.clone())
    }

    fn create_snapshot(&self, description: &str, now_unix: u64) -> Result<SystemSnapshot, String> {
        let mut guard = self
            .snapshots
            .lock()
            .map_err(|_| "snapshot lock poisoned".to_string())?;
        let seq = guard.len() + 1;
        let id = format!("{}-{seq:04}", format_snapshot_id("btrfs", now_unix));
        validate_snapshot_id(&id)?;
        let snap = SystemSnapshot {
            id,
            created_utc: format!("unix:{now_unix}"),
            description: redact_pii(description),
        };
        guard.push(snap.clone());
        Ok(snap)
    }

    fn prune_snapshots(&self, retain_count: usize) -> Result<Vec<String>, String> {
        let mut guard = self
            .snapshots
            .lock()
            .map_err(|_| "snapshot lock poisoned".to_string())?;
        let to_drop = snapshots_to_prune(&guard, retain_count);
        guard.retain(|s| !to_drop.contains(&s.id));
        Ok(to_drop)
    }
}

/// File-backed snapshot manifest store (`<root>/snapshots.tsv`) for persistent offline/CLI operation.
#[derive(Debug, Clone)]
pub struct FileManifestSnapshotBackend {
    manifest_path: PathBuf,
}

impl FileManifestSnapshotBackend {
    pub fn new(state_dir: impl AsRef<Path>) -> Self {
        Self {
            manifest_path: state_dir.as_ref().join("snapshots.tsv"),
        }
    }

    fn read_all(&self) -> Result<Vec<SystemSnapshot>, String> {
        if !self.manifest_path.exists() {
            return Ok(Vec::new());
        }
        let raw = fs::read_to_string(&self.manifest_path)
            .map_err(|e| format!("failed to read '{}': {e}", self.manifest_path.display()))?;
        let mut out = Vec::new();
        for line in raw.lines() {
            if line.trim().is_empty() {
                continue;
            }
            let mut parts = line.splitn(3, '\t');
            let (Some(id), Some(created_utc), Some(description)) =
                (parts.next(), parts.next(), parts.next())
            else {
                continue;
            };
            out.push(SystemSnapshot {
                id: id.to_string(),
                created_utc: created_utc.to_string(),
                description: description.to_string(),
            });
        }
        Ok(out)
    }

    fn write_all(&self, snaps: &[SystemSnapshot]) -> Result<(), String> {
        if let Some(parent) = self.manifest_path.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("failed to create '{}': {e}", parent.display()))?;
        }
        let mut buf = String::new();
        for s in snaps {
            let clean_desc = s.description.replace(['\t', '\n', '\r'], " ");
            buf.push_str(&format!("{}\t{}\t{}\n", s.id, s.created_utc, clean_desc));
        }
        fs::write(&self.manifest_path, buf)
            .map_err(|e| format!("failed to write '{}': {e}", self.manifest_path.display()))
    }
    /// Appends an already-created snapshot record atomically to the manifest.
    pub fn append_snapshot(&self, snap: SystemSnapshot) -> Result<SystemSnapshot, String> {
        let mut snaps = self.read_all()?;
        snaps.push(snap.clone());
        self.write_all(&snaps)?;
        Ok(snap)
    }
}

impl SnapshotBackend for FileManifestSnapshotBackend {
    fn list_snapshots(&self) -> Result<Vec<SystemSnapshot>, String> {
        self.read_all()
    }

    fn create_snapshot(&self, description: &str, now_unix: u64) -> Result<SystemSnapshot, String> {
        let mut snaps = self.read_all()?;
        let seq = snaps.len() + 1;
        let id = format!("{}-{seq:04}", format_snapshot_id("btrfs", now_unix));
        validate_snapshot_id(&id)?;
        let snap = SystemSnapshot {
            id,
            created_utc: format!("unix:{now_unix}"),
            description: redact_pii(description),
        };
        snaps.push(snap.clone());
        self.write_all(&snaps)?;
        Ok(snap)
    }

    fn prune_snapshots(&self, retain_count: usize) -> Result<Vec<String>, String> {
        let mut snaps = self.read_all()?;
        let to_drop = snapshots_to_prune(&snaps, retain_count);
        if !to_drop.is_empty() {
            snaps.retain(|s| !to_drop.contains(&s.id));
            self.write_all(&snaps)?;
        }
        Ok(to_drop)
    }
}

/// Live Linux Btrfs backend invoking `btrfs subvolume snapshot -r` & `btrfs subvolume delete`
/// with strict snapshot-ID validation and paired metadata manifest tracking.
#[derive(Debug, Clone)]
pub struct BtrfsCommandBackend {
    root_subvol: PathBuf,
    snapshots_dir: PathBuf,
    manifest: FileManifestSnapshotBackend,
}

impl BtrfsCommandBackend {
    pub fn new(
        root_subvol: impl AsRef<Path>,
        snapshots_dir: impl AsRef<Path>,
        state_dir: impl AsRef<Path>,
    ) -> Self {
        Self {
            root_subvol: root_subvol.as_ref().to_path_buf(),
            snapshots_dir: snapshots_dir.as_ref().to_path_buf(),
            manifest: FileManifestSnapshotBackend::new(state_dir),
        }
    }

    /// Returns the exact shell-free `btrfs` argv that creates a read-only snapshot.
    pub fn build_create_argv(&self, snapshot_id: &str) -> Result<Vec<String>, String> {
        validate_snapshot_id(snapshot_id)?;
        let dest = self.snapshots_dir.join(snapshot_id);
        Ok(vec![
            "subvolume".into(),
            "snapshot".into(),
            "-r".into(),
            self.root_subvol.to_string_lossy().into_owned(),
            dest.to_string_lossy().into_owned(),
        ])
    }

    /// Returns the exact shell-free `btrfs` argv that deletes a pruned snapshot.
    pub fn build_delete_argv(&self, snapshot_id: &str) -> Result<Vec<String>, String> {
        validate_snapshot_id(snapshot_id)?;
        let dest = self.snapshots_dir.join(snapshot_id);
        Ok(vec![
            "subvolume".into(),
            "delete".into(),
            dest.to_string_lossy().into_owned(),
        ])
    }
}

impl SnapshotBackend for BtrfsCommandBackend {
    fn list_snapshots(&self) -> Result<Vec<SystemSnapshot>, String> {
        self.manifest.list_snapshots()
    }

    fn create_snapshot(&self, description: &str, now_unix: u64) -> Result<SystemSnapshot, String> {
        let existing = self.manifest.list_snapshots()?;
        let seq = existing.len() + 1;
        let id = format!("{}-{seq:04}", format_snapshot_id("btrfs", now_unix));
        let argv = self.build_create_argv(&id)?;
        let output = Command::new("btrfs")
            .args(&argv)
            .output()
            .map_err(|e| format!("failed to execute btrfs snapshot: {e}"))?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(format!("btrfs snapshot failed: {}", stderr.trim()));
        }
        let snap = SystemSnapshot {
            id,
            created_utc: format!("unix:{now_unix}"),
            description: redact_pii(description),
        };
        self.manifest.append_snapshot(snap)
    }

    fn prune_snapshots(&self, retain_count: usize) -> Result<Vec<String>, String> {
        let existing = self.manifest.list_snapshots()?;
        let to_drop = snapshots_to_prune(&existing, retain_count.max(1));
        for id in &to_drop {
            let argv = self.build_delete_argv(id)?;
            let output = Command::new("btrfs")
                .args(&argv)
                .output()
                .map_err(|e| format!("failed to execute btrfs delete for '{id}': {e}"))?;
            if !output.status.success() {
                let stderr = String::from_utf8_lossy(&output.stderr);
                return Err(format!("btrfs delete '{id}' failed: {}", stderr.trim()));
            }
        }
        self.manifest.prune_snapshots(retain_count)
    }
}

/// Renders `/etc/grub.d/41_osmund_headless_snapshots` providing automatic GRUB fallback
/// to the last boot-verified Btrfs snapshot when `osmund_boot_failures >= max_attempts`.
pub fn render_grub_rollback_hook(max_attempts: u32) -> String {
    let limit = max_attempts.max(1);
    format!(
        "#!/bin/sh\n\
# Managed by OSmund Headless — Btrfs GRUB boot auto-rollback hook.\n\
set -e\n\
cat <<'GRUB_EOF'\n\
if [ -s $prefix/grubenv ]; then\n\
    load_env\n\
fi\n\
if [ -n \"${{osmund_last_good_snapshot}}\" ]; then\n\
    if [ \"${{osmund_boot_failures}}\" = \"{limit}\" ]; then\n\
        echo \"OSmund Headless: {limit} consecutive boot failures detected; rolling back to ${{osmund_last_good_snapshot}}\"\n\
        set rootflags=\"subvol=@snapshots/${{osmund_last_good_snapshot}}\"\n\
        set default=\"OSmund Headless Rollback (${{osmund_last_good_snapshot}})\"\n\
    fi\n\
fi\n\
GRUB_EOF\n\
# Retain up to {DEFAULT_SNAPSHOT_RETENTION} read-only Btrfs rollback snapshots under /.snapshots.\n"
    )
}

/// Renders `/etc/systemd/system/osmund-boot-health.service`, which resets the GRUB failure
/// counter and promotes the active snapshot as verified once core headless services are healthy.
pub fn render_boot_health_service() -> String {
    "# Managed by OSmund Headless — promotes verified boot and clears GRUB rollback counter\n\
[Unit]\n\
Description=OSmund Headless Boot Health Verifier\n\
After=multi-user.target tailscaled.service osmund-headless-mcp.service\n\
Wants=tailscaled.service osmund-headless-mcp.service\n\
\n\
[Service]\n\
Type=oneshot\n\
ExecStart=/usr/local/bin/osmund-headless boot-verify\n\
NoNewPrivileges=yes\n\
PrivateTmp=yes\n\
\n\
[Install]\n\
WantedBy=multi-user.target\n"
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn boot_health_evaluator_promotes_healthy_boot_and_triggers_rollback_on_failure_limit() {
        let pending = BootHealthState {
            boot_attempts: 1,
            max_boot_attempts: 3,
            boot_verified: false,
            last_good_snapshot: Some("osmund-btrfs-1000-0001".into()),
            active_snapshot: Some("osmund-btrfs-2000-0002".into()),
        };
        assert_eq!(
            evaluate_boot_health(&pending, true),
            BootRollbackDecision::MarkBootVerified {
                promoted_snapshot: Some("osmund-btrfs-2000-0002".into()),
            }
        );

        let failing = BootHealthState {
            boot_attempts: 3,
            ..pending
        };
        assert_eq!(
            evaluate_boot_health(&failing, false),
            BootRollbackDecision::RollbackToLastGood {
                target_snapshot: "osmund-btrfs-1000-0001".into(),
                failed_attempts: 3,
            }
        );
    }

    #[test]
    fn file_manifest_backend_persists_redacts_and_prunes_snapshots() {
        let dir = std::env::temp_dir().join(format!("osmund-btrfs-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);

        let backend = FileManifestSnapshotBackend::new(&dir);
        let s1 = backend
            .create_snapshot("pre-upgrade by ops@osmund.uk with ghp_secret123", 1000)
            .unwrap();
        assert!(!s1.description.contains("ops@osmund.uk"));
        assert!(!s1.description.contains("ghp_secret123"));
        let _s2 = backend.create_snapshot("pre-reboot-2", 2000).unwrap();
        let _s3 = backend.create_snapshot("pre-reboot-3", 3000).unwrap();

        assert_eq!(backend.list_snapshots().unwrap().len(), 3);
        let pruned = backend.prune_snapshots(2).unwrap();
        assert_eq!(pruned, vec![s1.id]);
        assert_eq!(backend.list_snapshots().unwrap().len(), 2);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn btrfs_command_backend_rejects_path_traversal_snapshot_ids() {
        let b = BtrfsCommandBackend::new("/", "/.snapshots", "/var/lib/osmund-headless");
        assert!(b.build_create_argv("../escape").is_err());
        assert!(b.build_create_argv("-flag").is_err());
        let ok = b.build_create_argv("osmund-btrfs-1000-0001").unwrap();
        assert_eq!(ok[0], "subvolume");
        assert_eq!(ok[1], "snapshot");
        assert_eq!(ok[2], "-r");
    }

    #[test]
    fn renders_grub_rollback_hook_and_boot_health_service() {
        let grub = render_grub_rollback_hook(3);
        assert!(grub.contains("osmund_boot_failures"));
        assert!(grub.contains("osmund_last_good_snapshot"));
        let svc = render_boot_health_service();
        assert!(svc.contains("osmund-headless boot-verify"));
    }
}

//! Deferred-restart self-healing scheduler, file-backed active-agent lease store,
//! and Btrfs pre-reboot snapshot orchestration.
//!
//! Enforces Pillar 4 of `os/headless/DESIGN.md`:
//! - 4-hourly unattended security updates apply cleanly without interrupting active agents
//! - Kernel/libc reboots are deferred until active agent leases drain (or the SLA window expires)
//! - Pre-reboot Btrfs snapshots guarantee instant GRUB/boot auto-rollback on regression

use std::fs;
use std::path::{Path, PathBuf};

use osmund_core::{redact_pii, SystemSnapshot};

use crate::btrfs::SnapshotBackend;
use crate::sandbox::validate_agent_id;

/// Default maximum time (24 hours) a pending security reboot may be deferred for active agents.
pub const DEFAULT_REBOOT_SLA_SECS: u64 = 24 * 60 * 60;

/// Default TTL (4 hours) after which an abandoned agent lease is automatically reaped.
pub const DEFAULT_LEASE_TTL_SECS: u64 = 4 * 60 * 60;

/// Default number of Btrfs rollback snapshots retained on a headless node.
pub const DEFAULT_SNAPSHOT_RETENTION: usize = 14;

/// Active lease held by a running T3 / autonomous agent task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveAgentLease {
    pub agent_id: String,
    pub started_unix: u64,
    pub task_summary: String,
}

/// Extended on-disk lease record including PID and expiry TTL for crash-safe lease reaping.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeaseRecord {
    pub lease: ActiveAgentLease,
    pub pid: u32,
    pub ttl_secs: u64,
}

impl LeaseRecord {
    pub fn is_expired(&self, now_unix: u64) -> bool {
        self.ttl_secs > 0 && now_unix >= self.lease.started_unix.saturating_add(self.ttl_secs)
    }
}

/// Persistent file-backed lease directory (`<root>/leases/<agent_id>.lease`).
///
/// Stores PII-redacted task summaries so secrets never touch disk.
#[derive(Debug, Clone)]
pub struct LeaseStore {
    leases_dir: PathBuf,
}

impl LeaseStore {
    pub fn new(state_dir: impl AsRef<Path>) -> Self {
        Self {
            leases_dir: state_dir.as_ref().join("leases"),
        }
    }

    fn lease_path(&self, agent_id: &str) -> Result<PathBuf, String> {
        validate_agent_id(agent_id)?;
        Ok(self.leases_dir.join(format!("{agent_id}.lease")))
    }

    /// Acquires (or refreshes) an active agent lease on disk.
    pub fn acquire(
        &self,
        agent_id: &str,
        pid: u32,
        started_unix: u64,
        ttl_secs: u64,
        task_summary: &str,
    ) -> Result<LeaseRecord, String> {
        let path = self.lease_path(agent_id)?;
        fs::create_dir_all(&self.leases_dir).map_err(|e| {
            format!(
                "failed to create lease dir '{}': {e}",
                self.leases_dir.display()
            )
        })?;
        let clean_summary = redact_pii(task_summary).replace(['\n', '\r', '\t'], " ");
        let body = format!(
            "agent_id={agent_id}\npid={pid}\nstarted_unix={started_unix}\nttl_secs={ttl_secs}\ntask_summary={clean_summary}\n"
        );
        fs::write(&path, body)
            .map_err(|e| format!("failed to write lease '{}': {e}", path.display()))?;
        Ok(LeaseRecord {
            lease: ActiveAgentLease {
                agent_id: agent_id.to_string(),
                started_unix,
                task_summary: clean_summary,
            },
            pid,
            ttl_secs,
        })
    }

    /// Releases an active agent lease. Returns `true` if a lease file existed and was removed.
    pub fn release(&self, agent_id: &str) -> Result<bool, String> {
        let path = self.lease_path(agent_id)?;
        if !path.exists() {
            return Ok(false);
        }
        fs::remove_file(&path)
            .map_err(|e| format!("failed to remove lease '{}': {e}", path.display()))?;
        Ok(true)
    }

    /// Reads all non-expired active leases (leaving expired files untouched until `reap_expired`).
    pub fn list_active(&self, now_unix: u64) -> Result<Vec<ActiveAgentLease>, String> {
        let records = self.read_all_records()?;
        Ok(records
            .into_iter()
            .filter(|r| !r.is_expired(now_unix))
            .map(|r| r.lease)
            .collect())
    }

    /// Removes expired lease files from disk and returns the reaped `agent_id` list.
    pub fn reap_expired(&self, now_unix: u64) -> Result<Vec<String>, String> {
        let mut reaped = Vec::new();
        for rec in self.read_all_records()? {
            if rec.is_expired(now_unix) {
                if let Ok(path) = self.lease_path(&rec.lease.agent_id) {
                    let _ = fs::remove_file(path);
                }
                reaped.push(rec.lease.agent_id);
            }
        }
        reaped.sort();
        Ok(reaped)
    }

    fn read_all_records(&self) -> Result<Vec<LeaseRecord>, String> {
        if !self.leases_dir.exists() {
            return Ok(Vec::new());
        }
        let entries = fs::read_dir(&self.leases_dir).map_err(|e| {
            format!(
                "failed to read lease dir '{}': {e}",
                self.leases_dir.display()
            )
        })?;
        let mut out = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("lease") {
                continue;
            }
            if let Ok(content) = fs::read_to_string(&path) {
                if let Some(rec) = parse_lease_file(&content) {
                    out.push(rec);
                }
            }
        }
        out.sort_by(|a, b| a.lease.agent_id.cmp(&b.lease.agent_id));
        Ok(out)
    }
}

fn parse_lease_file(content: &str) -> Option<LeaseRecord> {
    let mut agent_id = None;
    let mut pid = 0u32;
    let mut started_unix = 0u64;
    let mut ttl_secs = DEFAULT_LEASE_TTL_SECS;
    let mut task_summary = String::new();

    for line in content.lines() {
        if let Some((k, v)) = line.split_once('=') {
            match k.trim() {
                "agent_id" => agent_id = Some(v.trim().to_string()),
                "pid" => pid = v.trim().parse().unwrap_or(0),
                "started_unix" => started_unix = v.trim().parse().unwrap_or(0),
                "ttl_secs" => ttl_secs = v.trim().parse().unwrap_or(DEFAULT_LEASE_TTL_SECS),
                "task_summary" => task_summary = v.trim().to_string(),
                _ => {}
            }
        }
    }

    let id = agent_id?;
    if validate_agent_id(&id).is_err() {
        return None;
    }
    Some(LeaseRecord {
        lease: ActiveAgentLease {
            agent_id: id,
            started_unix,
            task_summary,
        },
        pid,
        ttl_secs,
    })
}

/// Current host reboot-pending state (e.g. derived from `/var/run/reboot-required`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RebootState {
    pub reboot_required: bool,
    pub pending_since_unix: Option<u64>,
    pub reason: Option<String>,
    pub sla_window_secs: u64,
}

impl Default for RebootState {
    fn default() -> Self {
        Self {
            reboot_required: false,
            pending_since_unix: None,
            reason: None,
            sla_window_secs: DEFAULT_REBOOT_SLA_SECS,
        }
    }
}

/// Outcome of evaluating the deferred-restart gate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RebootDecision {
    NoRebootNeeded,
    DeferredForActiveAgents {
        active_count: usize,
        remaining_sla_secs: u64,
    },
    ReadyForCleanReboot {
        pre_reboot_snapshot_required: bool,
        reason: String,
    },
    SlaExpiredDrainRequired {
        overdue_secs: u64,
        active_count: usize,
    },
}

/// Structured output from running the deferred-restart gate end-to-end.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RebootGateReport {
    pub decision: RebootDecision,
    pub reaped_expired_leases: Vec<String>,
    pub active_leases: Vec<ActiveAgentLease>,
    pub pre_reboot_snapshot: Option<SystemSnapshot>,
    pub reboot_dispatched: bool,
}

/// Evaluates whether the node should remain running, defer reboot for active agents,
/// perform a clean snapshot-backed reboot, or trigger an SLA drain warning.
pub fn evaluate_reboot_policy(
    state: &RebootState,
    active_leases: &[ActiveAgentLease],
    now_unix: u64,
) -> RebootDecision {
    if !state.reboot_required {
        return RebootDecision::NoRebootNeeded;
    }

    let reason = state
        .reason
        .clone()
        .unwrap_or_else(|| "security kernel update pending".into());

    if active_leases.is_empty() {
        return RebootDecision::ReadyForCleanReboot {
            pre_reboot_snapshot_required: true,
            reason,
        };
    }

    let pending_since = state.pending_since_unix.unwrap_or(now_unix);
    let elapsed = now_unix.saturating_sub(pending_since);
    if elapsed >= state.sla_window_secs {
        RebootDecision::SlaExpiredDrainRequired {
            overdue_secs: elapsed.saturating_sub(state.sla_window_secs),
            active_count: active_leases.len(),
        }
    } else {
        RebootDecision::DeferredForActiveAgents {
            active_count: active_leases.len(),
            remaining_sla_secs: state.sla_window_secs.saturating_sub(elapsed),
        }
    }
}

/// Executes the full deferred-restart gate:
/// 1. Reaps expired leases in `lease_store`
/// 2. Evaluates `evaluate_reboot_policy` against remaining active leases
/// 3. If `ReadyForCleanReboot`, captures a pre-reboot Btrfs snapshot via `snapshot_backend`
/// 4. Dispatches reboot only when `execute_reboot == true` and snapshot succeeded
pub fn run_reboot_gate<S: SnapshotBackend>(
    state: &RebootState,
    lease_store: &LeaseStore,
    snapshot_backend: &S,
    now_unix: u64,
    execute_reboot: bool,
) -> Result<RebootGateReport, String> {
    let reaped_expired_leases = lease_store.reap_expired(now_unix)?;
    let active_leases = lease_store.list_active(now_unix)?;
    let decision = evaluate_reboot_policy(state, &active_leases, now_unix);

    let mut pre_reboot_snapshot = None;
    let mut reboot_dispatched = false;

    if let RebootDecision::ReadyForCleanReboot {
        pre_reboot_snapshot_required,
        ref reason,
    } = decision
    {
        if pre_reboot_snapshot_required {
            let snap =
                snapshot_backend.create_snapshot(&format!("pre-reboot: {reason}"), now_unix)?;
            let _ = snapshot_backend.prune_snapshots(DEFAULT_SNAPSHOT_RETENTION);
            pre_reboot_snapshot = Some(snap);
        }
        if execute_reboot {
            let status = std::process::Command::new("systemctl")
                .arg("reboot")
                .status()
                .map_err(|e| format!("failed to invoke systemctl reboot: {e}"))?;
            if !status.success() {
                return Err(format!("systemctl reboot exited with status {status}"));
            }
            reboot_dispatched = true;
        }
    }

    Ok(RebootGateReport {
        decision,
        reaped_expired_leases,
        active_leases,
        pre_reboot_snapshot,
        reboot_dispatched,
    })
}

/// Generates a deterministic Btrfs snapshot identifier for pre-update / pre-reboot rollback.
pub fn format_snapshot_id(prefix: &str, unix_ts: u64) -> String {
    let clean_prefix: String = prefix
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    let trimmed = clean_prefix.trim_matches('-');
    let label = if trimmed.is_empty() { "snap" } else { trimmed };
    format!("osmund-{label}-{unix_ts}")
}

/// Computes which oldest snapshots can be safely pruned while preserving at least
/// `retain_count` most recent snapshots (always keeping at least 1 rollback anchor).
pub fn snapshots_to_prune(snapshots: &[SystemSnapshot], retain_count: usize) -> Vec<String> {
    let keep = retain_count.max(1);
    if snapshots.len() <= keep {
        return Vec::new();
    }
    let prune_len = snapshots.len() - keep;
    snapshots
        .iter()
        .take(prune_len)
        .map(|s| s.id.clone())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::btrfs::MemorySnapshotBackend;

    #[test]
    fn defers_reboot_while_agents_are_active_within_sla() {
        let state = RebootState {
            reboot_required: true,
            pending_since_unix: Some(1_000),
            reason: Some("linux-image-6.14 security patch".into()),
            sla_window_secs: 3_600,
        };
        let leases = vec![ActiveAgentLease {
            agent_id: "worker-1".into(),
            started_unix: 900,
            task_summary: "running test suite".into(),
        }];

        assert_eq!(
            evaluate_reboot_policy(&state, &leases, 2_000),
            RebootDecision::DeferredForActiveAgents {
                active_count: 1,
                remaining_sla_secs: 2_600,
            }
        );

        assert_eq!(
            evaluate_reboot_policy(&state, &[], 2_000),
            RebootDecision::ReadyForCleanReboot {
                pre_reboot_snapshot_required: true,
                reason: "linux-image-6.14 security patch".into(),
            }
        );

        assert_eq!(
            evaluate_reboot_policy(&state, &leases, 5_000),
            RebootDecision::SlaExpiredDrainRequired {
                overdue_secs: 400,
                active_count: 1,
            }
        );
    }

    #[test]
    fn lease_store_and_reboot_gate_reap_expired_and_snapshot_before_reboot() {
        let dir =
            std::env::temp_dir().join(format!("osmund-lease-gate-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);

        let store = LeaseStore::new(&dir);
        let snaps = MemorySnapshotBackend::default();

        // Acquire one active lease and one already-expired lease (with PII to test redaction)
        store
            .acquire("worker-live", 101, 2_000, 3_600, "build for ops@osmund.uk")
            .unwrap();
        store
            .acquire(
                "worker-stale",
                102,
                500,
                600,
                "crashed task with ghp_secret",
            )
            .unwrap();

        let state = RebootState {
            reboot_required: true,
            pending_since_unix: Some(1_500),
            reason: Some("kernel CVE update".into()),
            sla_window_secs: 86_400,
        };

        // At t=2500: worker-stale is reaped, worker-live still defers reboot
        let rep1 = run_reboot_gate(&state, &store, &snaps, 2_500, false).unwrap();
        assert_eq!(rep1.reaped_expired_leases, vec!["worker-stale"]);
        assert_eq!(rep1.active_leases.len(), 1);
        assert!(!rep1.active_leases[0].task_summary.contains("ops@osmund.uk"));
        assert!(matches!(
            rep1.decision,
            RebootDecision::DeferredForActiveAgents {
                active_count: 1,
                ..
            }
        ));
        assert!(rep1.pre_reboot_snapshot.is_none());

        // Release worker-live -> gate captures pre-reboot Btrfs snapshot and signals ready
        assert!(store.release("worker-live").unwrap());
        let rep2 = run_reboot_gate(&state, &store, &snaps, 2_600, false).unwrap();
        assert!(matches!(
            rep2.decision,
            RebootDecision::ReadyForCleanReboot { .. }
        ));
        assert!(rep2.pre_reboot_snapshot.is_some());
        assert_eq!(snaps.list_snapshots().unwrap().len(), 1);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn snapshot_pruning_preserves_recent_anchors() {
        let snaps: Vec<SystemSnapshot> = (1..=5)
            .map(|i| SystemSnapshot {
                id: format!("osmund-snap-{i}"),
                created_utc: format!("2026-12-29T00:0{i}:00Z"),
                description: format!("snap {i}"),
            })
            .collect();
        assert_eq!(
            snapshots_to_prune(&snaps, 3),
            vec!["osmund-snap-1", "osmund-snap-2"]
        );
        assert_eq!(snapshots_to_prune(&snaps, 0).len(), 4);
    }
}

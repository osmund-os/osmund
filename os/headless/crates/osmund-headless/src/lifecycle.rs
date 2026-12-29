//! Deferred-restart self-healing scheduler and Btrfs rollback snapshot planner.
//!
//! Enforces Pillar 4 of `os/headless/DESIGN.md`:
//! - 4-hourly unattended security updates apply cleanly without interrupting active agents
//! - Kernel/libc reboots are deferred until active agent leases drain (or the SLA window expires)
//! - Pre-reboot Btrfs snapshots guarantee instant GRUB/boot auto-rollback on regression

use osmund_core::SystemSnapshot;

/// Default maximum time (24 hours) a pending security reboot may be deferred for active agents.
pub const DEFAULT_REBOOT_SLA_SECS: u64 = 24 * 60 * 60;

/// Default number of Btrfs rollback snapshots retained on a headless node.
pub const DEFAULT_SNAPSHOT_RETENTION: usize = 14;

/// Active lease held by a running T3 / autonomous agent task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveAgentLease {
    pub agent_id: String,
    pub started_unix: u64,
    pub task_summary: String,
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

        // Once leases finish, cleanly reboot with pre-reboot snapshot
        assert_eq!(
            evaluate_reboot_policy(&state, &[], 2_000),
            RebootDecision::ReadyForCleanReboot {
                pre_reboot_snapshot_required: true,
                reason: "linux-image-6.14 security patch".into(),
            }
        );

        // If SLA expires while agents still hold leases, trigger drain warning
        assert_eq!(
            evaluate_reboot_policy(&state, &leases, 5_000),
            RebootDecision::SlaExpiredDrainRequired {
                overdue_secs: 400,
                active_count: 1,
            }
        );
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

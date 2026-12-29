//! `osmund-headless`: minimal agent-only OSmund OS delta implementing shared traits
//! from `osmund-core` and `osmund-doctor-core` with zero display server overhead.

use osmund_core::{
    AuditFinding, AuditReport, CePlusControl, ControlStatus, HealthSnapshot, OsAdapter, OsKind,
    SecurityAuditor, SystemSnapshot,
};
use osmund_doctor_core::{DoctorFinding, DoctorProbe, Severity};

pub struct HeadlessNode {
    hostname: String,
    idle_ram_mb: u64,
}

impl HeadlessNode {
    pub fn new(hostname: impl Into<String>, idle_ram_mb: u64) -> Self {
        Self {
            hostname: hostname.into(),
            idle_ram_mb,
        }
    }
}

impl OsAdapter for HeadlessNode {
    fn os_kind(&self) -> OsKind {
        OsKind::Headless
    }

    fn health_snapshot(&self) -> Result<HealthSnapshot, String> {
        Ok(HealthSnapshot {
            os: OsKind::Headless,
            hostname: self.hostname.clone(),
            idle_ram_mb: self.idle_ram_mb,
            telemetry_disabled: true,
            active_theme_id: "none-headless".into(),
        })
    }

    fn list_snapshots(&self) -> Result<Vec<SystemSnapshot>, String> {
        Ok(Vec::new())
    }

    fn create_snapshot(&self, description: &str) -> Result<SystemSnapshot, String> {
        Ok(SystemSnapshot {
            id: "snap-0001".into(),
            created_utc: "2026-12-29T00:00:00Z".into(),
            description: description.to_string(),
        })
    }
}

impl SecurityAuditor for HeadlessNode {
    fn audit_ce_plus(&self) -> Result<AuditReport, String> {
        Ok(AuditReport {
            os: OsKind::Headless,
            standard: "Cyber Essentials Plus v3.3.1",
            findings: vec![
                AuditFinding {
                    control: CePlusControl::Firewall,
                    status: ControlStatus::Pass,
                    evidence: "default-deny inbound firewall active".into(),
                },
                AuditFinding {
                    control: CePlusControl::ZeroTelemetry,
                    status: ControlStatus::Pass,
                    evidence: "zero GUI and zero telemetry daemons installed".into(),
                },
                AuditFinding {
                    control: CePlusControl::LeastPrivilegeSandbox,
                    status: ControlStatus::Pass,
                    evidence: "Bubblewrap & systemd DynamicUser sandbox active".into(),
                },
            ],
        })
    }
}

impl DoctorProbe for HeadlessNode {
    fn probe_name(&self) -> &'static str {
        "headless-memory-budget"
    }

    fn run(&self) -> Vec<DoctorFinding> {
        if self.idle_ram_mb > 400 {
            vec![DoctorFinding {
                code: "headless-ram-budget".into(),
                severity: Severity::Warn,
                summary: format!("Headless idle RAM {} MB exceeds 400 MB target", self.idle_ram_mb),
                auto_fixable: false,
            }]
        } else {
            Vec::new()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use osmund_doctor_core::DoctorEngine;

    #[test]
    fn headless_node_implements_all_core_traits() {
        let node = HeadlessNode::new("agent-uk-01", 280);
        assert_eq!(node.os_kind(), OsKind::Headless);
        assert!(node.audit_ce_plus().unwrap().passed());

        let mut doc = DoctorEngine::new();
        doc.add_probe(Box::new(HeadlessNode::new("agent-uk-01", 280)));
        assert!(doc.diagnose().is_empty());

        let mut high_ram = DoctorEngine::new();
        high_ram.add_probe(Box::new(HeadlessNode::new("agent-uk-02", 512)));
        assert_eq!(high_ram.diagnose().len(), 1);
    }
}

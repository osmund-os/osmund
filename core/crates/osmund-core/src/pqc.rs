#![forbid(unsafe_code)]
//! Unified console-level Post-Quantum Cryptography (PQC) posture and policy verification
//! shared across OSmund Linux, Windows, Mobile, and Headless.
//!
//! Covers NIST FIPS 203 (`ML-KEM` hybrid key exchange for TLS 1.3 and SSH consoles) and
//! NIST FIPS 204 / 205 (`ML-DSA` / `SLH-DSA` signed OS updates, packages, and manifests).
//! Pure Rust, zero `unsafe`, zero `dyn` on hot paths, zero external dependencies.

use crate::push_json_string;
use std::fmt;
use std::str::FromStr;

/// Canonical control ID in `core/security/ce-plus/controls-v3.3.1.json` for post-quantum readiness.
pub const CE_PQC_CONTROL_ID: &str = "ce-pqc";
pub const CE_PQC_CONTROL_TITLE: &str = "Post-Quantum Cryptography (ML-KEM & ML-DSA)";

/// Post-quantum key encapsulation mechanism (NIST FIPS 203) for TLS 1.3, SSH, and VPN handshakes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PqcKemAlgorithm {
    /// Hybrid X25519 + ML-KEM-768 (IANA TLS `X25519MLKEM768`, OpenSSH `mlkem768x25519-sha256`).
    MlKem768X25519,
    /// Hybrid X25519 + ML-KEM-1024 / SecP384r1MLKEM1024 high-assurance profile.
    MlKem1024Hybrid,
    /// Pure ML-KEM-768 (FIPS 203 Level 3).
    MlKem768,
    /// Pure ML-KEM-1024 (FIPS 203 Level 5).
    MlKem1024,
}

impl PqcKemAlgorithm {
    #[inline(always)]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::MlKem768X25519 => "ml-kem-768-x25519",
            Self::MlKem1024Hybrid => "ml-kem-1024-hybrid",
            Self::MlKem768 => "ml-kem-768",
            Self::MlKem1024 => "ml-kem-1024",
        }
    }

    #[inline(always)]
    pub const fn fips_standard(self) -> &'static str {
        "FIPS-203"
    }

    #[inline(always)]
    pub const fn tls_group_name(self) -> &'static str {
        match self {
            Self::MlKem768X25519 => "X25519MLKEM768",
            Self::MlKem1024Hybrid => "SecP384r1MLKEM1024",
            Self::MlKem768 => "MLKEM768",
            Self::MlKem1024 => "MLKEM1024",
        }
    }

    #[inline(always)]
    pub const fn ssh_kex_name(self) -> &'static str {
        match self {
            Self::MlKem768X25519 => "mlkem768x25519-sha256",
            Self::MlKem1024Hybrid => "mlkem1024nistp384-sha384",
            Self::MlKem768 => "mlkem768x25519-sha256",
            Self::MlKem1024 => "mlkem1024nistp384-sha384",
        }
    }

    /// Parses a TLS 1.3 named group token (e.g. `X25519MLKEM768`, `SecP384r1MLKEM1024`).
    pub fn from_tls_group(token: &str) -> Option<Self> {
        match token.trim().to_ascii_lowercase().as_str() {
            "x25519mlkem768" | "x25519_mlkem768" => Some(Self::MlKem768X25519),
            "secp384r1mlkem1024" | "x25519mlkem1024" => Some(Self::MlKem1024Hybrid),
            "mlkem768" | "ml-kem-768" => Some(Self::MlKem768),
            "mlkem1024" | "ml-kem-1024" => Some(Self::MlKem1024),
            _ => None,
        }
    }

    /// Parses an OpenSSH KEX algorithm token (e.g. `mlkem768x25519-sha256`).
    pub fn from_ssh_kex(token: &str) -> Option<Self> {
        match token.trim().to_ascii_lowercase().as_str() {
            "mlkem768x25519-sha256" => Some(Self::MlKem768X25519),
            "mlkem1024nistp384-sha384" | "mlkem1024x25519-sha512" => Some(Self::MlKem1024Hybrid),
            _ => None,
        }
    }
}

impl fmt::Display for PqcKemAlgorithm {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for PqcKemAlgorithm {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::from_tls_group(s)
            .or_else(|| Self::from_ssh_kex(s))
            .or_else(|| match s.trim().to_ascii_lowercase().as_str() {
                "ml-kem-768-x25519" => Some(Self::MlKem768X25519),
                "ml-kem-1024-hybrid" => Some(Self::MlKem1024Hybrid),
                _ => None,
            })
            .ok_or_else(|| format!("unsupported PQC KEM algorithm: {s}"))
    }
}

/// Post-quantum digital signature algorithm (NIST FIPS 204 / 205) for signed updates & packages.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PqcSigAlgorithm {
    /// ML-DSA-65 (NIST FIPS 204 Level 3 — default for OSmund updates & packages).
    MlDsa65,
    /// ML-DSA-87 (NIST FIPS 204 Level 5 — root & firmware signing).
    MlDsa87,
    /// SLH-DSA-SHA2-128s (NIST FIPS 205 stateless hash-based fallback).
    SlhDsaSha2_128s,
}

impl PqcSigAlgorithm {
    #[inline(always)]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::MlDsa65 => "ML-DSA-65",
            Self::MlDsa87 => "ML-DSA-87",
            Self::SlhDsaSha2_128s => "SLH-DSA-SHA2-128s",
        }
    }

    #[inline(always)]
    pub const fn fips_standard(self) -> &'static str {
        match self {
            Self::MlDsa65 | Self::MlDsa87 => "FIPS-204",
            Self::SlhDsaSha2_128s => "FIPS-205",
        }
    }
}

impl fmt::Display for PqcSigAlgorithm {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for PqcSigAlgorithm {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "ml-dsa-65" | "mldsa65" => Ok(Self::MlDsa65),
            "ml-dsa-87" | "mldsa87" => Ok(Self::MlDsa87),
            "slh-dsa-sha2-128s" | "slhdsa-sha2-128s" => Ok(Self::SlhDsaSha2_128s),
            other => Err(format!("unsupported PQC signature algorithm: {other}")),
        }
    }
}

/// Verifiable console-level post-quantum cryptography posture shared across all OSes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PqcConsolePosture {
    pub tls_ml_kem_active: bool,
    pub ssh_ml_kem_active: bool,
    pub update_ml_dsa_verified: bool,
    pub console_kex_enforced: bool,
    pub kem_algorithm: PqcKemAlgorithm,
    pub sig_algorithm: PqcSigAlgorithm,
}

impl PqcConsolePosture {
    /// Returns `true` only when every console-level PQC control (TLS ML-KEM, SSH ML-KEM,
    /// ML-DSA signed updates, and strict console KEX enforcement) is active simultaneously.
    #[inline(always)]
    pub const fn is_pqc_ready(self) -> bool {
        self.tls_ml_kem_active
            && self.ssh_ml_kem_active
            && self.update_ml_dsa_verified
            && self.console_kex_enforced
    }

    /// Serializes a deterministic JSON snapshot for `osmund audit --pqc --json`.
    pub fn to_json(self) -> String {
        let mut out = String::with_capacity(220);
        out.push_str("{\"control_id\":");
        push_json_string(&mut out, CE_PQC_CONTROL_ID);
        out.push_str(&format!(
            ",\"pqc_ready\":{},\"tls_ml_kem_active\":{},\"ssh_ml_kem_active\":{},\"update_ml_dsa_verified\":{},\"console_kex_enforced\":{},\"kem_algorithm\":",
            self.is_pqc_ready(),
            self.tls_ml_kem_active,
            self.ssh_ml_kem_active,
            self.update_ml_dsa_verified,
            self.console_kex_enforced
        ));
        push_json_string(&mut out, self.kem_algorithm.as_str());
        out.push_str(",\"tls_group\":");
        push_json_string(&mut out, self.kem_algorithm.tls_group_name());
        out.push_str(",\"ssh_kex\":");
        push_json_string(&mut out, self.kem_algorithm.ssh_kex_name());
        out.push_str(",\"sig_algorithm\":");
        push_json_string(&mut out, self.sig_algorithm.as_str());
        out.push('}');
        out
    }
}

/// Native per-OS auditor for console-level Post-Quantum Cryptography posture.
pub trait PostQuantumAuditor {
    fn audit_pqc(&self) -> Result<PqcConsolePosture, String>;
}

/// Zero-`dyn` helper that runs a `PostQuantumAuditor` statically.
#[inline]
pub fn audit_pqc_posture<A: PostQuantumAuditor>(auditor: &A) -> Result<PqcConsolePosture, String> {
    auditor.audit_pqc()
}

/// Parses an OpenSSH `ssh_config` or `sshd_config` snippet and returns the preferred PQC KEM
/// if `KexAlgorithms` explicitly prefers an `ML-KEM` hybrid KEX (ignoring `#` comments).
pub fn parse_ssh_config_ml_kem(config_text: &str) -> Option<PqcKemAlgorithm> {
    for raw_line in config_text.lines() {
        let line = raw_line.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let mut parts = line.split_whitespace();
        let Some(key) = parts.next() else {
            continue;
        };
        if !key.eq_ignore_ascii_case("KexAlgorithms") {
            continue;
        }
        let rest = parts.collect::<Vec<_>>().join(" ");
        let val = rest.trim_start_matches(['=', '+', '-', '^']).trim();
        // Check that the highest-priority (first) KEX in the list is ML-KEM hybrid.
        if let Some(first) = val.split(',').next() {
            if let Some(kem) = PqcKemAlgorithm::from_ssh_kex(first) {
                return Some(kem);
            }
        }
    }
    None
}

/// Parses a colon-separated TLS 1.3 group list (e.g. OpenSSL `Groups = X25519MLKEM768:X25519`)
/// and returns the preferred PQC KEM if the highest-priority group is `ML-KEM`.
pub fn parse_tls_groups_ml_kem(groups: &str) -> Option<PqcKemAlgorithm> {
    let first = groups
        .split([':', ',', ' '])
        .map(str::trim)
        .find(|s| !s.is_empty())?;
    PqcKemAlgorithm::from_tls_group(first)
}

/// Validates a signed OSmund update/package manifest header, ensuring it declares a FIPS 204/205
/// post-quantum signature algorithm, a 64-hex SHA-256 payload digest, and a non-empty signature.
pub fn validate_pqc_update_manifest(manifest: &str) -> Result<PqcSigAlgorithm, String> {
    let mut alg: Option<PqcSigAlgorithm> = None;
    let mut sha256_ok = false;
    let mut sig_ok = false;

    for raw_line in manifest.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((k, v)) = line.split_once(':') else {
            continue;
        };
        let key = k.trim().to_ascii_lowercase();
        let val = v.trim();
        match key.as_str() {
            "signature-algorithm" | "pqc-algorithm" | "algorithm" => {
                alg = Some(PqcSigAlgorithm::from_str(val)?);
            }
            "payload-sha256" | "sha256" => {
                sha256_ok = val.len() == 64 && val.bytes().all(|b| b.is_ascii_hexdigit());
            }
            "signature" | "pqc-signature" => {
                sig_ok = val.len() >= 64
                    && val
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'=' | b'-' | b'_'));
            }
            _ => {}
        }
    }

    let alg = alg.ok_or_else(|| "missing PQC signature algorithm in manifest".to_string())?;
    if !sha256_ok {
        return Err("missing or invalid 64-hex SHA-256 payload digest in manifest".into());
    }
    if !sig_ok {
        return Err("missing or invalid PQC signature blob in manifest".into());
    }
    Ok(alg)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ssh_and_tls_ml_kem_parsers_enforce_pqc_priority() {
        let good_ssh = "# OSmund console SSH policy\nKexAlgorithms mlkem768x25519-sha256,sntrup761x25519-sha512\n";
        assert_eq!(
            parse_ssh_config_ml_kem(good_ssh),
            Some(PqcKemAlgorithm::MlKem768X25519)
        );

        let classical_first = "KexAlgorithms curve25519-sha256,mlkem768x25519-sha256\n";
        assert_eq!(parse_ssh_config_ml_kem(classical_first), None);

        let commented = "# KexAlgorithms mlkem768x25519-sha256\n";
        assert_eq!(parse_ssh_config_ml_kem(commented), None);

        assert_eq!(
            parse_tls_groups_ml_kem("X25519MLKEM768:X25519:prime256v1"),
            Some(PqcKemAlgorithm::MlKem768X25519)
        );
        assert_eq!(
            parse_tls_groups_ml_kem("SecP384r1MLKEM1024:secp384r1"),
            Some(PqcKemAlgorithm::MlKem1024Hybrid)
        );
        assert_eq!(parse_tls_groups_ml_kem("X25519:X25519MLKEM768"), None);
    }

    #[test]
    fn update_manifest_validator_enforces_mldsa_and_rejects_classical_or_unsigned() {
        let valid = format!(
            "Algorithm: ML-DSA-65\nSHA256: {}\nSignature: {}\n",
            "a".repeat(64),
            "B".repeat(128)
        );
        assert_eq!(
            validate_pqc_update_manifest(&valid).unwrap(),
            PqcSigAlgorithm::MlDsa65
        );

        let classical = format!(
            "Algorithm: Ed25519\nSHA256: {}\nSignature: {}\n",
            "a".repeat(64),
            "B".repeat(128)
        );
        assert!(validate_pqc_update_manifest(&classical).is_err());

        let short_sig = format!("Algorithm: ML-DSA-87\nSHA256: {}\nSignature: abc\n", "a".repeat(64));
        assert!(validate_pqc_update_manifest(&short_sig).is_err());
    }

    #[test]
    fn pqc_console_posture_and_zero_dyn_auditor_round_trip() {
        struct MockPqcAuditor(bool);
        impl PostQuantumAuditor for MockPqcAuditor {
            fn audit_pqc(&self) -> Result<PqcConsolePosture, String> {
                Ok(PqcConsolePosture {
                    tls_ml_kem_active: true,
                    ssh_ml_kem_active: self.0,
                    update_ml_dsa_verified: true,
                    console_kex_enforced: true,
                    kem_algorithm: PqcKemAlgorithm::MlKem768X25519,
                    sig_algorithm: PqcSigAlgorithm::MlDsa65,
                })
            }
        }

        let ready = audit_pqc_posture(&MockPqcAuditor(true)).unwrap();
        assert!(ready.is_pqc_ready());
        let json = ready.to_json();
        assert!(json.contains("\"control_id\":\"ce-pqc\""));
        assert!(json.contains("\"pqc_ready\":true"));
        assert!(json.contains("\"tls_group\":\"X25519MLKEM768\""));
        assert!(json.contains("\"ssh_kex\":\"mlkem768x25519-sha256\""));
        assert!(json.contains("\"sig_algorithm\":\"ML-DSA-65\""));

        let degraded = audit_pqc_posture(&MockPqcAuditor(false)).unwrap();
        assert!(!degraded.is_pqc_ready());
    }
}

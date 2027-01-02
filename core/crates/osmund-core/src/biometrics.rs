#![forbid(unsafe_code)]
//! Shared cross-OS biometric provider contract for OSmund:
//!   - Mobile: `osmund-fingerprint` (under-display optical sensor / HBM illumination)
//!   - Linux: `fprintd` (capacitive, USB, and laptop sensors)
//!   - Windows: Windows Hello (`UserConsentVerifier`)
//!
//! Pure Rust, zero `unsafe`, zero `dyn` trait objects, zero C shims, zero external
//! dependencies, with deterministic JSON serialisation and fail-closed defaults.

use crate::biometric::BiometricVerifyResult;
use crate::json::{push_json_string, Json};
use std::fmt;
use std::str::FromStr;

/// Biometric authentication modality supported across OSmund platforms.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BiometricKind {
    Fingerprint,
    Face,
    Passkey,
}

impl BiometricKind {
    pub const ALL: [Self; 3] = [Self::Fingerprint, Self::Face, Self::Passkey];

    #[inline(always)]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Fingerprint => "fingerprint",
            Self::Face => "face",
            Self::Passkey => "passkey",
        }
    }

    pub fn to_json(self) -> String {
        let mut out = String::with_capacity(16);
        push_json_string(&mut out, self.as_str());
        out
    }
}

impl fmt::Display for BiometricKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for BiometricKind {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "fingerprint" | "fprintd" | "udfps" => Ok(Self::Fingerprint),
            "face" | "face-id" | "windows-hello-face" => Ok(Self::Face),
            "passkey" | "fido2" | "webauthn" => Ok(Self::Passkey),
            other => Err(format!("unknown biometric kind: {other}")),
        }
    }
}

/// Hardware and enrolment capability snapshot for a biometric provider.
///
/// Defaults fail closed: no hardware present, zero enrolments, HBM off, not ready.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct BiometricCapability {
    pub kind: BiometricKind,
    pub hardware_present: bool,
    pub enrolled_count: u32,
    pub hbm_illuminated: bool,
    pub ready: bool,
}

impl Default for BiometricCapability {
    #[inline]
    fn default() -> Self {
        Self::unavailable(BiometricKind::Fingerprint)
    }
}

impl BiometricCapability {
    /// Returns a fail-closed capability indicating the biometric provider is unavailable.
    #[inline(always)]
    pub const fn unavailable(kind: BiometricKind) -> Self {
        Self {
            kind,
            hardware_present: false,
            enrolled_count: 0,
            hbm_illuminated: false,
            ready: false,
        }
    }

    /// Returns `true` only when hardware is present, at least one credential is enrolled,
    /// and the provider reports itself ready for verification.
    #[inline(always)]
    pub const fn is_usable(&self) -> bool {
        self.hardware_present && self.enrolled_count > 0 && self.ready
    }

    /// Serialises this capability snapshot into deterministic JSON.
    pub fn to_json(&self) -> String {
        let mut out = String::with_capacity(144);
        out.push_str("{\"kind\":");
        push_json_string(&mut out, self.kind.as_str());
        out.push_str(&format!(
            ",\"hardware_present\":{},\"enrolled_count\":{},\"hbm_illuminated\":{},\"ready\":{}}}",
            self.hardware_present, self.enrolled_count, self.hbm_illuminated, self.ready
        ));
        out
    }

    /// Parses a capability snapshot from JSON, failing closed on missing or invalid fields.
    pub fn from_json(raw: &str) -> Result<Self, String> {
        let json = Json::parse(raw)?;
        let kind_str = json
            .get("kind")
            .and_then(Json::as_str)
            .ok_or_else(|| "missing or invalid 'kind' field".to_string())?;
        let kind = BiometricKind::from_str(kind_str)?;
        let hardware_present = json
            .get("hardware_present")
            .and_then(Json::as_bool)
            .ok_or_else(|| "missing or invalid 'hardware_present' field".to_string())?;
        let enrolled_count = json
            .get("enrolled_count")
            .and_then(Json::as_u32)
            .ok_or_else(|| "missing or invalid 'enrolled_count' field".to_string())?;
        let hbm_illuminated = json
            .get("hbm_illuminated")
            .and_then(Json::as_bool)
            .ok_or_else(|| "missing or invalid 'hbm_illuminated' field".to_string())?;
        let ready = json
            .get("ready")
            .and_then(Json::as_bool)
            .ok_or_else(|| "missing or invalid 'ready' field".to_string())?;

        Ok(Self {
            kind,
            hardware_present,
            enrolled_count,
            hbm_illuminated,
            ready,
        })
    }
}

/// Outcome of a biometric verification attempt.
///
/// Defaults fail closed to [`BiometricVerifyOutcome::Unavailable`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub enum BiometricVerifyOutcome {
    Matched {
        id: String,
    },
    NoMatch,
    Cancelled,
    #[default]
    Unavailable,
    LockedOut,
}

impl BiometricVerifyOutcome {
    #[inline(always)]
    pub const fn is_matched(&self) -> bool {
        matches!(self, Self::Matched { .. })
    }

    #[inline(always)]
    pub const fn status_str(&self) -> &'static str {
        match self {
            Self::Matched { .. } => "matched",
            Self::NoMatch => "no-match",
            Self::Cancelled => "cancelled",
            Self::Unavailable => "unavailable",
            Self::LockedOut => "locked-out",
        }
    }

    /// Maps this outcome onto [`BiometricVerifyResult`] for use with [`crate::BiometricGate`].
    #[inline(always)]
    pub const fn to_verify_result(&self) -> BiometricVerifyResult {
        match self {
            Self::Matched { .. } => BiometricVerifyResult::Matched,
            Self::NoMatch => BiometricVerifyResult::NoMatch,
            Self::Cancelled => BiometricVerifyResult::Cancelled,
            Self::Unavailable => BiometricVerifyResult::SensorUnavailable,
            Self::LockedOut => BiometricVerifyResult::LockedOut,
        }
    }

    /// Serialises this verification outcome into deterministic JSON.
    pub fn to_json(&self) -> String {
        let mut out = String::with_capacity(64);
        out.push_str("{\"outcome\":");
        push_json_string(&mut out, self.status_str());
        if let Self::Matched { id } = self {
            out.push_str(",\"id\":");
            push_json_string(&mut out, id);
        }
        out.push('}');
        out
    }

    /// Parses a verification outcome from JSON, failing closed on invalid input.
    pub fn from_json(raw: &str) -> Result<Self, String> {
        let json = Json::parse(raw)?;
        let outcome = json
            .get("outcome")
            .and_then(Json::as_str)
            .ok_or_else(|| "missing or invalid 'outcome' field".to_string())?;
        match outcome {
            "matched" => {
                let id = json
                    .get("id")
                    .and_then(Json::as_str)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| "matched outcome requires non-empty 'id' field".to_string())?;
                Ok(Self::Matched { id: id.to_string() })
            }
            "no-match" => Ok(Self::NoMatch),
            "cancelled" => Ok(Self::Cancelled),
            "unavailable" => Ok(Self::Unavailable),
            "locked-out" => Ok(Self::LockedOut),
            other => Err(format!("unknown biometric verify outcome: {other}")),
        }
    }
}

/// Cross-OS biometric provider contract implemented natively per platform:
///   - Mobile (`osmund-fingerprint`)
///   - Linux (`fprintd`)
///   - Windows (Windows Hello)
///
/// Designed strictly for static dispatch (zero `dyn` trait objects).
pub trait BiometricProvider {
    fn capability(&self) -> Result<BiometricCapability, String>;
    fn enrolled_ids(&self) -> Result<Vec<String>, String>;
    fn verify(&self, user: &str) -> Result<BiometricVerifyOutcome, String>;
}

/// Static-dispatch (zero `dyn`) fail-closed verification helper.
///
/// Rejects blank usernames and refuses to invoke `provider.verify` unless the
/// provider reports a usable capability (`hardware_present && enrolled_count > 0 && ready`).
#[inline]
pub fn verify_biometric_user<P: BiometricProvider>(
    provider: &P,
    user: &str,
) -> Result<BiometricVerifyOutcome, String> {
    let trimmed = user.trim();
    if trimmed.is_empty() {
        return Ok(BiometricVerifyOutcome::Unavailable);
    }
    let cap = provider.capability()?;
    if !cap.is_usable() {
        return Ok(BiometricVerifyOutcome::Unavailable);
    }
    provider.verify(trimmed)
}

/// Static-dispatch (zero `dyn`) helper that serialises a provider's capability snapshot to JSON.
#[inline]
pub fn biometric_capability_json<P: BiometricProvider>(provider: &P) -> Result<String, String> {
    Ok(provider.capability()?.to_json())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    struct MockProvider {
        cap: BiometricCapability,
        ids: Vec<String>,
        outcome: BiometricVerifyOutcome,
        verify_calls: Cell<u32>,
    }

    impl BiometricProvider for MockProvider {
        fn capability(&self) -> Result<BiometricCapability, String> {
            Ok(self.cap)
        }

        fn enrolled_ids(&self) -> Result<Vec<String>, String> {
            Ok(self.ids.clone())
        }

        fn verify(&self, _user: &str) -> Result<BiometricVerifyOutcome, String> {
            self.verify_calls.set(self.verify_calls.get() + 1);
            Ok(self.outcome.clone())
        }
    }

    #[test]
    fn fail_closed_defaults_are_unavailable() {
        let cap = BiometricCapability::default();
        assert_eq!(cap.kind, BiometricKind::Fingerprint);
        assert!(!cap.hardware_present);
        assert_eq!(cap.enrolled_count, 0);
        assert!(!cap.hbm_illuminated);
        assert!(!cap.ready);
        assert!(!cap.is_usable());

        let face_unavail = BiometricCapability::unavailable(BiometricKind::Face);
        assert_eq!(face_unavail.kind, BiometricKind::Face);
        assert!(!face_unavail.is_usable());

        let outcome = BiometricVerifyOutcome::default();
        assert_eq!(outcome, BiometricVerifyOutcome::Unavailable);
        assert!(!outcome.is_matched());
        assert_eq!(
            outcome.to_verify_result(),
            BiometricVerifyResult::SensorUnavailable
        );
    }

    #[test]
    fn capability_is_usable_requires_hardware_enrolment_and_ready() {
        let mut cap = BiometricCapability {
            kind: BiometricKind::Fingerprint,
            hardware_present: true,
            enrolled_count: 2,
            hbm_illuminated: true,
            ready: true,
        };
        assert!(cap.is_usable());

        cap.ready = false;
        assert!(!cap.is_usable());

        cap.ready = true;
        cap.enrolled_count = 0;
        assert!(!cap.is_usable());

        cap.enrolled_count = 1;
        cap.hardware_present = false;
        assert!(!cap.is_usable());
    }

    #[test]
    fn capability_and_outcome_json_roundtrip() {
        let cap = BiometricCapability {
            kind: BiometricKind::Fingerprint,
            hardware_present: true,
            enrolled_count: 3,
            hbm_illuminated: true,
            ready: true,
        };
        let encoded = cap.to_json();
        assert_eq!(
            encoded,
            "{\"kind\":\"fingerprint\",\"hardware_present\":true,\"enrolled_count\":3,\"hbm_illuminated\":true,\"ready\":true}"
        );
        assert_eq!(BiometricCapability::from_json(&encoded).unwrap(), cap);

        for outcome in [
            BiometricVerifyOutcome::Matched {
                id: "finger-1".to_string(),
            },
            BiometricVerifyOutcome::NoMatch,
            BiometricVerifyOutcome::Cancelled,
            BiometricVerifyOutcome::Unavailable,
            BiometricVerifyOutcome::LockedOut,
        ] {
            let json = outcome.to_json();
            assert_eq!(BiometricVerifyOutcome::from_json(&json).unwrap(), outcome);
        }

        // Matched without an id must fail closed.
        assert!(BiometricVerifyOutcome::from_json("{\"outcome\":\"matched\"}").is_err());
        assert!(
            BiometricVerifyOutcome::from_json("{\"outcome\":\"matched\",\"id\":\"\"}").is_err()
        );
        assert!(BiometricVerifyOutcome::from_json("{\"outcome\":\"bogus\"}").is_err());
    }

    #[test]
    fn biometric_kind_parses_and_formats() {
        assert_eq!(
            BiometricKind::from_str("fingerprint").unwrap(),
            BiometricKind::Fingerprint
        );
        assert_eq!(
            BiometricKind::from_str("face").unwrap(),
            BiometricKind::Face
        );
        assert_eq!(
            BiometricKind::from_str("passkey").unwrap(),
            BiometricKind::Passkey
        );
        assert_eq!(BiometricKind::Passkey.to_string(), "passkey");
        assert_eq!(BiometricKind::Passkey.to_json(), "\"passkey\"");
        assert!(BiometricKind::from_str("iris").is_err());
    }

    #[test]
    fn mock_provider_enforces_fail_closed_gate_via_static_dispatch() {
        let unready = MockProvider {
            cap: BiometricCapability::unavailable(BiometricKind::Fingerprint),
            ids: vec![],
            outcome: BiometricVerifyOutcome::Matched {
                id: "finger-0".into(),
            },
            verify_calls: Cell::new(0),
        };
        // Unready provider must never be invoked.
        assert_eq!(
            verify_biometric_user(&unready, "jordan").unwrap(),
            BiometricVerifyOutcome::Unavailable
        );
        assert_eq!(unready.verify_calls.get(), 0);

        let ready = MockProvider {
            cap: BiometricCapability {
                kind: BiometricKind::Fingerprint,
                hardware_present: true,
                enrolled_count: 1,
                hbm_illuminated: true,
                ready: true,
            },
            ids: vec!["finger-0".into()],
            outcome: BiometricVerifyOutcome::Matched {
                id: "finger-0".into(),
            },
            verify_calls: Cell::new(0),
        };

        // Blank username fails closed without calling hardware.
        assert_eq!(
            verify_biometric_user(&ready, "   ").unwrap(),
            BiometricVerifyOutcome::Unavailable
        );
        assert_eq!(ready.verify_calls.get(), 0);

        // Valid user with usable capability succeeds.
        let res = verify_biometric_user(&ready, "jordan").unwrap();
        assert_eq!(
            res,
            BiometricVerifyOutcome::Matched {
                id: "finger-0".into()
            }
        );
        assert!(res.is_matched());
        assert_eq!(ready.verify_calls.get(), 1);
        assert_eq!(ready.enrolled_ids().unwrap(), vec!["finger-0".to_string()]);

        let cap_json = biometric_capability_json(&ready).unwrap();
        assert!(cap_json.contains("\"hbm_illuminated\":true"));
        assert!(cap_json.contains("\"ready\":true"));
    }
}

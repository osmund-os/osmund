#![forbid(unsafe_code)]
//! Shared cross-OS Biometric / Fingerprint authentication contract for OSmund:
//!   - Linux: `fprintd` (capacitive / USB / laptop sensors)
//!   - Windows: Windows Hello (`UserConsentVerifier`)
//!   - Mobile: Under-display optical fingerprint sensor (UDFPS) / `fprintd`
//!
//! Enforces the Android / GrapheneOS security model uniformly across every OS:
//!   1. First unlock after boot (BFU) always requires primary password/PIN.
//!   2. Lockdown mode immediately disables biometrics until primary unlock succeeds.
//!   3. Five consecutive failed biometric reads fall back to primary password/PIN.
//!
//! Pure Rust, zero `unsafe`, zero `dyn` on hot paths, zero external dependencies.

use crate::push_json_string;
use std::fmt;
use std::str::FromStr;

/// Default maximum consecutive failed biometric reads before requiring primary auth.
pub const DEFAULT_MAX_BIOMETRIC_FAILS: u8 = 5;

/// Hardware biometric modality supported across OSmund OSes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BiometricKind {
    /// Capacitive / swipe / power-button fingerprint reader (Linux `fprintd`, laptops).
    Fingerprint,
    /// Under-display optical fingerprint sensor (Mobile UDFPS, e.g. Pixel 6 Pro).
    UnderDisplayOptical,
    /// Windows Hello biometric / platform authenticator.
    WindowsHello,
    /// Hardware face unlock (where supported by platform).
    Face,
}

impl BiometricKind {
    #[inline(always)]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Fingerprint => "fingerprint",
            Self::UnderDisplayOptical => "under-display-optical",
            Self::WindowsHello => "windows-hello",
            Self::Face => "face",
        }
    }

    #[inline(always)]
    pub const fn is_optical(self) -> bool {
        matches!(self, Self::UnderDisplayOptical)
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
            "fingerprint" | "fprintd" => Ok(Self::Fingerprint),
            "under-display-optical" | "udfps" | "optical" => Ok(Self::UnderDisplayOptical),
            "windows-hello" | "winhello" | "hello" => Ok(Self::WindowsHello),
            "face" => Ok(Self::Face),
            other => Err(format!("invalid biometric kind: {other}")),
        }
    }
}

/// Result returned by a native OS biometric verification call.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BiometricVerifyResult {
    Matched,
    NoMatch,
    SensorUnavailable,
    Cancelled,
    TimedOut,
    LockedOut,
}

/// High-level lock-screen biometric indicator state shared with `FingerprintIndicator.qml`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BiometricState {
    /// No sensor present or no biometric enrolled for this user.
    Unavailable,
    /// Biometrics disabled until primary password/PIN succeeds (BFU, lockdown, or >= 5 fails).
    RequiresPrimaryAuth,
    /// Sensor is armed and waiting for a touch / scan.
    Ready,
    /// Active verification in progress.
    Scanning,
    /// Verification succeeded.
    Matched,
    /// Last attempt did not match (retries still available).
    NoMatch,
    /// Sensor hardware or policy lockout active; primary password/PIN required.
    LockedOut,
}

impl BiometricState {
    #[inline(always)]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Unavailable => "unavailable",
            Self::RequiresPrimaryAuth => "requires-primary",
            Self::Ready => "ready",
            Self::Scanning => "scanning",
            Self::Matched => "matched",
            Self::NoMatch => "no-match",
            Self::LockedOut => "locked-out",
        }
    }
}

/// Configurable biometric security policy (compact `Copy`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BiometricPolicy {
    pub sensor_kind: BiometricKind,
    pub max_failed_attempts: u8,
    pub require_primary_after_boot: bool,
}

impl BiometricPolicy {
    #[inline(always)]
    pub const fn standard(sensor_kind: BiometricKind) -> Self {
        Self {
            sensor_kind,
            max_failed_attempts: DEFAULT_MAX_BIOMETRIC_FAILS,
            require_primary_after_boot: true,
        }
    }
}

/// Deterministic, zero-allocation biometric state machine shared across Linux, Windows, and Mobile.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BiometricGate {
    pub policy: BiometricPolicy,
    pub enrolled: bool,
    pub primary_unlocked_since_boot: bool,
    pub lockdown_active: bool,
    pub failed_attempts: u8,
    pub state: BiometricState,
}

impl BiometricGate {
    #[inline]
    pub const fn new(policy: BiometricPolicy, enrolled: bool) -> Self {
        let state = if !enrolled {
            BiometricState::Unavailable
        } else if policy.require_primary_after_boot {
            BiometricState::RequiresPrimaryAuth
        } else {
            BiometricState::Ready
        };
        Self {
            policy,
            enrolled,
            primary_unlocked_since_boot: false,
            lockdown_active: false,
            failed_attempts: 0,
            state,
        }
    }

    /// Returns `true` only when biometrics are enrolled and allowed by BFU, lockdown, and fail limits.
    #[inline(always)]
    pub const fn can_use_biometrics(&self) -> bool {
        self.enrolled
            && (!self.policy.require_primary_after_boot || self.primary_unlocked_since_boot)
            && !self.lockdown_active
            && self.failed_attempts < self.policy.max_failed_attempts
    }

    /// Enters lockdown mode: immediately disables biometrics until primary password/PIN unlock.
    #[inline]
    pub fn enter_lockdown(&mut self) {
        self.lockdown_active = true;
        if self.enrolled {
            self.state = BiometricState::RequiresPrimaryAuth;
        }
    }

    /// Records a successful primary password/PIN unlock: clears BFU, lockdown, and biometric fail counts.
    #[inline]
    pub fn record_primary_unlock(&mut self) {
        self.primary_unlocked_since_boot = true;
        self.lockdown_active = false;
        self.failed_attempts = 0;
        self.state = if self.enrolled {
            BiometricState::Ready
        } else {
            BiometricState::Unavailable
        };
    }

    /// Marks the sensor as actively scanning if biometrics are currently permitted.
    #[inline]
    pub fn begin_scan(&mut self) -> BiometricState {
        if !self.can_use_biometrics() {
            self.state = if !self.enrolled {
                BiometricState::Unavailable
            } else if self.failed_attempts >= self.policy.max_failed_attempts {
                BiometricState::LockedOut
            } else {
                BiometricState::RequiresPrimaryAuth
            };
            return self.state;
        }
        self.state = BiometricState::Scanning;
        self.state
    }

    /// Applies the outcome of a single biometric verification attempt.
    #[inline]
    pub fn record_verify(&mut self, result: BiometricVerifyResult) -> BiometricState {
        if !self.can_use_biometrics() {
            self.state = if !self.enrolled {
                BiometricState::Unavailable
            } else {
                BiometricState::RequiresPrimaryAuth
            };
            return self.state;
        }
        match result {
            BiometricVerifyResult::Matched => {
                self.failed_attempts = 0;
                self.state = BiometricState::Matched;
            }
            BiometricVerifyResult::NoMatch => {
                self.failed_attempts = self.failed_attempts.saturating_add(1);
                if self.failed_attempts >= self.policy.max_failed_attempts {
                    self.state = BiometricState::LockedOut;
                } else {
                    self.state = BiometricState::NoMatch;
                }
            }
            BiometricVerifyResult::LockedOut => {
                self.failed_attempts = self.policy.max_failed_attempts;
                self.state = BiometricState::LockedOut;
            }
            BiometricVerifyResult::SensorUnavailable => {
                self.state = BiometricState::Unavailable;
            }
            BiometricVerifyResult::Cancelled | BiometricVerifyResult::TimedOut => {
                self.state = BiometricState::Ready;
            }
        }
        self.state
    }

    /// Human-readable status hint for `LockSurface.qml` and `PhoneLock.qml`.
    #[inline]
    pub const fn status_hint(&self) -> &'static str {
        if !self.enrolled {
            return "";
        }
        if self.lockdown_active {
            return "Lockdown active — enter your password or PIN";
        }
        if self.policy.require_primary_after_boot && !self.primary_unlocked_since_boot {
            return "Primary password or PIN required after restart";
        }
        match self.state {
            BiometricState::Unavailable => "",
            BiometricState::RequiresPrimaryAuth => "Primary password or PIN required",
            BiometricState::Ready => "Touch the fingerprint sensor",
            BiometricState::Scanning => "Scanning fingerprint…",
            BiometricState::Matched => "Fingerprint recognised",
            BiometricState::NoMatch => "Finger not recognised",
            BiometricState::LockedOut => "Too many attempts — enter your password or PIN",
        }
    }

    /// Serializes a deterministic JSON status snapshot for lock-screen IPC / diagnostics.
    pub fn to_json(&self) -> String {
        let mut out = String::with_capacity(192);
        out.push_str("{\"sensor_kind\":");
        push_json_string(&mut out, self.policy.sensor_kind.as_str());
        out.push_str(&format!(
            ",\"optical\":{},\"enrolled\":{},\"allowed\":{},\"lockdown\":{},\"failed_attempts\":{},\"max_failed_attempts\":{},\"state\":",
            self.policy.sensor_kind.is_optical(),
            self.enrolled,
            self.can_use_biometrics(),
            self.lockdown_active,
            self.failed_attempts,
            self.policy.max_failed_attempts
        ));
        push_json_string(&mut out, self.state.as_str());
        out.push('}');
        out
    }
}

/// Native per-OS biometric authenticator (`fprintd` on Linux/Mobile, Windows Hello on Windows).
pub trait BiometricAuthenticator {
    fn sensor_kind(&self) -> BiometricKind;
    fn is_enrolled(&self, user: &str) -> Result<bool, String>;
    fn verify(&self, user: &str) -> Result<BiometricVerifyResult, String>;
}

/// Zero-`dyn` helper that runs `BiometricAuthenticator::verify` strictly through `BiometricGate`.
/// Refuses to invoke the hardware sensor when BFU, lockdown, or fail-limit rules forbid biometrics.
#[inline]
pub fn verify_with_gate<B: BiometricAuthenticator>(
    auth: &B,
    gate: &mut BiometricGate,
    user: &str,
) -> Result<BiometricState, String> {
    if !gate.can_use_biometrics() {
        return Ok(gate.begin_scan());
    }
    gate.begin_scan();
    let res = auth.verify(user)?;
    Ok(gate.record_verify(res))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    struct MockSensor {
        kind: BiometricKind,
        next: Cell<BiometricVerifyResult>,
        calls: Cell<u32>,
    }

    impl BiometricAuthenticator for MockSensor {
        fn sensor_kind(&self) -> BiometricKind {
            self.kind
        }
        fn is_enrolled(&self, _user: &str) -> Result<bool, String> {
            Ok(true)
        }
        fn verify(&self, _user: &str) -> Result<BiometricVerifyResult, String> {
            self.calls.set(self.calls.get() + 1);
            Ok(self.next.get())
        }
    }

    #[test]
    fn biometric_gate_enforces_bfu_five_fail_lockout_and_lockdown() {
        let sensor = MockSensor {
            kind: BiometricKind::UnderDisplayOptical,
            next: Cell::new(BiometricVerifyResult::Matched),
            calls: Cell::new(0),
        };
        let policy = BiometricPolicy::standard(sensor.sensor_kind());
        let mut gate = BiometricGate::new(policy, true);

        // 1. Before first unlock (BFU): sensor must NOT even be invoked.
        assert!(!gate.can_use_biometrics());
        assert_eq!(
            verify_with_gate(&sensor, &mut gate, "jordan").unwrap(),
            BiometricState::RequiresPrimaryAuth
        );
        assert_eq!(sensor.calls.get(), 0);

        // 2. Primary unlock arms biometrics.
        gate.record_primary_unlock();
        assert!(gate.can_use_biometrics());
        assert_eq!(
            verify_with_gate(&sensor, &mut gate, "jordan").unwrap(),
            BiometricState::Matched
        );
        assert_eq!(sensor.calls.get(), 1);

        // 3. Five failed biometric reads trigger LockedOut and stop sensor calls.
        sensor.next.set(BiometricVerifyResult::NoMatch);
        for expected_fails in 1..=4 {
            assert_eq!(
                verify_with_gate(&sensor, &mut gate, "jordan").unwrap(),
                BiometricState::NoMatch
            );
            assert_eq!(gate.failed_attempts, expected_fails);
        }
        assert_eq!(
            verify_with_gate(&sensor, &mut gate, "jordan").unwrap(),
            BiometricState::LockedOut
        );
        assert!(!gate.can_use_biometrics());
        let calls_at_lockout = sensor.calls.get();
        sensor.next.set(BiometricVerifyResult::Matched);
        assert_eq!(
            verify_with_gate(&sensor, &mut gate, "jordan").unwrap(),
            BiometricState::LockedOut
        );
        assert_eq!(sensor.calls.get(), calls_at_lockout);

        // 4. Primary unlock resets lockout; lockdown disables biometrics immediately.
        gate.record_primary_unlock();
        assert!(gate.can_use_biometrics());
        gate.enter_lockdown();
        assert!(!gate.can_use_biometrics());
        assert_eq!(gate.state, BiometricState::RequiresPrimaryAuth);

        let json = gate.to_json();
        assert!(json.contains("\"sensor_kind\":\"under-display-optical\""));
        assert!(json.contains("\"optical\":true"));
        assert!(json.contains("\"lockdown\":true"));
    }

    #[test]
    fn biometric_kind_parses_cross_os_aliases() {
        assert_eq!(BiometricKind::from_str("fprintd").unwrap(), BiometricKind::Fingerprint);
        assert_eq!(BiometricKind::from_str("udfps").unwrap(), BiometricKind::UnderDisplayOptical);
        assert_eq!(BiometricKind::from_str("windows-hello").unwrap(), BiometricKind::WindowsHello);
        assert!(BiometricKind::from_str("unknown").is_err());
    }
}

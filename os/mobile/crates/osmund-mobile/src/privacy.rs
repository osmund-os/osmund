#![forbid(unsafe_code)]
//! Mobile enforcement of `osmund-core` GrapheneOS-grade per-app privacy kill-switches,
//! auto-disable idle Wi-Fi/Bluetooth timeouts, and OS-level location privacy.
//!
//! Persists state in `/var/lib/osmund` (or `$OSMUND_PRIVACY_STATE_DIR` for isolated tests)
//! using the exact `privacy-switches.json` and `app-privacy/<app_id>.json` files read by
//! `osmund-camera`, `osmund-assistant`, `osmund-speech`, `/usr/lib/osmund/privacy-switches`,
//! and `PhoneSettings.qml`.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use osmund_core::{
    enforce_app_policy, enforce_system_privacy_policy, is_safe_path_segment, push_json_string,
    AppPermission, AppPermissionEnforcer, AppPermissionPolicy, IdleRadioPolicy,
    LocationPrivacyMode, OsKind, OsPaths, ProfileKind, SystemPrivacyEnforcer, SystemPrivacyPolicy,
};

pub const DEFAULT_PRIVACY_STATE_DIR: &str = "/var/lib/osmund";
pub const SYSTEM_PRIVACY_FILE: &str = "privacy-switches.json";
pub const APP_PRIVACY_DIR: &str = "app-privacy";

/// Decision produced by evaluating idle Wi-Fi and Bluetooth disconnect timers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IdleRadioDecision {
    pub disable_wifi: bool,
    pub disable_bluetooth: bool,
}

/// Concrete Mobile enforcer implementing `osmund_core::AppPermissionEnforcer` and
/// `osmund_core::SystemPrivacyEnforcer` with zero duplication.
#[derive(Debug, Clone)]
pub struct MobilePrivacyEnforcer {
    state_dir: PathBuf,
}

impl MobilePrivacyEnforcer {
    pub fn new(state_dir: impl Into<PathBuf>) -> Self {
        Self {
            state_dir: state_dir.into(),
        }
    }

    pub fn from_env() -> Self {
        let dir = env::var("OSMUND_PRIVACY_STATE_DIR")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                OsPaths::resolve(OsKind::Linux, "/root", None, None, None).system_state_dir()
            });
        Self::new(dir)
    }

    pub fn state_dir(&self) -> &Path {
        &self.state_dir
    }

    fn system_file(&self) -> PathBuf {
        self.state_dir.join(SYSTEM_PRIVACY_FILE)
    }

    fn app_dir(&self) -> PathBuf {
        self.state_dir.join(APP_PRIVACY_DIR)
    }

    fn app_file(&self, app_id: &str) -> Result<PathBuf, String> {
        if !is_safe_path_segment(app_id) {
            return Err(format!("invalid app_id: {app_id}"));
        }
        Ok(self.app_dir().join(format!("{app_id}.json")))
    }

    /// Toggles a single per-app permission kill-switch (`allowed = false` blocks the capability)
    /// and persists it via `osmund_core::enforce_app_policy`.
    pub fn set_app_permission(
        &self,
        app_id: &str,
        perm: AppPermission,
        allowed: bool,
    ) -> Result<AppPermissionPolicy, String> {
        let mut policy = self.active_policy(app_id)?;
        policy.set(perm, allowed);
        enforce_app_policy(self, &policy)?;
        Ok(policy)
    }

    /// Updates OS-level location privacy (`block` / `coarse` / `precise`) via `SystemPrivacyEnforcer`.
    pub fn set_location_mode(
        &self,
        mode: LocationPrivacyMode,
    ) -> Result<SystemPrivacyPolicy, String> {
        let mut sys = self.active_system_policy()?;
        sys.location_mode = mode;
        enforce_system_privacy_policy(self, &sys)?;
        Ok(sys)
    }

    /// Updates idle auto-disable timeout (in minutes, `0` = off) for Wi-Fi or Bluetooth.
    pub fn set_idle_radio_minutes(
        &self,
        radio: &str,
        minutes: u32,
    ) -> Result<SystemPrivacyPolicy, String> {
        if minutes > 1440 {
            return Err(format!(
                "idle timeout {minutes} minutes exceeds maximum 1440 minutes"
            ));
        }
        let mut sys = self.active_system_policy()?;
        let secs = minutes.saturating_mul(60);
        match radio.trim().to_ascii_lowercase().as_str() {
            "wifi" | "wi-fi" => sys.idle_radio.wifi_idle_timeout_secs = secs,
            "bluetooth" | "bt" => sys.idle_radio.bluetooth_idle_timeout_secs = secs,
            other => return Err(format!("unknown radio '{other}' (expected wifi|bluetooth)")),
        }
        enforce_system_privacy_policy(self, &sys)?;
        Ok(sys)
    }

    /// Updates a global hardware kill-switch (`camera`, `microphone`, `sensors`).
    pub fn set_hardware_switch(
        &self,
        sensor: &str,
        allowed: bool,
    ) -> Result<SystemPrivacyPolicy, String> {
        let mut sys = self.active_system_policy()?;
        match sensor.trim().to_ascii_lowercase().as_str() {
            "camera" | "cam" => sys.camera_allowed = allowed,
            "microphone" | "mic" => sys.microphone_allowed = allowed,
            "sensors" => sys.sensors_allowed = allowed,
            "location" | "gps" => {
                sys.location_mode = if allowed {
                    LocationPrivacyMode::Precise
                } else {
                    LocationPrivacyMode::Block
                };
            }
            other => {
                return Err(format!(
                    "unknown sensor '{other}' (expected camera|microphone|sensors|location)"
                ))
            }
        }
        enforce_system_privacy_policy(self, &sys)?;
        Ok(sys)
    }

    /// Computes the effective per-app policy combining profile ceiling, global kill-switches,
    /// and the app's persisted permission policy.
    pub fn effective_app_policy(
        &self,
        profile: ProfileKind,
        app_id: &str,
    ) -> Result<AppPermissionPolicy, String> {
        let sys = self.active_system_policy()?;
        let app = self.active_policy(app_id)?;
        Ok(sys.effective_app_policy(profile, &app))
    }

    /// Evaluates whether disconnected Wi-Fi or Bluetooth radios should be powered off now.
    pub fn evaluate_idle_radios(
        &self,
        wifi_disconnected_secs: u32,
        bluetooth_disconnected_secs: u32,
    ) -> Result<IdleRadioDecision, String> {
        let sys = self.active_system_policy()?;
        Ok(IdleRadioDecision {
            disable_wifi: sys.idle_radio.should_disable_wifi(wifi_disconnected_secs),
            disable_bluetooth: sys
                .idle_radio
                .should_disable_bluetooth(bluetooth_disconnected_secs),
        })
    }

    /// Lists all persisted per-app permission policies sorted by `app_id`.
    pub fn list_app_policies(&self) -> Result<Vec<AppPermissionPolicy>, String> {
        let dir = self.app_dir();
        if !dir.is_dir() {
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        let entries =
            fs::read_dir(&dir).map_err(|e| format!("failed to read {}: {e}", dir.display()))?;
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|s| s.to_str()) != Some("json") {
                continue;
            }
            let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            if !is_safe_path_segment(stem) {
                continue;
            }
            out.push(self.active_policy(stem)?);
        }
        out.sort_by(|a, b| a.app_id.cmp(&b.app_id));
        Ok(out)
    }

    /// Renders a combined JSON status payload containing system privacy controls and all per-app policies.
    pub fn render_status_json(&self) -> Result<String, String> {
        let sys = self.active_system_policy()?;
        let apps = self.list_app_policies()?;
        let mut out = String::with_capacity(384);
        out.push_str("{\"ok\":true,\"system\":");
        out.push_str(&sys.to_json());
        out.push_str(",\"apps\":[");
        for (idx, app) in apps.iter().enumerate() {
            if idx > 0 {
                out.push(',');
            }
            out.push_str(&app.to_json());
        }
        out.push_str("]}");
        Ok(out)
    }
}

impl AppPermissionEnforcer for MobilePrivacyEnforcer {
    fn apply_app_policy(&self, policy: &AppPermissionPolicy) -> Result<(), String> {
        let path = self.app_file(&policy.app_id)?;
        let dir = self.app_dir();
        fs::create_dir_all(&dir).map_err(|e| format!("failed to create {}: {e}", dir.display()))?;
        let mut body = policy.to_json();
        body.push('\n');
        write_atomic(&path, body.as_bytes())
    }

    fn active_policy(&self, app_id: &str) -> Result<AppPermissionPolicy, String> {
        let path = self.app_file(app_id)?;
        let mut policy = AppPermissionPolicy::deny_all(app_id)?;
        if !path.is_file() {
            return Ok(policy);
        }
        let text = fs::read_to_string(&path)
            .map_err(|e| format!("failed to read {}: {e}", path.display()))?;
        if let Some(v) = extract_json_bool(&text, "network") {
            policy.network = v;
        }
        if let Some(v) = extract_json_bool(&text, "camera") {
            policy.camera = v;
        }
        if let Some(v) = extract_json_bool(&text, "microphone") {
            policy.microphone = v;
        }
        if let Some(v) = extract_json_bool(&text, "sensors") {
            policy.sensors = v;
        }
        if let Some(v) = extract_json_bool(&text, "location") {
            policy.location = v;
        }
        if let Some(v) = extract_json_bool(&text, "clipboard") {
            policy.clipboard = v;
        }
        Ok(policy)
    }
}

impl SystemPrivacyEnforcer for MobilePrivacyEnforcer {
    fn apply_system_policy(&self, policy: &SystemPrivacyPolicy) -> Result<(), String> {
        fs::create_dir_all(&self.state_dir)
            .map_err(|e| format!("failed to create {}: {e}", self.state_dir.display()))?;
        // Keep top-level `camera`, `microphone`, and `location` booleans so `osmund-camera`,
        // `osmund-assistant`, `osmund-speech`, and `PhoneShade.qml` stay 100% compatible.
        let mut out = String::with_capacity(280);
        out.push_str("{\n");
        out.push_str(&format!("  \"camera\": {},\n", policy.camera_allowed));
        out.push_str(&format!(
            "  \"microphone\": {},\n",
            policy.microphone_allowed
        ));
        out.push_str(&format!("  \"sensors\": {},\n", policy.sensors_allowed));
        out.push_str(&format!(
            "  \"location\": {},\n",
            policy.location_mode.allows_any_location()
        ));
        out.push_str("  \"location_mode\": ");
        push_json_string(&mut out, policy.location_mode.as_str());
        out.push_str(",\n");
        out.push_str(&format!(
            "  \"wifi_idle_minutes\": {},\n",
            policy.idle_radio.wifi_idle_minutes()
        ));
        out.push_str(&format!(
            "  \"bluetooth_idle_minutes\": {},\n",
            policy.idle_radio.bluetooth_idle_minutes()
        ));
        out.push_str(&format!(
            "  \"mac_randomisation\": {}\n",
            policy.mac_randomisation
        ));
        out.push_str("}\n");
        write_atomic(&self.system_file(), out.as_bytes())
    }

    fn active_system_policy(&self) -> Result<SystemPrivacyPolicy, String> {
        let mut policy = SystemPrivacyPolicy::privacy_default();
        let path = self.system_file();
        if !path.is_file() {
            return Ok(policy);
        }
        let text = fs::read_to_string(&path)
            .map_err(|e| format!("failed to read {}: {e}", path.display()))?;
        if let Some(v) = extract_json_bool(&text, "camera") {
            policy.camera_allowed = v;
        }
        if let Some(v) = extract_json_bool(&text, "microphone") {
            policy.microphone_allowed = v;
        }
        if let Some(v) = extract_json_bool(&text, "sensors") {
            policy.sensors_allowed = v;
        }
        if let Some(mode_str) = extract_json_string(&text, "location_mode") {
            if let Ok(mode) = LocationPrivacyMode::from_str(&mode_str) {
                policy.location_mode = mode;
            }
        } else if let Some(loc_bool) = extract_json_bool(&text, "location") {
            policy.location_mode = if loc_bool {
                LocationPrivacyMode::Precise
            } else {
                LocationPrivacyMode::Block
            };
        }
        let wifi_mins = extract_json_u32(&text, "wifi_idle_minutes")
            .unwrap_or_else(|| policy.idle_radio.wifi_idle_minutes());
        let bt_mins = extract_json_u32(&text, "bluetooth_idle_minutes")
            .unwrap_or_else(|| policy.idle_radio.bluetooth_idle_minutes());
        policy.idle_radio = IdleRadioPolicy::from_minutes(wifi_mins, bt_mins);
        if let Some(v) = extract_json_bool(&text, "mac_randomisation") {
            policy.mac_randomisation = v;
        }
        Ok(policy)
    }
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let tmp = path.with_extension(format!("json.tmp.{}", std::process::id()));
    fs::write(&tmp, bytes).map_err(|e| format!("failed to write {}: {e}", tmp.display()))?;
    fs::rename(&tmp, path).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        format!("failed to commit {}: {e}", path.display())
    })
}

fn find_json_value<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    let needle = format!("\"{key}\"");
    let mut rest = text;
    while let Some(idx) = rest.find(&needle) {
        let after = &rest[idx + needle.len()..];
        let trimmed = after.trim_start();
        if let Some(val) = trimmed.strip_prefix(':') {
            return Some(val.trim_start());
        }
        rest = after;
    }
    None
}

fn extract_json_bool(text: &str, key: &str) -> Option<bool> {
    let val = find_json_value(text, key)?;
    if val.starts_with("true") {
        Some(true)
    } else if val.starts_with("false") {
        Some(false)
    } else {
        None
    }
}

fn extract_json_u32(text: &str, key: &str) -> Option<u32> {
    let val = find_json_value(text, key)?;
    let digits: String = val.chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() {
        None
    } else {
        digits.parse::<u32>().ok()
    }
}

fn extract_json_string(text: &str, key: &str) -> Option<String> {
    let val = find_json_value(text, key)?.strip_prefix('"')?;
    let end = val.find('"')?;
    Some(val[..end].to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use std::sync::atomic::{AtomicU64, Ordering};

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    fn private_temp_dir(label: &str) -> PathBuf {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = env::temp_dir().join(format!(
            "osmund-mobile-privacy-{label}-{}-{n}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
        dir
    }

    #[test]
    fn per_app_kill_switches_fail_closed_and_persist() {
        let dir = private_temp_dir("per-app");
        let enforcer = MobilePrivacyEnforcer::new(&dir);

        // Unconfigured app starts fail-closed for all capabilities.
        let initial = enforcer.active_policy("org.mozilla.firefox").unwrap();
        for perm in AppPermission::ALL {
            assert!(initial.is_kill_switched(perm));
        }

        // Grant Network only, keep Camera, Microphone, Sensors blocked.
        let updated = enforcer
            .set_app_permission("org.mozilla.firefox", AppPermission::Network, true)
            .unwrap();
        assert!(updated.allows(AppPermission::Network));
        assert!(updated.is_kill_switched(AppPermission::Camera));
        assert!(updated.is_kill_switched(AppPermission::Microphone));
        assert!(updated.is_kill_switched(AppPermission::Sensors));

        // Reload from disk and verify persistence.
        let reloaded = enforcer.active_policy("org.mozilla.firefox").unwrap();
        assert_eq!(reloaded, updated);

        // Path traversal is rejected fail-closed.
        assert!(enforcer
            .set_app_permission("../etc/passwd", AppPermission::Network, true)
            .is_err());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn idle_radio_location_privacy_and_effective_policy_work_end_to_end() {
        let dir = private_temp_dir("system");
        let enforcer = MobilePrivacyEnforcer::new(&dir);

        // Configure idle Wi-Fi = 15 min, Bluetooth = 5 min, Location = coarse.
        enforcer.set_idle_radio_minutes("wifi", 15).unwrap();
        enforcer.set_idle_radio_minutes("bluetooth", 5).unwrap();
        let sys = enforcer
            .set_location_mode(LocationPrivacyMode::Coarse)
            .unwrap();
        assert_eq!(sys.location_mode, LocationPrivacyMode::Coarse);
        assert_eq!(sys.idle_radio.wifi_idle_minutes(), 15);
        assert_eq!(sys.idle_radio.bluetooth_idle_minutes(), 5);

        let d1 = enforcer.evaluate_idle_radios(600, 300).unwrap();
        assert!(!d1.disable_wifi);
        assert!(d1.disable_bluetooth);

        let d2 = enforcer.evaluate_idle_radios(900, 299).unwrap();
        assert!(d2.disable_wifi);
        assert!(!d2.disable_bluetooth);

        // Backward-compatible keys in privacy-switches.json.
        let raw = fs::read_to_string(dir.join(SYSTEM_PRIVACY_FILE)).unwrap();
        assert!(raw.contains("\"location\": true"));
        assert!(raw.contains("\"location_mode\": \"coarse\""));
        assert!(raw.contains("\"wifi_idle_minutes\": 15"));
        assert!(raw.contains("\"bluetooth_idle_minutes\": 5"));

        // Global camera kill-switch overrides per-app camera grant.
        enforcer
            .set_app_permission("com.example.cam", AppPermission::Camera, true)
            .unwrap();
        enforcer.set_hardware_switch("camera", false).unwrap();
        let eff = enforcer
            .effective_app_policy(ProfileKind::Standard, "com.example.cam")
            .unwrap();
        assert!(eff.is_kill_switched(AppPermission::Camera));

        let status = enforcer.render_status_json().unwrap();
        assert!(status.contains("\"ok\":true"));
        assert!(
            status.contains("\"org.mozilla.firefox\"") || status.contains("\"com.example.cam\"")
        );

        let _ = fs::remove_dir_all(&dir);
    }
}

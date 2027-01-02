#![forbid(unsafe_code)]
//! GrapheneOS-grade per-app privacy kill-switches, system privacy posture, and
//! Family / Kids / Guest / Agent sandboxed profile enforcement for OSmund Linux.
//!
//! Implements `osmund_core::AppPermissionEnforcer` and `osmund_core::SystemPrivacyEnforcer`
//! on `LinuxAdapter`, translating shared policies into real kernel-enforced Bubblewrap
//! (`bwrap`) sandboxes, Polkit privilege boundaries, NetworkManager MAC randomisation,
//! and GeoClue location controls.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::str::FromStr;

use osmund_core::{
    is_safe_path_segment, AppPermission, AppPermissionEnforcer, AppPermissionPolicy,
    IdleRadioPolicy, LocationPrivacyMode, ProfileKind, SystemPrivacyEnforcer, SystemPrivacyPolicy,
};

use crate::LinuxAdapter;

/// Relative path under `LinuxPaths::state_dir` for per-app privacy JSON files.
pub const APPS_PRIVACY_SUBDIR: &str = "privacy/apps";
/// Relative path under `LinuxPaths::state_dir` for the system-wide privacy JSON file.
pub const SYSTEM_PRIVACY_FILE: &str = "privacy/system.json";
/// Relative path under `LinuxPaths::etc_dir` for NetworkManager MAC randomisation.
pub const NM_MAC_RAND_CONF: &str = "NetworkManager/conf.d/98-osmund-mac-randomisation.conf";
/// Relative path under `LinuxPaths::etc_dir` for GeoClue location privacy policy.
pub const GEOCLUE_PRIVACY_CONF: &str = "geoclue/conf.d/99-osmund-location.conf";
/// Relative path under `LinuxPaths::etc_dir` for Kids/Guest Polkit privilege boundaries.
pub const POLKIT_PROFILE_RULES: &str = "polkit-1/rules.d/90-osmund-profile-boundaries.rules";

impl LinuxAdapter {
    fn app_policy_path(&self, app_id: &str) -> Result<PathBuf, String> {
        if !is_safe_path_segment(app_id) {
            return Err(format!("invalid app_id: {app_id}"));
        }
        Ok(self
            .paths
            .state_dir
            .join(APPS_PRIVACY_SUBDIR)
            .join(format!("{app_id}.json")))
    }

    fn system_policy_path(&self) -> PathBuf {
        self.paths.state_dir.join(SYSTEM_PRIVACY_FILE)
    }

    /// Computes the effective per-app policy after clamping to `profile` and active
    /// system-wide hardware kill-switches.
    pub fn effective_app_policy(
        &self,
        app_id: &str,
        profile: ProfileKind,
    ) -> Result<AppPermissionPolicy, String> {
        let sys = self.active_system_policy()?;
        let app = self.active_policy(app_id)?;
        Ok(sys.effective_app_policy(profile, &app))
    }

    /// Lists all persisted per-app policy IDs sorted lexicographically.
    pub fn list_app_policy_ids(&self) -> Vec<String> {
        let dir = self.paths.state_dir.join(APPS_PRIVACY_SUBDIR);
        let Ok(entries) = fs::read_dir(&dir) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) == Some("json") {
                if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                    if is_safe_path_segment(stem) {
                        out.push(stem.to_string());
                    }
                }
            }
        }
        out.sort();
        out
    }

    /// Writes the Polkit privilege-boundary rules for `Kids`, `Guest`, and `AgentSandbox`
    /// profiles into `<etc_dir>/polkit-1/rules.d/90-osmund-profile-boundaries.rules`.
    pub fn write_profile_polkit_rules(&self) -> Result<PathBuf, String> {
        let dst = self.paths.etc_dir.join(POLKIT_PROFILE_RULES);
        atomic_write(&dst, render_polkit_profile_rules().as_bytes())?;
        Ok(dst)
    }
}

impl AppPermissionEnforcer for LinuxAdapter {
    fn apply_app_policy(&self, policy: &AppPermissionPolicy) -> Result<(), String> {
        let path = self.app_policy_path(&policy.app_id)?;
        atomic_write(&path, policy.to_json().as_bytes())
    }

    fn active_policy(&self, app_id: &str) -> Result<AppPermissionPolicy, String> {
        let path = self.app_policy_path(app_id)?;
        let Ok(raw) = fs::read_to_string(&path) else {
            // Fail-closed default: all 6 sensitive capabilities denied until explicitly granted.
            return AppPermissionPolicy::deny_all(app_id);
        };
        parse_app_policy_json(app_id, &raw)
    }
}

impl SystemPrivacyEnforcer for LinuxAdapter {
    fn apply_system_policy(&self, policy: &SystemPrivacyPolicy) -> Result<(), String> {
        let path = self.system_policy_path();
        atomic_write(&path, policy.to_json().as_bytes())?;

        // Best-effort sync of /etc drop-ins when etc_dir is writable (root or rooted test dir).
        let nm_path = self.paths.etc_dir.join(NM_MAC_RAND_CONF);
        let nm_body = render_nm_mac_randomisation_conf(policy.mac_randomisation);
        let _ = atomic_write(&nm_path, nm_body.as_bytes());

        let geo_path = self.paths.etc_dir.join(GEOCLUE_PRIVACY_CONF);
        let geo_body = render_geoclue_conf(policy.location_mode);
        let _ = atomic_write(&geo_path, geo_body.as_bytes());

        Ok(())
    }

    fn active_system_policy(&self) -> Result<SystemPrivacyPolicy, String> {
        let path = self.system_policy_path();
        let Ok(raw) = fs::read_to_string(&path) else {
            return Ok(SystemPrivacyPolicy::privacy_default());
        };
        parse_system_policy_json(&raw)
    }
}

/// Builds deterministic Bubblewrap (`bwrap`) arguments that enforce `effective`
/// per-app kill-switches and `profile` isolation boundaries at the Linux kernel level.
pub fn build_bwrap_args(
    effective: &AppPermissionPolicy,
    profile: ProfileKind,
    xdg_runtime_dir: Option<&str>,
    home_dir: Option<&str>,
    command: &[String],
) -> Result<Vec<String>, String> {
    if command.is_empty() {
        return Err("command must not be empty".to_string());
    }
    let mut args = vec![
        "--die-with-parent".to_string(),
        "--new-session".to_string(),
        "--unshare-pid".to_string(),
        "--ro-bind".to_string(),
        "/usr".to_string(),
        "/usr".to_string(),
        "--ro-bind".to_string(),
        "/etc".to_string(),
        "/etc".to_string(),
        "--symlink".to_string(),
        "usr/lib".to_string(),
        "/lib".to_string(),
        "--symlink".to_string(),
        "usr/lib64".to_string(),
        "/lib64".to_string(),
        "--symlink".to_string(),
        "usr/bin".to_string(),
        "/bin".to_string(),
        "--proc".to_string(),
        "/proc".to_string(),
        "--dev".to_string(),
        "/dev".to_string(),
        "--tmpfs".to_string(),
        "/tmp".to_string(),
    ];

    // Network kill-switch: isolate into an empty network namespace (no external NICs).
    if effective.is_kill_switched(AppPermission::Network) {
        args.push("--unshare-net".to_string());
    }

    // Camera: `--dev /dev` omits `/dev/video*` by default. Only bind `/dev/video0` when allowed.
    if effective.allows(AppPermission::Camera) && Path::new("/dev/video0").exists() {
        args.push("--dev-bind".to_string());
        args.push("/dev/video0".to_string());
        args.push("/dev/video0".to_string());
    }

    // Sensors kill-switch: mask Linux IIO sensor bus.
    if effective.is_kill_switched(AppPermission::Sensors) {
        args.push("--tmpfs".to_string());
        args.push("/sys/bus/iio".to_string());
    }

    // Location kill-switch: mark GeoClue disabled inside the sandbox environment.
    if effective.is_kill_switched(AppPermission::Location) {
        args.push("--setenv".to_string());
        args.push("OSMUND_LOCATION_BLOCKED".to_string());
        args.push("1".to_string());
    }

    // Clipboard kill-switch: mark clipboard restricted for portal/shell awareness.
    if effective.is_kill_switched(AppPermission::Clipboard) {
        args.push("--setenv".to_string());
        args.push("OSMUND_CLIPBOARD_BLOCKED".to_string());
        args.push("1".to_string());
    }

    // Home handling: Guest gets an ephemeral tmpfs wiped on exit; Kids/Agent/Standard bind home.
    if let Some(home) = home_dir.filter(|h| !h.is_empty()) {
        if profile.ephemeral_home() {
            args.push("--tmpfs".to_string());
            args.push(home.to_string());
        } else {
            args.push("--bind".to_string());
            args.push(home.to_string());
            args.push(home.to_string());
        }
    }

    // Runtime dir & microphone kill-switch: bind XDG_RUNTIME_DIR, masking audio sockets if denied.
    if let Some(rt) = xdg_runtime_dir.filter(|r| !r.is_empty()) {
        args.push("--bind".to_string());
        args.push(rt.to_string());
        args.push(rt.to_string());
        if effective.is_kill_switched(AppPermission::Microphone) {
            for rel in ["pipewire-0", "pulse"] {
                let target = Path::new(rt).join(rel);
                if target.is_dir() {
                    args.push("--tmpfs".to_string());
                    args.push(target.to_string_lossy().into_owned());
                } else if target.exists() {
                    args.push("--ro-bind".to_string());
                    args.push("/dev/null".to_string());
                    args.push(target.to_string_lossy().into_owned());
                }
            }
            args.push("--setenv".to_string());
            args.push("OSMUND_MIC_BLOCKED".to_string());
            args.push("1".to_string());
        }
    }

    args.push("--setenv".to_string());
    args.push("OSMUND_PROFILE".to_string());
    args.push(profile.as_str().to_string());
    args.push("--".to_string());
    args.extend(command.iter().cloned());
    Ok(args)
}

/// Launches `command` inside `bwrap` enforcing `effective` and `profile`.
pub fn exec_in_bwrap(
    effective: &AppPermissionPolicy,
    profile: ProfileKind,
    xdg_runtime_dir: Option<&str>,
    home_dir: Option<&str>,
    command: &[String],
) -> Result<i32, String> {
    let args = build_bwrap_args(effective, profile, xdg_runtime_dir, home_dir, command)?;
    let status = Command::new("bwrap")
        .args(&args)
        .status()
        .map_err(|e| format!("failed to launch bwrap (install bubblewrap): {e}"))?;
    Ok(status.code().unwrap_or(1))
}

/// Renders the Polkit JavaScript rule enforcing `ProfileKind::allows_admin_elevation() == false`
/// and `allows_security_config_changes() == false` for `osmund-kids` and `osmund-guest` groups.
pub fn render_polkit_profile_rules() -> String {
    r#"// Managed by osmund-linux (osmund_core::ProfileKind privilege boundaries).
// Kids and Guest profiles cannot elevate privileges, install packages, or alter firewall/network/PQC settings.
polkit.addRule(function(action, subject) {
    if (subject.isInGroup("osmund-kids") || subject.isInGroup("osmund-guest")) {
        if (action.id === "org.freedesktop.policykit.exec" ||
            action.id.indexOf("org.freedesktop.packagekit.") === 0 ||
            action.id.indexOf("org.freedesktop.NetworkManager.") === 0 ||
            action.id.indexOf("org.freedesktop.systemd1.") === 0 ||
            action.id.indexOf("uk.osmund.security.") === 0) {
            return polkit.Result.NO;
        }
    }
});
"#
    .to_string()
}

/// Renders the NetworkManager MAC randomisation drop-in.
pub fn render_nm_mac_randomisation_conf(enabled: bool) -> String {
    let mode = if enabled { "random" } else { "preserve" };
    format!(
        "# Managed by osmund-linux (SystemPrivacyPolicy::mac_randomisation)\n\
         [device]\n\
         wifi.scan-rand-mac-address={}\n\
         [connection]\n\
         wifi.cloned-mac-address={mode}\n\
         ethernet.cloned-mac-address={mode}\n",
        if enabled { "yes" } else { "no" }
    )
}

/// Renders the GeoClue location privacy drop-in.
pub fn render_geoclue_conf(mode: LocationPrivacyMode) -> String {
    let allow = mode.allows_any_location();
    let gps = mode.allows_fine_gps();
    format!(
        "# Managed by osmund-linux (SystemPrivacyPolicy::location_mode={})\n\
         [wifi]\n\
         enable={allow}\n\
         [3g]\n\
         enable={allow}\n\
         [cdma]\n\
         enable={allow}\n\
         [modem-gps]\n\
         enable={gps}\n\
         [network-nmea]\n\
         enable={gps}\n",
        mode.as_str()
    )
}

/// Parses a `ProfileKind` from CLI input.
pub fn parse_profile_kind(raw: &str) -> Result<ProfileKind, String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "standard" | "default" => Ok(ProfileKind::Standard),
        "kids" | "family" => Ok(ProfileKind::Kids),
        "guest" => Ok(ProfileKind::Guest),
        "agent" | "agent-sandbox" => Ok(ProfileKind::AgentSandbox),
        other => Err(format!(
            "invalid profile '{other}' (expected standard|kids|guest|agent-sandbox)"
        )),
    }
}

fn atomic_write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("failed to create {}: {e}", parent.display()))?;
    }
    let tmp = path.with_extension(format!("tmp.{}", std::process::id()));
    fs::write(&tmp, bytes).map_err(|e| format!("failed to write {}: {e}", tmp.display()))?;
    fs::rename(&tmp, path).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        format!("failed to rename {} -> {}: {e}", tmp.display(), path.display())
    })
}

fn extract_json_bool(raw: &str, key: &str) -> Option<bool> {
    let needle = format!("\"{key}\":");
    let rest = raw.split_once(&needle)?.1.trim_start();
    if rest.starts_with("true") {
        Some(true)
    } else if rest.starts_with("false") {
        Some(false)
    } else {
        None
    }
}

fn extract_json_u32(raw: &str, key: &str) -> Option<u32> {
    let needle = format!("\"{key}\":");
    let rest = raw.split_once(&needle)?.1.trim_start();
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse().ok()
}

fn extract_json_str<'a>(raw: &'a str, key: &str) -> Option<&'a str> {
    let needle = format!("\"{key}\":\"");
    let rest = raw.split_once(&needle)?.1;
    let end = rest.find('"')?;
    Some(&rest[..end])
}

fn parse_app_policy_json(app_id: &str, raw: &str) -> Result<AppPermissionPolicy, String> {
    let mut pol = AppPermissionPolicy::deny_all(app_id)?;
    if let Some(v) = extract_json_bool(raw, "network") {
        pol.network = v;
    }
    if let Some(v) = extract_json_bool(raw, "camera") {
        pol.camera = v;
    }
    if let Some(v) = extract_json_bool(raw, "microphone") {
        pol.microphone = v;
    }
    if let Some(v) = extract_json_bool(raw, "sensors") {
        pol.sensors = v;
    }
    if let Some(v) = extract_json_bool(raw, "location") {
        pol.location = v;
    }
    if let Some(v) = extract_json_bool(raw, "clipboard") {
        pol.clipboard = v;
    }
    Ok(pol)
}

fn parse_system_policy_json(raw: &str) -> Result<SystemPrivacyPolicy, String> {
    let mut pol = SystemPrivacyPolicy::privacy_default();
    if let Some(v) = extract_json_bool(raw, "camera_allowed") {
        pol.camera_allowed = v;
    }
    if let Some(v) = extract_json_bool(raw, "microphone_allowed") {
        pol.microphone_allowed = v;
    }
    if let Some(v) = extract_json_bool(raw, "sensors_allowed") {
        pol.sensors_allowed = v;
    }
    if let Some(s) = extract_json_str(raw, "location_mode") {
        pol.location_mode = LocationPrivacyMode::from_str(s)?;
    }
    let wifi = extract_json_u32(raw, "wifi_idle_timeout_secs")
        .unwrap_or(pol.idle_radio.wifi_idle_timeout_secs);
    let bt = extract_json_u32(raw, "bluetooth_idle_timeout_secs")
        .unwrap_or(pol.idle_radio.bluetooth_idle_timeout_secs);
    pol.idle_radio = IdleRadioPolicy {
        wifi_idle_timeout_secs: wifi,
        bluetooth_idle_timeout_secs: bt,
    };
    if let Some(v) = extract_json_bool(raw, "mac_randomisation") {
        pol.mac_randomisation = v;
    }
    Ok(pol)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::LinuxPaths;
    use osmund_core::{enforce_app_policy, enforce_system_privacy_policy};
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_adapter(tag: &str) -> (LinuxAdapter, PathBuf) {
        let uniq = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "osmund-privacy-{tag}-{}-{uniq}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        let adapter = LinuxAdapter::from_paths(LinuxPaths::rooted(&dir));
        (adapter, dir)
    }

    #[test]
    fn app_policy_fails_closed_and_roundtrips() {
        let (adapter, dir) = temp_adapter("app-rt");
        let default_pol = adapter.active_policy("brave-browser").unwrap();
        assert!(default_pol.is_kill_switched(AppPermission::Network));
        assert!(default_pol.is_kill_switched(AppPermission::Camera));
        assert!(default_pol.is_kill_switched(AppPermission::Microphone));
        assert!(default_pol.is_kill_switched(AppPermission::Sensors));

        let mut custom = default_pol;
        custom.set(AppPermission::Network, true);
        custom.set(AppPermission::Microphone, true);
        enforce_app_policy(&adapter, &custom).unwrap();

        let loaded = adapter.active_policy("brave-browser").unwrap();
        assert_eq!(loaded, custom);
        assert_eq!(adapter.list_app_policy_ids(), vec!["brave-browser"]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn system_policy_writes_nm_and_geoclue_and_clamps_profiles() {
        let (adapter, dir) = temp_adapter("sys-rt");
        let mut sys = SystemPrivacyPolicy::privacy_default();
        sys.camera_allowed = false;
        sys.location_mode = LocationPrivacyMode::Block;
        sys.idle_radio = IdleRadioPolicy::from_minutes(15, 5);
        enforce_system_privacy_policy(&adapter, &sys).unwrap();

        let loaded = adapter.active_system_policy().unwrap();
        assert_eq!(loaded, sys);

        let nm = fs::read_to_string(adapter.paths().etc_dir.join(NM_MAC_RAND_CONF)).unwrap();
        assert!(nm.contains("wifi.cloned-mac-address=random"));
        let geo = fs::read_to_string(adapter.paths().etc_dir.join(GEOCLUE_PRIVACY_CONF)).unwrap();
        assert!(geo.contains("enable=false"));

        // Even if an app requests camera + location, global kill-switch & Kids profile clamp them off.
        let mut req = AppPermissionPolicy::deny_all("edu-app").unwrap();
        req.set(AppPermission::Network, true);
        req.set(AppPermission::Camera, true);
        req.set(AppPermission::Location, true);
        enforce_app_policy(&adapter, &req).unwrap();

        let eff_kids = adapter
            .effective_app_policy("edu-app", ProfileKind::Kids)
            .unwrap();
        assert!(!eff_kids.camera);
        assert!(!eff_kids.location);
        assert!(eff_kids.network);

        let polkit_path = adapter.write_profile_polkit_rules().unwrap();
        let rules = fs::read_to_string(polkit_path).unwrap();
        assert!(rules.contains("osmund-kids"));
        assert!(rules.contains("osmund-guest"));
        assert!(rules.contains("org.freedesktop.policykit.exec"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn bwrap_args_enforce_network_sensors_and_guest_ephemeral_home() {
        let pol = AppPermissionPolicy::deny_all("untrusted-app").unwrap();
        let args = build_bwrap_args(
            &pol,
            ProfileKind::Guest,
            Some("/run/user/1000"),
            Some("/home/guest"),
            &["/usr/bin/true".to_string()],
        )
        .unwrap();
        assert!(args.contains(&"--unshare-net".to_string()));
        assert!(args.contains(&"--unshare-pid".to_string()));
        assert!(args.windows(2).any(|w| w == ["--tmpfs", "/sys/bus/iio"]));
        assert!(args.windows(2).any(|w| w == ["--tmpfs", "/home/guest"]));
        assert!(args.windows(2).any(|w| w == ["OSMUND_PROFILE", "guest"]));
        assert!(args
            .windows(2)
            .any(|w| w == ["OSMUND_LOCATION_BLOCKED", "1"]));
    }

    #[test]
    fn rejects_path_traversal_app_ids() {
        let (adapter, dir) = temp_adapter("bad-id");
        assert!(adapter.active_policy("../etc/passwd").is_err());
        let _ = fs::remove_dir_all(&dir);
    }
}

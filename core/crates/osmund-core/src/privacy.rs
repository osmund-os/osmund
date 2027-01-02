#![forbid(unsafe_code)]
//! GrapheneOS-grade per-app privacy controls, idle radio auto-disable policy, and
//! Family / Kids / Guest / Agent sandboxed profile ceilings shared across Linux, Windows,
//! Mobile, and Headless.
//!
//! Pure Rust, zero `unsafe`, zero `dyn` on hot paths, zero external dependencies.

use crate::{is_safe_path_segment, push_json_string};
use std::fmt;
use std::str::FromStr;

/// Hardware and OS capabilities that can be gated per-application (GrapheneOS model).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AppPermission {
    Network,
    Camera,
    Microphone,
    Sensors,
    Location,
    Clipboard,
}

impl AppPermission {
    pub const ALL: [Self; 6] = [
        Self::Network,
        Self::Camera,
        Self::Microphone,
        Self::Sensors,
        Self::Location,
        Self::Clipboard,
    ];

    #[inline(always)]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Network => "network",
            Self::Camera => "camera",
            Self::Microphone => "microphone",
            Self::Sensors => "sensors",
            Self::Location => "location",
            Self::Clipboard => "clipboard",
        }
    }
}

impl fmt::Display for AppPermission {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for AppPermission {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "network" | "net" => Ok(Self::Network),
            "camera" | "cam" => Ok(Self::Camera),
            "microphone" | "mic" => Ok(Self::Microphone),
            "sensors" => Ok(Self::Sensors),
            "location" | "gps" => Ok(Self::Location),
            "clipboard" => Ok(Self::Clipboard),
            other => Err(format!("invalid app permission: {other}")),
        }
    }
}

/// Per-application permission policy (fail-closed by default: every sensitive capability denied
/// until explicitly granted).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppPermissionPolicy {
    pub app_id: String,
    pub network: bool,
    pub camera: bool,
    pub microphone: bool,
    pub sensors: bool,
    pub location: bool,
    pub clipboard: bool,
}

impl AppPermissionPolicy {
    /// Fail-closed default policy: all 6 sensitive capabilities denied.
    pub fn deny_all(app_id: impl Into<String>) -> Result<Self, String> {
        let app_id = app_id.into();
        if !is_safe_path_segment(&app_id) {
            return Err(format!("invalid app_id: {app_id}"));
        }
        Ok(Self {
            app_id,
            network: false,
            camera: false,
            microphone: false,
            sensors: false,
            location: false,
            clipboard: false,
        })
    }

    #[inline(always)]
    pub const fn allows(&self, perm: AppPermission) -> bool {
        match perm {
            AppPermission::Network => self.network,
            AppPermission::Camera => self.camera,
            AppPermission::Microphone => self.microphone,
            AppPermission::Sensors => self.sensors,
            AppPermission::Location => self.location,
            AppPermission::Clipboard => self.clipboard,
        }
    }

    /// Returns `true` when the kill-switch for `perm` is active (access blocked).
    #[inline(always)]
    pub const fn is_kill_switched(&self, perm: AppPermission) -> bool {
        !self.allows(perm)
    }

    #[inline(always)]
    pub fn set(&mut self, perm: AppPermission, allowed: bool) {
        match perm {
            AppPermission::Network => self.network = allowed,
            AppPermission::Camera => self.camera = allowed,
            AppPermission::Microphone => self.microphone = allowed,
            AppPermission::Sensors => self.sensors = allowed,
            AppPermission::Location => self.location = allowed,
            AppPermission::Clipboard => self.clipboard = allowed,
        }
    }

    /// Serializes a deterministic JSON representation for per-app sandbox configs.
    pub fn to_json(&self) -> String {
        let mut out = String::with_capacity(160);
        out.push_str("{\"app_id\":");
        push_json_string(&mut out, &self.app_id);
        out.push_str(&format!(
            ",\"network\":{},\"camera\":{},\"microphone\":{},\"sensors\":{},\"location\":{},\"clipboard\":{}}}",
            self.network, self.camera, self.microphone, self.sensors, self.location, self.clipboard
        ));
        out
    }
}

/// Native per-OS enforcer for per-app kill-switches (Bubblewrap/AppArmor/nftables on Linux/Mobile,
/// Windows Firewall / AppContainer capabilities on Windows).
pub trait AppPermissionEnforcer {
    fn apply_app_policy(&self, policy: &AppPermissionPolicy) -> Result<(), String>;
    fn active_policy(&self, app_id: &str) -> Result<AppPermissionPolicy, String>;
}

/// Zero-`dyn` helper that validates and enforces a per-app permission policy statically.
#[inline]
pub fn enforce_app_policy<E: AppPermissionEnforcer>(
    enforcer: &E,
    policy: &AppPermissionPolicy,
) -> Result<(), String> {
    if !is_safe_path_segment(&policy.app_id) {
        return Err(format!("invalid app_id: {}", policy.app_id));
    }
    enforcer.apply_app_policy(policy)
}

/// OS-level location privacy posture (GrapheneOS / OSmund privacy model).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum LocationPrivacyMode {
    /// Block all GPS/GNSS hardware and network location providers (privacy-first default).
    #[default]
    Block,
    /// Allow coarse / approximate location only; fine GNSS coordinates remain blocked.
    Coarse,
    /// Allow precise GNSS/GPS location for explicitly permitted apps.
    Precise,
}

impl LocationPrivacyMode {
    pub const ALL: [Self; 3] = [Self::Block, Self::Coarse, Self::Precise];

    #[inline(always)]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Block => "block",
            Self::Coarse => "coarse",
            Self::Precise => "precise",
        }
    }

    #[inline(always)]
    pub const fn allows_any_location(self) -> bool {
        !matches!(self, Self::Block)
    }

    #[inline(always)]
    pub const fn allows_fine_gps(self) -> bool {
        matches!(self, Self::Precise)
    }
}

impl fmt::Display for LocationPrivacyMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for LocationPrivacyMode {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "block" | "off" | "disabled" | "none" => Ok(Self::Block),
            "coarse" | "approximate" => Ok(Self::Coarse),
            "precise" | "on" | "fine" | "gps" => Ok(Self::Precise),
            other => Err(format!("invalid location privacy mode: {other}")),
        }
    }
}

/// Auto-disable idle Wi-Fi and Bluetooth policy (GrapheneOS radio hygiene).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IdleRadioPolicy {
    /// Seconds disconnected before automatically powering off Wi-Fi (`0` = disabled).
    pub wifi_idle_timeout_secs: u32,
    /// Seconds disconnected before automatically powering off Bluetooth (`0` = disabled).
    pub bluetooth_idle_timeout_secs: u32,
}

impl IdleRadioPolicy {
    /// Standard user-selectable idle radio timeout presets in minutes (`0` = off).
    pub const PRESET_MINUTES: [u32; 4] = [0, 5, 15, 30];

    /// Privacy-first default: disable disconnected Wi-Fi after 5 min and Bluetooth after 5 min.
    #[inline(always)]
    pub const fn privacy_default() -> Self {
        Self {
            wifi_idle_timeout_secs: 300,
            bluetooth_idle_timeout_secs: 300,
        }
    }

    /// Idle auto-disable turned off for both radios.
    #[inline(always)]
    pub const fn disabled() -> Self {
        Self {
            wifi_idle_timeout_secs: 0,
            bluetooth_idle_timeout_secs: 0,
        }
    }

    /// Constructs a policy from timeout values expressed in minutes (`0` = off).
    #[inline(always)]
    pub const fn from_minutes(wifi_mins: u32, bluetooth_mins: u32) -> Self {
        Self {
            wifi_idle_timeout_secs: wifi_mins.saturating_mul(60),
            bluetooth_idle_timeout_secs: bluetooth_mins.saturating_mul(60),
        }
    }

    #[inline(always)]
    pub const fn wifi_idle_minutes(self) -> u32 {
        self.wifi_idle_timeout_secs / 60
    }

    #[inline(always)]
    pub const fn bluetooth_idle_minutes(self) -> u32 {
        self.bluetooth_idle_timeout_secs / 60
    }

    #[inline(always)]
    pub const fn should_disable_wifi(self, disconnected_secs: u32) -> bool {
        self.wifi_idle_timeout_secs > 0 && disconnected_secs >= self.wifi_idle_timeout_secs
    }

    #[inline(always)]
    pub const fn should_disable_bluetooth(self, disconnected_secs: u32) -> bool {
        self.bluetooth_idle_timeout_secs > 0
            && disconnected_secs >= self.bluetooth_idle_timeout_secs
    }

    /// Serialises a deterministic JSON representation for shell and daemon sync.
    pub fn to_json(self) -> String {
        format!(
            "{{\"wifi_idle_timeout_secs\":{},\"bluetooth_idle_timeout_secs\":{},\"wifi_idle_minutes\":{},\"bluetooth_idle_minutes\":{}}}",
            self.wifi_idle_timeout_secs,
            self.bluetooth_idle_timeout_secs,
            self.wifi_idle_minutes(),
            self.bluetooth_idle_minutes()
        )
    }
}

/// System-wide OS privacy posture shared across Linux, Windows, and Mobile.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SystemPrivacyPolicy {
    pub camera_allowed: bool,
    pub microphone_allowed: bool,
    pub sensors_allowed: bool,
    pub location_mode: LocationPrivacyMode,
    pub idle_radio: IdleRadioPolicy,
    pub mac_randomisation: bool,
}

impl SystemPrivacyPolicy {
    /// Privacy-first default: location blocked, idle radios off after 5 min, MAC randomisation on.
    #[inline(always)]
    pub const fn privacy_default() -> Self {
        Self {
            camera_allowed: true,
            microphone_allowed: true,
            sensors_allowed: true,
            location_mode: LocationPrivacyMode::Block,
            idle_radio: IdleRadioPolicy::privacy_default(),
            mac_randomisation: true,
        }
    }

    /// Computes the effective per-app policy after applying profile ceilings and global kill-switches.
    pub fn effective_app_policy(
        &self,
        profile: ProfileKind,
        requested: &AppPermissionPolicy,
    ) -> AppPermissionPolicy {
        let mut out = profile.clamp_app_policy(requested);
        if !self.camera_allowed {
            out.camera = false;
        }
        if !self.microphone_allowed {
            out.microphone = false;
        }
        if !self.sensors_allowed {
            out.sensors = false;
        }
        if !self.location_mode.allows_any_location() {
            out.location = false;
        }
        out
    }

    /// Serialises a deterministic JSON representation for cross-OS privacy dashboards.
    pub fn to_json(&self) -> String {
        let mut out = String::with_capacity(240);
        out.push_str(&format!(
            "{{\"camera_allowed\":{},\"microphone_allowed\":{},\"sensors_allowed\":{},\"location_mode\":",
            self.camera_allowed, self.microphone_allowed, self.sensors_allowed
        ));
        push_json_string(&mut out, self.location_mode.as_str());
        out.push_str(",\"idle_radio\":");
        out.push_str(&self.idle_radio.to_json());
        out.push_str(&format!(
            ",\"mac_randomisation\":{}}}",
            self.mac_randomisation
        ));
        out
    }
}

impl Default for SystemPrivacyPolicy {
    fn default() -> Self {
        Self::privacy_default()
    }
}

/// Native per-OS enforcer for system-wide privacy controls (hardware kill-switches,
/// idle Wi-Fi/Bluetooth auto-disable, and OS-level location privacy).
pub trait SystemPrivacyEnforcer {
    fn apply_system_policy(&self, policy: &SystemPrivacyPolicy) -> Result<(), String>;
    fn active_system_policy(&self) -> Result<SystemPrivacyPolicy, String>;
}

/// Zero-`dyn` helper that enforces a `SystemPrivacyPolicy` statically.
#[inline]
pub fn enforce_system_privacy_policy<E: SystemPrivacyEnforcer>(
    enforcer: &E,
    policy: &SystemPrivacyPolicy,
) -> Result<(), String> {
    enforcer.apply_system_policy(policy)
}

/// Sandboxed user / session profile classes (matching "Omarchy Kids", Guest, and Agent desktops).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ProfileKind {
    Standard,
    Kids,
    Guest,
    AgentSandbox,
}

impl ProfileKind {
    #[inline(always)]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Standard => "standard",
            Self::Kids => "kids",
            Self::Guest => "guest",
            Self::AgentSandbox => "agent-sandbox",
        }
    }

    /// Returns `true` if this profile is allowed to escalate privileges (sudo / polkit / UAC).
    #[inline(always)]
    pub const fn allows_admin_elevation(self) -> bool {
        matches!(self, Self::Standard)
    }

    /// Returns `true` if this profile may alter firewall, PQC, or system security controls.
    #[inline(always)]
    pub const fn allows_security_config_changes(self) -> bool {
        matches!(self, Self::Standard)
    }

    /// Returns `true` if session state is ephemeral and wiped on sign-out.
    #[inline(always)]
    pub const fn ephemeral_home(self) -> bool {
        matches!(self, Self::Guest)
    }

    /// Returns `true` if all apps in this profile must run inside mandatory sandboxing.
    #[inline(always)]
    pub const fn requires_mandatory_sandbox(self) -> bool {
        matches!(self, Self::Kids | Self::Guest | Self::AgentSandbox)
    }

    /// Clamps a requested `AppPermissionPolicy` to this profile's hard security ceiling.
    pub fn clamp_app_policy(self, requested: &AppPermissionPolicy) -> AppPermissionPolicy {
        let mut out = requested.clone();
        if matches!(self, Self::Kids | Self::Guest) {
            out.location = false;
        }
        if matches!(self, Self::AgentSandbox) {
            // Isolated agent desktop: never grant raw camera, mic, or location by default.
            out.camera = false;
            out.microphone = false;
            out.location = false;
        }
        out
    }
}

impl fmt::Display for ProfileKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for ProfileKind {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "standard" | "default" => Ok(Self::Standard),
            "kids" | "family" => Ok(Self::Kids),
            "guest" => Ok(Self::Guest),
            "agent-sandbox" | "agent" => Ok(Self::AgentSandbox),
            other => Err(format!("invalid profile kind: {other}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[test]
    fn app_permission_policy_is_fail_closed_and_enforced_statically() {
        let mut pol = AppPermissionPolicy::deny_all("org.example.browser").unwrap();
        for p in AppPermission::ALL {
            assert!(!pol.allows(p));
        }
        pol.set(AppPermission::Network, true);
        assert!(pol.allows(AppPermission::Network));
        assert!(!pol.allows(AppPermission::Camera));
        assert!(pol.to_json().contains("\"network\":true"));
        assert!(AppPermissionPolicy::deny_all("../escape").is_err());

        struct MockEnforcer(RefCell<Option<AppPermissionPolicy>>);
        impl AppPermissionEnforcer for MockEnforcer {
            fn apply_app_policy(&self, policy: &AppPermissionPolicy) -> Result<(), String> {
                *self.0.borrow_mut() = Some(policy.clone());
                Ok(())
            }
            fn active_policy(&self, app_id: &str) -> Result<AppPermissionPolicy, String> {
                self.0
                    .borrow()
                    .clone()
                    .ok_or_else(|| format!("missing policy for {app_id}"))
            }
        }

        let enforcer = MockEnforcer(RefCell::new(None));
        enforce_app_policy(&enforcer, &pol).unwrap();
        assert_eq!(enforcer.active_policy("org.example.browser").unwrap(), pol);
    }

    #[test]
    fn idle_radio_and_profile_ceilings_protect_kids_guest_and_agent_sessions() {
        let radio = IdleRadioPolicy::privacy_default();
        assert!(!radio.should_disable_wifi(299));
        assert!(radio.should_disable_wifi(300));
        assert!(radio.should_disable_bluetooth(300));

        assert!(ProfileKind::Standard.allows_admin_elevation());
        assert!(!ProfileKind::Kids.allows_admin_elevation());
        assert!(!ProfileKind::Guest.allows_security_config_changes());
        assert!(ProfileKind::Guest.ephemeral_home());
        assert!(ProfileKind::AgentSandbox.requires_mandatory_sandbox());

        let mut req = AppPermissionPolicy::deny_all("com.demo.app").unwrap();
        req.network = true;
        req.camera = true;
        req.microphone = true;
        req.location = true;

        let kids_clamped = ProfileKind::Kids.clamp_app_policy(&req);
        assert!(!kids_clamped.location);
        assert!(kids_clamped.network);

        let agent_clamped = ProfileKind::AgentSandbox.clamp_app_policy(&req);
        assert!(!agent_clamped.camera);
        assert!(!agent_clamped.microphone);
        assert!(!agent_clamped.location);
        assert!(agent_clamped.network);
    }

    #[test]
    fn location_privacy_idle_presets_and_system_policy_enforcement() {
        assert_eq!(LocationPrivacyMode::default(), LocationPrivacyMode::Block);
        assert!(!LocationPrivacyMode::Block.allows_any_location());
        assert!(LocationPrivacyMode::Coarse.allows_any_location());
        assert!(!LocationPrivacyMode::Coarse.allows_fine_gps());
        assert!(LocationPrivacyMode::Precise.allows_fine_gps());
        assert_eq!(
            "off".parse::<LocationPrivacyMode>().unwrap(),
            LocationPrivacyMode::Block
        );
        assert_eq!(
            "coarse".parse::<LocationPrivacyMode>().unwrap(),
            LocationPrivacyMode::Coarse
        );
        assert_eq!(
            "precise".parse::<LocationPrivacyMode>().unwrap(),
            LocationPrivacyMode::Precise
        );
        assert!("bogus".parse::<LocationPrivacyMode>().is_err());

        let radio = IdleRadioPolicy::from_minutes(15, 30);
        assert_eq!(radio.wifi_idle_timeout_secs, 900);
        assert_eq!(radio.bluetooth_idle_timeout_secs, 1800);
        assert_eq!(radio.wifi_idle_minutes(), 15);
        assert_eq!(radio.bluetooth_idle_minutes(), 30);
        assert!(radio.to_json().contains("\"wifi_idle_minutes\":15"));

        let off = IdleRadioPolicy::disabled();
        assert!(!off.should_disable_wifi(999_999));
        assert!(!off.should_disable_bluetooth(999_999));

        let mut sys = SystemPrivacyPolicy::privacy_default();
        sys.camera_allowed = false;
        sys.sensors_allowed = false;

        let mut app = AppPermissionPolicy::deny_all("org.example.map").unwrap();
        app.network = true;
        app.camera = true;
        app.microphone = true;
        app.sensors = true;
        app.location = true;

        let eff = sys.effective_app_policy(ProfileKind::Standard, &app);
        assert!(eff.network);
        assert!(eff.is_kill_switched(AppPermission::Camera));
        assert!(!eff.is_kill_switched(AppPermission::Microphone));
        assert!(eff.is_kill_switched(AppPermission::Sensors));
        assert!(eff.is_kill_switched(AppPermission::Location));
        assert!(sys.to_json().contains("\"location_mode\":\"block\""));

        struct MockSysEnforcer(RefCell<SystemPrivacyPolicy>);
        impl SystemPrivacyEnforcer for MockSysEnforcer {
            fn apply_system_policy(&self, policy: &SystemPrivacyPolicy) -> Result<(), String> {
                *self.0.borrow_mut() = *policy;
                Ok(())
            }
            fn active_system_policy(&self) -> Result<SystemPrivacyPolicy, String> {
                Ok(*self.0.borrow())
            }
        }
        let enforcer = MockSysEnforcer(RefCell::new(SystemPrivacyPolicy::privacy_default()));
        enforce_system_privacy_policy(&enforcer, &sys).unwrap();
        assert_eq!(enforcer.active_system_policy().unwrap(), sys);
    }
}

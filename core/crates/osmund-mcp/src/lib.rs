#![forbid(unsafe_code)]
//! `osmund-mcp`: shared human-first Computer Use safety gates (`takeover_grace_ms = 2500`,
//! mouse-yank override, lock-screen pause), HUD overlay state contract, sensitive-action
//! classification, zero-`dyn` JSON-RPC 2.0 MCP server, and OS-agnostic `ComputerDriver` /
//! `McpToolProvider` traits.

pub mod hud;
pub mod protocol;
pub mod semantic;
pub mod sensitive;

use osmund_core::redact_pii;
use std::fmt;

pub use hud::{
    ApprovalChannel, ApprovalDecision, HudPausedReason, HudSnapshot, HudStatus,
    RemoteApprovalResponse, TakeoverCountdown,
};
pub use protocol::{
    render_mcp_server_entry_json, tool_descriptor, McpJsonRpcServer, McpToolDescriptor,
    JSONRPC_INTERNAL_ERROR, JSONRPC_INVALID_PARAMS, JSONRPC_INVALID_REQUEST,
    JSONRPC_METHOD_NOT_FOUND, JSONRPC_PARSE_ERROR, MAX_MCP_MESSAGE_BYTES,
};
pub use semantic::{
    new_semantic_mcp_provider, serve_semantic_mcp_stdio, system_unix_secs, SemanticAction,
    SemanticActionKind, SemanticMcpProvider, SemanticNode, SemanticQuery, SemanticRect,
    SemanticRole, SemanticState, SemanticTree, SemanticUiBackend, OSMUND_UI_SERVER,
    OSMUND_UI_TOOLS,
};
pub use sensitive::{classify_sensitive_action, SensitiveCategory};

pub const DEFAULT_TAKEOVER_GRACE_MS: u64 = 2500;
pub const MAX_TAKEOVER_GRACE_MS: u64 = 10_000;
pub const DEFAULT_IDLE_REARM_SECS: u64 = 30;

pub const MCP_SCHEMA_VERSION: &str = "1.0.0";
pub const SUPPORTED_PROTOCOL_VERSIONS: [&str; 3] = ["2024-11-05", "2025-03-26", "2025-06-18"];
pub const LOOPBACK_CDP_HOST: &str = "127.0.0.1";

pub const OSMUND_LOCAL_SERVER: &str = "osmund-local";
pub const OSMUND_LOCAL_LEGACY_ALIAS: &str = "obuntu-local";
pub const OSMUND_COMPUTER_SERVER: &str = "osmund-computer";
pub const OSMUND_COMPUTER_LEGACY_ALIAS: &str = "obuntu-computer";

pub const OSMUND_LOCAL_TOOLS: [&str; 10] = [
    "obuntu_state",
    "obuntu_set",
    "obuntu_system_health",
    "obuntu_hardware_info",
    "obuntu_journal_errors",
    "obuntu_security_audit",
    "obuntu_snapshots_list",
    "obuntu_ai_models",
    "obuntu_llm_probe",
    "obuntu_llm_plan",
];

pub const OSMUND_COMPUTER_TOOLS: [&str; 21] = [
    "computer_observe",
    "computer_click",
    "computer_hover",
    "computer_drag",
    "computer_scroll",
    "computer_type",
    "computer_type_secret",
    "computer_key",
    "computer_extract_text",
    "computer_locate_visual",
    "computer_annotate",
    "computer_focus_window",
    "computer_open_app",
    "computer_open_url",
    "computer_browser",
    "computer_macro",
    "computer_recipe",
    "computer_request_access",
    "computer_request_secret",
    "computer_run_with_secret",
    "computer_stop",
];

/// Returns `true` when `version` is a supported MCP protocol version from the OSmund contract.
#[inline]
pub fn is_supported_protocol_version(version: &str) -> bool {
    SUPPORTED_PROTOCOL_VERSIONS.contains(&version)
}

/// Strictly validates that a Chrome DevTools Protocol (CDP) endpoint is loopback-only
/// (`http://` or `ws://` targeting `127.0.0.1`, `[::1]`, or `localhost`, with no userinfo
/// and an optional valid port `1..=65535`).
pub fn is_loopback_cdp_endpoint(endpoint: &str) -> bool {
    let trimmed = endpoint.trim();
    let rest = if let Some(r) = trimmed.strip_prefix("http://") {
        r
    } else if let Some(r) = trimmed.strip_prefix("ws://") {
        r
    } else {
        return false;
    };

    if rest.is_empty() {
        return false;
    }

    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    if authority.is_empty() || authority.contains('@') || authority.contains('\\') {
        return false;
    }

    let (host, port_str) = if let Some(after_open) = authority.strip_prefix('[') {
        let Some(close_idx) = after_open.find(']') else {
            return false;
        };
        let ipv6_host = &authority[..=close_idx + 1];
        let remainder = &after_open[close_idx + 1..];
        if remainder.is_empty() {
            (ipv6_host, None)
        } else if let Some(port) = remainder.strip_prefix(':') {
            (ipv6_host, Some(port))
        } else {
            return false;
        }
    } else if let Some((h, p)) = authority.split_once(':') {
        (h, Some(p))
    } else {
        (authority, None)
    };

    let host_ok = host == LOOPBACK_CDP_HOST
        || host == "[::1]"
        || host.eq_ignore_ascii_case("localhost");
    if !host_ok {
        return false;
    }

    if let Some(p) = port_str {
        if p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()) {
            return false;
        }
        match p.parse::<u16>() {
            Ok(port) if port > 0 => {}
            _ => return false,
        }
    }

    true
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SafetyPolicy {
    pub allow_mcp_control: bool,
    pub allow_clipboard_read: bool,
    pub mouse_yank_override: bool,
    pub require_confirm_sensitive: bool,
    pub pause_on_lock_screen: bool,
    pub takeover_grace_ms: u64,
    pub idle_rearm_secs: u64,
}

impl Default for SafetyPolicy {
    fn default() -> Self {
        Self {
            allow_mcp_control: true,
            allow_clipboard_read: false,
            mouse_yank_override: true,
            require_confirm_sensitive: true,
            pause_on_lock_screen: true,
            takeover_grace_ms: DEFAULT_TAKEOVER_GRACE_MS,
            idle_rearm_secs: DEFAULT_IDLE_REARM_SECS,
        }
    }
}

impl SafetyPolicy {
    #[inline]
    pub fn with_grace_ms(mut self, ms: u64) -> Self {
        self.takeover_grace_ms = ms.min(MAX_TAKEOVER_GRACE_MS);
        self
    }

    #[inline]
    pub fn with_idle_rearm_secs(mut self, secs: u64) -> Self {
        self.idle_rearm_secs = secs;
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CancelReason {
    MouseMoved,
    EscapeDoublePress,
    HudStopClicked,
    ScreenLocked,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BlockReason {
    McpControlDisabled,
    ScreenLocked,
    Aborted(CancelReason),
    GraceCountdownRequired { duration_ms: u64 },
    SensitiveConfirmationRequired,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GateDecision {
    Allow,
    RequireGraceCountdown { duration_ms: u64 },
    RequireConfirmation,
    Blocked(BlockReason),
}

/// Shared session arming & grace-countdown gate used identically on Linux & Windows.
#[derive(Debug, Clone)]
pub struct TakeoverGate {
    policy: SafetyPolicy,
    armed_at_unix: Option<u64>,
    aborted: Option<CancelReason>,
}

impl TakeoverGate {
    #[inline]
    pub fn new(policy: SafetyPolicy) -> Self {
        Self {
            policy,
            armed_at_unix: None,
            aborted: None,
        }
    }

    #[inline]
    pub fn policy(&self) -> &SafetyPolicy {
        &self.policy
    }

    /// Returns whether the pre-takeover grace countdown must run before physical input.
    ///
    /// Fails safe (returns `true`) if the gate was aborted or if the clock moves backwards
    /// (`now_unix < armed_at_unix`).
    #[inline]
    pub fn requires_grace_countdown(&self, now_unix: u64) -> bool {
        if self.policy.takeover_grace_ms == 0 {
            return false;
        }
        if self.aborted.is_some() {
            return true;
        }
        match self.armed_at_unix {
            None => true,
            Some(ts) => now_unix < ts || (now_unix - ts) > self.policy.idle_rearm_secs,
        }
    }

    /// Returns `true` when MCP control is enabled, the gate is not aborted, and the active
    /// burst arming window has not expired or experienced clock rollback.
    #[inline]
    pub fn is_armed(&self, now_unix: u64) -> bool {
        if !self.policy.allow_mcp_control || self.aborted.is_some() {
            return false;
        }
        match self.armed_at_unix {
            Some(ts) => now_unix >= ts && (now_unix - ts) <= self.policy.idle_rearm_secs,
            None => false,
        }
    }

    /// Arms the gate after a completed grace countdown and clears any prior abort flag.
    #[inline]
    pub fn mark_armed(&mut self, now_unix: u64) {
        self.armed_at_unix = Some(now_unix);
        self.aborted = None;
    }

    /// Extends the active burst window if and only if the gate is currently armed at `now_unix`.
    /// Never silently arms an unarmed or aborted gate.
    #[inline]
    pub fn touch_activity(&mut self, now_unix: u64) -> bool {
        if self.is_armed(now_unix) {
            self.armed_at_unix = Some(now_unix);
            true
        } else {
            false
        }
    }

    #[inline]
    pub fn cancel(&mut self, reason: CancelReason) {
        self.armed_at_unix = None;
        self.aborted = Some(reason);
    }

    /// Applies mouse-yank override if enabled by policy. Returns `true` when control was cancelled.
    #[inline]
    pub fn on_mouse_yank(&mut self) -> bool {
        if self.policy.mouse_yank_override {
            self.cancel(CancelReason::MouseMoved);
            true
        } else {
            false
        }
    }

    /// Pauses and disarms control on screen lock if enabled by policy. Returns `true` when cancelled.
    #[inline]
    pub fn on_lock_screen(&mut self) -> bool {
        if self.policy.pause_on_lock_screen {
            self.cancel(CancelReason::ScreenLocked);
            true
        } else {
            false
        }
    }

    #[inline]
    pub fn stop_and_rearm(&mut self) {
        self.armed_at_unix = None;
        self.aborted = None;
    }

    #[inline]
    pub fn aborted_reason(&self) -> Option<CancelReason> {
        self.aborted
    }

    #[inline]
    pub fn can_read_clipboard(&self) -> bool {
        self.policy.allow_mcp_control && self.policy.allow_clipboard_read
    }

    /// Evaluates whether a physical input action may proceed immediately, requires explicit
    /// confirmation or a grace countdown, or is blocked by safety policy.
    #[inline]
    pub fn evaluate(&self, now_unix: u64, screen_locked: bool, sensitive: bool) -> GateDecision {
        if !self.policy.allow_mcp_control {
            return GateDecision::Blocked(BlockReason::McpControlDisabled);
        }
        if screen_locked && self.policy.pause_on_lock_screen {
            return GateDecision::Blocked(BlockReason::ScreenLocked);
        }
        if let Some(reason) = self.aborted {
            return GateDecision::Blocked(BlockReason::Aborted(reason));
        }
        if sensitive && self.policy.require_confirm_sensitive {
            return GateDecision::RequireConfirmation;
        }
        if self.requires_grace_countdown(now_unix) {
            return GateDecision::RequireGraceCountdown {
                duration_ms: self.policy.takeover_grace_ms,
            };
        }
        GateDecision::Allow
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiElement {
    pub id: String,
    pub role: String,
    pub label: String,
}

impl UiElement {
    pub fn redacted(&self) -> Self {
        Self {
            id: self.id.clone(),
            role: self.role.clone(),
            label: redact_pii(&self.label),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Observation {
    pub active_window: String,
    pub screen_locked: bool,
    pub elements: Vec<UiElement>,
}

impl Observation {
    /// Returns a copy with PII & secrets redacted from window titles and element labels.
    pub fn redacted(&self) -> Self {
        Self {
            active_window: redact_pii(&self.active_window),
            screen_locked: self.screen_locked,
            elements: self.elements.iter().map(UiElement::redacted).collect(),
        }
    }
}

/// Platform-specific desktop automation driver (Wayland/AT-SPI2/waypilot-core on Linux,
/// Win32/UIA/WinRT-OCR on Windows).
pub trait ComputerDriver {
    fn observe(&self, include_clipboard: bool) -> Result<Observation, String>;
    fn click(&self, target: &str, double: bool) -> Result<(), String>;
    fn type_text(&self, target: Option<&str>, text: &str, submit: bool) -> Result<(), String>;
    fn press_key(&self, combo: &str) -> Result<(), String>;
    fn stop(&self) -> Result<(), String>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GuardError {
    Blocked(BlockReason),
    Driver(String),
}

impl fmt::Display for GuardError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            GuardError::Blocked(reason) => write!(f, "action blocked by TakeoverGate: {reason:?}"),
            GuardError::Driver(err) => write!(f, "computer driver error: {err}"),
        }
    }
}

/// Zero-`dyn` statically monomorphised wrapper enforcing `TakeoverGate`, clipboard policy,
/// lock-screen auto-pause, mouse-yank cancellation, and PII redaction around any OS-native
/// `ComputerDriver`.
#[derive(Debug)]
pub struct GuardedComputerDriver<D: ComputerDriver> {
    driver: D,
    gate: TakeoverGate,
    screen_locked: bool,
    redact_observations: bool,
}

impl<D: ComputerDriver> GuardedComputerDriver<D> {
    #[inline]
    pub fn new(driver: D, policy: SafetyPolicy) -> Self {
        Self {
            driver,
            gate: TakeoverGate::new(policy),
            screen_locked: false,
            redact_observations: true,
        }
    }

    #[inline]
    pub fn with_pii_redaction(mut self, enabled: bool) -> Self {
        self.redact_observations = enabled;
        self
    }

    #[inline]
    pub fn gate(&self) -> &TakeoverGate {
        &self.gate
    }

    #[inline]
    pub fn gate_mut(&mut self) -> &mut TakeoverGate {
        &mut self.gate
    }

    #[inline]
    pub fn inner(&self) -> &D {
        &self.driver
    }

    #[inline]
    pub fn into_inner(self) -> D {
        self.driver
    }

    #[inline]
    pub fn set_screen_locked(&mut self, locked: bool) {
        self.screen_locked = locked;
        if locked {
            self.gate.on_lock_screen();
        }
    }

    /// Handles a mouse-yank event: cancels the gate and calls `driver.stop()` to clear the HUD.
    pub fn on_mouse_yank(&mut self) -> Result<bool, String> {
        if self.gate.on_mouse_yank() {
            self.driver.stop()?;
            Ok(true)
        } else {
            Ok(false)
        }
    }

    pub fn observe(&mut self, request_clipboard: bool) -> Result<Observation, GuardError> {
        if !self.gate.policy().allow_mcp_control {
            return Err(GuardError::Blocked(BlockReason::McpControlDisabled));
        }
        let allow_clipboard = request_clipboard && self.gate.can_read_clipboard();
        let obs = self
            .driver
            .observe(allow_clipboard)
            .map_err(GuardError::Driver)?;
        self.screen_locked = obs.screen_locked;
        if obs.screen_locked {
            self.gate.on_lock_screen();
        }
        if self.redact_observations {
            Ok(obs.redacted())
        } else {
            Ok(obs)
        }
    }

    #[inline]
    fn authorize_physical(&mut self, now_unix: u64, sensitive: bool) -> Result<(), GuardError> {
        match self.gate.evaluate(now_unix, self.screen_locked, sensitive) {
            GateDecision::Allow => {
                self.gate.touch_activity(now_unix);
                Ok(())
            }
            GateDecision::RequireGraceCountdown { duration_ms } => Err(GuardError::Blocked(
                BlockReason::GraceCountdownRequired { duration_ms },
            )),
            GateDecision::RequireConfirmation => {
                Err(GuardError::Blocked(BlockReason::SensitiveConfirmationRequired))
            }
            GateDecision::Blocked(reason) => Err(GuardError::Blocked(reason)),
        }
    }

    #[inline]
    pub fn click(
        &mut self,
        now_unix: u64,
        target: &str,
        double: bool,
        sensitive: bool,
    ) -> Result<(), GuardError> {
        self.authorize_physical(now_unix, sensitive)?;
        self.driver.click(target, double).map_err(GuardError::Driver)
    }

    #[inline]
    pub fn type_text(
        &mut self,
        now_unix: u64,
        target: Option<&str>,
        text: &str,
        submit: bool,
        sensitive: bool,
    ) -> Result<(), GuardError> {
        self.authorize_physical(now_unix, sensitive)?;
        self.driver
            .type_text(target, text, submit)
            .map_err(GuardError::Driver)
    }

    #[inline]
    pub fn press_key(
        &mut self,
        now_unix: u64,
        combo: &str,
        sensitive: bool,
    ) -> Result<(), GuardError> {
        self.authorize_physical(now_unix, sensitive)?;
        self.driver.press_key(combo).map_err(GuardError::Driver)
    }

    /// Always stops automation, clears HUD overlays, and disarms the takeover gate.
    #[inline]
    pub fn stop(&mut self) -> Result<(), String> {
        self.gate.stop_and_rearm();
        self.driver.stop()
    }
}

/// Canonical MCP server tool registry trait (`osmund-local` and `osmund-computer`).
pub trait McpToolProvider {
    fn server_name(&self) -> &'static str;
    fn tool_names(&self) -> Vec<&'static str>;
    fn call_tool(&self, name: &str, args_json: &str) -> Result<String, String>;
}

/// Zero-`dyn` static dispatcher that verifies `name` is registered on `provider`
/// before invoking `call_tool`.
#[inline]
pub fn dispatch_mcp_tool<P: McpToolProvider>(
    provider: &P,
    name: &str,
    args_json: &str,
) -> Result<String, String> {
    if !provider.tool_names().contains(&name) {
        return Err(format!(
            "unknown MCP tool '{name}' on server '{}'",
            provider.server_name()
        ));
    }
    provider.call_tool(name, args_json)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn grace_countdown_arms_bursts_and_rearms_on_idle_or_stop() {
        let mut gate = TakeoverGate::new(SafetyPolicy::default());
        assert_eq!(gate.policy().takeover_grace_ms, 2500);
        assert!(gate.requires_grace_countdown(1000));
        assert!(!gate.is_armed(1000));

        gate.mark_armed(1000);
        assert!(gate.is_armed(1000));
        assert!(!gate.requires_grace_countdown(1010));
        // Exact boundary at idle_rearm_secs (30s): still armed
        assert!(!gate.requires_grace_countdown(1030));
        assert!(gate.is_armed(1030));
        // 1s past boundary: re-arms
        assert!(gate.requires_grace_countdown(1031));
        assert!(!gate.is_armed(1031));

        gate.mark_armed(2000);
        gate.cancel(CancelReason::MouseMoved);
        assert_eq!(gate.aborted_reason(), Some(CancelReason::MouseMoved));
        assert!(gate.requires_grace_countdown(2001));
        assert!(!gate.is_armed(2001));

        gate.stop_and_rearm();
        assert_eq!(gate.aborted_reason(), None);
        assert!(gate.requires_grace_countdown(2002));
        assert!(!gate.is_armed(2002));
    }

    #[test]
    fn takeover_gate_fails_safe_on_clock_rollback_and_respects_policy_flags() {
        let mut gate = TakeoverGate::new(SafetyPolicy::default());
        gate.mark_armed(5000);
        // Backwards clock jump must fail safe and require grace countdown
        assert!(gate.requires_grace_countdown(4999));
        assert!(!gate.is_armed(4999));
        assert!(!gate.touch_activity(4999));

        // Forward monotonic touch refreshes window
        assert!(gate.touch_activity(5025));
        assert!(gate.is_armed(5050));
        assert!(!gate.requires_grace_countdown(5050));

        // Disabled MCP control blocks everything even if armed
        let mut disabled = TakeoverGate::new(SafetyPolicy {
            allow_mcp_control: false,
            ..SafetyPolicy::default()
        });
        disabled.mark_armed(1000);
        assert!(!disabled.is_armed(1000));
        assert!(!disabled.can_read_clipboard());
        assert_eq!(
            disabled.evaluate(1000, false, false),
            GateDecision::Blocked(BlockReason::McpControlDisabled)
        );

        // Zero grace disables countdown only when not blocked/aborted
        let zero_grace = TakeoverGate::new(SafetyPolicy::default().with_grace_ms(0));
        assert!(!zero_grace.requires_grace_countdown(1000));
        assert_eq!(zero_grace.evaluate(1000, false, false), GateDecision::Allow);
        assert_eq!(
            zero_grace.evaluate(1000, false, true),
            GateDecision::RequireConfirmation
        );
        assert_eq!(
            zero_grace.evaluate(1000, true, false),
            GateDecision::Blocked(BlockReason::ScreenLocked)
        );
    }

    #[test]
    fn mouse_yank_and_lock_screen_override_policies() {
        let mut gate = TakeoverGate::new(SafetyPolicy::default());
        gate.mark_armed(1000);
        assert!(gate.on_mouse_yank());
        assert_eq!(gate.aborted_reason(), Some(CancelReason::MouseMoved));
        assert_eq!(
            gate.evaluate(1001, false, false),
            GateDecision::Blocked(BlockReason::Aborted(CancelReason::MouseMoved))
        );

        gate.mark_armed(1005);
        assert!(gate.on_lock_screen());
        assert_eq!(gate.aborted_reason(), Some(CancelReason::ScreenLocked));
        assert_eq!(
            gate.evaluate(1006, true, false),
            GateDecision::Blocked(BlockReason::ScreenLocked)
        );

        // When overrides are explicitly disabled in policy, handlers return false
        let mut permissive = TakeoverGate::new(SafetyPolicy {
            mouse_yank_override: false,
            pause_on_lock_screen: false,
            allow_clipboard_read: true,
            ..SafetyPolicy::default()
        });
        permissive.mark_armed(1000);
        assert!(!permissive.on_mouse_yank());
        assert!(!permissive.on_lock_screen());
        assert!(permissive.can_read_clipboard());
        assert_eq!(permissive.evaluate(1005, true, false), GateDecision::Allow);
    }

    #[test]
    fn grace_ms_clamps_at_max() {
        let policy = SafetyPolicy::default().with_grace_ms(99_999);
        assert_eq!(policy.takeover_grace_ms, MAX_TAKEOVER_GRACE_MS);

        let custom_rearm = SafetyPolicy::default().with_idle_rearm_secs(5);
        let mut gate = TakeoverGate::new(custom_rearm);
        gate.mark_armed(100);
        assert!(!gate.requires_grace_countdown(105));
        assert!(gate.requires_grace_countdown(106));
    }

    #[test]
    fn loopback_cdp_endpoint_validation_rejects_remote_and_smuggled_hosts() {
        assert!(is_loopback_cdp_endpoint("http://127.0.0.1:9222"));
        assert!(is_loopback_cdp_endpoint("ws://127.0.0.1:9222/devtools/browser/abc"));
        assert!(is_loopback_cdp_endpoint("http://localhost:9222/json/version"));
        assert!(is_loopback_cdp_endpoint("ws://[::1]:9222/devtools/page/1"));
        assert!(is_loopback_cdp_endpoint("http://127.0.0.1"));

        // Must reject non-loopback, wrong schemes, userinfo smuggling, and invalid ports
        assert!(!is_loopback_cdp_endpoint("http://0.0.0.0:9222"));
        assert!(!is_loopback_cdp_endpoint("http://192.168.1.50:9222"));
        assert!(!is_loopback_cdp_endpoint("https://127.0.0.1:9222"));
        assert!(!is_loopback_cdp_endpoint("http://127.0.0.1.evil.com:9222"));
        assert!(!is_loopback_cdp_endpoint("http://127.0.0.1@evil.com:9222"));
        assert!(!is_loopback_cdp_endpoint("http://localhost:0"));
        assert!(!is_loopback_cdp_endpoint("http://localhost:99999"));
        assert!(!is_loopback_cdp_endpoint("ws://[::1]:"));
        assert!(!is_loopback_cdp_endpoint(""));
    }

    #[test]
    fn guarded_driver_enforces_grace_clipboard_lock_yank_and_redaction() {
        struct MockDriver {
            clicks: Cell<u32>,
            stops: Cell<u32>,
            last_clipboard_flag: Cell<bool>,
            screen_locked: Cell<bool>,
        }

        impl ComputerDriver for MockDriver {
            fn observe(&self, include_clipboard: bool) -> Result<Observation, String> {
                self.last_clipboard_flag.set(include_clipboard);
                Ok(Observation {
                    active_window: "Mail - jordan@osmund.uk".into(),
                    screen_locked: self.screen_locked.get(),
                    elements: vec![UiElement {
                        id: "btn-1".into(),
                        role: "button".into(),
                        label: "Copy ghp_secret999".into(),
                    }],
                })
            }
            fn click(&self, _target: &str, _double: bool) -> Result<(), String> {
                self.clicks.set(self.clicks.get() + 1);
                Ok(())
            }
            fn type_text(
                &self,
                _target: Option<&str>,
                _text: &str,
                _submit: bool,
            ) -> Result<(), String> {
                Ok(())
            }
            fn press_key(&self, _combo: &str) -> Result<(), String> {
                Ok(())
            }
            fn stop(&self) -> Result<(), String> {
                self.stops.set(self.stops.get() + 1);
                Ok(())
            }
        }

        let driver = MockDriver {
            clicks: Cell::new(0),
            stops: Cell::new(0),
            last_clipboard_flag: Cell::new(true),
            screen_locked: Cell::new(false),
        };
        let mut guarded = GuardedComputerDriver::new(driver, SafetyPolicy::default());

        // Observe denies clipboard by default and redacts PII
        let obs = guarded.observe(true).unwrap();
        assert!(!guarded.inner().last_clipboard_flag.get());
        assert_eq!(obs.active_window, "Mail - <REDACTED_EMAIL>");
        assert_eq!(obs.elements[0].label, "Copy <REDACTED_SECRET>");

        // Unarmed click is blocked with mandatory 2500ms grace countdown
        assert_eq!(
            guarded.click(1000, "btn-1", false, false),
            Err(GuardError::Blocked(BlockReason::GraceCountdownRequired {
                duration_ms: DEFAULT_TAKEOVER_GRACE_MS
            }))
        );
        assert_eq!(guarded.inner().clicks.get(), 0);

        // Arming allows normal input, blocks sensitive input without confirmation
        guarded.gate_mut().mark_armed(1000);
        assert!(guarded.click(1001, "btn-1", false, false).is_ok());
        assert_eq!(guarded.inner().clicks.get(), 1);
        assert_eq!(
            guarded.type_text(1002, Some("pwd"), "secret", true, true),
            Err(GuardError::Blocked(
                BlockReason::SensitiveConfirmationRequired
            ))
        );

        // Mouse yank cancels immediately and stops driver/HUD
        assert!(guarded.on_mouse_yank().unwrap());
        assert_eq!(guarded.inner().stops.get(), 1);
        assert_eq!(
            guarded.press_key(1003, "Return", false),
            Err(GuardError::Blocked(BlockReason::Aborted(
                CancelReason::MouseMoved
            )))
        );

        // Observing a locked screen automatically disarms and pauses control
        guarded.gate_mut().mark_armed(2000);
        guarded.inner().screen_locked.set(true);
        let locked_obs = guarded.observe(false).unwrap();
        assert!(locked_obs.screen_locked);
        assert_eq!(
            guarded.gate().aborted_reason(),
            Some(CancelReason::ScreenLocked)
        );
        assert_eq!(
            guarded.click(2001, "btn-1", false, false),
            Err(GuardError::Blocked(BlockReason::ScreenLocked))
        );

        // Stop always succeeds and clears abort state
        assert!(guarded.stop().is_ok());
        assert_eq!(guarded.gate().aborted_reason(), None);
        assert_eq!(guarded.inner().stops.get(), 2);
    }

    #[test]
    fn mcp_contract_json_matches_rust_constants() {
        let contract = include_str!("../../../mcp-spec/osmund-mcp-contract.json");
        assert!(contract.contains(&format!("\"schema_version\": \"{MCP_SCHEMA_VERSION}\"")));
        assert!(contract.contains(&format!("\"takeover_grace_ms\": {DEFAULT_TAKEOVER_GRACE_MS}")));
        assert!(contract.contains(&format!("\"loopback_only_cdp\": \"{LOOPBACK_CDP_HOST}\"")));
        assert!(contract.contains(&format!("\"{OSMUND_LOCAL_SERVER}\"")));
        assert!(contract.contains(&format!("\"legacy_alias\": \"{OSMUND_LOCAL_LEGACY_ALIAS}\"")));
        assert!(contract.contains(&format!("\"{OSMUND_COMPUTER_SERVER}\"")));
        assert!(contract.contains(&format!("\"legacy_alias\": \"{OSMUND_COMPUTER_LEGACY_ALIAS}\"")));

        for ver in SUPPORTED_PROTOCOL_VERSIONS {
            assert!(is_supported_protocol_version(ver));
            assert!(contract.contains(&format!("\"{ver}\"")));
        }
        assert!(!is_supported_protocol_version("1999-01-01"));

        for tool in OSMUND_LOCAL_TOOLS {
            assert!(contract.contains(&format!("\"{tool}\"")), "missing {tool}");
        }
        for tool in OSMUND_COMPUTER_TOOLS {
            assert!(contract.contains(&format!("\"{tool}\"")), "missing {tool}");
        }
    }

    #[test]
    fn static_mcp_tool_dispatch_rejects_unregistered_tools() {
        struct MockLocalServer;
        impl McpToolProvider for MockLocalServer {
            fn server_name(&self) -> &'static str {
                OSMUND_LOCAL_SERVER
            }
            fn tool_names(&self) -> Vec<&'static str> {
                OSMUND_LOCAL_TOOLS.to_vec()
            }
            fn call_tool(&self, name: &str, _args_json: &str) -> Result<String, String> {
                Ok(format!("{{\"tool\":\"{name}\",\"ok\":true}}"))
            }
        }

        let server = MockLocalServer;
        let ok = dispatch_mcp_tool(&server, "obuntu_system_health", "{}").unwrap();
        assert!(ok.contains("obuntu_system_health"));
        let err = dispatch_mcp_tool(&server, "shell_exec_backdoor", "{}").unwrap_err();
        assert!(err.contains("unknown MCP tool"));
    }
}

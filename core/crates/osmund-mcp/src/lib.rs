//! `osmund-mcp`: shared human-first Computer Use safety gates (`takeover_grace_ms = 2500`,
//! mouse-yank override, lock-screen pause) and OS-agnostic `ComputerDriver` / `McpToolProvider` traits.

pub const DEFAULT_TAKEOVER_GRACE_MS: u64 = 2500;
pub const MAX_TAKEOVER_GRACE_MS: u64 = 10_000;
pub const DEFAULT_IDLE_REARM_SECS: u64 = 30;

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
    pub fn with_grace_ms(mut self, ms: u64) -> Self {
        self.takeover_grace_ms = ms.min(MAX_TAKEOVER_GRACE_MS);
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CancelReason {
    MouseMoved,
    EscapeDoublePress,
    HudStopClicked,
    ScreenLocked,
}

/// Shared session arming & grace-countdown gate used identically on Linux & Windows.
#[derive(Debug, Clone)]
pub struct TakeoverGate {
    policy: SafetyPolicy,
    armed_at_unix: Option<u64>,
    aborted: Option<CancelReason>,
}

impl TakeoverGate {
    pub fn new(policy: SafetyPolicy) -> Self {
        Self {
            policy,
            armed_at_unix: None,
            aborted: None,
        }
    }

    pub fn policy(&self) -> &SafetyPolicy {
        &self.policy
    }

    /// Returns whether the pre-takeover grace countdown must run before physical input.
    pub fn requires_grace_countdown(&self, now_unix: u64) -> bool {
        if self.policy.takeover_grace_ms == 0 {
            return false;
        }
        match self.armed_at_unix {
            None => true,
            Some(ts) => now_unix.saturating_sub(ts) > self.policy.idle_rearm_secs,
        }
    }

    pub fn mark_armed(&mut self, now_unix: u64) {
        self.armed_at_unix = Some(now_unix);
        self.aborted = None;
    }

    pub fn cancel(&mut self, reason: CancelReason) {
        self.armed_at_unix = None;
        self.aborted = Some(reason);
    }

    pub fn stop_and_rearm(&mut self) {
        self.armed_at_unix = None;
        self.aborted = None;
    }

    pub fn aborted_reason(&self) -> Option<CancelReason> {
        self.aborted
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiElement {
    pub id: String,
    pub role: String,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Observation {
    pub active_window: String,
    pub screen_locked: bool,
    pub elements: Vec<UiElement>,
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

/// Canonical MCP server tool registry trait (`osmund-local` and `osmund-computer`).
pub trait McpToolProvider {
    fn server_name(&self) -> &'static str;
    fn tool_names(&self) -> Vec<&'static str>;
    fn call_tool(&self, name: &str, args_json: &str) -> Result<String, String>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grace_countdown_arms_bursts_and_rearms_on_idle_or_stop() {
        let mut gate = TakeoverGate::new(SafetyPolicy::default());
        assert_eq!(gate.policy().takeover_grace_ms, 2500);
        assert!(gate.requires_grace_countdown(1000));

        gate.mark_armed(1000);
        assert!(!gate.requires_grace_countdown(1010));
        assert!(gate.requires_grace_countdown(1031));

        gate.mark_armed(2000);
        gate.cancel(CancelReason::MouseMoved);
        assert_eq!(gate.aborted_reason(), Some(CancelReason::MouseMoved));
        assert!(gate.requires_grace_countdown(2001));

        gate.stop_and_rearm();
        assert_eq!(gate.aborted_reason(), None);
        assert!(gate.requires_grace_countdown(2002));
    }

    #[test]
    fn grace_ms_clamps_at_max() {
        let policy = SafetyPolicy::default().with_grace_ms(99_999);
        assert_eq!(policy.takeover_grace_ms, MAX_TAKEOVER_GRACE_MS);
    }
}

//! Wayland/AT-SPI2/`waypilot-core` desktop driver implementing `osmund_mcp::ComputerDriver`
//! with full shared `TakeoverGate` safety enforcement, loopback-only CDP validation,
//! and zero-PII output redaction.

use std::cell::RefCell;

use osmund_core::redact_pii;
use osmund_mcp::{
    is_loopback_cdp_endpoint, BlockReason, CancelReason, ComputerDriver, GateDecision, Observation,
    SafetyPolicy, TakeoverGate, UiElement,
};

/// Wayland/AT-SPI2/`waypilot-core` desktop automation driver guarded by `TakeoverGate`.
pub struct WaypilotDriver {
    gate: RefCell<TakeoverGate>,
    screen_locked: RefCell<bool>,
    now_unix: RefCell<u64>,
    active_window: RefCell<String>,
    recorded_actions: RefCell<Vec<String>>,
}

impl WaypilotDriver {
    pub fn new(policy: SafetyPolicy) -> Self {
        Self {
            gate: RefCell::new(TakeoverGate::new(policy)),
            screen_locked: RefCell::new(false),
            now_unix: RefCell::new(1_000),
            active_window: RefCell::new("hyprland".into()),
            recorded_actions: RefCell::new(Vec::new()),
        }
    }

    pub fn set_clock(&self, now_unix: u64) {
        *self.now_unix.borrow_mut() = now_unix;
    }

    pub fn set_active_window(&self, title: impl Into<String>) {
        *self.active_window.borrow_mut() = title.into();
    }

    pub fn set_screen_locked(&self, locked: bool) {
        *self.screen_locked.borrow_mut() = locked;
        if locked {
            self.gate.borrow_mut().on_lock_screen();
        }
    }

    pub fn on_mouse_yank(&self) -> bool {
        self.gate.borrow_mut().on_mouse_yank()
    }

    pub fn arm(&self, now_unix: u64) {
        *self.now_unix.borrow_mut() = now_unix;
        self.gate.borrow_mut().mark_armed(now_unix);
    }

    pub fn cancel(&self, reason: CancelReason) {
        self.gate.borrow_mut().cancel(reason);
    }

    pub fn gate_decision(&self, sensitive: bool) -> GateDecision {
        let gate = self.gate.borrow();
        let now = *self.now_unix.borrow();
        if !gate.policy().allow_mcp_control {
            return GateDecision::Blocked(BlockReason::McpControlDisabled);
        }
        if *self.screen_locked.borrow() && gate.policy().pause_on_lock_screen {
            return GateDecision::Blocked(BlockReason::ScreenLocked);
        }
        if let Some(reason) = gate.aborted_reason() {
            return GateDecision::Blocked(BlockReason::Aborted(reason));
        }
        if sensitive && gate.policy().require_confirm_sensitive {
            return GateDecision::RequireConfirmation;
        }
        if gate.requires_grace_countdown(now) {
            return GateDecision::RequireGraceCountdown {
                duration_ms: gate.policy().takeover_grace_ms,
            };
        }
        GateDecision::Allow
    }

    pub fn recorded_actions(&self) -> Vec<String> {
        self.recorded_actions.borrow().clone()
    }

    /// Validates a browser Chrome DevTools Protocol endpoint strictly against loopback-only rules.
    pub fn connect_browser_cdp(&self, endpoint: &str) -> Result<(), String> {
        if !is_loopback_cdp_endpoint(endpoint) {
            return Err(format!(
                "refused non-loopback CDP endpoint: {}",
                redact_pii(endpoint)
            ));
        }
        self.ensure_safe_input(false)?;
        self.recorded_actions
            .borrow_mut()
            .push(format!("waypilot:cdp:{endpoint}"));
        Ok(())
    }

    fn ensure_safe_input(&self, sensitive: bool) -> Result<(), String> {
        match self.gate_decision(sensitive) {
            GateDecision::Allow => {
                let now = *self.now_unix.borrow();
                self.gate.borrow_mut().touch_activity(now);
                Ok(())
            }
            GateDecision::RequireGraceCountdown { duration_ms } => Err(format!(
                "pre-takeover grace countdown required ({duration_ms} ms) before physical input"
            )),
            GateDecision::RequireConfirmation => {
                Err("explicit human confirmation required for sensitive action".into())
            }
            GateDecision::Blocked(reason) => Err(format!("blocked by safety gate: {reason:?}")),
        }
    }
}

impl ComputerDriver for WaypilotDriver {
    fn observe(&self, include_clipboard: bool) -> Result<Observation, String> {
        let gate = self.gate.borrow();
        if include_clipboard && !gate.policy().allow_clipboard_read {
            return Err("clipboard read disabled by safety policy".into());
        }
        let active_window = redact_pii(&self.active_window.borrow());
        let elements = vec![UiElement {
            id: "wl-root".into(),
            role: "desktop".into(),
            label: active_window.clone(),
        }];
        Ok(Observation {
            active_window,
            screen_locked: *self.screen_locked.borrow(),
            elements,
        })
    }

    fn click(&self, target: &str, double: bool) -> Result<(), String> {
        self.ensure_safe_input(false)?;
        let kind = if double { "double-click" } else { "click" };
        self.recorded_actions
            .borrow_mut()
            .push(format!("waypilot:{kind}:{}", redact_pii(target)));
        Ok(())
    }

    fn type_text(&self, target: Option<&str>, text: &str, submit: bool) -> Result<(), String> {
        self.ensure_safe_input(false)?;
        self.recorded_actions.borrow_mut().push(format!(
            "waypilot:type:{}:{}:submit={submit}",
            target.map(redact_pii).unwrap_or_else(|| "focused".into()),
            text.len()
        ));
        Ok(())
    }

    fn press_key(&self, combo: &str) -> Result<(), String> {
        self.ensure_safe_input(false)?;
        self.recorded_actions
            .borrow_mut()
            .push(format!("waypilot:key:{combo}"));
        Ok(())
    }

    fn stop(&self) -> Result<(), String> {
        self.gate.borrow_mut().stop_and_rearm();
        self.recorded_actions
            .borrow_mut()
            .push("waypilot:stop".into());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enforces_grace_countdown_idle_rearm_yank_lock_and_cdp_loopback() {
        let driver = WaypilotDriver::new(SafetyPolicy::default());

        // Unarmed driver requires grace countdown before physical input
        assert!(matches!(
            driver.gate_decision(false),
            GateDecision::RequireGraceCountdown { duration_ms: 2500 }
        ));
        assert!(driver.click("btn-save", false).is_err());

        // Arming allows burst input within 30s idle window
        driver.arm(1000);
        driver.set_clock(1010);
        driver.click("btn-save", false).unwrap();
        driver.type_text(Some("search"), "osmund", true).unwrap();
        driver.press_key("Super+Space").unwrap();

        // Idle timeout (>30s after last activity at 1010) forces re-arm
        driver.set_clock(1042);
        assert!(driver.click("btn-save", false).is_err());

        // Mouse yank aborts immediately
        driver.arm(2000);
        assert!(driver.on_mouse_yank());
        assert!(driver.click("btn-save", false).is_err());

        // Lock screen pauses & disarms
        driver.arm(3000);
        driver.set_screen_locked(true);
        assert!(driver.click("btn-save", false).is_err());
        driver.set_screen_locked(false);
        driver.stop().unwrap();
        driver.arm(3010);

        // Loopback-only CDP enforcement
        assert!(driver.connect_browser_cdp("http://192.168.1.50:9222").is_err());
        assert!(driver.connect_browser_cdp("ws://127.0.0.1:9222/devtools/browser").is_ok());

        // Clipboard read denied by default policy; PII redacted from observation
        driver.set_active_window("Mail - alice@osmund.uk ghp_secret123");
        assert!(driver.observe(true).is_err());
        let obs = driver.observe(false).unwrap();
        assert!(!obs.active_window.contains("alice@osmund.uk"));
        assert!(!obs.active_window.contains("ghp_secret123"));
    }
}

#![forbid(unsafe_code)]
//! Human-first Mobile Computer Use driver (`osmund-mcp`) with `TakeoverGate`
//! (`takeover_grace_ms = 2500`, physical touch-yank override, lock-screen pause,
//! and unconditional hard block on payment / banking / NFC windows).

use std::cell::RefCell;

use osmund_mcp::{CancelReason, ComputerDriver, Observation, SafetyPolicy, TakeoverGate};

/// Mobile touch driver implementing `osmund_mcp::ComputerDriver` with strict payment UI isolation.
pub struct MobileTouchDriver {
    device_codename: String,
    gate: RefCell<TakeoverGate>,
    screen_locked: RefCell<bool>,
    payment_ui_active: RefCell<bool>,
    active_app: RefCell<String>,
    recorded_actions: RefCell<Vec<String>>,
}

impl MobileTouchDriver {
    pub fn new(device_codename: impl Into<String>, policy: SafetyPolicy) -> Self {
        Self {
            device_codename: device_codename.into(),
            gate: RefCell::new(TakeoverGate::new(policy)),
            screen_locked: RefCell::new(false),
            payment_ui_active: RefCell::new(false),
            active_app: RefCell::new("osmund-shell".into()),
            recorded_actions: RefCell::new(Vec::new()),
        }
    }

    pub fn arm(&self, now_unix: u64) {
        self.gate.borrow_mut().mark_armed(now_unix);
    }

    pub fn set_screen_locked(&self, locked: bool) {
        *self.screen_locked.borrow_mut() = locked;
        if locked {
            self.gate.borrow_mut().cancel(CancelReason::ScreenLocked);
        }
    }

    /// Physical finger touch cancels autonomous input immediately (mobile equivalent of mouse-yank).
    pub fn on_physical_touch_interrupt(&self) {
        self.gate.borrow_mut().cancel(CancelReason::MouseMoved);
    }

    pub fn set_active_app(&self, app_id: impl Into<String>) {
        let app = app_id.into();
        let is_sensitive = is_payment_or_banking_surface(&app);
        *self.payment_ui_active.borrow_mut() = is_sensitive;
        *self.active_app.borrow_mut() = app;
    }

    pub fn set_payment_ui_active(&self, active: bool) {
        *self.payment_ui_active.borrow_mut() = active;
    }

    pub fn recorded_actions(&self) -> Vec<String> {
        self.recorded_actions.borrow().clone()
    }

    fn ensure_safe_touch(&self) -> Result<(), String> {
        let gate = self.gate.borrow();
        if !gate.policy().allow_mcp_control {
            return Err("MCP mobile touch control disabled by safety policy".into());
        }
        if *self.screen_locked.borrow() && gate.policy().pause_on_lock_screen {
            return Err("paused while phone screen is locked".into());
        }
        if *self.payment_ui_active.borrow() {
            return Err(
                "hard-blocked: MCP automation is forbidden while payment/banking/NFC UI is active"
                    .into(),
            );
        }
        if let Some(reason) = gate.aborted_reason() {
            return Err(format!("aborted by safety gate: {reason:?}"));
        }
        Ok(())
    }
}

/// Detects payment, wallet, NFC, or banking UI surfaces where AI input must ALWAYS be blocked.
pub fn is_payment_or_banking_surface(app_id: &str) -> bool {
    let lower = app_id.to_ascii_lowercase();
    const PROTECTED_MARKERS: [&str; 12] = [
        "osmund-payment",
        "curve",
        "wallet",
        "monzo",
        "starling",
        "nationwide",
        "barclays",
        "natwest",
        "hsbc",
        "lloyds",
        "revolut",
        "chase",
    ];
    PROTECTED_MARKERS.iter().any(|m| lower.contains(m))
}

impl ComputerDriver for MobileTouchDriver {
    fn observe(&self, _include_clipboard: bool) -> Result<Observation, String> {
        let active_window = if *self.payment_ui_active.borrow() {
            "<REDACTED_PAYMENT_SURFACE>".to_string()
        } else {
            format!("{}:{}", self.device_codename, self.active_app.borrow())
        };
        Ok(Observation {
            active_window,
            screen_locked: *self.screen_locked.borrow(),
            elements: Vec::new(),
        })
    }

    fn click(&self, target: &str, double: bool) -> Result<(), String> {
        self.ensure_safe_touch()?;
        let kind = if double { "double-tap" } else { "tap" };
        self.recorded_actions
            .borrow_mut()
            .push(format!("mobile:{kind}:{target}"));
        Ok(())
    }

    fn type_text(&self, target: Option<&str>, text: &str, submit: bool) -> Result<(), String> {
        self.ensure_safe_touch()?;
        self.recorded_actions.borrow_mut().push(format!(
            "mobile:type:{}:{}:submit={submit}",
            target.unwrap_or("focused"),
            text.len()
        ));
        Ok(())
    }

    fn press_key(&self, combo: &str) -> Result<(), String> {
        self.ensure_safe_touch()?;
        self.recorded_actions
            .borrow_mut()
            .push(format!("mobile:key:{combo}"));
        Ok(())
    }

    fn stop(&self) -> Result<(), String> {
        self.gate.borrow_mut().stop_and_rearm();
        self.recorded_actions
            .borrow_mut()
            .push("mobile:stop".into());
        Ok(())
    }
}

#![forbid(unsafe_code)]

use osmund_mcp::{
    BlockReason, CancelReason, ComputerDriver, GateDecision, GuardError, GuardedComputerDriver,
    Observation, SafetyPolicy, TakeoverGate, UiElement, DEFAULT_IDLE_REARM_SECS,
    DEFAULT_TAKEOVER_GRACE_MS, MAX_TAKEOVER_GRACE_MS,
};
use std::cell::Cell;

struct RecordingDriver {
    fail_inputs: Cell<bool>,
    observe_calls: Cell<u32>,
    click_calls: Cell<u32>,
    type_calls: Cell<u32>,
    key_calls: Cell<u32>,
    stop_calls: Cell<u32>,
}

impl RecordingDriver {
    fn new() -> Self {
        Self {
            fail_inputs: Cell::new(false),
            observe_calls: Cell::new(0),
            click_calls: Cell::new(0),
            type_calls: Cell::new(0),
            key_calls: Cell::new(0),
            stop_calls: Cell::new(0),
        }
    }
}

impl ComputerDriver for RecordingDriver {
    fn observe(&self, _include_clipboard: bool) -> Result<Observation, String> {
        self.observe_calls.set(self.observe_calls.get() + 1);
        Ok(Observation {
            active_window: "Terminal - /home/alice/project".into(),
            screen_locked: false,
            elements: vec![UiElement {
                id: "input-0".into(),
                role: "textbox".into(),
                label: "token=sk-live-secret".into(),
            }],
        })
    }

    fn click(&self, _target: &str, _double: bool) -> Result<(), String> {
        self.click_calls.set(self.click_calls.get() + 1);
        if self.fail_inputs.get() {
            return Err("synthetic click failure".into());
        }
        Ok(())
    }

    fn type_text(
        &self,
        _target: Option<&str>,
        _text: &str,
        _submit: bool,
    ) -> Result<(), String> {
        self.type_calls.set(self.type_calls.get() + 1);
        if self.fail_inputs.get() {
            return Err("synthetic type failure".into());
        }
        Ok(())
    }

    fn press_key(&self, _combo: &str) -> Result<(), String> {
        self.key_calls.set(self.key_calls.get() + 1);
        if self.fail_inputs.get() {
            return Err("synthetic key failure".into());
        }
        Ok(())
    }

    fn stop(&self) -> Result<(), String> {
        self.stop_calls.set(self.stop_calls.get() + 1);
        Ok(())
    }
}

#[test]
fn takeover_gate_handles_u64_max_zero_rearm_and_all_cancel_reasons() {
    let mut gate = TakeoverGate::new(SafetyPolicy::default());
    gate.mark_armed(u64::MAX);
    assert!(gate.is_armed(u64::MAX));
    assert!(!gate.requires_grace_countdown(u64::MAX));
    // Clock rollback from u64::MAX must fail safe
    assert!(!gate.is_armed(u64::MAX - 1));
    assert!(gate.requires_grace_countdown(u64::MAX - 1));

    // All four CancelReason variants disarm and block until re-armed
    for reason in [
        CancelReason::MouseMoved,
        CancelReason::EscapeDoublePress,
        CancelReason::HudStopClicked,
        CancelReason::ScreenLocked,
    ] {
        gate.mark_armed(100);
        gate.cancel(reason);
        assert_eq!(gate.aborted_reason(), Some(reason));
        assert_eq!(
            gate.evaluate(100, false, false),
            GateDecision::Blocked(BlockReason::Aborted(reason))
        );
        gate.stop_and_rearm();
        assert_eq!(gate.aborted_reason(), None);
        assert_eq!(
            gate.evaluate(100, false, false),
            GateDecision::RequireGraceCountdown {
                duration_ms: DEFAULT_TAKEOVER_GRACE_MS
            }
        );
    }

    // Zero idle_rearm_secs expires as soon as the clock advances by 1 second
    let mut strict_idle = TakeoverGate::new(SafetyPolicy::default().with_idle_rearm_secs(0));
    strict_idle.mark_armed(500);
    assert!(!strict_idle.requires_grace_countdown(500));
    assert!(strict_idle.requires_grace_countdown(501));

    // Zero grace still honours abort state
    let mut zero_grace = TakeoverGate::new(SafetyPolicy::default().with_grace_ms(0));
    zero_grace.cancel(CancelReason::EscapeDoublePress);
    assert_eq!(
        zero_grace.evaluate(500, false, false),
        GateDecision::Blocked(BlockReason::Aborted(CancelReason::EscapeDoublePress))
    );

    // Extreme grace & rearm values clamp cleanly
    let maxed = SafetyPolicy::default()
        .with_grace_ms(u64::MAX)
        .with_idle_rearm_secs(u64::MAX);
    assert_eq!(maxed.takeover_grace_ms, MAX_TAKEOVER_GRACE_MS);
    let mut maxed_gate = TakeoverGate::new(maxed);
    maxed_gate.mark_armed(0);
    assert!(maxed_gate.is_armed(u64::MAX));
    assert_eq!(DEFAULT_IDLE_REARM_SECS, 30);
}

#[test]
fn guarded_driver_blocks_when_disabled_extends_active_bursts_and_surfaces_driver_errors() {
    let disabled_policy = SafetyPolicy {
        allow_mcp_control: false,
        ..SafetyPolicy::default()
    };
    let mut disabled = GuardedComputerDriver::new(RecordingDriver::new(), disabled_policy);
    assert_eq!(
        disabled.observe(false),
        Err(GuardError::Blocked(BlockReason::McpControlDisabled))
    );
    assert_eq!(disabled.inner().observe_calls.get(), 0);

    let mut guarded = GuardedComputerDriver::new(RecordingDriver::new(), SafetyPolicy::default());
    let obs = guarded.observe(false).unwrap();
    assert_eq!(obs.active_window, "Terminal - /home/<REDACTED_USER>/project");
    assert_eq!(obs.elements[0].label, "token=<REDACTED_SECRET>");

    // Active burst extends arming window via touch_activity
    guarded.gate_mut().mark_armed(1000);
    assert!(guarded.click(1020, "btn", false, false).is_ok());
    assert!(guarded.type_text(1045, Some("input-0"), "hi", true, false).is_ok());
    assert!(guarded.press_key(1070, "Ctrl+S", false).is_ok());
    assert_eq!(guarded.inner().click_calls.get(), 1);
    assert_eq!(guarded.inner().type_calls.get(), 1);
    assert_eq!(guarded.inner().key_calls.get(), 1);

    // 31 seconds after last touch (1070 -> 1101), burst expires and requires grace countdown again
    assert_eq!(
        guarded.press_key(1101, "Return", false),
        Err(GuardError::Blocked(BlockReason::GraceCountdownRequired {
            duration_ms: DEFAULT_TAKEOVER_GRACE_MS
        }))
    );

    // Driver errors propagate as GuardError::Driver
    guarded.gate_mut().mark_armed(2000);
    guarded.inner().fail_inputs.set(true);
    assert_eq!(
        guarded.click(2001, "btn", true, false),
        Err(GuardError::Driver("synthetic click failure".into()))
    );
}

#[test]
#[ignore = "run with `cargo test --release -- --ignored --nocapture` to print hot-path throughput"]
fn bench_takeover_gate_and_guarded_driver_zero_dyn() {
    use std::hint::black_box;
    use std::time::Instant;

    let mut gate = TakeoverGate::new(SafetyPolicy::default());
    gate.mark_armed(10_000);
    let iters: u64 = 10_000_000;
    let start = Instant::now();
    let mut allowed = 0u64;
    for i in 0..iters {
        let decision = gate.evaluate(black_box(10_000 + (i & 15)), black_box(false), black_box(false));
        if decision == GateDecision::Allow {
            allowed += 1;
        }
    }
    let gate_elapsed = start.elapsed();
    let gate_ns = gate_elapsed.as_nanos() as f64 / iters as f64;
    assert_eq!(allowed, iters);

    let mut guarded = GuardedComputerDriver::new(RecordingDriver::new(), SafetyPolicy::default());
    guarded.gate_mut().mark_armed(10_000);
    let click_iters: u64 = 5_000_000;
    let start_click = Instant::now();
    for i in 0..click_iters {
        guarded
            .click(
                black_box(10_000 + (i >> 18)),
                black_box("btn"),
                false,
                false,
            )
            .unwrap();
    }
    let click_elapsed = start_click.elapsed();
    let click_ns = click_elapsed.as_nanos() as f64 / click_iters as f64;
    assert_eq!(guarded.inner().click_calls.get(), click_iters as u32);
    eprintln!(
        "[bench osmund-mcp] TakeoverGate::evaluate: {gate_ns:.2} ns/op ({iters} iters in {:?}); GuardedComputerDriver::click: {click_ns:.2} ns/op ({click_iters} iters in {:?})",
        gate_elapsed, click_elapsed
    );
}

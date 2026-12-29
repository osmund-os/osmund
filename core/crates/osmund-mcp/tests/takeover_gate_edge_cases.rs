#![forbid(unsafe_code)]

use osmund_mcp::{
    classify_sensitive_action, render_mcp_server_entry_json, tool_descriptor, BlockReason,
    CancelReason, ComputerDriver, GateDecision, GuardError, GuardedComputerDriver, HudPausedReason,
    HudSnapshot, HudStatus, McpJsonRpcServer, McpToolProvider, Observation, SafetyPolicy,
    SensitiveCategory, TakeoverCountdown, TakeoverGate, UiElement, DEFAULT_IDLE_REARM_SECS,
    DEFAULT_TAKEOVER_GRACE_MS, JSONRPC_INVALID_PARAMS, JSONRPC_METHOD_NOT_FOUND,
    JSONRPC_PARSE_ERROR, MAX_TAKEOVER_GRACE_MS, OSMUND_COMPUTER_TOOLS, OSMUND_LOCAL_SERVER,
    OSMUND_LOCAL_TOOLS,
};
use std::cell::Cell;
use std::io::Cursor;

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
fn takeover_countdown_and_hud_snapshot_match_quickshell_overlay_contract() {
    let mut cd = TakeoverCountdown::start(10_000, DEFAULT_TAKEOVER_GRACE_MS);
    assert_eq!(cd.duration_ms(), 2500);
    assert_eq!(cd.remaining_ms(10_000), 2500);
    assert_eq!(cd.remaining_ms(11_000), 1500);
    assert!(!cd.is_complete(12_499));
    assert!(cd.is_complete(12_500));
    // Clock rollback must never complete countdown prematurely
    assert_eq!(cd.remaining_ms(9_999), 2500);
    assert!(!cd.is_complete(9_999));

    cd.cancel(CancelReason::MouseMoved);
    assert_eq!(cd.cancelled_reason(), Some(CancelReason::MouseMoved));
    assert!(!cd.is_complete(99_999));

    // HUD states serialize exact ComputerOverlay.qml fields and redact PII
    let idle = HudSnapshot::idle().to_json();
    assert!(idle.contains("\"active\":false"));
    assert!(idle.contains("\"status\":\"idle\""));

    let banner = HudSnapshot::countdown(
        1500,
        2500,
        "Clicking button for alice@osmund.uk",
        "Claude (ghp_tok123)",
        4242,
        1_700_000_000,
    )
    .to_json();
    assert!(banner.contains("\"status\":\"paused\""));
    assert!(banner.contains("\"paused_reason\":\"takeover\""));
    assert!(banner.contains("\"grace_remaining_ms\":1500"));
    assert!(banner.contains("\"grace_total_ms\":2500"));
    assert!(banner.contains("<REDACTED_EMAIL>"));
    assert!(banner.contains("<REDACTED_SECRET>"));
    assert!(!banner.contains("alice@osmund.uk"));
    assert!(!banner.contains("ghp_tok123"));

    let active = HudSnapshot::active("Opening settings", "OSmund AI", 2, 5, 4242, 1_700_000_001);
    assert_eq!(active.status, HudStatus::Active);
    assert!(active.to_json().contains("\"step\":2,\"max_steps\":5"));

    let locked = HudSnapshot::paused(
        HudPausedReason::Locked,
        "Screen locked",
        "OSmund AI",
        4242,
        1_700_000_002,
    );
    assert!(locked.to_json().contains("\"paused_reason\":\"locked\""));

    let aborted = HudSnapshot::aborted(CancelReason::MouseMoved, "OSmund AI", 4242, 1_700_000_003);
    let aborted_json = aborted.to_json();
    assert!(aborted_json.contains("\"status\":\"aborted\""));
    assert!(aborted_json.contains("\"paused_reason\":\"takeover\""));
}

#[test]
fn sensitive_action_classifier_gates_high_impact_actions_without_censoring_benign_text() {
    assert_eq!(
        classify_sensitive_action("computer_type_secret", "{}"),
        Some(SensitiveCategory::SecretTool)
    );
    assert_eq!(
        classify_sensitive_action("computer_type", r#"{"text":"sudo apt remove ufw"}"#),
        Some(SensitiveCategory::PrivilegeEscalation)
    );
    assert_eq!(
        classify_sensitive_action("computer_type", r#"{"text":"ufw disable"}"#),
        Some(SensitiveCategory::SecurityPolicyTamper)
    );
    assert_eq!(
        classify_sensitive_action("computer_type", r#"{"text":"rm -rf /"}"#),
        Some(SensitiveCategory::DestructiveCommand)
    );
    assert_eq!(
        classify_sensitive_action("computer_type", r#"{"target":"password input","text":"abc"}"#),
        Some(SensitiveCategory::CredentialEntry)
    );
    // Benign lawful speech/code must never be falsely flagged
    assert_eq!(
        classify_sensitive_action(
            "computer_type",
            r#"{"target":"editor","text":"Hello from Britain — writing Rust code."}"#
        ),
        None
    );
}

#[test]
fn jsonrpc_mcp_server_handles_ndjson_content_length_negotiation_and_redaction() {
    struct MockServer;
    impl McpToolProvider for MockServer {
        fn server_name(&self) -> &'static str {
            OSMUND_LOCAL_SERVER
        }
        fn tool_names(&self) -> Vec<&'static str> {
            OSMUND_LOCAL_TOOLS.to_vec()
        }
        fn call_tool(&self, name: &str, args_json: &str) -> Result<String, String> {
            if name == "obuntu_state" {
                Ok(format!("state ok user=alice@osmund.uk token=ghp_abc123 args={args_json}"))
            } else {
                Err("simulated tool failure for bob@osmund.uk".into())
            }
        }
    }

    let server = McpJsonRpcServer::new(MockServer);

    // 1. Initialize negotiates supported protocol version
    let init = server
        .handle_message(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26"}}"#)
        .unwrap();
    assert!(init.contains("\"protocolVersion\":\"2025-03-26\""));
    assert!(init.contains("\"name\":\"osmund-local\""));

    // 2. Notification produces no response
    assert!(server
        .handle_message(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#)
        .is_none());

    // 3. Ping & tools/list
    assert_eq!(
        server.handle_message(r#"{"jsonrpc":"2.0","id":"p1","method":"ping"}"#).unwrap(),
        r#"{"jsonrpc":"2.0","id":"p1","result":{}}"#
    );
    let list = server
        .handle_message(r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#)
        .unwrap();
    for tool in OSMUND_LOCAL_TOOLS {
        assert!(list.contains(&format!("\"name\":\"{tool}\"")));
        let desc = tool_descriptor(tool).expect("every local tool must have a descriptor");
        assert_eq!(desc.name, tool);
        assert!(list.contains(desc.description));
        assert!(list.contains("\"readOnlyHint\":"));
    }
    for tool in OSMUND_COMPUTER_TOOLS {
        let desc = tool_descriptor(tool).expect("every computer tool must have a descriptor");
        assert_eq!(desc.name, tool);
        assert!(!desc.description.is_empty());
    }
    assert!(tool_descriptor("nonexistent_tool").is_none());

    // Zero-bloat stack layout assertions
    assert_eq!(std::mem::size_of::<CancelReason>(), 1);
    assert_eq!(std::mem::size_of::<HudStatus>(), 1);
    assert_eq!(std::mem::size_of::<HudPausedReason>(), 1);
    assert_eq!(std::mem::size_of::<SensitiveCategory>(), 1);
    assert!(std::mem::size_of::<TakeoverCountdown>() <= 32);
    assert!(std::mem::size_of::<TakeoverGate>() <= 64);

    // 4. tools/call redacts PII in output & error paths, rejects unknown tools
    let call_ok = server
        .handle_message(r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"obuntu_state","arguments":{"verbose":true}}}"#)
        .unwrap();
    assert!(call_ok.contains("\"isError\":false"));
    assert!(call_ok.contains("<REDACTED_EMAIL>"));
    assert!(call_ok.contains("<REDACTED_SECRET>"));
    assert!(!call_ok.contains("alice@osmund.uk"));
    assert!(!call_ok.contains("ghp_abc123"));

    let call_err = server
        .handle_message(r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"obuntu_set"}}"#)
        .unwrap();
    assert!(call_err.contains("\"isError\":true"));
    assert!(!call_err.contains("bob@osmund.uk"));

    let unknown = server
        .handle_message(r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"evil_tool"}}"#)
        .unwrap();
    assert!(unknown.contains(&format!("\"code\":{JSONRPC_METHOD_NOT_FOUND}")));

    let bad_params = server
        .handle_message(r#"{"jsonrpc":"2.0","id":6,"method":"tools/call"}"#)
        .unwrap();
    assert!(bad_params.contains(&format!("\"code\":{JSONRPC_INVALID_PARAMS}")));

    let parse_err = server.handle_message("not-json").unwrap();
    assert!(parse_err.contains(&format!("\"code\":{JSONRPC_PARSE_ERROR}")));

    // 5. Stdio transport supports both NDJSON and Content-Length framing
    let ndjson_in = "{\"jsonrpc\":\"2.0\",\"id\":10,\"method\":\"ping\"}\n{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n";
    let mut ndjson_out = Vec::new();
    let count = server
        .serve_stdio(Cursor::new(ndjson_in.as_bytes()), &mut ndjson_out)
        .unwrap();
    assert_eq!(count, 2);
    assert_eq!(
        String::from_utf8(ndjson_out).unwrap(),
        "{\"jsonrpc\":\"2.0\",\"id\":10,\"result\":{}}\n"
    );

    let body = r#"{"jsonrpc":"2.0","id":11,"method":"ping"}"#;
    let framed_in = format!("Content-Length: {}\r\n\r\n{}", body.len(), body);
    let mut framed_out = Vec::new();
    let framed_count = server
        .serve_stdio(Cursor::new(framed_in.as_bytes()), &mut framed_out)
        .unwrap();
    assert_eq!(framed_count, 1);
    let framed_text = String::from_utf8(framed_out).unwrap();
    assert!(framed_text.starts_with("Content-Length: "));
    assert!(framed_text.contains("\"id\":11"));

    // 5b. Non-ASCII multi-byte UTF-8 lines never panic on Content-Length prefix checks
    let mut utf8_out = Vec::new();
    let utf8_count = server
        .serve_stdio(Cursor::new("££££££££££££££££\n".as_bytes()), &mut utf8_out)
        .unwrap();
    assert_eq!(utf8_count, 1);
    assert!(String::from_utf8(utf8_out)
        .unwrap()
        .contains(&format!("\"code\":{JSONRPC_PARSE_ERROR}")));

    // 6. Client registration snippet
    let entry = render_mcp_server_entry_json("osmund-local", "osmund", &["mcp", "local"]);
    assert_eq!(
        entry,
        r#"{"osmund-local":{"command":"osmund","args":["mcp","local"]}}"#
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

    struct BenchServer;
    impl McpToolProvider for BenchServer {
        fn server_name(&self) -> &'static str {
            OSMUND_LOCAL_SERVER
        }
        fn tool_names(&self) -> Vec<&'static str> {
            OSMUND_LOCAL_TOOLS.to_vec()
        }
        fn call_tool(&self, _name: &str, _args_json: &str) -> Result<String, String> {
            Ok("ok".into())
        }
    }
    let rpc = McpJsonRpcServer::new(BenchServer);
    let rpc_req = r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"obuntu_state","arguments":{}}}"#;
    let rpc_iters: u64 = 100_000;
    let start_rpc = Instant::now();
    let mut rpc_bytes = 0usize;
    for _ in 0..rpc_iters {
        let resp = rpc.handle_message(black_box(rpc_req)).unwrap();
        rpc_bytes += black_box(resp.len());
    }
    let rpc_elapsed = start_rpc.elapsed();
    let rpc_ns = rpc_elapsed.as_nanos() as f64 / rpc_iters as f64;

    let sens_iters: u64 = 200_000;
    let sens_args = r#"{"target":"editor","text":"Hello from Britain — writing Rust code."}"#;
    let start_sens = Instant::now();
    let mut sens_hits = 0u64;
    for _ in 0..sens_iters {
        if classify_sensitive_action(black_box("computer_type"), black_box(sens_args)).is_some() {
            sens_hits += 1;
        }
    }
    let sens_elapsed = start_sens.elapsed();
    let sens_ns = sens_elapsed.as_nanos() as f64 / sens_iters as f64;
    assert_eq!(sens_hits, 0);

    eprintln!(
        "[bench osmund-mcp] TakeoverGate::evaluate={gate_ns:.2} ns/op; GuardedComputerDriver::click={click_ns:.2} ns/op; McpJsonRpcServer::tools/call={rpc_ns:.1} ns/op (bytes={rpc_bytes}); classify_sensitive_action={sens_ns:.1} ns/op"
    );
}

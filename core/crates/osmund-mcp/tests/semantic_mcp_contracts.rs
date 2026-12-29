#![forbid(unsafe_code)]

use osmund_mcp::{
    serve_semantic_mcp_stdio, tool_descriptor, CancelReason, McpJsonRpcServer, SafetyPolicy,
    SemanticAction, SemanticActionKind, SemanticMcpProvider, SemanticNode, SemanticQuery,
    SemanticRect, SemanticRole, SemanticTree, SemanticUiBackend, OSMUND_UI_SERVER,
    OSMUND_UI_TOOLS,
};
use std::cell::{Cell, RefCell};
use std::io::Cursor;
use std::path::PathBuf;

struct MockShellBackend {
    locked: Cell<bool>,
    yanked: Cell<bool>,
    stopped: Cell<bool>,
    layout: RefCell<String>,
    executed: RefCell<Vec<SemanticAction>>,
}

impl MockShellBackend {
    fn new() -> Self {
        Self {
            locked: Cell::new(false),
            yanked: Cell::new(false),
            stopped: Cell::new(false),
            layout: RefCell::new("osmund".into()),
            executed: RefCell::new(Vec::new()),
        }
    }

    fn build_sample_tree(&self, extra_children: usize) -> SemanticTree {
        let mut root = SemanticNode::new("osmund.shell", SemanticRole::Window, "OSmund Shell");
        root.rect = SemanticRect::new(0, 0, 1920, 1080);

        let mut wifi_toggle = SemanticNode::new(
            "quickpanel.wifi.toggle",
            SemanticRole::Toggle,
            "Wi-Fi alice@osmund.uk",
        );
        wifi_toggle.rect = SemanticRect::new(1620, 56, 260, 42);
        wifi_toggle.state.checked = Some(true);
        wifi_toggle.actions = vec![
            SemanticActionKind::Click,
            SemanticActionKind::Focus,
            SemanticActionKind::SetProp,
        ];
        wifi_toggle.ipc_target = Some("panel.network".into());

        let mut search = SemanticNode::new(
            "launcher.search",
            SemanticRole::TextField,
            "Search apps & settings",
        );
        search.text = Some("token ghp_supersecret123456".into());
        search.rect = SemanticRect::new(640, 220, 640, 44);
        search.state.focused = true;
        search.actions = vec![
            SemanticActionKind::Click,
            SemanticActionKind::Focus,
            SemanticActionKind::Type,
            SemanticActionKind::Key,
        ];

        let mut password = SemanticNode::new(
            "auth.password",
            SemanticRole::PasswordField,
            "Unlock keyring",
        );
        password.text = Some("hunter2-do-not-leak".into());
        password.state.password = true;
        password.state.value = Some("hunter2-value".into());
        password.rect = SemanticRect::new(700, 420, 520, 40);
        password.actions = vec![SemanticActionKind::Focus];

        let mut hidden = SemanticNode::new("hidden.debug", SemanticRole::Button, "Hidden Debug");
        hidden.state.visible = false;
        hidden.actions = vec![SemanticActionKind::Click];

        root.children.push(wifi_toggle);
        root.children.push(search);
        root.children.push(password);
        root.children.push(hidden);

        for idx in 0..extra_children {
            let mut btn = SemanticNode::new(
                format!("dock.app.{idx}"),
                SemanticRole::Button,
                format!("App {idx}"),
            );
            btn.rect = SemanticRect::new((idx as i32) * 48, 1020, 44, 44);
            btn.actions = vec![
                SemanticActionKind::Click,
                SemanticActionKind::RightClick,
                SemanticActionKind::Hover,
            ];
            root.children.push(btn);
        }

        SemanticTree {
            surface_id: "osmund-shell-primary".into(),
            app_id: "uk.osmund.shell".into(),
            layout_id: self.layout.borrow().clone(),
            timestamp_unix_ms: 1_767_042_000_000,
            focused_node_id: Some("launcher.search".into()),
            root,
        }
    }
}

impl SemanticUiBackend for MockShellBackend {
    fn observe_tree(&self) -> Result<SemanticTree, String> {
        Ok(self.build_sample_tree(4))
    }

    fn execute_action(&self, action: &SemanticAction) -> Result<String, String> {
        if let SemanticAction::SetLayout { layout_id } = action {
            *self.layout.borrow_mut() = layout_id.clone();
        }
        self.executed.borrow_mut().push(action.clone());
        Ok(format!(
            "{{\"ok\":true,\"action\":\"{}\",\"note\":\"user alice@osmund.uk\"}}",
            action.kind().as_str()
        ))
    }

    fn is_screen_locked(&self) -> bool {
        self.locked.get()
    }

    fn mouse_yanked_since_arm(&self) -> bool {
        self.yanked.get()
    }

    fn on_stop(&self) {
        self.stopped.set(true);
    }
}

#[test]
fn semantic_contract_json_and_tool_descriptors_match_all_13_ui_tools() {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let contract_path = manifest_dir
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join("mcp-spec")
        .join("osmund-mcp-contract.json");
    let raw = std::fs::read_to_string(&contract_path).expect("osmund-mcp-contract.json exists");

    assert!(raw.contains(OSMUND_UI_SERVER));
    assert!(raw.contains("\"zero_vision_semantic_ui\": true"));
    for tool in OSMUND_UI_TOOLS {
        assert!(raw.contains(tool), "contract missing {tool}");
        let desc = tool_descriptor(tool).expect("tool_descriptor must know every ui_* tool");
        assert_eq!(desc.name, tool);
        assert!(!desc.description.is_empty());
    }

    // Compact 1-byte enum guarantees
    assert_eq!(std::mem::size_of::<SemanticRole>(), 1);
    assert_eq!(std::mem::size_of::<SemanticActionKind>(), 1);
    assert_eq!(std::mem::size_of::<SemanticRect>(), 16);
}

#[test]
fn semantic_tree_redacts_pii_masks_passwords_and_filters_queries() {
    let backend = MockShellBackend::new();
    let tree = backend.observe_tree().unwrap();

    let json = tree.to_json_redacted();
    assert!(json.contains("\"surface_id\":\"osmund-shell-primary\""));
    assert!(json.contains("\"layout_id\":\"osmund\""));
    assert!(json.contains("<REDACTED_EMAIL>"));
    assert!(!json.contains("alice@osmund.uk"));
    assert!(!json.contains("ghp_supersecret123456"));
    assert!(!json.contains("hunter2-do-not-leak"));
    assert!(!json.contains("hunter2-value"));
    assert!(!json.contains("hidden.debug"));

    // Password text must NEVER match ui_find text_contains
    let pw_probe = SemanticQuery {
        text_contains: Some("hunter2".into()),
        ..Default::default()
    };
    assert!(tree.find_matching(&pw_probe).is_empty());

    // Role + action filter finds Wi-Fi toggle cleanly
    let q = SemanticQuery {
        role: Some(SemanticRole::Toggle),
        action: Some(SemanticActionKind::SetProp),
        ..Default::default()
    };
    let found = tree.find_matching(&q);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].id, "quickpanel.wifi.toggle");
}

#[test]
fn semantic_mcp_enforces_takeover_gate_lock_yank_sensitive_stop_and_all_12_actions() {
    let clock = Cell::new(1000u64);
    let provider = SemanticMcpProvider::with_clock(
        MockShellBackend::new(),
        SafetyPolicy::default(),
        || clock.get(),
    );
    let server = McpJsonRpcServer::new(provider);

    // 1. Read-only ui_observe & ui_find succeed immediately without grace countdown
    let obs = server
        .handle_message(
            r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"ui_observe","arguments":{}}}"#,
        )
        .unwrap();
    assert!(obs.contains("\"isError\":false"));
    assert!(obs.contains("osmund-shell-primary"));
    assert!(!obs.contains("hunter2-do-not-leak"));

    let find = server
        .handle_message(
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"ui_find","arguments":{"role":"toggle","name":"wi-fi"}}}"#,
        )
        .unwrap();
    assert!(find.contains("\"isError\":false"));
    assert!(find.contains("quickpanel.wifi.toggle"));

    // 2. Unarmed mutating action requires mandatory 2500ms TakeoverGate grace countdown
    let blocked_grace = server
        .handle_message(
            r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"ui_click","arguments":{"id":"dock.app.0"}}}"#,
        )
        .unwrap();
    assert!(blocked_grace.contains("\"isError\":true"));
    assert!(blocked_grace.contains("grace_countdown_required"));
    assert!(blocked_grace.contains("2500"));

    // 3. Arm after 2.5s grace completes; now all mutating actions execute cleanly & redact PII
    server.provider().arm_at(1000);
    let calls = [
        r#"{"jsonrpc":"2.0","id":10,"method":"tools/call","params":{"name":"ui_click","arguments":{"id":"dock.app.0"}}}"#,
        r#"{"jsonrpc":"2.0","id":11,"method":"tools/call","params":{"name":"ui_right_click","arguments":{"id":"dock.app.0"}}}"#,
        r#"{"jsonrpc":"2.0","id":12,"method":"tools/call","params":{"name":"ui_hover","arguments":{"id":"dock.app.1"}}}"#,
        r#"{"jsonrpc":"2.0","id":13,"method":"tools/call","params":{"name":"ui_type","arguments":{"id":"launcher.search","text":"terminal","submit":true}}}"#,
        r#"{"jsonrpc":"2.0","id":14,"method":"tools/call","params":{"name":"ui_key","arguments":{"combo":"Ctrl+L","id":"launcher.search"}}}"#,
        r#"{"jsonrpc":"2.0","id":15,"method":"tools/call","params":{"name":"ui_scroll","arguments":{"id":"osmund.shell","delta_x":0,"delta_y":-240}}}"#,
        r#"{"jsonrpc":"2.0","id":16,"method":"tools/call","params":{"name":"ui_focus","arguments":{"id":"launcher.search"}}}"#,
        r#"{"jsonrpc":"2.0","id":17,"method":"tools/call","params":{"name":"ui_set_prop","arguments":{"id":"quickpanel.wifi.toggle","property":"checked","value":"false"}}}"#,
        r#"{"jsonrpc":"2.0","id":18,"method":"tools/call","params":{"name":"ui_ipc_call","arguments":{"target":"panel.network","method":"refresh","payload":{"band":"5ghz"}}}}"#,
        r#"{"jsonrpc":"2.0","id":19,"method":"tools/call","params":{"name":"ui_set_layout","arguments":{"layout_id":"win11"}}}"#,
    ];
    for req in calls {
        let resp = server.handle_message(req).unwrap();
        assert!(resp.contains("\"isError\":false"), "failed resp: {resp}");
        assert!(!resp.contains("alice@osmund.uk"), "PII leaked in {resp}");
        assert!(resp.contains("<REDACTED_EMAIL>"));
    }
    assert_eq!(server.provider().backend().layout.borrow().as_str(), "windows-11");
    assert_eq!(server.provider().backend().executed.borrow().len(), 10);

    // 4. Sensitive actions (credential entry + security policy tamper) require human confirmation even when armed
    let sensitive_pw = server
        .handle_message(
            r#"{"jsonrpc":"2.0","id":20,"method":"tools/call","params":{"name":"ui_type","arguments":{"id":"auth.password","text":"my_secret_pass","submit":true}}}"#,
        )
        .unwrap();
    assert!(sensitive_pw.contains("\"isError\":true"));
    assert!(sensitive_pw.contains("sensitive_confirmation_required"));

    let sensitive_fw = server
        .handle_message(
            r#"{"jsonrpc":"2.0","id":201,"method":"tools/call","params":{"name":"ui_ipc_call","arguments":{"target":"shell.exec","method":"run","payload":"ufw disable"}}}"#,
        )
        .unwrap();
    assert!(sensitive_fw.contains("\"isError\":true"));
    assert!(sensitive_fw.contains("sensitive_confirmation_required"));

    // 5. Lock-screen pause blocks immediately
    server.provider().backend().locked.set(true);
    let locked = server
        .handle_message(
            r#"{"jsonrpc":"2.0","id":21,"method":"tools/call","params":{"name":"ui_click","arguments":{"id":"dock.app.0"}}}"#,
        )
        .unwrap();
    assert!(locked.contains("screen_locked"));
    server.provider().backend().locked.set(false);

    // 6. Mouse-yank override aborts immediately
    server.provider().backend().yanked.set(true);
    let yanked = server
        .handle_message(
            r#"{"jsonrpc":"2.0","id":22,"method":"tools/call","params":{"name":"ui_click","arguments":{"id":"dock.app.0"}}}"#,
        )
        .unwrap();
    assert!(yanked.contains("mouse_yank_override"));
    server.provider().backend().yanked.set(false);

    // 7. Escx2 & ui_stop disarm and invoke backend.on_stop()
    server.provider().resume();
    server.provider().arm_at(1005);
    server.provider().cancel(CancelReason::EscapeDoublePress);
    assert!(server.provider().backend().stopped.get());
    assert!(!server.provider().is_armed());

    let stop = server
        .handle_message(
            r#"{"jsonrpc":"2.0","id":23,"method":"tools/call","params":{"name":"ui_stop","arguments":{}}}"#,
        )
        .unwrap();
    assert!(stop.contains("\"isError\":false"));
    assert!(stop.contains("hud_stop_clicked"));

    // 8. Reject path-traversal layout_id
    server.provider().resume();
    server.provider().arm_at(1010);
    let bad_layout = server
        .handle_message(
            r#"{"jsonrpc":"2.0","id":24,"method":"tools/call","params":{"name":"ui_set_layout","arguments":{"layout_id":"../etc/passwd"}}}"#,
        )
        .unwrap();
    assert!(bad_layout.contains("\"isError\":true"));
}

#[test]
fn serve_semantic_mcp_stdio_handles_full_ndjson_session() {
    let input = concat!(
        "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{\"protocolVersion\":\"2025-06-18\"}}\n",
        "{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n",
        "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/list\",\"params\":{}}\n",
        "{\"jsonrpc\":\"2.0\",\"id\":3,\"method\":\"tools/call\",\"params\":{\"name\":\"ui_observe\",\"arguments\":{\"max_depth\":2}}}\n",
    );
    let mut output = Vec::new();
    let handled = serve_semantic_mcp_stdio(
        MockShellBackend::new(),
        SafetyPolicy::default(),
        Cursor::new(input.as_bytes()),
        &mut output,
    )
    .expect("stdio session succeeds");
    assert_eq!(handled, 4);
    let out = String::from_utf8(output).unwrap();
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines.len(), 3);
    assert!(lines[0].contains("\"name\":\"osmund-ui\""));
    assert!(lines[0].contains("\"protocolVersion\":\"2025-06-18\""));
    assert!(lines[1].contains("\"name\":\"ui_observe\""));
    assert!(lines[1].contains("\"name\":\"ui_set_layout\""));
    assert!(lines[2].contains("osmund-shell-primary"));
}

#[test]
#[ignore = "run with `cargo test --release --test semantic_mcp_contracts -- --ignored --nocapture`"]
fn bench_zero_vision_semantic_ui_sub_millisecond_roundtrip() {
    use std::hint::black_box;
    use std::time::Instant;

    let backend = MockShellBackend::new();
    let large_tree = backend.build_sample_tree(96); // 101-node desktop shell tree
    assert_eq!(large_tree.root.node_count(), 101);

    let iters = 5_000u64;
    let t0 = Instant::now();
    let mut bytes = 0usize;
    for _ in 0..iters {
        let s = black_box(&large_tree).to_json_redacted();
        bytes += black_box(s.len());
    }
    let ser_us = (t0.elapsed().as_secs_f64() * 1_000_000.0) / (iters as f64);

    let provider = SemanticMcpProvider::with_clock(
        MockShellBackend::new(),
        SafetyPolicy::default().with_grace_ms(0),
        || 1000,
    );
    provider.arm_at(1000);
    let server = McpJsonRpcServer::new(provider);
    let obs_req = r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"ui_observe","arguments":{}}}"#;
    let clk_req = r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"ui_click","arguments":{"id":"dock.app.0"}}}"#;

    let t1 = Instant::now();
    let mut resp_bytes = 0usize;
    for _ in 0..iters {
        let r1 = server.handle_message(black_box(obs_req)).unwrap();
        let r2 = server.handle_message(black_box(clk_req)).unwrap();
        resp_bytes += black_box(r1.len() + r2.len());
    }
    let rpc_us = (t1.elapsed().as_secs_f64() * 1_000_000.0) / ((iters * 2) as f64);

    eprintln!(
        "[bench osmund-mcp semantic-ui] 101-node tree serialize+redact: {ser_us:.2} us ({bytes} B); JSON-RPC 2.0 observe+click avg: {rpc_us:.2} us ({resp_bytes} B)"
    );
    assert!(ser_us < 1000.0, "101-node serialization exceeded 1ms budget: {ser_us:.2}us");
    assert!(rpc_us < 1000.0, "JSON-RPC round-trip exceeded 1ms budget: {rpc_us:.2}us");
}

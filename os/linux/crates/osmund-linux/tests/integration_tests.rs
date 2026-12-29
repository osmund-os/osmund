//! Cross-contract integration tests verifying `osmund-linux` against canonical monorepo
//! contracts (`core/cli-spec/commands.json`, `core/mcp-spec/osmund-mcp-contract.json`,
//! `core/security/ce-plus/controls-v3.3.1.json`, `core/themes/manifest.json`) and exercising
//! the compiled `osmund-linux` CLI binary end-to-end.

use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use osmund_core::{builtin_osmund_themes, SecurityAuditor};
use osmund_linux::{
    LinuxAdapter, LinuxComputerMcpServer, LinuxLocalMcpServer, LinuxPaths, LinuxSemanticUiBackend,
    SemanticSockets, WaypilotDriver,
};
use osmund_mcp::{new_semantic_mcp_provider, McpToolProvider, SafetyPolicy};

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf()
}

#[test]
fn mcp_servers_match_canonical_core_mcp_contract() {
    let contract_path = repo_root().join("core/mcp-spec/osmund-mcp-contract.json");
    let contract = fs::read_to_string(&contract_path)
        .unwrap_or_else(|e| panic!("failed to read {}: {e}", contract_path.display()));

    let local = LinuxLocalMcpServer::new(LinuxAdapter::from_paths(LinuxPaths::rooted("/nonexistent")));
    assert!(contract.contains(&format!("\"{}\"", local.server_name())));
    for tool in local.tool_names() {
        assert!(
            contract.contains(&format!("\"{tool}\"")),
            "local tool {tool} missing from core/mcp-spec/osmund-mcp-contract.json"
        );
    }

    let comp = LinuxComputerMcpServer::new(WaypilotDriver::new(SafetyPolicy::default()));
    assert!(contract.contains(&format!("\"{}\"", comp.server_name())));
    for tool in comp.tool_names() {
        assert!(
            contract.contains(&format!("\"{tool}\"")),
            "computer tool {tool} missing from core/mcp-spec/osmund-mcp-contract.json"
        );
    }

    let ui = new_semantic_mcp_provider(
        LinuxSemanticUiBackend::new(
            LinuxAdapter::from_paths(LinuxPaths::rooted("/nonexistent")),
            WaypilotDriver::new(SafetyPolicy::default()),
            SemanticSockets::from_runtime_dir("/nonexistent"),
        ),
        SafetyPolicy::default(),
    );
    assert_eq!(ui.server_name(), "osmund-ui");
    assert_eq!(ui.tool_names().len(), 13);
    assert!(contract.contains("\"osmund-ui\""));
    for tool in ui.tool_names() {
        assert!(
            contract.contains(&format!("\"{tool}\"")),
            "ui tool {tool} missing from core/mcp-spec/osmund-mcp-contract.json"
        );
    }
}

#[test]
fn themes_and_ce_plus_controls_match_core_manifests() {
    let root = repo_root();
    let themes_json = fs::read_to_string(root.join("core/themes/manifest.json")).unwrap();
    for t in builtin_osmund_themes() {
        assert!(themes_json.contains(&format!("\"{}\"", t.id)));
        assert!(themes_json.contains(t.bg));
        assert!(themes_json.contains(t.accent));
    }

    let ce_json = fs::read_to_string(root.join("core/security/ce-plus/controls-v3.3.1.json")).unwrap();
    assert!(ce_json.contains("Cyber Essentials Plus v3.3.1"));

    let adapter = LinuxAdapter::from_paths(LinuxPaths::rooted("/nonexistent"));
    let report = adapter.audit_ce_plus().unwrap();
    assert_eq!(report.findings.len(), 5);
}

#[test]
fn cli_binary_status_audit_doctor_theme_snapshot_and_mcp_stdio() {
    let bin = env!("CARGO_BIN_EXE_osmund-linux");

    let st = Command::new(bin)
        .args(["status", "--synthetic", "--json"])
        .output()
        .unwrap();
    assert!(st.status.success(), "status failed: {}", String::from_utf8_lossy(&st.stderr));
    let st_out = String::from_utf8_lossy(&st.stdout);
    assert!(st_out.contains("\"os\":\"linux\""));
    assert!(st_out.contains("\"ubuntu_2604_intact\":true"));

    let au = Command::new(bin)
        .args(["audit", "--ce-plus", "--synthetic", "--json"])
        .output()
        .unwrap();
    assert!(au.status.success(), "audit failed: {}", String::from_utf8_lossy(&au.stderr));
    assert!(String::from_utf8_lossy(&au.stdout).contains("\"passed\":true"));

    let doc = Command::new(bin)
        .args(["doctor", "--fix", "--synthetic", "--json"])
        .output()
        .unwrap();
    assert!(doc.status.success());
    assert!(String::from_utf8_lossy(&doc.stdout).contains("\"healthy\":true"));

    let th = Command::new(bin)
        .args(["theme", "list", "--json"])
        .output()
        .unwrap();
    assert!(th.status.success());
    let th_out = String::from_utf8_lossy(&th.stdout);
    assert!(th_out.contains("osmund-admiralty"));
    assert!(th_out.contains("osmund-dover-chalk"));

    let pm = Command::new(bin)
        .args(["package-migration", "--json"])
        .output()
        .unwrap();
    assert!(pm.status.success());
    let pm_out = String::from_utf8_lossy(&pm.stdout);
    assert!(pm_out.contains("https://osmund.uk"));
    assert!(pm_out.contains("osmund-workstation"));

    // End-to-end MCP JSON-RPC 2.0 stdio round-trip
    let mut child = Command::new(bin)
        .args(["mcp-stdio", "--synthetic"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    {
        let stdin = child.stdin.as_mut().unwrap();
        writeln!(
            stdin,
            "{{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{{\"protocolVersion\":\"2025-06-18\"}}}}"
        )
        .unwrap();
        writeln!(
            stdin,
            "{{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/list\",\"params\":{{}}}}"
        )
        .unwrap();
    }
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success());
    let lines: Vec<&str> = std::str::from_utf8(&out.stdout).unwrap().lines().collect();
    assert_eq!(lines.len(), 2);
    assert!(lines[0].contains("\"name\":\"osmund-local\""));
    assert!(lines[1].contains("obuntu_security_audit"));

    // End-to-end Zero-Vision `osmund-ui` MCP stdio round-trip (13 canonical `ui_*` tools)
    let mut ui_child = Command::new(bin)
        .args(["mcp-stdio", "--ui", "--synthetic"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    {
        let stdin = ui_child.stdin.as_mut().unwrap();
        writeln!(
            stdin,
            "{{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{{\"protocolVersion\":\"2025-06-18\"}}}}"
        )
        .unwrap();
        writeln!(
            stdin,
            "{{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/list\",\"params\":{{}}}}"
        )
        .unwrap();
    }
    let ui_out = ui_child.wait_with_output().unwrap();
    assert!(ui_out.status.success());
    let ui_lines: Vec<&str> = std::str::from_utf8(&ui_out.stdout).unwrap().lines().collect();
    assert_eq!(ui_lines.len(), 2);
    assert!(ui_lines[0].contains("\"name\":\"osmund-ui\""));
    assert!(ui_lines[1].contains("ui_observe"));
    assert!(ui_lines[1].contains("ui_set_layout"));
    assert!(ui_lines[1].contains("ui_stop"));
}

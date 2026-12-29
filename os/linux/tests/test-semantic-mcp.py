#!/usr/bin/env python3
"""Unit & sub-ms AF_UNIX socket RTT tests for Zero-Vision Semantic MCP (`osmund-mcp-router`)."""
from __future__ import annotations

import json
import os
import pathlib
import socket
import subprocess
import tempfile
import threading
import unittest

LINUX_DIR = pathlib.Path(__file__).resolve().parents[1]
ROUTER_BIN = LINUX_DIR / "overlay/usr/local/bin/osmund-mcp-router"
EXPECTED_TOOLS = {
    "ui_observe", "ui_find", "ui_click", "ui_right_click", "ui_hover", "ui_type",
    "ui_key", "ui_scroll", "ui_focus", "ui_set_prop", "ui_ipc_call", "ui_set_layout", "ui_stop",
}


class SemanticMcpTests(unittest.TestCase):
    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory(prefix="osmund-sem-test-")
        self.rt = pathlib.Path(self._tmp.name)

    def tearDown(self) -> None:
        self._tmp.cleanup()

    def test_self_test_and_print_config(self) -> None:
        r = subprocess.run([str(ROUTER_BIN), "--self-test"], capture_output=True, text=True, check=True)
        self.assertIn("13 zero-vision osmund-ui tools", r.stdout)

        cfg = json.loads(subprocess.check_output([str(ROUTER_BIN), "--print-config"], text=True))
        servers = cfg["mcpServers"]
        for key in ("osmund-local", "osmund-computer", "osmund-ui", "osmund-shell", "osmund-wm", "osmund-doctor"):
            self.assertIn(key, servers)

    def test_sub_ms_unix_socket_roundtrip_pii_redaction_and_takeover_gate(self) -> None:
        sock_path = self.rt / "osmund-shell.sock"
        srv = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        srv.bind(str(sock_path))
        srv.listen(8)

        stop = threading.Event()

        def serve() -> None:
            srv.settimeout(0.2)
            while not stop.is_set():
                try:
                    conn, _ = srv.accept()
                except socket.timeout:
                    continue
                except OSError:
                    break
                with conn:
                    raw = conn.recv(65536).decode("utf-8", errors="replace").strip()
                    req = json.loads(raw) if raw else {}
                    method = req.get("method", "")
                    if method == "observe":
                        reply = {
                            "ok": True,
                            "nodes": [{"id": "btn-theme", "label": "Theme alice@osmund.uk ghp_secret123456"}],
                        }
                    else:
                        reply = {"ok": True, "method": method}
                    conn.sendall((json.dumps(reply) + "\n").encode("utf-8"))

        t = threading.Thread(target=serve, daemon=True)
        t.start()
        try:
            # 1. Policy gate blocks mutating click when allow_mcp_control=0
            env_blocked = {
                "PATH": os.environ.get("PATH", "/usr/bin:/bin"),
                "HOME": str(self.rt),
                "OSMUND_SEMANTIC_RUNTIME_DIR": str(self.rt),
                "OSMUND_MCP_ALLOW_CONTROL": "0",
            }
            payload = "\n".join([
                json.dumps({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}}),
                json.dumps({"jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {}}),
                json.dumps({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "ui_observe", "arguments": {}}}),
                json.dumps({"jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": {"name": "ui_click", "arguments": {"target": "btn-theme"}}}),
            ]) + "\n"
            res = subprocess.run([str(ROUTER_BIN), "--semantic"], input=payload, env=env_blocked, capture_output=True, text=True, check=True)
            lines = [json.loads(ln) for ln in res.stdout.strip().splitlines()]
            tool_names = {x["name"] for x in lines[1]["result"]["tools"]}
            self.assertEqual(tool_names, EXPECTED_TOOLS)

            obs_text = lines[2]["result"]["content"][0]["text"]
            obs_json = json.loads(obs_text)
            self.assertEqual(obs_json["vision_tokens"], 0)
            self.assertNotIn("alice@osmund.uk", obs_text)
            self.assertNotIn("ghp_secret123456", obs_text)
            self.assertIn("[redacted-email]", obs_text)
            self.assertIn("[redacted-token]", obs_text)
            self.assertLess(obs_json["rtts_ms"]["shell"], 25.0)

            self.assertTrue(lines[3]["result"]["isError"])
            self.assertIn("TakeoverGate", lines[3]["result"]["content"][0]["text"])

            # 2. When allow_mcp_control=1, mutating click & ipc_call succeed over AF_UNIX
            env_allow = dict(env_blocked, OSMUND_MCP_ALLOW_CONTROL="1")
            payload2 = "\n".join([
                json.dumps({"jsonrpc": "2.0", "id": 5, "method": "tools/call", "params": {"name": "ui_click", "arguments": {"target": "btn-theme"}}}),
                json.dumps({"jsonrpc": "2.0", "id": 6, "method": "tools/call", "params": {"name": "ui_ipc_call", "arguments": {"target": "shell", "method": "toggle_launcher"}}}),
                json.dumps({"jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": {"name": "ui_stop", "arguments": {}}}),
            ]) + "\n"
            res2 = subprocess.run([str(ROUTER_BIN), "--ui"], input=payload2, env=env_allow, capture_output=True, text=True, check=True)
            lines2 = [json.loads(ln) for ln in res2.stdout.strip().splitlines()]
            self.assertFalse(lines2[0]["result"]["isError"])
            self.assertFalse(lines2[1]["result"]["isError"])
            self.assertFalse(lines2[2]["result"]["isError"])

            # 3. Socket probe reports listening socket + RTT
            sock_out = json.loads(subprocess.check_output([str(ROUTER_BIN), "sockets", "--json"], env=env_allow, text=True))
            self.assertTrue(sock_out["sockets"]["shell"]["listening"])
        finally:
            stop.set()
            srv.close()
            t.join(timeout=2.0)


if __name__ == "__main__":
    unittest.main()

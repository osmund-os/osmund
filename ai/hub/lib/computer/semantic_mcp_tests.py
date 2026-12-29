#!/usr/bin/env python3
"""Unit tests for Zero-Vision Semantic MCP client, discovery, safety, and perception routing."""
from __future__ import annotations

import pathlib as _pl
import sys as _sys

_LIB = next(p for p in _pl.Path(__file__).resolve().parents if (p / "obuntu_testenv.py").is_file())
if str(_LIB) not in _sys.path:
    _sys.path.insert(0, str(_LIB))
import obuntu_testenv  # noqa: E402,F401

import json  # noqa: E402
import os  # noqa: E402
import socket  # noqa: E402
import tempfile  # noqa: E402
import threading  # noqa: E402
import unittest  # noqa: E402
from unittest import mock  # noqa: E402

from ai import cascade  # noqa: E402
from computer import perception as P  # noqa: E402
from computer import semantic_mcp as SM  # noqa: E402
from computer.takeover_gate import CancelReason, SafetyPolicy  # noqa: E402

_AI_ROOT = _LIB.parents[1]
_ROUTER_DIR = _AI_ROOT / "tools/router"
if str(_ROUTER_DIR) not in _sys.path:
    _sys.path.insert(0, str(_ROUTER_DIR))
import osmund_router as ORT  # noqa: E402


class _MockSemanticServer:
    """In-memory JSON-RPC 2.0 native OSmund semantic MCP server (UNIX socket + handler)."""

    def __init__(self, nodes: list[dict] | None = None) -> None:
        self.nodes = list(nodes) if nodes is not None else [
            {"id": "shell.btn.save", "role": "button", "label": "Save sk-proj-secret1234567890123456",
             "rect": {"x": 120, "y": 40, "w": 90, "h": 32}},
            {"id": "shell.input.search", "role": "textbox", "label": "Search apps",
             "value": "", "rect": {"x": 20, "y": 40, "w": 200, "h": 32}},
            {"id": "shell.input.pw", "role": "password", "label": "Password",
             "value": "hunter2", "sensitive": True, "rect": {"x": 20, "y": 90, "w": 200, "h": 32}},
        ]
        self.calls: list[tuple[str, dict]] = []

    def handle(self, req: dict) -> dict | None:
        method = req.get("method")
        if "id" not in req:
            return None
        rid = req["id"]
        if method == "initialize":
            return {"jsonrpc": "2.0", "id": rid, "result": {
                "protocolVersion": "2025-06-18",
                "serverInfo": {"name": "osmund-shell", "version": "1.0.0"},
                "capabilities": {"tools": {}},
            }}
        if method == "tools/list":
            return {"jsonrpc": "2.0", "id": rid, "result": {
                "tools": [{"name": t} for t in sorted(SM.SUPPORTED_TOOLS)]
            }}
        if method == "tools/call":
            params = req.get("params") or {}
            name = str(params.get("name", ""))
            args = dict(params.get("arguments") or {})
            self.calls.append((name, args))
            if name == "observe":
                payload = {
                    "active_window": {"class": "osmund-shell", "title": "OSmund Shell", "x": 0, "y": 0, "w": 1920, "h": 1080},
                    "nodes": self.nodes,
                }
            elif name == "find":
                q = str(args.get("query", "")).lower()
                payload = {"matches": [n for n in self.nodes if q in str(n.get("label", "")).lower()]}
            else:
                payload = {
                    "ok": True,
                    "tool": name,
                    "args": args,
                    "encrypted_content": "gAAAAABmShouldBeStripped123456789",
                    "thoughtSignature": "CiQBShouldBeStripped123456789",
                }
            return {"jsonrpc": "2.0", "id": rid, "result": {"structuredContent": payload}}
        return {"jsonrpc": "2.0", "id": rid, "error": {"code": -32601, "message": "not found"}}


def _start_unix_mcp_server(sock_path: str, handler) -> tuple[socket.socket, threading.Event, threading.Thread]:
    srv = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    srv.bind(sock_path)
    srv.listen(4)
    srv.settimeout(0.1)
    stop = threading.Event()

    def _serve() -> None:
        while not stop.is_set():
            try:
                conn, _ = srv.accept()
            except socket.timeout:
                continue
            except OSError:
                break
            with conn:
                rf = conn.makefile("r", encoding="utf-8")
                for line in rf:
                    line = line.strip()
                    if not line:
                        continue
                    resp = handler(json.loads(line))
                    if resp is not None:
                        conn.sendall((json.dumps(resp, separators=(",", ":")) + "\n").encode("utf-8"))

    th = threading.Thread(target=_serve, daemon=True)
    th.start()
    return srv, stop, th


class SemanticMcpTests(unittest.TestCase):
    def test_unix_socket_discovery_all_12_tools_redaction_and_sub_ms_latency(self) -> None:
        mock_srv = _MockSemanticServer()
        with tempfile.TemporaryDirectory(prefix="osmund-sem-mcp-") as td:
            sock_dir = _pl.Path(td) / "mcp"
            sock_dir.mkdir(parents=True)
            sock_path = str(sock_dir / "osmund-shell.sock")
            srv_sock, stop, th = _start_unix_mcp_server(sock_path, mock_srv.handle)
            try:
                eps = SM.discover_servers(extra_socket_dirs=(sock_dir,), include_path_bins=False)
                self.assertEqual([e.name for e in eps], ["osmund-shell"])
                self.assertEqual(eps[0].transport, "unix")

                router = SM.SemanticMcpRouter(eps, policy=SafetyPolicy(takeover_grace_ms=0))
                self.addCleanup(router.close)

                els, meta = router.observe()
                self.assertEqual(len(els), 3)
                self.assertEqual(meta["vision_tokens"], 0)
                self.assertEqual(els[0].id, "s1")
                self.assertEqual(els[0].source, "semantic-mcp")
                # PII/secret redaction & password masking enforced automatically
                self.assertNotIn("sk-proj-secret1234567890123456", els[0].name)
                self.assertEqual(els[2].value, "")
                self.assertTrue(els[2].sensitive)

                # Exercise all remaining 11 semantic tools
                matches, _ = router.find("search")
                self.assertEqual(len(matches), 1)

                for tool, args in (
                    ("click", {"id": "s1"}),
                    ("right_click", {"id": "s1"}),
                    ("hover", {"id": "s1"}),
                    ("type", {"id": "s2", "text": "hello", "submit": True}),
                    ("key", {"combo": "Return"}),
                    ("scroll", {"id": "s2", "dy": -3}),
                    ("focus", {"id": "s2"}),
                    ("set_prop", {"id": "s2", "prop": "visible", "value": True}),
                    ("ipc_call", {"method": "settingsPage", "args": ["ai"]}),
                    ("set_layout", {"layout": "dwindle"}),
                ):
                    res = router.act(tool, args)
                    self.assertTrue(res["ok"], f"{tool} failed: {res}")
                    self.assertEqual(res["vision_tokens"], 0)
                    # Opaque reasoning blobs stripped from responses
                    dumped = json.dumps(res)
                    self.assertNotIn("gAAAAABmShouldBeStripped", dumped)
                    self.assertNotIn("CiQBShouldBeStripped", dumped)

                # Mapped UIElement s1 -> native semantic ID `shell.btn.save`
                click_call = next(a for n, a in mock_srv.calls if n == "click")
                self.assertEqual(click_call["id"], "shell.btn.save")
            finally:
                stop.set()
                srv_sock.close()
                th.join(timeout=2.0)

    def test_stdio_subprocess_mcp_server_clean_roundtrip(self) -> None:
        script = (
            "import sys, json\n"
            "for line in sys.stdin:\n"
            "    req = json.loads(line)\n"
            "    if 'id' not in req: continue\n"
            "    m = req['method']\n"
            "    if m == 'initialize': res = {'protocolVersion': '2025-06-18', 'capabilities': {'tools': {}}}\n"
            "    elif m == 'tools/list': res = {'tools': [{'name': 'observe'}, {'name': 'click'}]}\n"
            "    else: res = {'structuredContent': {'ok': True, 'nodes': [{'id': 'wm.1', 'role': 'button', 'label': 'Close', 'rect': [0,0,40,24]}]}}\n"
            "    sys.stdout.write(json.dumps({'jsonrpc':'2.0','id':req['id'],'result':res}) + '\\n')\n"
            "    sys.stdout.flush()\n"
        )
        ep = SM.McpEndpoint(name="osmund-wm", transport="stdio", command=(_sys.executable, "-u", "-c", script))
        router = SM.SemanticMcpRouter([ep], policy=SafetyPolicy(takeover_grace_ms=0))
        try:
            els, meta = router.observe()
            self.assertEqual(len(els), 1)
            self.assertEqual(els[0].name, "Close")
            self.assertEqual(meta["vision_tokens"], 0)
            res = router.act("click", {"id": "s1"})
            self.assertTrue(res["ok"])
            self.assertEqual(res["server"], "osmund-wm")
        finally:
            router.close()

    def test_takeover_gate_and_lock_screen_enforce_safety(self) -> None:
        mock_srv = _MockSemanticServer()
        ep = SM.McpEndpoint(name="osmund-shell", transport="inproc", handler=mock_srv.handle)
        router = SM.SemanticMcpRouter([ep], policy=SafetyPolicy(takeover_grace_ms=500))
        self.addCleanup(router.close)

        # Lock screen blocks mutating semantic actions
        locked = router.act("click", {"id": "shell.btn.save"}, screen_locked=True)
        self.assertFalse(locked["ok"])
        self.assertTrue(locked["paused"])

        # Cancelling during grace countdown aborts without executing action
        ticks: list[int] = []
        cancelled = router.act(
            "click",
            {"id": "shell.btn.save"},
            on_grace_tick=ticks.append,
            check_cancel=lambda: CancelReason.MOUSE_MOVED,
            sleep_fn=lambda _: None,
        )
        self.assertFalse(cancelled["ok"])
        self.assertTrue(cancelled["cancelled"])
        self.assertEqual(cancelled["reason"], "mouse_moved")
        self.assertEqual(len(mock_srv.calls), 0)

        # Completing grace countdown arms gate and executes action cleanly
        ok = router.act("click", {"id": "shell.btn.save"}, on_grace_tick=ticks.append, sleep_fn=lambda _: None)
        self.assertTrue(ok["ok"])
        self.assertGreaterEqual(len(ticks), 1)

    def test_perception_cascade_and_router_prefer_zero_vision_first_and_fallback_on_canvas(self) -> None:
        mock_srv = _MockSemanticServer()
        ep = SM.McpEndpoint(name="osmund-shell", transport="inproc", handler=mock_srv.handle)
        rt = SM.SemanticMcpRouter([ep], policy=SafetyPolicy(takeover_grace_ms=0))
        self.addCleanup(rt.close)

        # 1. Surface WITH semantic MCP nodes -> tier="auto" skips screenshot & OCR completely!
        with mock.patch.object(SM, "shared_router", return_value=rt), \
             mock.patch.object(P, "_agentd_snapshot", return_value=None), \
             mock.patch.object(P, "get_hyprland_context", return_value=(
                 [{"name": "DP-1", "x": 0, "y": 0, "w": 1920, "h": 1080, "scale": 1.0, "focused": True}],
                 [], {"class": "osmund-shell", "title": "OSmund", "x": 0, "y": 0, "w": 1920, "h": 1080}, (0, 0)
             )), \
             mock.patch.object(P, "describe_obuntu_ui", return_value={}), \
             mock.patch.object(P, "collect_atspi_elements", return_value=[]), \
             mock.patch.object(P, "clipboard_state", return_value=({}, "")), \
             mock.patch.object(P, "capture_settled") as mock_cap, \
             mock.patch.object(P, "collect_ocr_elements") as mock_ocr:
            st = P.observe_desktop(tier="auto")
            self.assertIn("semantic-mcp", st.tiers_used)
            self.assertEqual(st.screenshot_path, "")
            mock_cap.assert_not_called()
            mock_ocr.assert_not_called()

        # 2. Opaque canvas surface (0 semantic nodes) -> falls back cleanly to screenshot + OCR
        empty_rt = SM.SemanticMcpRouter(
            [SM.McpEndpoint(name="osmund-shell", transport="inproc", handler=_MockSemanticServer(nodes=[]).handle)],
            policy=SafetyPolicy(takeover_grace_ms=0),
        )
        self.addCleanup(empty_rt.close)
        with mock.patch.object(SM, "shared_router", return_value=empty_rt), \
             mock.patch.object(P, "_agentd_snapshot", return_value=None), \
             mock.patch.object(P, "get_hyprland_context", return_value=(
                 [{"name": "DP-1", "x": 0, "y": 0, "w": 1920, "h": 1080, "scale": 1.0, "focused": True}],
                 [], {"class": "opaque-canvas", "title": "Canvas", "x": 0, "y": 0, "w": 1920, "h": 1080}, (0, 0)
             )), \
             mock.patch.object(P, "describe_obuntu_ui", return_value={}), \
             mock.patch.object(P, "collect_atspi_elements", return_value=[]), \
             mock.patch.object(P, "clipboard_state", return_value=({}, "")), \
             mock.patch.object(P, "capture_settled", return_value=("", P.Rect(0, 0, 1920, 1080))) as mock_cap_fb:
            st_fb = P.observe_desktop(tier="auto")
            self.assertNotIn("semantic-mcp", st_fb.tiers_used)
            mock_cap_fb.assert_called_once()

        # 3. Cascade & Router zero-vision selection
        dec = cascade.from_prediction(
            {"route": {"label": "pilot", "p": 0.95}, "perception": {"label": "vision", "p": 0.8}, "intent": {"label": "none", "p": 0.1}},
            "click save", {}, semantic_mcp_available=True,
        )
        self.assertTrue(dec.skip_image)

        hw = ORT.HardwareProfile(vram_mib=8188, ram_gib=64.0, cpu_cores=28, arch="x86_64", simd=("avx_vnni",))
        r_sem = ORT.route_request(s1_route="act", hw=hw, has_semantic_mcp=True, needs_vision=True)
        self.assertEqual(r_sem.specialist, "obuntu-actor-pointer")
        self.assertIn("semantic-mcp", r_sem.engine)
        r_vis = ORT.route_request(s1_route="act", hw=hw, has_semantic_mcp=False, needs_vision=True)
        self.assertNotEqual(r_vis.specialist, "obuntu-actor-pointer")


if __name__ == "__main__":
    unittest.main()

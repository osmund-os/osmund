#!/usr/bin/env python3
"""Unit tests for Zero-Vision Semantic MCP client (`servers.osmund-ui`), discovery, safety, and routing."""
from __future__ import annotations

import pathlib as _pl
import sys as _sys

_LIB = next(p for p in _pl.Path(__file__).resolve().parents if (p / "obuntu_testenv.py").is_file())
if str(_LIB) not in _sys.path:
    _sys.path.insert(0, str(_LIB))
import obuntu_testenv  # noqa: E402,F401

import json  # noqa: E402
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


class _MockOsmundUiServer:
    """In-memory JSON-RPC 2.0 `servers.osmund-ui` server matching `core/crates/osmund-mcp/src/semantic.rs`."""

    def __init__(self, *, children: list[dict] | None = None, legacy_short_names: bool = False) -> None:
        self.legacy_short_names = legacy_short_names
        self.children = list(children) if children is not None else [
            {
                "id": "shell.btn.save",
                "role": "button",
                "name": "Save sk-proj-secret1234567890123456",
                "rect": {"x": 120, "y": 40, "w": 90, "h": 32},
                "state": {"enabled": True, "visible": True, "focused": False},
                "actions": ["click", "right_click", "hover", "focus"],
                "children": [],
            },
            {
                "id": "shell.input.search",
                "role": "text_field",
                "name": "Search apps",
                "rect": {"x": 20, "y": 40, "w": 200, "h": 32},
                "state": {"enabled": True, "visible": True, "focused": True, "value": ""},
                "actions": ["click", "type", "focus"],
                "children": [],
            },
            {
                "id": "shell.input.pw",
                "role": "password_field",
                "name": "Password",
                "rect": {"x": 20, "y": 90, "w": 200, "h": 32},
                "state": {"enabled": True, "visible": True, "focused": False, "password": True, "sensitive": True, "value": "hunter2"},
                "actions": ["focus"],
                "children": [],
            },
            {
                "id": "shell.hidden.debug",
                "role": "button",
                "name": "Hidden Debug",
                "rect": {"x": 0, "y": 0, "w": 10, "h": 10},
                "state": {"enabled": True, "visible": False, "focused": False},
                "actions": ["click"],
                "children": [],
            },
        ]
        self.calls: list[tuple[str, dict]] = []

    def _advertised_tools(self) -> list[str]:
        if self.legacy_short_names:
            return [SM.CANONICAL_TO_SHORT[t] for t in SM.CANONICAL_UI_TOOLS]
        return list(SM.CANONICAL_UI_TOOLS)

    def handle(self, req: dict) -> dict | None:
        method = req.get("method")
        if "id" not in req:
            return None
        rid = req["id"]
        if method == "initialize":
            return {"jsonrpc": "2.0", "id": rid, "result": {
                "protocolVersion": "2025-06-18",
                "serverInfo": {"name": "osmund-ui", "version": "1.0.0"},
                "capabilities": {"tools": {}},
            }}
        if method == "tools/list":
            return {"jsonrpc": "2.0", "id": rid, "result": {
                "tools": [{"name": t} for t in self._advertised_tools()]
            }}
        if method == "tools/call":
            params = req.get("params") or {}
            name = str(params.get("name", ""))
            args = dict(params.get("arguments") or {})
            if self.legacy_short_names and name.startswith("ui_"):
                return {"jsonrpc": "2.0", "id": rid, "error": {"code": -32601, "message": f"unknown tool: {name}"}}
            self.calls.append((name, args))
            if name in ("ui_observe", "observe"):
                # Exact canonical `SemanticTree::to_json_filtered()` structure (text content block)
                tree = {
                    "surface_id": "osmund-shell.primary",
                    "app_id": "osmund-shell",
                    "layout_id": "macos",
                    "timestamp_unix_ms": 1735500000000,
                    "focused_node_id": "shell.input.search",
                    "root": {
                        "id": "root",
                        "role": "window",
                        "name": "OSmund Shell",
                        "rect": {"x": 0, "y": 0, "w": 1920, "h": 1080},
                        "state": {"enabled": True, "visible": True, "focused": False},
                        "actions": [],
                        "children": self.children,
                    },
                }
                return {"jsonrpc": "2.0", "id": rid, "result": {
                    "content": [{"type": "text", "text": json.dumps(tree)}]
                }}
            if name in ("ui_find", "find"):
                q = str(args.get("name_contains") or args.get("query") or "").lower()
                matches = [n for n in self.children if n.get("state", {}).get("visible", True) and q in str(n.get("name", "")).lower()]
                return {"jsonrpc": "2.0", "id": rid, "result": {
                    "content": [{"type": "text", "text": json.dumps({"surface_id": "osmund-shell.primary", "count": len(matches), "matches": matches})}]
                }}
            if name in ("ui_stop", "stop"):
                return {"jsonrpc": "2.0", "id": rid, "result": {
                    "content": [{"type": "text", "text": json.dumps({"stopped": True, "reason": "hud_stop_clicked"})}]
                }}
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
    def test_unix_socket_discovery_all_13_osmund_ui_tools_tree_redaction_and_arg_normalization(self) -> None:
        mock_srv = _MockOsmundUiServer()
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

                # 1. `ui_observe` parses nested Rust SemanticTree (skips invisible node, masks password, redacts secrets)
                els, meta = router.observe()
                self.assertEqual(len(els), 3)  # hidden node skipped cleanly!
                self.assertEqual(meta["vision_tokens"], 0)
                self.assertEqual(meta["surfaces"][0]["surface_id"], "osmund-shell.primary")
                self.assertEqual(meta["surfaces"][0]["layout_id"], "macos")
                self.assertEqual(els[0].id, "s1")
                self.assertEqual(els[0].source, "semantic-mcp")
                self.assertTrue(els[0].clickable)
                self.assertTrue(els[1].focused)
                self.assertTrue(els[1].editable)
                self.assertNotIn("sk-proj-secret1234567890123456", els[0].name)
                self.assertEqual(els[2].value, "")
                self.assertTrue(els[2].sensitive)

                # 2. `ui_find` sends canonical `name_contains`
                matches, _ = router.find("search")
                self.assertEqual(len(matches), 1)
                self.assertEqual(matches[0]["id"], "shell.input.search")

                # 3. Exercise all remaining 10 mutating `ui_*` tools + verify wire normalization!
                for tool, args in (
                    ("ui_click", {"id": "s1"}),
                    ("ui_right_click", {"id": "s1"}),
                    ("ui_hover", {"id": "s1"}),
                    ("ui_type", {"id": "s2", "text": "hello", "submit": True}),
                    ("ui_key", {"combo": "Return"}),
                    ("ui_scroll", {"id": "s2", "dx": 0, "dy": -120}),
                    ("ui_focus", {"id": "s2"}),
                    ("ui_set_prop", {"id": "s2", "prop": "visible", "value": "true"}),
                    ("ui_ipc_call", {"target": "osmund-shell", "method": "settingsPage", "args": ["ai"]}),
                    ("ui_set_layout", {"layout": "kde"}),
                ):
                    res = router.act(tool, args)
                    self.assertTrue(res["ok"], f"{tool} failed: {res}")
                    self.assertEqual(res["tool"], tool)
                    self.assertEqual(res["vision_tokens"], 0)
                    dumped = json.dumps(res)
                    self.assertNotIn("gAAAAABmShouldBeStripped", dumped)
                    self.assertNotIn("CiQBShouldBeStripped", dumped)

                # Verify exact canonical `osmund-mcp` wire names & normalized argument keys
                calls_by_name = {n: a for n, a in mock_srv.calls}
                self.assertEqual(calls_by_name["ui_click"]["id"], "shell.btn.save")
                self.assertEqual(calls_by_name["ui_scroll"]["delta_y"], -120)
                self.assertEqual(calls_by_name["ui_set_prop"]["property"], "visible")
                self.assertEqual(calls_by_name["ui_set_layout"]["layout_id"], "kde")
                self.assertEqual(calls_by_name["ui_ipc_call"]["payload"], ["ai"])

                # 4. `ui_stop` always succeeds immediately even when screen is locked and disarms TakeoverGate
                stop_res = router.act("ui_stop", {}, screen_locked=True)
                self.assertTrue(stop_res["ok"])
                self.assertTrue(stop_res["stopped"])
                self.assertEqual(router.gate.aborted_reason, CancelReason.HUD_STOP_CLICKED)
                self.assertIn("ui_stop", {n for n, _ in mock_srv.calls})
            finally:
                stop.set()
                srv_sock.close()
                th.join(timeout=2.0)

    def test_root_pillar_socket_discovery_priority_and_router_cache(self) -> None:
        with tempfile.TemporaryDirectory(prefix="osmund-pillar-socks-") as td:
            rt_dir = _pl.Path(td)
            # Create canonical pillar sockets matching osmund-linux::SemanticSockets & osmund-doctor-core
            for name in ("osmund-doctor.sock", "osmund-wm.sock", "osmund-shell.sock"):
                (rt_dir / name).touch()
            with mock.patch.dict("os.environ", {"XDG_RUNTIME_DIR": str(rt_dir), "OSMUND_SEMANTIC_MCP_SERVERS": ""}, clear=False):
                eps = SM.discover_servers(include_path_bins=False)
                # Priority order: osmund-shell -> osmund-wm -> osmund-doctor
                self.assertEqual([e.name for e in eps[:3]], ["osmund-shell", "osmund-wm", "osmund-doctor"])
                self.assertTrue(all(e.transport == "unix" for e in eps[:3]))

                router = SM.SemanticMcpRouter()
                self.addCleanup(router.close)
                with mock.patch.object(SM, "discover_servers", wraps=SM.discover_servers) as spy:
                    first = router._endpoints()
                    second = router._endpoints()
                    self.assertEqual([e.name for e in first], [e.name for e in second])
                    self.assertEqual(spy.call_count, 1)  # TTL cache avoids repeated syscalls
                    router.refresh_servers()
                    self.assertEqual(spy.call_count, 2)

    def test_legacy_short_name_server_auto_fallback(self) -> None:
        legacy_srv = _MockOsmundUiServer(legacy_short_names=True)
        ep = SM.McpEndpoint(name="legacy-shell", transport="inproc", handler=legacy_srv.handle)
        router = SM.SemanticMcpRouter([ep], policy=SafetyPolicy(takeover_grace_ms=0))
        self.addCleanup(router.close)

        els, meta = router.observe()
        self.assertEqual(len(els), 3)
        self.assertEqual(meta["vision_tokens"], 0)
        res = router.act("ui_click", {"id": "s1"})
        self.assertTrue(res["ok"])
        # Client adapted seamlessly to short names on the legacy server
        self.assertEqual(legacy_srv.calls[-1][0], "click")

    def test_stdio_subprocess_mcp_server_clean_roundtrip(self) -> None:
        script = (
            "import sys, json\n"
            "for line in sys.stdin:\n"
            "    req = json.loads(line)\n"
            "    if 'id' not in req: continue\n"
            "    m = req['method']\n"
            "    if m == 'initialize': res = {'protocolVersion': '2025-06-18', 'capabilities': {'tools': {}}}\n"
            "    elif m == 'tools/list': res = {'tools': [{'name': 'ui_observe'}, {'name': 'ui_click'}]}\n"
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
            res = router.act("ui_click", {"id": "s1"})
            self.assertTrue(res["ok"])
            self.assertEqual(res["server"], "osmund-wm")
        finally:
            router.close()

    def test_takeover_gate_and_lock_screen_enforce_safety(self) -> None:
        mock_srv = _MockOsmundUiServer()
        ep = SM.McpEndpoint(name="osmund-shell", transport="inproc", handler=mock_srv.handle)
        router = SM.SemanticMcpRouter([ep], policy=SafetyPolicy(takeover_grace_ms=500))
        self.addCleanup(router.close)

        # Lock screen blocks mutating semantic actions
        locked = router.act("ui_click", {"id": "shell.btn.save"}, screen_locked=True)
        self.assertFalse(locked["ok"])
        self.assertTrue(locked["paused"])

        # Cancelling during grace countdown aborts without executing action
        ticks: list[int] = []
        cancelled = router.act(
            "ui_click",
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
        ok = router.act("ui_click", {"id": "shell.btn.save"}, on_grace_tick=ticks.append, sleep_fn=lambda _: None)
        self.assertTrue(ok["ok"])
        self.assertGreaterEqual(len(ticks), 1)

    def test_perception_cascade_and_router_prefer_zero_vision_first_and_fallback_on_canvas(self) -> None:
        mock_srv = _MockOsmundUiServer()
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
            [SM.McpEndpoint(name="osmund-shell", transport="inproc", handler=_MockOsmundUiServer(children=[]).handle)],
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

    def test_semantic_delta_diffs_schema_grammar_and_browser_cdp_adapter(self) -> None:
        # 1. Semantic delta diffing: first observe full, second identical -> 0 changed, third 1 mutated
        nodes = [
            {"id": f"n{i}", "role": "button", "name": f"Item {i}", "rect": {"x": i * 20, "y": 10, "w": 60, "h": 24},
             "state": {"enabled": True, "visible": True, "focused": False}, "actions": ["click"], "children": []}
            for i in range(12)
        ]
        srv = _MockOsmundUiServer(children=nodes)
        ep = SM.McpEndpoint(name="osmund-shell", transport="inproc", handler=srv.handle)
        rt = SM.SemanticMcpRouter([ep], policy=SafetyPolicy(takeover_grace_ms=0))
        self.addCleanup(rt.close)

        els0, m0 = rt.observe_delta()
        self.assertFalse(m0["is_delta"])
        self.assertEqual(len(els0), 12)

        # Second call identical -> 0 changed, 12 unchanged, 12x compression!
        els1, m1 = rt.observe_delta()
        self.assertTrue(m1["is_delta"])
        self.assertEqual(len(els1), 0)
        self.assertEqual(m1["unchanged_count"], 12)
        self.assertGreaterEqual(m1["delta_compression_x"], 10.0)
        self.assertGreater(m1["prompt_tokens_saved"], 100)
        self.assertIn("UI unchanged", SM.format_semantic_delta(els1, m1))

        # Mutate 1 node & remove 1 node -> only changed + removed emitted, unchanged s1 still clickable!
        srv.children[2] = {**srv.children[2], "name": "Item 2 Updated"}
        srv.children.pop()
        els2, m2 = rt.observe_delta()
        self.assertTrue(m2["is_delta"])
        self.assertEqual(len(els2), 1)
        self.assertEqual(els2[0].name, "Item 2 Updated")
        self.assertEqual(len(m2["removed_ids"]), 1)
        self.assertIn("REMOVED:", SM.format_semantic_delta(els2, m2))
        # Unchanged s1 is still mapped and clickable!
        click_unch = rt.act("ui_click", {"id": "s1"})
        self.assertTrue(click_unch["ok"])

        # 2. Strict GBNF/JSON schema locks canonical tools & live element IDs
        schema = SM.build_semantic_action_schema(els0[:3])
        self.assertEqual(schema["properties"]["tool"]["enum"], list(SM.CANONICAL_UI_TOOLS))
        self.assertEqual(schema["properties"]["id"]["enum"], ["s1", "s2", "s3"])

        # 3. BrowserSemanticAdapter bridges Chromium CDP DOM into canonical `servers.osmund-ui`
        from computer import Rect, UIElement
        fake_dom = [
            UIElement(id="b1", role="button", name="Publish story", rect=Rect(100, 200, 120, 36), source="cdp", clickable=True),
            UIElement(id="b2", role="textbox", name="Title", rect=Rect(100, 100, 400, 40), source="cdp", editable=True, clickable=True),
        ]
        clicked: list[tuple[str, bool]] = []
        filled: list[tuple[str, str, bool]] = []
        cdp_ep = SM.browser_cdp_endpoint(
            {"class": "brave-browser", "title": "Medium", "x": 0, "y": 0, "w": 1520, "h": 850},
            collect_fn=lambda *_a, **_k: (fake_dom, {"url": "https://medium.com/p/1/edit"}),
            click_fn=lambda el, right=False: (clicked.append((el.id, right)) or True, "ok"),
            fill_fn=lambda el, text, submit=False: (filled.append((el.id, text, submit)) or True, "ok"),
        )
        brt = SM.SemanticMcpRouter([cdp_ep], policy=SafetyPolicy(takeover_grace_ms=0))
        self.addCleanup(brt.close)

        bels, bmeta = brt.observe()
        self.assertEqual(len(bels), 2)
        self.assertEqual(bmeta["vision_tokens"], 0)
        self.assertEqual(bmeta["surfaces"][0]["surface_id"], "https://medium.com/p/1/edit")
        fmatches, _ = brt.find("publish")
        self.assertEqual(len(fmatches), 1)
        self.assertTrue(brt.act("ui_click", {"id": "s1"})["ok"])
        self.assertTrue(brt.act("ui_type", {"id": "s2", "text": "OSmund Launch", "submit": True})["ok"])
        self.assertEqual(clicked, [("b1", False)])
        self.assertEqual(filled, [("b2", "OSmund Launch", True)])


if __name__ == "__main__":
    unittest.main()

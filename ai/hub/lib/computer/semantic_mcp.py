"""Zero-Vision Semantic UI MCP client, auto-discovery, and safety router for OSmund AI.

Routes UI observation and widget/window actions directly to native OSmund JSON-RPC 2.0
MCP servers (`osmund-shell mcp`, `osmund-wm mcp`, `osmund mcp`, `osmund-doctor mcp`,
`osmund-mobile mcp`, `osmund-headless mcp`) implementing the canonical `servers.osmund-ui`
contract (`core/mcp-spec/osmund-mcp-contract.json` & `core/crates/osmund-mcp/src/semantic.rs`):
  - < 1 ms round-trip latency and 0 vision tokens (no grim screenshot, no OCR, no VLM)
  - Canonical 13 `ui_*` tools (with automatic fallback for legacy short-name servers):
      ui_observe, ui_find, ui_click, ui_right_click, ui_hover, ui_type (+ submit),
      ui_key, ui_scroll, ui_focus, ui_set_prop, ui_ipc_call, ui_set_layout, ui_stop
  - Parses both canonical nested `SemanticTree` (`root` + `state` + `actions` + `children`)
    and flat `nodes` payloads, enforcing `TakeoverGate`, opaque reasoning stripping
    (arXiv:2608.09867), password masking, and PII/secret redaction on every call.
  - Falls back cleanly to AT-SPI2 / OCR / Set-of-Mark / VLM only for opaque canvas or
    legacy surfaces with no semantic nodes.
"""
from __future__ import annotations

import atexit
import dataclasses
import json
import os
import pathlib
import shutil
import socket
import subprocess
import threading
import time
from typing import Any, Callable

from ai import osmund_paths as _op
from ai import reasoning_guard as _rg
from . import Rect, UIElement
from .takeover_gate import CancelReason, SafetyPolicy, TakeoverGate

PROTOCOL_VERSION = "2025-06-18"
OSMUND_UI_SERVER = "osmund-ui"

# Exact 13 canonical tools published by `core/mcp-spec/osmund-mcp-contract.json` (`servers.osmund-ui`)
# and `core/crates/osmund-mcp/src/semantic.rs` (`OSMUND_UI_TOOLS`).
CANONICAL_UI_TOOLS: tuple[str, ...] = (
    "ui_observe",
    "ui_find",
    "ui_click",
    "ui_right_click",
    "ui_hover",
    "ui_type",
    "ui_key",
    "ui_scroll",
    "ui_focus",
    "ui_set_prop",
    "ui_ipc_call",
    "ui_set_layout",
    "ui_stop",
)

CANONICAL_TO_SHORT: dict[str, str] = {
    tool: tool[3:] for tool in CANONICAL_UI_TOOLS
}
TOOL_ALIAS_TO_CANONICAL: dict[str, str] = {
    **{tool: tool for tool in CANONICAL_UI_TOOLS},
    **{short: tool for tool, short in CANONICAL_TO_SHORT.items()},
}

SUPPORTED_TOOLS: frozenset[str] = frozenset(TOOL_ALIAS_TO_CANONICAL.keys())
READ_ONLY_SEMANTIC_TOOLS: frozenset[str] = frozenset({"ui_observe", "ui_find", "observe", "find"})
EMERGENCY_STOP_TOOLS: frozenset[str] = frozenset({"ui_stop", "stop"})
MUTATING_SEMANTIC_TOOLS: frozenset[str] = SUPPORTED_TOOLS - READ_ONLY_SEMANTIC_TOOLS - EMERGENCY_STOP_TOOLS

# Discovery priority: shell/wm UI trees first, then OS pillar servers.
NATIVE_MCP_BINARIES: tuple[str, ...] = (
    "osmund-shell",
    "osmund-wm",
    "osmund",
    "osmund-doctor",
    "osmund-mobile",
    "osmund-headless",
)

# Typical vision token cost of a single 1024px+ VLM screenshot observation (for telemetry/benchmarks).
LEGACY_VISION_TOKENS_PER_SCREENSHOT = 1024

_CONTAINER_ROLES: frozenset[str] = frozenset({
    "window", "panel", "dialog", "toolbar", "dock", "menu", "scroll_area",
})
_CLICKABLE_ROLES: frozenset[str] = frozenset({
    "button", "push button", "toggle", "checkbox", "radio", "radio_button",
    "menuitem", "menu_item", "menu item", "tab", "page tab", "link",
    "listitem", "list_item", "list item", "icon", "switch", "chip",
})
_EDITABLE_ROLES: frozenset[str] = frozenset({
    "entry", "textbox", "text", "text_field", "input", "password", "password_field", "search",
})


def canonicalize_tool_name(name: str) -> str | None:
    """Normalize any canonical `ui_*` or legacy short semantic tool name to canonical `ui_*`."""
    return TOOL_ALIAS_TO_CANONICAL.get((name or "").strip().lower())


@dataclasses.dataclass(frozen=True)
class McpEndpoint:
    name: str
    transport: str                     # "unix" | "stdio" | "inproc"
    socket_path: str = ""
    command: tuple[str, ...] = ()
    handler: Callable[[dict[str, Any]], dict[str, Any] | None] | None = None


def _redact_string(text: str) -> str:
    s = _rg.redact_opaque_reasoning_text(text or "", strip_think=True)
    try:
        from ai import providers as ap
        s = ap.redact_text(s)
    except Exception:
        pass
    return s


def _sanitize_value(val: Any) -> Any:
    cleaned = _rg.strip_opaque_reasoning_obj(val)
    if isinstance(cleaned, str):
        return _redact_string(cleaned)
    if isinstance(cleaned, dict):
        return {k: _sanitize_value(v) for k, v in cleaned.items()}
    if isinstance(cleaned, list):
        return [_sanitize_value(v) for v in cleaned]
    return cleaned


def _parse_env_endpoints(raw: str) -> list[McpEndpoint]:
    out: list[McpEndpoint] = []
    for item in (raw or "").split(","):
        item = item.strip()
        if not item:
            continue
        if "=" in item:
            name, target = item.split("=", 1)
            name, target = name.strip(), target.strip()
        else:
            target = item
            name = pathlib.Path(target.split()[0]).stem
        if not name or not target:
            continue
        if target.startswith("/") and (target.endswith(".sock") or os.path.exists(target)):
            out.append(McpEndpoint(name=name, transport="unix", socket_path=target))
        else:
            parts = tuple(target.split())
            if len(parts) == 1:
                parts = (parts[0], "mcp")
            out.append(McpEndpoint(name=name, transport="stdio", command=parts))
    return out


def discover_servers(
    *,
    extra_socket_dirs: tuple[pathlib.Path, ...] = (),
    include_path_bins: bool = True,
) -> list[McpEndpoint]:
    """Auto-discover local OSmund native `<bin> mcp` AF_UNIX sockets and stdio servers.

    Checks in priority order:
      1. Explicit `OSMUND_SEMANTIC_MCP_SERVERS` env override
      2. Canonical pillar AF_UNIX sockets matching `osmund-linux::SemanticSockets` &
         `osmund-doctor-core::osmund_doctor_socket_path()`:
         `$XDG_RUNTIME_DIR/{osmund-shell,osmund-wm,osmund,osmund-doctor,osmund-headless}.sock`
         and `/run/osmund/<name>.sock`
      3. Dedicated `mcp/*.sock` directories (`$XDG_RUNTIME_DIR/osmund/mcp/`, `/run/osmund/mcp/`,
         legacy `$XDG_RUNTIME_DIR/obuntu/mcp/`)
      4. Native `<bin> mcp` executables on `PATH`
    """
    found: list[McpEndpoint] = []
    seen_names: set[str] = set()

    # 1. Explicit override: OSMUND_SEMANTIC_MCP_SERVERS="osmund-shell=/run/.../shell.sock,osmund-wm=osmund-wm mcp"
    env_spec = os.environ.get("OSMUND_SEMANTIC_MCP_SERVERS", "").strip()
    for ep in _parse_env_endpoints(env_spec):
        if ep.name not in seen_names:
            seen_names.add(ep.name)
            found.append(ep)

    # 2. Canonical pillar root AF_UNIX sockets (`$XDG_RUNTIME_DIR/osmund-*.sock`, `/run/osmund/osmund-*.sock`)
    xdg_run = os.environ.get("XDG_RUNTIME_DIR", "").strip()
    pillar_dirs: list[pathlib.Path] = []
    if xdg_run:
        pillar_dirs.append(pathlib.Path(xdg_run))
    pillar_dirs.append(_op.run_dir())
    for pdir in pillar_dirs:
        if not pdir.is_dir():
            continue
        for name in NATIVE_MCP_BINARIES:
            if name in seen_names:
                continue
            sp = pdir / f"{name}.sock"
            if sp.exists():
                seen_names.add(name)
                found.append(McpEndpoint(name=name, transport="unix", socket_path=str(sp)))

    # 3. Live UNIX sockets under extra dirs, $XDG_RUNTIME_DIR/osmund/mcp/, /run/osmund/mcp/, legacy obuntu/mcp/
    sock_dirs: list[pathlib.Path] = list(extra_socket_dirs)
    sock_dirs.extend([
        _op.runtime_dir() / "mcp",
        _op.run_dir() / "mcp",
        _op.legacy_runtime_dir() / "mcp",
    ])
    for sdir in sock_dirs:
        if not sdir.is_dir():
            continue
        try:
            entries = sorted(sdir.glob("*.sock"))
        except OSError:
            continue
        for sp in entries:
            name = sp.stem
            if name not in seen_names:
                seen_names.add(name)
                found.append(McpEndpoint(name=name, transport="unix", socket_path=str(sp)))

    # 4. Native `<bin> mcp` executables on PATH (skipped during isolated unit tests unless explicitly requested)
    if include_path_bins and os.environ.get("OBUNTU_TESTING") != "1":
        for binary in NATIVE_MCP_BINARIES:
            if binary in seen_names:
                continue
            resolved = shutil.which(binary)
            if resolved:
                seen_names.add(binary)
                found.append(McpEndpoint(name=binary, transport="stdio", command=(resolved, "mcp")))

    return found


def _normalize_wire_args(
    canonical_tool: str,
    args: dict[str, Any],
    *,
    server_name: str = "",
) -> dict[str, Any]:
    """Normalize caller kwargs to match `core/crates/osmund-mcp/src/semantic.rs` wire schema."""
    out = dict(args)
    if canonical_tool == "ui_find":
        q = out.pop("query", None)
        if isinstance(q, str) and q.strip() and "name_contains" not in out and "name" not in out:
            out["name_contains"] = q.strip()
    elif canonical_tool == "ui_scroll":
        if "dx" in out and "delta_x" not in out:
            out["delta_x"] = int(out.pop("dx"))
        if "dy" in out and "delta_y" not in out:
            out["delta_y"] = int(out.pop("dy"))
    elif canonical_tool == "ui_set_prop":
        if "prop" in out and "property" not in out:
            out["property"] = str(out.pop("prop"))
    elif canonical_tool == "ui_ipc_call":
        if "args" in out and "payload" not in out:
            out["payload"] = out.pop("args")
        if "target" not in out and server_name:
            out["target"] = server_name
    elif canonical_tool == "ui_set_layout":
        if "layout" in out and "layout_id" not in out:
            out["layout_id"] = str(out.pop("layout"))
    return out


class SemanticMcpClient:
    """Persistent, low-latency JSON-RPC 2.0 MCP client for a single OSmund semantic server."""

    def __init__(self, endpoint: McpEndpoint, *, timeout_s: float = 1.5) -> None:
        self.endpoint = endpoint
        self.timeout_s = float(timeout_s)
        self._lock = threading.Lock()
        self._req_id = 0
        self._initialized = False
        self._tools: set[str] | None = None
        self._prefer_short_names = False
        self._sock: socket.socket | None = None
        self._sock_rfile: Any = None
        self._proc: subprocess.Popen[str] | None = None

    def _next_id(self) -> int:
        self._req_id += 1
        return self._req_id

    def _ensure_connected(self) -> None:
        if self.endpoint.transport == "inproc":
            return
        if self.endpoint.transport == "unix":
            if self._sock is None:
                s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
                s.settimeout(self.timeout_s)
                s.connect(self.endpoint.socket_path)
                self._sock = s
                self._sock_rfile = s.makefile("r", encoding="utf-8", errors="replace")
            return
        if self.endpoint.transport == "stdio":
            if self._proc is None or self._proc.poll() is not None:
                self._proc = subprocess.Popen(
                    list(self.endpoint.command),
                    stdin=subprocess.PIPE,
                    stdout=subprocess.PIPE,
                    stderr=subprocess.DEVNULL,
                    text=True,
                    bufsize=1,
                )
                self._initialized = False
            return
        raise ValueError(f"Unsupported MCP transport: {self.endpoint.transport!r}")

    def _send_rpc(self, payload: dict[str, Any], *, expect_reply: bool = True) -> dict[str, Any] | None:
        if self.endpoint.transport == "inproc":
            assert self.endpoint.handler is not None
            return self.endpoint.handler(payload)

        line = json.dumps(payload, separators=(",", ":"), ensure_ascii=False) + "\n"
        self._ensure_connected()

        if self.endpoint.transport == "unix":
            assert self._sock is not None and self._sock_rfile is not None
            self._sock.sendall(line.encode("utf-8"))
            if not expect_reply:
                return None
            raw = self._sock_rfile.readline()
            if not raw:
                self._drop_connection()
                raise ConnectionError(f"EOF from semantic MCP socket {self.endpoint.socket_path}")
            return json.loads(raw)

        assert self._proc is not None and self._proc.stdin is not None and self._proc.stdout is not None
        self._proc.stdin.write(line)
        self._proc.stdin.flush()
        if not expect_reply:
            return None
        raw = self._proc.stdout.readline()
        if not raw:
            self._drop_connection()
            raise ConnectionError(f"EOF from semantic MCP process {self.endpoint.name}")
        return json.loads(raw)

    def _ensure_initialized(self) -> None:
        if self._initialized:
            return
        resp = self._send_rpc({
            "jsonrpc": "2.0",
            "id": self._next_id(),
            "method": "initialize",
            "params": {
                "protocolVersion": PROTOCOL_VERSION,
                "capabilities": {},
                "clientInfo": {"name": "osmund-ai", "version": "1.0.0"},
            },
        })
        if not isinstance(resp, dict) or "error" in resp:
            raise RuntimeError(f"MCP initialize failed for {self.endpoint.name}: {resp}")
        self._send_rpc({"jsonrpc": "2.0", "method": "notifications/initialized", "params": {}}, expect_reply=False)
        self._initialized = True

    def list_tools(self) -> set[str]:
        with self._lock:
            if self._tools is not None:
                return set(self._tools)
            self._ensure_initialized()
            resp = self._send_rpc({"jsonrpc": "2.0", "id": self._next_id(), "method": "tools/list", "params": {}})
            tools_raw = ((resp or {}).get("result") or {}).get("tools") or []
            names = {str(t.get("name", "")) for t in tools_raw if isinstance(t, dict) and t.get("name")}
            self._tools = names
            if names and not any(n.startswith("ui_") for n in names) and any(n in CANONICAL_TO_SHORT.values() for n in names):
                self._prefer_short_names = True
            return set(names)

    def _wire_tool_name(self, canonical_name: str) -> str:
        short = CANONICAL_TO_SHORT.get(canonical_name, canonical_name)
        if self._tools is not None:
            if canonical_name in self._tools:
                return canonical_name
            if short in self._tools:
                return short
        if self._prefer_short_names:
            return short
        return canonical_name

    def call_tool(self, name: str, arguments: dict[str, Any] | None = None) -> tuple[dict[str, Any], float]:
        """Invoke a native semantic MCP tool (canonical `ui_*` first, auto-fallback to legacy short name)."""
        canonical = canonicalize_tool_name(name) or name
        wire_name = self._wire_tool_name(canonical)
        t0 = time.perf_counter()
        with self._lock:
            self._ensure_initialized()
            resp = self._send_rpc({
                "jsonrpc": "2.0",
                "id": self._next_id(),
                "method": "tools/call",
                "params": {"name": wire_name, "arguments": arguments or {}},
            })
            # Seamless fallback for older servers advertising only unprefixed tool names
            if (
                isinstance(resp, dict)
                and "error" in resp
                and wire_name == canonical
                and canonical in CANONICAL_TO_SHORT
            ):
                err_obj = resp.get("error") or {}
                err_msg = str(err_obj.get("message", "")).lower()
                err_code = err_obj.get("code")
                if err_code == -32601 or "unknown tool" in err_msg or "not found" in err_msg:
                    short_name = CANONICAL_TO_SHORT[canonical]
                    resp2 = self._send_rpc({
                        "jsonrpc": "2.0",
                        "id": self._next_id(),
                        "method": "tools/call",
                        "params": {"name": short_name, "arguments": arguments or {}},
                    })
                    if isinstance(resp2, dict) and "error" not in resp2:
                        self._prefer_short_names = True
                        resp = resp2
        dt_ms = (time.perf_counter() - t0) * 1000.0
        if not isinstance(resp, dict):
            raise RuntimeError(f"Invalid JSON-RPC response from {self.endpoint.name}")
        if "error" in resp:
            err = resp["error"]
            raise RuntimeError(f"MCP tool {wire_name} failed on {self.endpoint.name}: {err}")
        result = resp.get("result") or {}
        if result.get("isError"):
            parsed_err = _extract_tool_payload(result)
            raise RuntimeError(f"MCP tool {wire_name} returned error on {self.endpoint.name}: {parsed_err}")
        parsed = _extract_tool_payload(result)
        return parsed, dt_ms

    def _drop_connection(self) -> None:
        self._initialized = False
        if self._sock_rfile is not None:
            try:
                self._sock_rfile.close()
            except Exception:
                pass
            self._sock_rfile = None
        if self._sock is not None:
            try:
                self._sock.close()
            except Exception:
                pass
            self._sock = None
        if self._proc is not None:
            try:
                if self._proc.stdin:
                    self._proc.stdin.close()
                if self._proc.stdout:
                    self._proc.stdout.close()
                self._proc.terminate()
                self._proc.wait(timeout=1.0)
            except Exception:
                try:
                    self._proc.kill()
                except Exception:
                    pass
            self._proc = None

    def close(self) -> None:
        with self._lock:
            self._drop_connection()


def _extract_tool_payload(result: dict[str, Any]) -> dict[str, Any]:
    """Normalize MCP `tools/call` responses (structuredContent or JSON-in-text content blocks)."""
    sc = result.get("structuredContent")
    if isinstance(sc, dict):
        return sc
    content = result.get("content")
    if isinstance(content, list):
        if len(content) == 1:
            b0 = content[0]
            if isinstance(b0, dict) and b0.get("type") == "text":
                t0 = b0.get("text")
                if isinstance(t0, str) and t0:
                    try:
                        obj = json.loads(t0)
                        return obj if isinstance(obj, dict) else {"data": obj}
                    except ValueError:
                        return {"text": t0}
        texts = [
            b["text"] for b in content
            if isinstance(b, dict) and b.get("type") == "text" and isinstance(b.get("text"), str) and b["text"]
        ]
        if texts:
            joined = "\n".join(texts).strip()
            try:
                obj = json.loads(joined)
                return obj if isinstance(obj, dict) else {"data": obj}
            except ValueError:
                return {"text": joined}
    return result if isinstance(result, dict) else {}


def _flatten_semantic_tree(root: dict[str, Any], out: list[dict[str, Any]], *, max_nodes: int) -> None:
    """Pre-order flatten of canonical Rust `osmund-mcp` `SemanticNode` trees (`root` + `children`)."""
    if len(out) >= max_nodes or not isinstance(root, dict):
        return
    state = root.get("state") if isinstance(root.get("state"), dict) else {}
    if state.get("visible") is False:
        return
    role_l = str(root.get("role") or root.get("kind") or "").lower()
    children = root.get("children") if isinstance(root.get("children"), list) else []
    actions = root.get("actions") if isinstance(root.get("actions"), list) else []
    # Emit every non-container node, plus containers only when they expose explicit interactive actions.
    if actions or role_l not in _CONTAINER_ROLES:
        out.append(root)
        if len(out) >= max_nodes:
            return
    for ch in children:
        if len(out) >= max_nodes:
            break
        if isinstance(ch, dict):
            _flatten_semantic_tree(ch, out, max_nodes=max_nodes)


def _extract_observe_nodes(payload: dict[str, Any], *, max_nodes: int) -> list[dict[str, Any]]:
    """Extract normalized node dicts from either canonical `SemanticTree` (`root`) or flat `nodes`."""
    if isinstance(payload.get("root"), dict):
        flat: list[dict[str, Any]] = []
        _flatten_semantic_tree(payload["root"], flat, max_nodes=max_nodes)
        return flat
    nodes = payload.get("nodes") or payload.get("elements") or payload.get("tree") or []
    if isinstance(nodes, dict):
        flat = []
        _flatten_semantic_tree(nodes, flat, max_nodes=max_nodes)
        return flat
    return [n for n in nodes if isinstance(n, dict)][:max_nodes]


def _node_to_ui_element(
    node: dict[str, Any],
    idx: int,
    server_name: str,
    *,
    redact_pii: bool = True,
) -> UIElement:
    """Convert a canonical `osmund-ui` `SemanticNode` or flat node dict into a `UIElement`."""
    sem_id = str(node.get("id") or node.get("node_id") or f"{server_name}:{idx}")
    role = str(node.get("role") or node.get("kind") or "widget")
    state = node.get("state") if isinstance(node.get("state"), dict) else {}
    actions_raw = node.get("actions") if isinstance(node.get("actions"), list) else []
    actions_set = {str(a).lower() for a in actions_raw}

    raw_name = str(node.get("label") or node.get("name") or node.get("text") or "")
    raw_val = str(state.get("value") if state.get("value") is not None else (node.get("value") or ""))
    role_l = role.lower()
    sensitive = bool(
        node.get("sensitive")
        or node.get("password")
        or state.get("sensitive")
        or state.get("password")
        or "password" in role_l
    )
    if sensitive:
        raw_val = ""
    elif redact_pii:
        raw_name = _redact_string(raw_name)
        raw_val = _redact_string(raw_val)
    else:
        raw_name = _rg.strip_think_tags(raw_name)
        raw_val = _rg.strip_think_tags(raw_val)

    r = node.get("rect") or node.get("bounds") or {}
    if isinstance(r, (list, tuple)) and len(r) >= 4:
        rect = Rect(int(r[0]), int(r[1]), max(1, int(r[2])), max(1, int(r[3])))
    elif isinstance(r, dict):
        rect = Rect(
            int(r.get("x", 0)),
            int(r.get("y", 0)),
            max(1, int(r.get("w", r.get("width", 1)))),
            max(1, int(r.get("h", r.get("height", 1)))),
        )
    else:
        rect = Rect(0, 0, 1, 1)

    focused = bool(state.get("focused", node.get("focused", False)))
    checked = state.get("checked") if "checked" in state else node.get("checked")
    clickable = bool(
        node.get(
            "clickable",
            bool(actions_set & {"click", "right_click", "ui_click", "ui_right_click"})
            or role_l in _CLICKABLE_ROLES,
        )
    )
    editable = bool(
        node.get(
            "editable",
            bool(actions_set & {"type", "ui_type"}) or role_l in _EDITABLE_ROLES,
        )
    )
    return UIElement(
        id=f"s{idx}",
        role=role,
        name=raw_name[:120],
        rect=rect,
        source="semantic-mcp",
        value=raw_val[:120],
        focused=focused,
        checked=checked,
        sensitive=sensitive,
        clickable=clickable,
        editable=editable,
        score=1.0,
        _cdp_meta={"semantic_server": server_name, "semantic_id": sem_id},
    )


class SemanticMcpRouter:
    """Unified Zero-Vision Semantic MCP orchestrator (`servers.osmund-ui`) with TakeoverGate & privacy."""

    def __init__(
        self,
        endpoints: list[McpEndpoint] | None = None,
        *,
        policy: SafetyPolicy | None = None,
        redact_pii: bool = True,
        timeout_s: float = 1.5,
    ) -> None:
        self._explicit_endpoints = endpoints
        self.policy = policy if policy is not None else SafetyPolicy()
        self.gate = TakeoverGate(self.policy)
        self.redact_pii = bool(redact_pii)
        self.timeout_s = float(timeout_s)
        self._clients: dict[str, SemanticMcpClient] = {}
        self._node_map: dict[str, tuple[str, str]] = {}  # UIElement.id ("s1") -> (server_name, semantic_node_id)
        self._endpoints_cache: list[McpEndpoint] | None = None
        self._endpoints_ts: float = 0.0
        self._discovery_ttl_s: float = 2.0
        self.stats: dict[str, Any] = {
            "semantic_observes": 0,
            "semantic_actions": 0,
            "vision_tokens_used": 0,
            "vision_tokens_saved": 0,
            "last_round_trip_ms": 0.0,
        }
        atexit.register(self.close)

    def refresh_servers(self) -> list[McpEndpoint]:
        """Invalidate the endpoint discovery cache and re-scan local sockets/binaries."""
        self._endpoints_cache = None
        self._endpoints_ts = 0.0
        return self._endpoints()

    def _endpoints(self) -> list[McpEndpoint]:
        if self._explicit_endpoints is not None:
            return list(self._explicit_endpoints)
        now = time.monotonic()
        if self._endpoints_cache is not None and (now - self._endpoints_ts) < self._discovery_ttl_s:
            return list(self._endpoints_cache)
        eps = discover_servers()
        self._endpoints_cache = eps
        self._endpoints_ts = now
        return list(eps)

    def _client_for(self, ep: McpEndpoint) -> SemanticMcpClient:
        cli = self._clients.get(ep.name)
        if cli is None:
            cli = SemanticMcpClient(ep, timeout_s=self.timeout_s)
            self._clients[ep.name] = cli
        return cli

    def available_servers(self) -> list[dict[str, Any]]:
        return [
            {"name": ep.name, "transport": ep.transport, "target": ep.socket_path or " ".join(ep.command)}
            for ep in self._endpoints()
        ]

    def observe(
        self,
        *,
        max_elements: int = 80,
        max_depth: int | None = None,
        include_hidden: bool = False,
        redact_pii: bool | None = None,
    ) -> tuple[list[UIElement], dict[str, Any]]:
        """Query all discovered native `osmund-ui` MCP servers via `ui_observe` (0 vision tokens, <1 ms)."""
        redact = self.redact_pii if redact_pii is None else bool(redact_pii)
        elements: list[UIElement] = []
        self._node_map.clear()
        meta: dict[str, Any] = {
            "servers": [],
            "round_trip_ms": 0.0,
            "vision_tokens": 0,
            "active_window": {},
            "windows": [],
            "surfaces": [],
        }
        obs_args: dict[str, Any] = {}
        if max_depth is not None:
            obs_args["max_depth"] = int(max_depth)
        if include_hidden:
            obs_args["include_hidden"] = True

        idx = 0
        for ep in self._endpoints():
            try:
                cli = self._client_for(ep)
                payload, dt_ms = cli.call_tool("ui_observe", obs_args)
            except Exception:
                continue
            meta["servers"].append(ep.name)
            meta["round_trip_ms"] = round(meta["round_trip_ms"] + dt_ms, 3)

            if payload.get("surface_id") or payload.get("app_id"):
                surf_info = {
                    "server": ep.name,
                    "surface_id": str(payload.get("surface_id", "")),
                    "app_id": str(payload.get("app_id", "")),
                    "layout_id": str(payload.get("layout_id", "")),
                    "focused_node_id": payload.get("focused_node_id"),
                }
                meta["surfaces"].append(_sanitize_value(surf_info) if redact else surf_info)

            if not meta["active_window"]:
                if isinstance(payload.get("active_window"), dict):
                    meta["active_window"] = _sanitize_value(payload["active_window"]) if redact else payload["active_window"]
                elif isinstance(payload.get("root"), dict):
                    root = payload["root"]
                    rr = root.get("rect") if isinstance(root.get("rect"), dict) else {}
                    aw = {
                        "class": str(payload.get("app_id") or ep.name),
                        "title": str(root.get("name") or payload.get("surface_id") or ep.name),
                        "x": int(rr.get("x", 0)),
                        "y": int(rr.get("y", 0)),
                        "w": int(rr.get("w", 0)),
                        "h": int(rr.get("h", 0)),
                    }
                    meta["active_window"] = _sanitize_value(aw) if redact else aw
            if isinstance(payload.get("windows"), list) and not meta["windows"]:
                meta["windows"] = _sanitize_value(payload["windows"]) if redact else payload["windows"]

            nodes = _extract_observe_nodes(payload, max_nodes=max(1, max_elements - len(elements)))
            for node in nodes:
                idx += 1
                el = _node_to_ui_element(node, idx, ep.name, redact_pii=redact)
                sem_id = str(node.get("id") or node.get("node_id") or f"{ep.name}:{idx}")
                self._node_map[el.id] = (ep.name, sem_id)
                elements.append(el)
                if len(elements) >= max_elements:
                    break
            if len(elements) >= max_elements:
                break

        if elements:
            self.stats["semantic_observes"] += 1
            self.stats["vision_tokens_saved"] += LEGACY_VISION_TOKENS_PER_SCREENSHOT
            self.stats["last_round_trip_ms"] = meta["round_trip_ms"]
        return elements, meta

    def find(
        self,
        query: str,
        *,
        role: str = "",
        server: str = "",
        max_results: int = 32,
    ) -> tuple[list[dict[str, Any]], float]:
        """Zero-vision semantic node query via canonical `ui_find` tool."""
        matches: list[dict[str, Any]] = []
        tot_ms = 0.0
        for ep in self._endpoints():
            if server and ep.name != server:
                continue
            try:
                cli = self._client_for(ep)
                args: dict[str, Any] = {"name_contains": query, "query": query, "max_results": int(max_results)}
                if role:
                    args["role"] = role
                payload, dt_ms = cli.call_tool("ui_find", args)
                tot_ms += dt_ms
                items = payload.get("matches") or payload.get("nodes") or payload.get("elements") or []
                for it in items if isinstance(items, list) else []:
                    if isinstance(it, dict):
                        entry = _sanitize_value(it) if self.redact_pii else dict(it)
                        entry.setdefault("server", ep.name)
                        matches.append(entry)
            except Exception:
                continue
        return matches, round(tot_ms, 3)

    def stop(self, *, server: str = "") -> dict[str, Any]:
        """Immediately disarm local TakeoverGate and broadcast `ui_stop` to connected semantic server(s)."""
        self.gate.cancel(CancelReason.HUD_STOP_CLICKED)
        stopped: list[str] = []
        tot_ms = 0.0
        for ep in self._endpoints():
            if server and ep.name != server:
                continue
            if not server and ep.name not in self._clients and self._explicit_endpoints is None:
                continue
            try:
                cli = self._client_for(ep)
                _, dt_ms = cli.call_tool("ui_stop", {})
                tot_ms += dt_ms
                stopped.append(ep.name)
            except Exception:
                continue
        return {
            "ok": True,
            "stopped": True,
            "servers": stopped,
            "round_trip_ms": round(tot_ms, 3),
            "vision_tokens": 0,
        }

    def resolve_semantic_target(self, target: str, el: UIElement | None = None) -> tuple[str, str] | None:
        """Map a UIElement or target ID (`s1` or `osmund-shell:btn-save`) to `(server_name, semantic_id)`."""
        if el is not None and el.source == "semantic-mcp":
            if el.id in self._node_map:
                return self._node_map[el.id]
            meta = getattr(el, "_cdp_meta", None) or {}
            if meta.get("semantic_server") and meta.get("semantic_id"):
                return str(meta["semantic_server"]), str(meta["semantic_id"])
        t = (target or "").strip()
        if t in self._node_map:
            return self._node_map[t]
        if ":" in t:
            srv, sid = t.split(":", 1)
            known = {ep.name for ep in self._endpoints()}
            if srv in known and sid:
                return srv, sid
        return None

    def act(
        self,
        tool: str,
        arguments: dict[str, Any] | None = None,
        *,
        server: str = "",
        target_el: UIElement | None = None,
        screen_locked: bool = False,
        on_grace_tick: Callable[[int], None] | None = None,
        check_cancel: Callable[[], CancelReason | None] | None = None,
        sleep_fn: Callable[[float], None] = time.sleep,
    ) -> dict[str, Any]:
        """Execute a native `servers.osmund-ui` MCP tool with TakeoverGate, privacy & PII enforcement."""
        canonical = canonicalize_tool_name(tool)
        if canonical is None:
            return {"ok": False, "error": f"Unsupported semantic MCP tool: {tool!r}", "vision_tokens": 0}

        # Emergency stop (`ui_stop`) ALWAYS executes immediately — never blocked by lock screen or grace.
        if canonical == "ui_stop":
            return self.stop(server=server)

        if screen_locked and self.policy.pause_on_lock_screen:
            self.gate.cancel(CancelReason.SCREEN_LOCKED)
            return {"ok": False, "paused": True, "reason": "screen_locked", "vision_tokens": 0}

        args = dict(arguments or {})
        resolved_server = server
        if canonical != "ui_ipc_call" and (
            target_el is not None or isinstance(args.get("id"), str) or isinstance(args.get("target"), str)
        ):
            raw_t = str(args.get("id") or args.get("target") or "")
            mapped = self.resolve_semantic_target(raw_t, target_el)
            if mapped is not None:
                srv, sid = mapped
                resolved_server = resolved_server or srv
                args["id"] = sid
                args.pop("target", None)

        if canonical in MUTATING_SEMANTIC_TOOLS:
            if not self.policy.allow_mcp_control:
                return {"ok": False, "blocked": True, "reason": "allow_mcp_control_disabled", "vision_tokens": 0}
            cancelled = self.gate.run_grace_countdown(
                on_tick=on_grace_tick,
                check_cancel=check_cancel,
                sleep_fn=sleep_fn,
            )
            if cancelled is not None:
                return {"ok": False, "cancelled": True, "reason": cancelled.value, "vision_tokens": 0}

        eps = self._endpoints()
        chosen = None
        if resolved_server:
            chosen = next((ep for ep in eps if ep.name == resolved_server), None)
        elif eps:
            chosen = eps[0]
        if chosen is None:
            return {"ok": False, "error": "No native OSmund semantic MCP server available", "vision_tokens": 0}

        wire_args = _normalize_wire_args(canonical, args, server_name=chosen.name)
        # Scrub any accidental opaque reasoning blobs from outbound arguments
        clean_args = _rg.strip_opaque_reasoning_obj(wire_args)
        cli = self._client_for(chosen)
        payload, dt_ms = cli.call_tool(canonical, clean_args)
        safe_payload = _sanitize_value(payload) if self.redact_pii else _rg.strip_opaque_reasoning_obj(payload)
        self.stats["semantic_actions"] += 1
        self.stats["last_round_trip_ms"] = round(dt_ms, 3)
        return {
            "ok": bool(safe_payload.get("ok", True)),
            "server": chosen.name,
            "tool": canonical,
            "round_trip_ms": round(dt_ms, 3),
            "vision_tokens": 0,
            "result": safe_payload,
        }

    def close(self) -> None:
        for cli in list(self._clients.values()):
            cli.close()
        self._clients.clear()


_DEFAULT_ROUTER_LOCK = threading.Lock()
_DEFAULT_ROUTER: SemanticMcpRouter | None = None


def shared_router() -> SemanticMcpRouter:
    global _DEFAULT_ROUTER
    with _DEFAULT_ROUTER_LOCK:
        if _DEFAULT_ROUTER is None:
            _DEFAULT_ROUTER = SemanticMcpRouter()
        return _DEFAULT_ROUTER


def observe_semantic_tree(
    *,
    max_elements: int = 80,
    redact_pii: bool = True,
    router: SemanticMcpRouter | None = None,
) -> tuple[list[UIElement], dict[str, Any]]:
    """Convenience entry point for `perception.observe_desktop()` Zero-Vision-FIRST path."""
    if os.environ.get("OSMUND_SEMANTIC_MCP", "").strip().lower() in ("0", "off", "no", "false"):
        return [], {"servers": [], "round_trip_ms": 0.0, "vision_tokens": 0}
    rt = router or shared_router()
    return rt.observe(max_elements=max_elements, redact_pii=redact_pii)

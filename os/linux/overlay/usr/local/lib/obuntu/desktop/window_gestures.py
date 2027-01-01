"""Aero Snap (magnetic edge & corner tiling) and Aero Shake (shake-to-minimise-others)
for Obuntu floating windows on Hyprland 0.53+.

Communicates directly with Hyprland over its UNIX domain sockets
($XDG_RUNTIME_DIR/hypr/$HYPRLAND_INSTANCE_SIGNATURE/.socket.sock and .socket2.sock)
using Python stdlib socket.AF_UNIX — zero hyprctl subprocesses in the watch loop
and near-zero idle CPU (blocks on .socket2.sock via select when no floating
window is focused or when the screen is locked).
"""
from __future__ import annotations

import contextlib
import errno
import fcntl
import json
import math
import os
import pathlib
import select
import shutil
import signal
import socket
import subprocess
import sys
import threading
import time

from desktop import window_layout as wl

try:
    import lockstate as _lockstate
except Exception:  # pragma: no cover - optional standalone import
    _lockstate = None


DEFAULT_CONFIG: dict[str, Any] = {
    "edge_snap": True,
    "shake_minimize": True,
    "snap_threshold_px": 32,
    "corner_band_px": 140,
    "only_in_freedom": False,
}

BOOL_KEYS: frozenset[str] = frozenset({"edge_snap", "shake_minimize", "only_in_freedom"})
INT_KEYS: frozenset[str] = frozenset({"snap_threshold_px", "corner_band_px"})

SNAP_LABELS: dict[str, str] = {
    "left": "Left Half",
    "right": "Right Half",
    "top": "Top Half",
    "bottom": "Bottom Half",
    "maximize": "Maximise",
    "top-left": "Top-Left Quarter",
    "top-right": "Top-Right Quarter",
    "bottom-left": "Bottom-Left Quarter",
    "bottom-right": "Bottom-Right Quarter",
    "center": "Centre",
    "left-third": "Left Third",
    "center-third": "Centre Third",
    "right-third": "Right Third",
    "left-two-thirds": "Left Two-Thirds",
    "right-two-thirds": "Right Two-Thirds",
}

MINIMIZED_WS = "special:minimized"
SHELL_QML = "/usr/share/obuntu/quickshell/shell.qml"

# Watch loop tuning constants
IDLE_POLL_S = 0.150          # 150 ms when a floating window is focused
DRAG_POLL_S = 0.030          # 30 ms while actively dragging
LOCKED_POLL_S = 3.0          # 3 s while screen is locked (focus events still wake immediately on unlock)
REST_AFTER_S = 3.0           # mouse and window still this long: rest
REST_POLL_S = 0.500          # while resting, only ask where the mouse is: it moves before a window is dragged
DEEP_REST_AFTER_S = 20.0     # mouse still this long while resting: slow down further to save idle power
DEEP_REST_POLL_S = 1.500     # deep-rest cursor poll (any Hyprland window event still wakes at once)
HELD_POLL_S = 0.400          # while an app is full screen in the good part of a damaged screen
DROP_SETTLE_S = 0.180        # 180 ms of stillness marks drag release
CURSOR_RELEASE_PX = 3.0      # cursor moving >= 3 px while window is stationary proves release
POST_SNAP_GRACE_S = 0.450    # 450 ms grace after snapping so release twitch never auto-unsnaps
UNSNAP_DRAG_PX = 25.0        # drag > 25 px from snapped pos restores pre-snap size


# ---------------------------------------------------------------------------
# Paths & atomic JSON state helpers
# ---------------------------------------------------------------------------

def config_path() -> pathlib.Path:
    return wl.config_home() / "obuntu" / "window-gestures.json"


def runtime_dir() -> pathlib.Path:
    rt = os.environ.get("XDG_RUNTIME_DIR") or f"/run/user/{os.getuid()}"
    return pathlib.Path(rt)


def snap_state_path() -> pathlib.Path:
    return runtime_dir() / "obuntu-snap-state.json"


def shake_state_path() -> pathlib.Path:
    return runtime_dir() / "obuntu-shake-state.json"


def lock_path() -> pathlib.Path:
    return runtime_dir() / "obuntu-window-gestures.lock"


def pid_path() -> pathlib.Path:
    return runtime_dir() / "obuntu-window-gestures.pid"


def _read_json_dict(path: pathlib.Path) -> dict[str, Any]:
    try:
        data = json.loads(path.read_text(encoding="utf-8"))
        return data if isinstance(data, dict) else {}
    except (OSError, ValueError):
        return {}


def _write_json_atomic(path: pathlib.Path, data: dict[str, Any], *, indent: int | None = None) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    tmp = path.with_name(f".{path.name}.{os.getpid()}.tmp")
    text = json.dumps(data, indent=indent) + ("\n" if indent is not None else "")
    tmp.write_text(text, encoding="utf-8")
    os.replace(tmp, path)


def _coerce_bool(val: Any, default: bool) -> bool:
    if isinstance(val, bool):
        return val
    if isinstance(val, (int, float)):
        return bool(val)
    if isinstance(val, str):
        s = val.strip().lower()
        if s in ("1", "true", "yes", "on", "enable", "enabled"):
            return True
        if s in ("0", "false", "no", "off", "disable", "disabled"):
            return False
    return default


def _parse_bool_strict(val: Any) -> bool:
    if isinstance(val, bool):
        return val
    if isinstance(val, int) and val in (0, 1):
        return bool(val)
    if isinstance(val, str):
        s = val.strip().lower()
        if s in ("1", "true", "yes", "on"):
            return True
        if s in ("0", "false", "no", "off"):
            return False
    raise ValueError(f"expected boolean value (true/false), got {val!r}")


def _coerce_int(val: Any, default: int, lo: int, hi: int) -> int:
    try:
        if isinstance(val, bool):
            return default
        return max(lo, min(hi, int(val)))
    except (TypeError, ValueError):
        return default


def normalize_config(raw: dict[str, Any] | None) -> dict[str, Any]:
    src = raw if isinstance(raw, dict) else {}
    return {
        "edge_snap": _coerce_bool(src.get("edge_snap"), DEFAULT_CONFIG["edge_snap"]),
        "shake_minimize": _coerce_bool(src.get("shake_minimize"), DEFAULT_CONFIG["shake_minimize"]),
        "snap_threshold_px": _coerce_int(src.get("snap_threshold_px"), DEFAULT_CONFIG["snap_threshold_px"], 4, 120),
        "corner_band_px": _coerce_int(src.get("corner_band_px"), DEFAULT_CONFIG["corner_band_px"], 20, 480),
        "only_in_freedom": _coerce_bool(src.get("only_in_freedom"), DEFAULT_CONFIG["only_in_freedom"]),
    }


def load_config(path: pathlib.Path | None = None) -> dict[str, Any]:
    p = path or config_path()
    return normalize_config(_read_json_dict(p))


def save_config(cfg: dict[str, Any], path: pathlib.Path | None = None) -> dict[str, Any]:
    p = path or config_path()
    merged = load_config(p)
    if isinstance(cfg, dict):
        merged.update(cfg)
    clean = normalize_config(merged)
    _write_json_atomic(p, clean, indent=2)
    return clean


def set_config_value(key: str, raw_value: Any, path: pathlib.Path | None = None) -> dict[str, Any]:
    k = (key or "").strip().lower().replace("-", "_")
    if k not in DEFAULT_CONFIG:
        valid = ", ".join(sorted(DEFAULT_CONFIG))
        raise ValueError(f"unknown gesture setting {key!r} (expected one of: {valid})")
    if k in BOOL_KEYS:
        val: Any = _parse_bool_strict(raw_value)
    else:
        try:
            if isinstance(raw_value, bool):
                raise ValueError("bool not allowed for int setting")
            val = int(str(raw_value).strip())
        except (TypeError, ValueError) as exc:
            raise ValueError(f"expected integer for {k}, got {raw_value!r}") from exc
    return save_config({k: val}, path)


# ---------------------------------------------------------------------------
# Snap & Shake runtime state helpers
# ---------------------------------------------------------------------------

def load_snap_state(path: pathlib.Path | None = None) -> dict[str, Any]:
    return _read_json_dict(path or snap_state_path())


def save_snap_state(state: dict[str, Any], path: pathlib.Path | None = None) -> None:
    try:
        _write_json_atomic(path or snap_state_path(), state)
    except OSError:
        pass


def record_snap_state(
    addr: str,
    zone: str,
    prev_at: tuple[int, int] | list[int],
    prev_size: tuple[int, int] | list[int],
    snapped_rect: tuple[int, int, int, int] | list[int],
    *,
    path: pathlib.Path | None = None,
) -> dict[str, Any]:
    """Save pre-snap floating geometry for `addr` (preserving original pre-snap size across re-snaps)."""
    st = load_snap_state(path)
    existing = st.get(addr) if isinstance(st.get(addr), dict) else None
    keep_at = existing.get("prev_at") if existing and isinstance(existing.get("prev_at"), list) and len(existing["prev_at"]) == 2 else [int(prev_at[0]), int(prev_at[1])]
    keep_size = existing.get("prev_size") if existing and isinstance(existing.get("prev_size"), list) and len(existing["prev_size"]) == 2 else [int(prev_size[0]), int(prev_size[1])]
    entry = {
        "zone": str(zone),
        "prev_at": [int(keep_at[0]), int(keep_at[1])],
        "prev_size": [int(keep_size[0]), int(keep_size[1])],
        "snapped_rect": [int(snapped_rect[0]), int(snapped_rect[1]), int(snapped_rect[2]), int(snapped_rect[3])],
    }
    st[addr] = entry
    save_snap_state(st, path)
    return entry


def pop_snap_state(addr: str, *, path: pathlib.Path | None = None) -> dict[str, Any] | None:
    st = load_snap_state(path)
    entry = st.pop(addr, None)
    if entry is not None:
        save_snap_state(st, path)
    return entry if isinstance(entry, dict) else None


def load_shake_state(path: pathlib.Path | None = None) -> dict[str, Any]:
    return _read_json_dict(path or shake_state_path())


def save_shake_state(state: dict[str, Any], path: pathlib.Path | None = None) -> None:
    try:
        _write_json_atomic(path or shake_state_path(), state)
    except OSError:
        pass


# ---------------------------------------------------------------------------
# Pure Geometry: Monitor areas & Snap zone detection
# ---------------------------------------------------------------------------

def monitor_raw_area(m: dict[str, Any]) -> tuple[int, int, int, int]:
    """Raw monitor layout area (x, y, w, h) before reserved bar/dock insets."""
    sc = float(m.get("scale") or 1.0)
    w = float(m.get("width", 1920)) / sc
    h = float(m.get("height", 1080)) / sc
    if int(m.get("transform", 0)) % 2:
        w, h = h, w
    return int(m.get("x", 0)), int(m.get("y", 0)), max(200, int(round(w))), max(160, int(round(h)))


def _display_safe_area_insets(monitor_name: str) -> tuple[int, int, int, int]:
    """Read (top, bottom, left, right) dead-zone insets from ~/.config/osmund/display-safe-areas.json."""
    if not monitor_name:
        return (0, 0, 0, 0)
    data = _read_json_dict(wl.config_home() / "osmund" / "display-safe-areas.json")
    mons = data.get("monitors")
    if not isinstance(mons, dict):
        return (0, 0, 0, 0)
    entry = mons.get(monitor_name)
    if not isinstance(entry, dict):
        return (0, 0, 0, 0)
    ins = entry.get("insets") if isinstance(entry.get("insets"), dict) else entry
    return (
        max(0, int(ins.get("top", 0) or 0)),
        max(0, int(ins.get("bottom", 0) or 0)),
        max(0, int(ins.get("left", 0) or 0)),
        max(0, int(ins.get("right", 0) or 0)),
    )


def monitor_areas_for_point(
    monitors: list[dict[str, Any]],
    cx: float,
    cy: float,
    fallback_monitor_id: Any = None,
) -> tuple[tuple[int, int, int, int], tuple[int, int, int, int]]:
    """Return (usable_area, raw_area) for the monitor containing (cx, cy), respecting DisplaySafeArea."""
    if not monitors:
        return (0, 0, 1920, 1080), (0, 0, 1920, 1080)
    chosen = None
    for m in monitors:
        rx, ry, rw, rh = monitor_raw_area(m)
        if rx <= cx < rx + rw and ry <= cy < ry + rh:
            chosen = m
            break
    if chosen is None and fallback_monitor_id is not None:
        chosen = next((m for m in monitors if m.get("id") == fallback_monitor_id), None)
    if chosen is None:
        chosen = next((m for m in monitors if m.get("focused")), monitors[0])
    raw = monitor_raw_area(chosen)
    ux, uy, uw, uh = wl.monitor_usable_area([chosen], chosen.get("id"))
    st, sb, sl, sr = _display_safe_area_insets(str(chosen.get("name") or ""))
    if st or sb or sl or sr:
        rx, ry, rw, rh = raw
        safe_x0 = max(ux, rx + sl)
        safe_y0 = max(uy, ry + st)
        safe_x1 = min(ux + uw, rx + rw - sr)
        safe_y1 = min(uy + uh, ry + rh - sb)
        if safe_x1 - safe_x0 >= 320 and safe_y1 - safe_y0 >= 240:
            ux, uy, uw, uh = safe_x0, safe_y0, safe_x1 - safe_x0, safe_y1 - safe_y0
    return (ux, uy, uw, uh), raw


def detect_snap_zone(
    cursor_x: float,
    cursor_y: float,
    mon_area: tuple[int, int, int, int],
    threshold_px: int = 32,
    corner_band_px: int = 140,
    raw_area: tuple[int, int, int, int] | None = None,
    win_rect: tuple[float, float, float, float] | None = None,
) -> str | None:
    """Determine the magnetic Aero Snap zone for a cursor/window position on a monitor.

    `mon_area = (mx, my, mw, mh)` is the usable monitor area (after top bar & dock
    reserved insets). Optional `raw_area = (rx, ry, rw, rh)` gives the full outer
    monitor bounds so slamming the cursor all the way to y = 0 (over the top bar)
    or y = mon_h - 1 (over the dock) still triggers maximize / corner zones cleanly.
    Optional `win_rect = (at_x, at_y, w, h)` also triggers edge/top snapping when a
    wide dragged window's own edge is pushed past the monitor boundary.
    """
    mx, my, mw, mh = mon_area
    if mw <= 0 or mh <= 0:
        return None
    t = max(1, int(threshold_px))
    cb = max(t, min(int(corner_band_px), mw // 3, mh // 3))

    cx = float(cursor_x)
    cy = float(cursor_y)

    near_left = cx <= mx + t
    near_right = cx >= mx + mw - 1 - t
    near_top = cy <= my + t
    near_bottom = cy >= my + mh - 1 - t

    if raw_area is not None:
        rx, ry, rw, rh = raw_area
        if rw <= 0 or rh <= 0:
            return None
        if cx < rx or cx >= rx + rw or cy < ry or cy >= ry + rh:
            return None
        near_left = near_left or (cx <= rx + t)
        near_right = near_right or (cx >= rx + rw - 1 - t)
        near_top = near_top or (cy <= ry + t)
        near_bottom = near_bottom or (cy >= ry + rh - 1 - t)

    if win_rect is not None and len(win_rect) == 4:
        wx, wy, ww, wh = (float(win_rect[0]), float(win_rect[1]), float(win_rect[2]), float(win_rect[3]))
        if ww > 0 and wh > 0:
            bx, _by, bw, _bh = raw_area if raw_area is not None else mon_area
            win_left = wx <= bx - 8
            win_right = (wx + ww) >= (bx + bw + 8)
            if win_left and win_right:
                left_over = bx - wx
                right_over = (wx + ww) - (bx + bw)
                if left_over > right_over:
                    win_right = False
                elif right_over > left_over:
                    win_left = False
                else:
                    win_left = win_right = False
            near_left = near_left or win_left
            near_right = near_right or win_right
            if wy <= my - 6:
                near_top = True

    in_left_band = cx <= mx + cb
    in_right_band = cx >= mx + mw - 1 - cb
    in_top_band = cy <= my + cb
    in_bottom_band = cy >= my + mh - 1 - cb

    if (near_left and in_top_band) or (near_top and in_left_band):
        return "top-left"
    if (near_right and in_top_band) or (near_top and in_right_band):
        return "top-right"
    if (near_left and in_bottom_band) or (near_bottom and in_left_band):
        return "bottom-left"
    if (near_right and in_bottom_band) or (near_bottom and in_right_band):
        return "bottom-right"
    if near_left:
        return "left"
    if near_right:
        return "right"
    if near_top:
        return "maximize"
    return None


def compute_unsnap_rect(
    cursor_x: float,
    cursor_y: float,
    cur_at: tuple[int, int],
    cur_size: tuple[int, int],
    prev_size: tuple[int, int],
    mon_area: tuple[int, int, int, int],
) -> tuple[int, int, int, int]:
    """Compute restored floating (x, y, w, h) centered horizontally under cursor."""
    mx, my, mw, mh = mon_area
    pw = max(240, min(int(prev_size[0]), mw))
    ph = max(180, min(int(prev_size[1]), mh))

    # Keep cursor horizontally centered on the restored window
    nx = int(round(cursor_x - pw / 2.0))
    # Preserve relative vertical grab point (keeps titlebar grabs right on the titlebar)
    cur_h = max(1, int(cur_size[1]))
    rel_y = max(0.0, min(1.0, (cursor_y - cur_at[1]) / float(cur_h)))
    ny = int(round(cursor_y - rel_y * ph))

    nx = max(mx - pw + 80, min(mx + mw - 80, nx))
    ny = max(my, min(my + mh - 60, ny))
    return nx, ny, pw, ph


# ---------------------------------------------------------------------------
# Pure Gesture Detection: Aero Shake (deterministic, timestamp-injectable)
# ---------------------------------------------------------------------------

class ShakeDetector:
    """Detects intentional horizontal window shaking during active dragging.

    Criteria:
      - At least `min_reversals` (default 3) horizontal direction reversals
        within a rolling `window_s` (default 0.85 s) window.
      - Each leg must travel at least `min_leg_px` (default 42 px) horizontally.
      - Vertical span during the shake stays bounded:
        `y_span <= max(max_y_span_px, max_y_ratio * total_abs_dx)`
        (default `max(120, 0.75 * total_abs_dx)`) so diagonal drags never false-fire.
      - Enforces `cooldown_s` (default 1.2 s) after firing so one continuous shake
        never double-toggles.
    """

    def __init__(
        self,
        *,
        min_reversals: int = 3,
        window_s: float = 0.85,
        min_leg_px: float = 42.0,
        max_y_span_px: float = 120.0,
        max_y_ratio: float = 0.75,
        cooldown_s: float = 1.2,
    ) -> None:
        self.min_reversals = int(min_reversals)
        self.window_s = float(window_s)
        self.min_leg_px = float(min_leg_px)
        self.max_y_span_px = float(max_y_span_px)
        self.max_y_ratio = float(max_y_ratio)
        self.cooldown_s = float(cooldown_s)
        self._samples: list[tuple[float, float, float]] = []
        self._last_fire_ts: float | None = None

    def reset(self, *, clear_cooldown: bool = False) -> None:
        """Clear accumulated trajectory (e.g. drag end or active window change)."""
        self._samples.clear()
        if clear_cooldown:
            self._last_fire_ts = None

    def add_sample(self, x: float, y: float, ts: float | None = None) -> bool:
        """Record a dragged window `.at` position. Returns True if shake triggers."""
        now = time.monotonic() if ts is None else float(ts)
        if self._last_fire_ts is not None and (now - self._last_fire_ts) < self.cooldown_s:
            return False

        fx, fy = float(x), float(y)
        if self._samples and self._samples[-1][0] == fx and self._samples[-1][1] == fy:
            # Position unchanged; still prune aged samples
            cutoff = now - self.window_s
            self._samples = [s for s in self._samples if s[2] >= cutoff]
            return False

        self._samples.append((fx, fy, now))
        cutoff = now - self.window_s
        if self._samples[0][2] < cutoff:
            self._samples = [s for s in self._samples if s[2] >= cutoff]

        if len(self._samples) < self.min_reversals + 2:
            return False

        if self._evaluate():
            self._last_fire_ts = now
            self._samples.clear()
            return True
        return False

    def _evaluate(self) -> bool:
        samples = self._samples
        min_leg = self.min_leg_px

        direction = 0
        anchor_x = samples[0][0]
        extreme_x = anchor_x
        min_x = anchor_x
        min_idx = 0
        max_x = anchor_x
        max_idx = 0
        first_leg_start_idx = 0
        legs: list[tuple[int, float]] = []

        for idx in range(1, len(samples)):
            sx = samples[idx][0]
            if direction == 0:
                if sx < min_x:
                    min_x = sx
                    min_idx = idx
                if sx > max_x:
                    max_x = sx
                    max_idx = idx
                if sx - min_x >= min_leg:
                    direction = 1
                    anchor_x = min_x
                    extreme_x = sx
                    first_leg_start_idx = min_idx
                elif max_x - sx >= min_leg:
                    direction = -1
                    anchor_x = max_x
                    extreme_x = sx
                    first_leg_start_idx = max_idx
            elif direction == 1:
                if sx > extreme_x:
                    extreme_x = sx
                elif extreme_x - sx >= min_leg:
                    legs.append((1, extreme_x - anchor_x))
                    direction = -1
                    anchor_x = extreme_x
                    extreme_x = sx
            else:  # direction == -1
                if sx < extreme_x:
                    extreme_x = sx
                elif sx - extreme_x >= min_leg:
                    legs.append((-1, anchor_x - extreme_x))
                    direction = 1
                    anchor_x = extreme_x
                    extreme_x = sx

        if direction != 0 and abs(extreme_x - anchor_x) >= min_leg:
            legs.append((direction, abs(extreme_x - anchor_x)))

        reversals = len(legs) - 1
        if reversals < self.min_reversals:
            return False

        total_abs_dx = sum(dist for _, dist in legs)
        active_ys = [s[1] for s in samples[first_leg_start_idx:]]
        y_span = (max(active_ys) - min(active_ys)) if active_ys else 0.0
        max_allowed_y = max(self.max_y_span_px, self.max_y_ratio * total_abs_dx)
        return y_span <= max_allowed_y


# ---------------------------------------------------------------------------
# Direct Hyprland UNIX Socket IPC (Zero-Fork)
# ---------------------------------------------------------------------------

def hypr_socket_path(name: str = ".socket.sock") -> str | None:
    sig = os.environ.get("HYPRLAND_INSTANCE_SIGNATURE", "").strip()
    if not sig:
        return None
    rt = runtime_dir()
    p = rt / "hypr" / sig / name
    if p.exists():
        return str(p)
    p2 = pathlib.Path("/tmp/hypr") / sig / name
    return str(p2) if p2.exists() else None


class HyprSocket:
    """Zero-fork Hyprland IPC over AF_UNIX .socket.sock and .socket2.sock."""

    def __init__(
        self,
        cmd_sock_path: str | None = None,
        event_sock_path: str | None = None,
        timeout: float = 0.5,
    ) -> None:
        self._cmd_path = cmd_sock_path
        self._event_path = event_sock_path
        self.timeout = float(timeout)

    def cmd_path(self) -> str | None:
        return self._cmd_path or hypr_socket_path(".socket.sock")

    def event_path(self) -> str | None:
        return self._event_path or hypr_socket_path(".socket2.sock")

    def raw(self, payload: str) -> str:
        sp = self.cmd_path()
        if not sp:
            return ""
        try:
            with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as s:
                s.settimeout(self.timeout)
                s.connect(sp)
                s.sendall(payload.encode("utf-8"))
                chunks: list[bytes] = []
                while True:
                    chunk = s.recv(65536)
                    if not chunk:
                        break
                    chunks.append(chunk)
                return b"".join(chunks).decode("utf-8", errors="replace").strip()
        except OSError:
            return ""

    def query(self, cmd: str) -> Any:
        out = self.raw(f"j/{cmd}")
        if not out:
            return None
        try:
            return json.loads(out)
        except ValueError:
            return None

    def dispatch(self, dispatcher: str, args: str = "") -> str:
        line = f"/dispatch {dispatcher} {args}".rstrip()
        return self.raw(line)

    def batch(self, commands: list[str]) -> str:
        if not commands:
            return "ok"
        if len(commands) == 1:
            c = commands[0]
            return self.raw(c if c.startswith("/") else f"/{c}")
        return self.raw("[[BATCH]]" + " ; ".join(commands))

    def connect_events(self) -> socket.socket | None:
        sp = self.event_path()
        if not sp:
            return None
        s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        try:
            s.settimeout(2.0)
            s.connect(sp)
            s.setblocking(False)
            return s
        except OSError:
            s.close()
            return None


# ---------------------------------------------------------------------------
# Notifications & Quickshell SnapOverlay IPC (non-blocking coalescing worker)
# ---------------------------------------------------------------------------

def default_notify(title: str, body: str = "") -> None:
    if not shutil.which("notify-send"):
        return
    try:
        subprocess.Popen(
            ["notify-send", "-a", "OSmund", "-t", "2200", title, body],
            stdin=subprocess.DEVNULL,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            start_new_session=True,
        )
    except OSError:
        pass


class SnapOverlayClient:
    """Async coalescing client for Quickshell's `snapPreview` IPC target.

    Never blocks the 30 ms drag watch loop and never spams duplicate calls.
    """

    def __init__(self, shell_qml: str = SHELL_QML) -> None:
        self.shell_qml = shell_qml
        self._lock = threading.Lock()
        self._cond = threading.Condition(self._lock)
        self._pending: tuple[Any, ...] | None = None
        self._last_sent: tuple[Any, ...] | None = None
        self._stop = False
        self._worker: threading.Thread | None = None

    def _ensure_worker(self) -> None:
        if self._worker is None or not self._worker.is_alive():
            self._worker = threading.Thread(target=self._run, name="snap-preview-ipc", daemon=True)
            self._worker.start()

    def _exec_ipc(self, args: list[str]) -> None:
        if not shutil.which("qs"):
            return
        try:
            subprocess.run(
                ["qs", "-p", self.shell_qml, "ipc", "call", "--", "snapPreview", *args],
                stdin=subprocess.DEVNULL,
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
                timeout=1.5,
            )
        except (OSError, subprocess.SubprocessError):
            pass

    def _run(self) -> None:
        while True:
            with self._cond:
                while self._pending is None and not self._stop:
                    self._cond.wait(timeout=1.0)
                if self._stop and self._pending is None:
                    return
                item = self._pending
                self._pending = None
            if item is None:
                continue
            if item[0] == "show":
                _, x, y, w, h, label = item
                self._exec_ipc(["show", str(int(x)), str(int(y)), str(int(w)), str(int(h)), str(label)])
            elif item[0] == "hide":
                self._exec_ipc(["hide"])

    def show(self, x: int, y: int, w: int, h: int, label: str) -> None:
        key = ("show", int(x), int(y), int(w), int(h), str(label))
        with self._cond:
            if self._last_sent == key:
                return
            self._last_sent = key
            self._pending = key
            self._ensure_worker()
            self._cond.notify()

    def hide(self) -> None:
        key = ("hide",)
        with self._cond:
            if self._last_sent == key or self._last_sent is None:
                return
            self._last_sent = key
            self._pending = key
            self._ensure_worker()
            self._cond.notify()

    def close(self) -> None:
        with self._cond:
            self._stop = True
            was_shown = self._last_sent is not None and self._last_sent[0] == "show"
            self._pending = None
            self._last_sent = ("hide",)
            self._cond.notify_all()
        if was_shown:
            self._exec_ipc(["hide"])


# ---------------------------------------------------------------------------
# MorphGlass: windows that fuse when dropped against each other
# ---------------------------------------------------------------------------

Rect = tuple[int, int, int, int]


def morphglass_config_path() -> pathlib.Path:
    return wl.config_home() / "osmund" / "morphglass.json"


def morphglass_enabled(layout: str, path: pathlib.Path | None = None) -> bool:
    """MorphGlass is a window layout of its own, and an option (on by default) in Freedom."""
    if layout == "morphglass":
        return True
    if layout != "freedom":
        return False
    return _coerce_bool(_read_json_dict(path or morphglass_config_path()).get("enabled"), True)


def set_morphglass_enabled(on: bool, path: pathlib.Path | None = None) -> None:
    p = path or morphglass_config_path()
    cfg = _read_json_dict(p)
    cfg.setdefault("schema", "osmund.morphglass/v1")
    cfg["enabled"] = bool(on)
    p.parent.mkdir(parents=True, exist_ok=True)
    _write_json_atomic(p, cfg, indent=2)


class MorphEngine:
    """The long-lived `osmund-linux morphglass serve` process, which remembers the fused groups.

    Started on the first drag. When it is missing, too old or stops, MorphGlass is off for a minute
    and everything else keeps working.
    """

    RETRY_S = 60.0
    REPLY_TIMEOUT_S = 0.5

    def __init__(self, argv: list[str] | None = None) -> None:
        self.argv = argv
        self._proc: subprocess.Popen[bytes] | None = None
        self._buf = b""
        self._retry_at = 0.0

    def _start(self) -> bool:
        if self._proc is not None and self._proc.poll() is None:
            return True
        self.close()
        if time.monotonic() < self._retry_at:
            return False
        argv = self.argv or [shutil.which("osmund-linux") or "/usr/local/bin/osmund-linux", "morphglass", "serve"]
        try:
            self._proc = subprocess.Popen(argv, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, bufsize=0)
        except OSError:
            self._retry_at = time.monotonic() + self.RETRY_S
            return False
        return True

    @property
    def fresh(self) -> bool:
        """True when no process is running, so nothing is remembered."""
        return self._proc is None or self._proc.poll() is not None

    def ask(self, *args: object) -> dict[str, Any] | None:
        if not self._start():
            return None
        proc = self._proc
        assert proc is not None and proc.stdin is not None and proc.stdout is not None
        try:
            proc.stdin.write((" ".join(str(a) for a in args) + "\n").encode())
            deadline = time.monotonic() + self.REPLY_TIMEOUT_S
            while b"\n" not in self._buf:
                left = deadline - time.monotonic()
                if left <= 0 or not select.select([proc.stdout], [], [], left)[0]:
                    raise OSError(errno.ETIMEDOUT, "no answer")
                chunk = os.read(proc.stdout.fileno(), 65536)
                if not chunk:
                    raise OSError(errno.EPIPE, "stopped")
                self._buf += chunk
            line, self._buf = self._buf.split(b"\n", 1)
            reply = json.loads(line)
        except (OSError, ValueError):
            self.close()
            self._retry_at = time.monotonic() + self.RETRY_S
            return None
        return reply if isinstance(reply, dict) and "error" not in reply else None

    def close(self) -> None:
        proc, self._proc, self._buf = self._proc, None, b""
        if proc is None:
            return
        for pipe in (proc.stdin, proc.stdout):
            with contextlib.suppress(OSError):
                if pipe is not None:
                    pipe.close()
        if proc.poll() is None:
            proc.kill()
        with contextlib.suppress(subprocess.SubprocessError):
            proc.wait(timeout=1.0)


class MorphOverlayClient:
    """Hands the overlay state to the shell through a file that MorphGlassOverlay.qml watches.

    An IPC call starts a process and takes a few hundred milliseconds: too slow to follow a drag.
    """

    def __init__(self, path: pathlib.Path | None = None) -> None:
        self.path = path or runtime_dir() / "osmund-morphglass.json"
        self._last: str | None = None

    def publish(self, state: dict[str, Any] | None) -> None:
        text = json.dumps(state if state is not None else {"enabled": False}, separators=(",", ":"))
        if text == self._last:
            return
        tmp = self.path.with_name(f".{self.path.name}.tmp")
        try:
            tmp.write_text(text, encoding="utf-8")
            os.replace(tmp, self.path)          # the shell never sees half a state
            self._last = text
        except OSError:
            pass

    def hide(self) -> None:
        self.publish(None)

    close = hide


class MorphGlass:
    """Connects window drags to the MorphGlass engine: what to ask it, and what to do with the answer.

    Hyprland places the window itself, with the title bar drawn above it. The engine works with the
    whole window including that bar, so windows stacked on each other do not cover one another's bar.
    """

    def __init__(self, hypr: Any, *, engine: Any | None = None, overlay: Any | None = None) -> None:
        self.hypr = hypr
        self.engine = engine if engine is not None else MorphEngine()
        self.overlay = overlay if overlay is not None else MorphOverlayClient()
        self.ready = False
        self.used = False                       # nothing to follow up until a first drag
        self._bars: dict[str, int] = {}
        self._minimize_quiet_until = 0.0

    # -- geometry --------------------------------------------------------
    def _outer(self, addr: str, at: Any, size: Any) -> str:
        bar = self._bars.get(addr, 0)
        return f"{int(at[0])},{int(at[1]) - bar},{int(size[0])},{int(size[1]) + bar}"

    def _apply(self, reply: dict[str, Any], skip: str | None = None) -> dict[str, Rect]:
        placed: dict[str, Rect] = {}
        cmds: list[str] = []
        for addr, x, y, w, h in reply.get("windows") or []:
            bar = self._bars.get(addr, 0)
            placed[addr] = (x, y + bar, w, h - bar)
            if addr != skip:
                cmds += [
                    f"dispatch resizewindowpixel exact {w} {h - bar},address:{addr}",
                    f"dispatch movewindowpixel exact {x} {y + bar},address:{addr}",
                ]
        if cmds:
            self.hypr.batch(cmds)
        return placed

    def _show(self, reply: dict[str, Any] | None) -> None:
        self.ready = bool(reply and reply.get("ready"))
        self.overlay.publish(reply.get("overlay") if reply else None)

    # -- keeping up with the windows that exist --------------------------
    def sync(self, ws: int, safe: Rect, dragged: tuple[str, Any, Any] | None = None) -> dict[str, Any] | None:
        """`dragged` is (address, at, size) from before the drag: by now it has moved, but it has not left its group."""
        clients = self.hypr.query("clients")
        if not isinstance(clients, list):
            return None
        self.used = True
        if self.engine.fresh:
            self.engine.ask("config", morphglass_config_path())
        here: list[str] = []
        away: list[str] = []
        for c in clients:
            addr = str(c.get("address") or "")
            space = c.get("workspace") or {}
            if not addr or not c.get("mapped", True):
                continue
            if space.get("name") == MINIMIZED_WS:
                away.append(addr)
            elif space.get("id") == ws and c.get("floating") and not c.get("fullscreen") and not c.get("pinned") and not c.get("hidden"):
                self._bars[addr] = wl.active_titlebar_height(c)
                at, size = dragged[1:] if dragged and dragged[0] == addr else (c["at"], c["size"])
                here.append(f"{addr}:{self._outer(addr, at, size)}")
        return self.engine.ask("sync", ws, ",".join(map(str, safe)), ";".join(here) or "-", ",".join(away) or "-")

    def refresh(self, workspace: dict[str, Any] | None, safe: Rect) -> None:
        """Redraws the groups of the workspace in view. Nothing is drawn over a full-screen window."""
        if not self.used or not isinstance(workspace, dict):
            return
        reply = self.sync(int(workspace.get("id") or 0), safe)
        self._show(None if workspace.get("hasfullscreen") else reply)

    # -- a drag ----------------------------------------------------------
    def drag(self, ws: int, addr: str, start: tuple[Any, Any], now: tuple[Any, Any], safe: Rect) -> None:
        self._show(self.engine.ask("drag", ws, addr, self._outer(addr, *start), self._outer(addr, *now), ",".join(map(str, safe))))

    def drop(self, ws: int, addr: str, start: tuple[Any, Any], now: tuple[Any, Any], safe: Rect) -> Rect | None:
        """Ends a drag. Returns where the dropped window went when it fused or its group moved."""
        reply = self.engine.ask("drop", ws, addr, self._outer(addr, *start), self._outer(addr, *now), ",".join(map(str, safe)))
        self._show(reply)
        return self._apply(reply).get(addr) if reply else None

    def resize(self, ws: int, addr: str, old: tuple[Any, Any], new: tuple[Any, Any], safe: Rect) -> Rect | None:
        reply = self.engine.ask("resize", ws, addr, self._outer(addr, *old), self._outer(addr, *new), ",".join(map(str, safe)))
        if not reply or reply.get("outcome") != "resized":
            return None
        self._show(reply)
        return self._apply(reply).get(addr)

    # -- minimising a group ----------------------------------------------
    def quiet_minimize(self, seconds: float = 1.0) -> None:
        """A shake minimises the other windows on purpose: do not take the shaken one along."""
        self._minimize_quiet_until = time.monotonic() + seconds

    def moved_to_workspace(self, addr: str, name: str, target: int | None) -> None:
        if not self.used or time.monotonic() < self._minimize_quiet_until:
            return
        away = name == MINIMIZED_WS
        reply = self.engine.ask("minimize", addr, "-" if away or target is None else target)
        if not reply or reply.get("outcome") not in ("minimized", "restored"):
            return
        dest = MINIMIZED_WS if away else target
        self.hypr.batch([f"dispatch movetoworkspacesilent {dest},address:{m}" for m in reply.get("members") or [] if m != addr])
        self._show(reply)

    def hide(self) -> None:
        self.ready = False
        self.overlay.hide()

    def close(self) -> None:
        self.overlay.close()
        self.engine.close()


# ---------------------------------------------------------------------------
# Aero Shake Action: Minimise Others / Restore Others
# ---------------------------------------------------------------------------

def toggle_shake_minimize(
    addr: str,
    ws_id: int | None = None,
    *,
    hypr: HyprSocket | None = None,
    query_fn: Callable[[str], Any] | None = None,
    batch_fn: Callable[[list[str]], Any] | None = None,
    state_path: pathlib.Path | None = None,
    notify_fn: Callable[[str, str], None] | None = default_notify,
) -> dict[str, Any]:
    """Toggle Aero Shake minimise-others for window `addr` on workspace `ws_id`.

    - First shake: moves all other mapped, non-pinned, non-fullscreen windows on
      `ws_id` to `special:minimized`, keeps `addr` focused on top, and saves state.
    - Second shake: restores those windows back to `ws_id` (if still minimised),
      keeps `addr` on top, and clears state.
    """
    sock = hypr or HyprSocket()
    q = query_fn or sock.query
    b = batch_fn or sock.batch

    clients = [c for c in (q("clients") or []) if isinstance(c, dict)]
    target = next((c for c in clients if c.get("address") == addr), None)
    if ws_id is None and target is not None:
        ws_id = (target.get("workspace") or {}).get("id")
    if ws_id is None:
        return {"action": "noop", "count": 0, "windows": []}

    live_addrs = {c.get("address") for c in clients if c.get("address")}
    minimized_addrs = {
        c.get("address")
        for c in clients
        if c.get("address") and (c.get("workspace") or {}).get("name") == MINIMIZED_WS
    }

    state = load_shake_state(state_path)
    # Prune stale entries for closed windows
    state = {k: v for k, v in state.items() if k in live_addrs and isinstance(v, dict)}

    prev_entry = state.get(addr)
    if prev_entry:
        stored = [a for a in (prev_entry.get("windows") or []) if isinstance(a, str)]
        to_restore = [a for a in stored if a in minimized_addrs]
        state.pop(addr, None)
        if to_restore:
            cmds = [f"dispatch movetoworkspacesilent {ws_id},address:{other}" for other in to_restore]
            cmds.append(f"dispatch focuswindow address:{addr}")
            cmds.append(f"dispatch alterzorder top,address:{addr}")
            b(cmds)
            save_shake_state(state, state_path)
            n = len(to_restore)
            if notify_fn is not None:
                notify_fn("Windows restored", f"Restored {n} window{'s' if n != 1 else ''}")
            return {"action": "restored", "count": n, "windows": to_restore}
        save_shake_state(state, state_path)

    others = [
        c["address"]
        for c in clients
        if c.get("address")
        and c.get("address") != addr
        and c.get("mapped", True)
        and not c.get("hidden", False)
        and not c.get("pinned", False)
        and int(c.get("fullscreen") or 0) != 2
        and int(c.get("fullscreenClient") or 0) != 2
        and (c.get("workspace") or {}).get("id") == ws_id
    ]
    if not others:
        return {"action": "noop", "count": 0, "windows": []}

    cmds = [f"dispatch movetoworkspacesilent {MINIMIZED_WS},address:{other}" for other in others]
    cmds.append(f"dispatch focuswindow address:{addr}")
    cmds.append(f"dispatch alterzorder top,address:{addr}")
    b(cmds)

    state[addr] = {"ws": int(ws_id), "windows": others}
    save_shake_state(state, state_path)

    label = "window"
    if target is not None:
        raw_label = str(target.get("title") or target.get("class") or "window").strip()
        label = (raw_label[:42] + "…") if len(raw_label) > 43 else raw_label
    n = len(others)
    if notify_fn is not None:
        notify_fn(f"Focused {label}", f"Minimised {n} other window{'s' if n != 1 else ''} — shake again to restore")
    return {"action": "minimized", "count": n, "windows": others}


# ---------------------------------------------------------------------------
# Stateful Gesture Controller (purely testable step-by-step + used by daemon)
# ---------------------------------------------------------------------------

class GestureController:
    """Drives Aero Snap preview/drop, drag-out unsnap restore, and Aero Shake."""

    def __init__(
        self,
        hypr: HyprSocket,
        *,
        overlay: Any | None = None,
        notify_fn: Callable[[str, str], None] | None = default_notify,
        config_file: pathlib.Path | None = None,
        snap_state_file: pathlib.Path | None = None,
        shake_state_file: pathlib.Path | None = None,
        layout_conf_file: pathlib.Path | None = None,
        is_locked_fn: Callable[[], bool] | None = None,
        clock_fn: Callable[[], float] = time.monotonic,
        morph: Any | None = None,
        morph_config_file: pathlib.Path | None = None,
        compositor_snaps: bool = False,
    ) -> None:
        self.hypr = hypr
        self.compositor_snaps = compositor_snaps    # it snaps to edges itself: doing it here too would place a window twice
        self.morph = morph                      # None: no MorphGlass (tests of the other gestures)
        self.morph_config_file = morph_config_file
        self.morph_on = False
        self._morph_mtime: float = -1.0
        self._morph_ctx: tuple[int, Rect] | None = None     # workspace and work area of the current drag
        self._resize_from: tuple[tuple[int, int], tuple[int, int]] | None = None
        self.overlay = overlay if overlay is not None else SnapOverlayClient()
        self.notify_fn = notify_fn
        self.config_file = config_file
        self.snap_state_file = snap_state_file
        self.shake_state_file = shake_state_file
        self.layout_conf_file = layout_conf_file
        self.clock_fn = clock_fn

        if is_locked_fn is not None:
            self._is_locked = is_locked_fn
        elif _lockstate is not None:
            watcher = _lockstate.Watcher()
            self._is_locked = watcher.locked
        else:
            self._is_locked = lambda: False

        self.shake = ShakeDetector()
        self.config: dict[str, Any] = self._load_config(self.config_file)
        self._cfg_mtime: float = -1.0
        self._layout_mtime: float = -1.0
        self._layout_mode: str = wl.read_layout(self.layout_conf_file)

        # Active tracking state
        self.active_addr: str | None = None
        self.active_floating: bool = False
        self.last_at: tuple[int, int] | None = None
        self.last_size: tuple[int, int] | None = None
        self.last_cursor: tuple[float, float] | None = None
        self.drag_start_at: tuple[int, int] | None = None
        self.drag_start_size: tuple[int, int] | None = None
        self.dragging: bool = False
        self.resting = False
        self.still_since, self.rest_cursor = 0.0, None
        self.last_move_ts: float = 0.0
        self.post_snap_until: float = 0.0
        self.active_zone: str | None = None
        self.active_rect: tuple[int, int, int, int] | None = None
        self.active_snap_rect: tuple[int, int, int, int] | None = None
        self.shake_fired_in_drag: bool = False
        self._monitors_cache: list[dict[str, Any]] = []
        self._monitors_ts: float = 0.0
        self._focus_follows_mouse: bool | None = None
        self._held_full_screen: set[str] = set()    # full screen, as far as the app knows, in the good part of a damaged screen

    def _cursor(self) -> tuple[float, float] | None:
        c = self.hypr.query("cursorpos")
        return (float(c["x"]), float(c["y"])) if isinstance(c, dict) and "x" in c and "y" in c else None

    def _wake(self) -> None:
        if self.resting:
            self.resting = False
            self.last_at = None                     # it may have been moved by a shortcut meanwhile: that is no drag
        self.still_since, self.rest_cursor = self.clock_fn(), None

    def _idle(self, now: float) -> float:
        """The next wait while nothing is dragged: rests once the mouse has stayed where it is for a while."""
        if now - self.still_since >= REST_AFTER_S:
            cur, before = self._cursor(), self.rest_cursor
            self.still_since, self.rest_cursor = now, cur
            if cur is not None and cur == before:
                self.resting = True
                return REST_POLL_S
        return IDLE_POLL_S

    def _load_config(self, path: pathlib.Path | None) -> dict[str, Any]:
        cfg = load_config(path)
        if self.compositor_snaps:
            cfg["edge_snap"] = False
        return cfg

    def reload_config(self, *, force: bool = False) -> dict[str, Any]:
        p = self.config_file or config_path()
        try:
            mt = p.stat().st_mtime
        except OSError:
            mt = 0.0
        if force or mt != self._cfg_mtime:
            self._cfg_mtime = mt
            self.config = self._load_config(p)

        lp = self.layout_conf_file or wl.layout_conf_path()
        try:
            lmt = lp.stat().st_mtime
        except OSError:
            lmt = 0.0
        lmt_changed = lmt != self._layout_mtime
        if force or lmt_changed:
            self._layout_mtime = lmt
            self._layout_mode = wl.read_layout(lp)
        if self.morph is not None:
            mp = self.morph_config_file or morphglass_config_path()
            try:
                mmt = mp.stat().st_mtime
            except OSError:
                mmt = 0.0
            if mmt != self._morph_mtime and self.morph.used:
                self.morph.engine.ask("config", mp)
            if force or mmt != self._morph_mtime or lmt_changed:
                self._morph_mtime = mmt
                was, self.morph_on = self.morph_on, morphglass_enabled(self._layout_mode, mp)
                if was and not self.morph_on:
                    self.morph.hide()
                    self.morph.engine.close()
                    self.morph.used = False
        return self.config

    def gestures_enabled_now(self) -> bool:
        if self.morph_on:
            return True
        if not (self.config.get("edge_snap") or self.config.get("shake_minimize")):
            return False
        if self.config.get("only_in_freedom") and self._layout_mode != "freedom":
            return False
        return True

    def _get_monitors(self, now: float, *, force: bool = False) -> list[dict[str, Any]]:
        if force or not self._monitors_cache or (now - self._monitors_ts) > 2.0:
            mons = self.hypr.query("monitors")
            if isinstance(mons, list):
                self._monitors_cache = mons
                self._monitors_ts = now
        return self._monitors_cache

    def cancel_drag(self, *, clear_active: bool = False) -> None:
        if self.active_zone is not None:
            self.overlay.hide()
        if self.dragging and self._morph_ctx is not None and self.morph is not None:
            self.morph.ready = False
        self.dragging = False
        self._morph_ctx = None
        self.last_cursor = None
        self.active_zone = None
        self.active_rect = None
        self.active_snap_rect = None
        self.drag_start_at = None
        self.drag_start_size = None
        self.shake_fired_in_drag = False
        self.shake.reset()
        if clear_active:
            self.active_addr = None
            self.active_floating = False
            self.last_at = None
            self.last_size = None
            self.post_snap_until = 0.0

    def handle_hypr_event(self, event_line: str) -> None:
        """Process one line from Hyprland's .socket2.sock."""
        if ">>" not in event_line:
            return
        name, _, _data = event_line.partition(">>")
        if name in ("monitoradded", "monitorremoved", "monitoraddedv2", "configreloaded"):
            self._monitors_ts = 0.0
            self._focus_follows_mouse = None
            self.reload_config(force=True)
        elif name in ("activewindowv2", "changefloatingmode", "workspace", "workspacev2", "closewindow", "fullscreen"):
            # Refresh active window state on next tick
            self._wake()
            win = self._refresh_active_window()
            self._morph_refresh()
            if name == "fullscreen" and _data.strip() == "1" and win:
                self._full_screen_in_good_part(win)
            if name == "activewindowv2" and win:
                self._raise_focused(win, _data)

            if name == "closewindow":
                self._held_full_screen.discard(f"0x{_data.strip().removeprefix('0x')}")
        elif name == "movewindowv2" and self.morph is not None and self.morph_on:
            addr, _, rest = _data.partition(",")
            ws_id, _, ws_name = rest.partition(",")
            self.morph.moved_to_workspace(f"0x{addr.removeprefix('0x')}", ws_name, _coerce_int(ws_id, 1, 1, 1 << 30))
            self._morph_refresh()

    def _full_screen_in_good_part(self, win: dict[str, Any]) -> None:
        """On a screen that is broken in part, full screen means the whole good part. The app is told it is full screen;
        Hyprland keeps it where a maximised window goes. osmund-wm makes the screen itself smaller instead."""
        if self.compositor_snaps or _coerce_int(win.get("fullscreen"), 0, 0, 3) != 2:
            return
        addr = str(win["address"])
        if addr in self._held_full_screen:      # the key again: Hyprland goes from "maximised" to real full screen, but it means "leave"
            self._held_full_screen.discard(addr)
            self.hypr.dispatch("fullscreenstate", "0 0")
            return
        mon = next((m for m in self._get_monitors(self.clock_fn()) if m.get("id") == win.get("monitor")), None)
        if mon and any(_display_safe_area_insets(str(mon.get("name") or ""))):
            self._held_full_screen.add(addr)
            self.hypr.dispatch("fullscreenstate", "1 2")

    def _release_full_screen(self) -> None:
        """An app that leaves full screen by itself only changes what it is told, and nothing says so: the window stays big."""
        win = self.hypr.query("activewindow")
        addr = str(win.get("address") or "") if isinstance(win, dict) else ""
        if addr in self._held_full_screen and not (win.get("fullscreen") == 1 and win.get("fullscreenClient") == 2):
            self._held_full_screen.discard(addr)
            if win.get("fullscreen"):
                self.hypr.dispatch("fullscreenstate", "0 0")

    def _morph_refresh(self) -> None:
        if self.morph is None or not self.morph_on or not self.morph.used or self.dragging or self._resize_from is not None:
            return
        self.morph.refresh(self.hypr.query("activeworkspace"), self._morph_area(self.clock_fn(), None))

    def _morph_area(self, now: float, win: dict[str, Any] | None) -> Rect:
        """The work area windows may fill, with the same margin edge snapping leaves."""
        mons = self._get_monitors(now)
        mon = next((m for m in mons if (m.get("id") == win.get("monitor") if win else m.get("focused"))), mons[0] if mons else {})
        x, y, w, h = monitor_raw_area(mon) if mon else (0, 0, 1920, 1080)
        usable, _raw = monitor_areas_for_point(mons, x + w / 2, y + h / 2, mon.get("id"))
        return wl.compute_snap_rect(usable, "maximize")

    def _raise_focused(self, win: dict[str, Any], event_addr: str) -> None:
        """The window you type in is the one in front. Hyprland raises a floating window that is clicked, but not one that
        gets the focus in another way (a shortcut, a notification, a window closing, coming back to a workspace): it stayed
        behind a smaller window, which then covered what you were typing in."""
        addr = str(win["address"])
        if not win.get("floating") or win.get("fullscreen") or addr.removeprefix("0x") != event_addr.strip().removeprefix("0x"):
            return
        if self._focus_follows_mouse is None:       # asked once; again after the settings are loaded anew
            opt = self.hypr.query("getoption input:follow_mouse")
            self._focus_follows_mouse = isinstance(opt, dict) and opt.get("int") == 1
        if not self._focus_follows_mouse:           # with focus on hover, passing over a window must not raise it
            self.hypr.dispatch("alterzorder", f"top,address:{addr}")

    def _refresh_active_window(self) -> dict[str, Any] | None:
        win = self.hypr.query("activewindow")
        if not isinstance(win, dict) or not win.get("address"):
            self.cancel_drag(clear_active=True)
            return None

        addr = str(win["address"])
        is_float = bool(win.get("floating")) and not bool(win.get("fullscreen")) and not bool(win.get("fullscreenClient"))
        at_raw = win.get("at") or [0, 0]
        sz_raw = win.get("size") or [0, 0]
        at = (int(at_raw[0]), int(at_raw[1]))
        size = (int(sz_raw[0]), int(sz_raw[1]))

        if addr != self.active_addr or not is_float:
            self.cancel_drag()
            self._resize_from = None
            self.active_addr = addr
            self.active_floating = is_float
            self.last_at = at
            self.last_size = size
            return win

        self.active_floating = is_float
        return win

    def _maybe_restore_pre_snap(
        self,
        addr: str,
        at: tuple[int, int],
        size: tuple[int, int],
        cursor: tuple[float, float],
        mon_area: tuple[int, int, int, int],
    ) -> tuple[tuple[int, int], tuple[int, int]] | None:
        """If dragging out of a snapped window (> 25 px), restore its pre-snap floating size."""
        if self.clock_fn() < self.post_snap_until:
            return None
        st = load_snap_state(self.snap_state_file)
        entry = st.get(addr)
        if not isinstance(entry, dict):
            return None
        srect = entry.get("snapped_rect")
        psize = entry.get("prev_size")
        if not (isinstance(srect, list) and len(srect) == 4 and isinstance(psize, list) and len(psize) == 2):
            return None
        # Only auto-unsnap if window still roughly matches the snapped size
        if abs(size[0] - int(srect[2])) > 24 or abs(size[1] - int(srect[3])) > 24:
            return None
        dist = math.hypot(at[0] - int(srect[0]), at[1] - int(srect[1]))
        if dist <= UNSNAP_DRAG_PX:
            return None

        pop_snap_state(addr, path=self.snap_state_file)
        nx, ny, pw, ph = compute_unsnap_rect(
            cursor[0], cursor[1], at, size, (int(psize[0]), int(psize[1])), mon_area
        )
        self.hypr.batch([
            f"dispatch resizewindowpixel exact {pw} {ph},address:{addr}",
            f"dispatch movewindowpixel exact {nx} {ny},address:{addr}",
        ])
        return (nx, ny), (pw, ph)

    def _morph_drag(self, win: dict[str, Any], addr: str, at: tuple[int, int], size: tuple[int, int], now: float) -> None:
        if self.morph is None or not self.morph_on or self.drag_start_at is None:
            return
        if self.shake_fired_in_drag:
            self.morph.hide()
            return
        size0 = self.drag_start_size or size
        if self._morph_ctx is None:
            ws = _coerce_int((win.get("workspace") or {}).get("id"), 0, -(1 << 31), 1 << 31)
            self._morph_ctx = (ws, self._morph_area(now, win))
            self.morph.sync(*self._morph_ctx, (addr, self.drag_start_at, size0))
        ws, area = self._morph_ctx
        self.morph.drag(ws, addr, (self.drag_start_at, size0), (at, size), area)

    def _morph_drop(self, addr: str, ctx: tuple[int, Rect], start: tuple[Any, Any]) -> None:
        assert self.morph is not None and self.last_at is not None and self.last_size is not None
        placed = self.morph.drop(ctx[0], addr, start, (self.last_at, self.last_size), ctx[1])
        if placed is not None:
            self.last_at, self.last_size = placed[:2], placed[2:]
            self.post_snap_until = self.clock_fn() + POST_SNAP_GRACE_S

    def _morph_resize(self, win: dict[str, Any], addr: str, at: tuple[int, int], size: tuple[int, int], now: float) -> None:
        """A border was dragged and has come to rest: the windows sharing that edge follow."""
        start, self._resize_from = self._resize_from, None
        if start is None or self.morph is None or not self.morph_on or not self.morph.used:
            return
        ws = _coerce_int((win.get("workspace") or {}).get("id"), 0, -(1 << 31), 1 << 31)
        placed = self.morph.resize(ws, addr, start, (at, size), self._morph_area(now, win))
        if placed is not None:
            self.last_at, self.last_size = placed[:2], placed[2:]
            self.post_snap_until = now + POST_SNAP_GRACE_S

    def _finish_drag(self, addr: str) -> None:
        ctx = self._morph_ctx
        zone = self.active_zone
        rect = self.active_snap_rect or self.active_rect
        pre_at = self.drag_start_at
        pre_size = self.drag_start_size
        shook = self.shake_fired_in_drag

        self.cancel_drag()

        if zone and rect and not shook and self.config.get("edge_snap"):
            rx, ry, rw, rh = rect
            if pre_at is not None and pre_size is not None:
                record_snap_state(addr, zone, pre_at, pre_size, rect, path=self.snap_state_file)
            self.hypr.batch([
                f"dispatch resizewindowpixel exact {rw} {rh},address:{addr}",
                f"dispatch movewindowpixel exact {rx} {ry},address:{addr}",
                f"dispatch alterzorder top,address:{addr}",
            ])
            self.last_at = (rx, ry)
            self.last_size = (rw, rh)
            self.post_snap_until = self.clock_fn() + POST_SNAP_GRACE_S
            if ctx is not None:
                self._morph_refresh()           # it left its group for the screen edge
        elif ctx is not None and pre_at is not None and not shook:
            self._morph_drop(addr, ctx, (pre_at, pre_size or self.last_size))

    def poll_once(self) -> float | None:
        """Run one poll cycle, and look after held full-screen windows while there are any."""
        wait = self._poll_gestures()
        if self._held_full_screen:
            self._release_full_screen()
            return min(wait or HELD_POLL_S, HELD_POLL_S)
        return wait

    def _poll_gestures(self) -> float | None:
        """Run one poll cycle. Returns the recommended select() timeout in seconds (or None to sleep)."""
        now = self.clock_fn()
        self.reload_config()

        if self._is_locked():
            if self.dragging or self.active_zone is not None:
                self.cancel_drag()
            return LOCKED_POLL_S

        if not self.gestures_enabled_now():
            if self.dragging or self.active_zone is not None:
                self.cancel_drag()
            return None

        if self.resting:
            if self._cursor() == self.rest_cursor:
                return DEEP_REST_POLL_S if (now - self.still_since) >= DEEP_REST_AFTER_S else REST_POLL_S
            self._wake()

        win = self.hypr.query("activewindow")
        if not isinstance(win, dict) or not win.get("address"):
            self.cancel_drag(clear_active=True)
            return None

        addr = str(win["address"])
        is_float = bool(win.get("floating")) and not bool(win.get("fullscreen")) and not bool(win.get("fullscreenClient"))
        if not is_float:
            self.cancel_drag()
            self.active_addr = addr
            self.active_floating = False
            return None

        at_raw = win.get("at") or [0, 0]
        sz_raw = win.get("size") or [0, 0]
        at = (int(at_raw[0]), int(at_raw[1]))
        size = (int(sz_raw[0]), int(sz_raw[1]))

        if addr != self.active_addr or not self.active_floating:
            self.cancel_drag()
            self.active_addr = addr
            self.active_floating = True
            self.last_at = at
            self.last_size = size
            return IDLE_POLL_S

        if not self.dragging and now < self.post_snap_until:
            self.last_at = at
            self.last_size = size
            return IDLE_POLL_S

        # Detect active move (position changed while size stayed constant — ignores border resize)
        moved = (self.last_at is not None and at != self.last_at and self.last_size == size)
        if moved and self._resize_from is not None:
            self.last_at = at                   # the left or top border is being dragged: still the same resize
            return IDLE_POLL_S

        if moved:
            if not self.dragging:
                self.dragging = True
                self.drag_start_at = self.last_at
                self.drag_start_size = self.last_size
                self.shake_fired_in_drag = False
                self.shake.reset()
                # Seed shake detector with the position right before movement started
                if self.last_at is not None:
                    self.shake.add_sample(self.last_at[0], self.last_at[1], now - 0.02)

            self.last_move_ts = now
            self.last_at = at
            self.last_size = size

            cpos = self.hypr.query("cursorpos")
            has_cpos = isinstance(cpos, dict) and "x" in cpos and "y" in cpos
            cx = float(cpos["x"]) if has_cpos else float(at[0] + size[0] // 2)
            cy = float(cpos["y"]) if has_cpos else float(at[1])
            self.last_cursor = (cx, cy) if has_cpos else None

            mons = self._get_monitors(now)
            usable, raw = monitor_areas_for_point(mons, cx, cy, win.get("monitor"))

            # Pre-snap drag-out restore
            restored = self._maybe_restore_pre_snap(addr, at, size, (cx, cy), usable)
            if restored is not None:
                at, size = restored
                self.last_at, self.last_size = restored
                self.drag_start_size = self.last_size
                # Reset shake samples so synthetic restore jump never counts as a shake leg
                self.shake.reset()
                self.shake.add_sample(self.last_at[0], self.last_at[1], now)
            else:
                # Evaluate Aero Shake
                if self.config.get("shake_minimize") and self.shake.add_sample(at[0], at[1], now):
                    self.shake_fired_in_drag = True
                    if self.morph is not None:
                        self.morph.quiet_minimize()
                    if self.active_zone is not None:
                        self.active_zone = None
                        self.active_rect = None
                        self.active_snap_rect = None
                        self.overlay.hide()
                    ws_id = (win.get("workspace") or {}).get("id")
                    toggle_shake_minimize(
                        addr,
                        ws_id,
                        hypr=self.hypr,
                        state_path=self.shake_state_file,
                        notify_fn=self.notify_fn,
                    )

            self._morph_drag(win, addr, at, size, now)

            # Evaluate Aero Snap preview (suppressed right after a shake trigger in the same drag)
            if self.config.get("edge_snap") and not self.shake_fired_in_drag:
                # A window about to fuse may hang over the screen edge without meaning to snap there:
                # then only the mouse at the edge counts.
                fusing = self.morph is not None and self.morph.ready
                zone = detect_snap_zone(
                    cx,
                    cy,
                    usable,
                    threshold_px=int(self.config.get("snap_threshold_px", DEFAULT_CONFIG["snap_threshold_px"])),
                    corner_band_px=int(self.config.get("corner_band_px", DEFAULT_CONFIG["corner_band_px"])),
                    raw_area=raw,
                    win_rect=None if fusing else (at[0], at[1], size[0], size[1]),
                )
                if zone is not None:
                    preview_rect = wl.compute_snap_rect(usable, zone)
                    tb_h = wl.active_titlebar_height(win)
                    snap_rect = wl.compute_snap_rect(usable, zone, titlebar_h=tb_h)
                    if zone != self.active_zone or preview_rect != self.active_rect or snap_rect != self.active_snap_rect:
                        self.active_zone = zone
                        self.active_rect = preview_rect
                        self.active_snap_rect = snap_rect
                        self.overlay.show(preview_rect[0], preview_rect[1], preview_rect[2], preview_rect[3], SNAP_LABELS.get(zone, zone))
                else:
                    if self.active_zone is not None:
                        self.active_zone = None
                        self.active_rect = None
                        self.active_snap_rect = None
                        self.overlay.hide()

            return DRAG_POLL_S

        # Update tracked geometry if window was resized
        if self.last_size != size:
            if self.dragging:
                self.cancel_drag()
            elif self._resize_from is None and self.last_at is not None and self.last_size is not None:
                self._resize_from = (self.last_at, self.last_size)
            self.last_at = at
            self.last_size = size
            return IDLE_POLL_S

        # Position unchanged while dragging: detect immediate cursor-move release or settle window
        if self.dragging:
            cpos = self.hypr.query("cursorpos")
            if isinstance(cpos, dict) and "x" in cpos and "y" in cpos:
                cur_cursor = (float(cpos["x"]), float(cpos["y"]))
                if self.last_cursor is None:
                    self.last_cursor = cur_cursor
                elif math.hypot(cur_cursor[0] - self.last_cursor[0], cur_cursor[1] - self.last_cursor[1]) >= CURSOR_RELEASE_PX:
                    self._finish_drag(addr)
                    return IDLE_POLL_S
            if (now - self.last_move_ts) >= DROP_SETTLE_S:
                self._finish_drag(addr)
                return IDLE_POLL_S
            return DRAG_POLL_S

        self.last_at = at
        self.last_size = size
        if self._resize_from is not None:
            self._morph_resize(win, addr, at, size, now)
            return IDLE_POLL_S
        return self._idle(now)


# ---------------------------------------------------------------------------
# Singleton flock guard & Daemon runner
# ---------------------------------------------------------------------------

def _acquire_singleton_lock() -> int | None:
    lp = lock_path()
    lp.parent.mkdir(parents=True, exist_ok=True)
    fd = os.open(str(lp), os.O_CREAT | os.O_RDWR, 0o600)
    try:
        fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
    except OSError as exc:
        os.close(fd)
        if exc.errno in (errno.EACCES, errno.EAGAIN):
            return None
        raise
    os.ftruncate(fd, 0)
    os.write(fd, f"{os.getpid()}\n".encode("ascii"))
    try:
        pid_path().write_text(f"{os.getpid()}\n", encoding="utf-8")
    except OSError:
        pass
    return fd


def running_pid() -> int | None:
    """Return PID of the running gestures daemon if the singleton lock is held, else None."""
    lp = lock_path()
    if not lp.exists():
        return None
    try:
        fd = os.open(str(lp), os.O_RDWR)
    except OSError:
        return None
    try:
        try:
            fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
            # We got the lock -> no daemon is running
            fcntl.flock(fd, fcntl.LOCK_UN)
            return None
        except OSError as exc:
            if exc.errno not in (errno.EACCES, errno.EAGAIN):
                return None
        # Lock is held by live daemon; read its PID
        try:
            raw = os.pread(fd, 32, 0).decode("ascii", errors="ignore").strip()
            pid = int(raw)
            os.kill(pid, 0)
            return pid
        except (ValueError, OSError):
            try:
                pid = int(pid_path().read_text(encoding="utf-8").strip())
                os.kill(pid, 0)
                return pid
            except (OSError, ValueError):
                return None
    finally:
        os.close(fd)


def daemon_status() -> dict[str, Any]:
    pid = running_pid()
    return {
        "running": pid is not None,
        "pid": pid,
        "config": load_config(),
        "config_path": str(config_path()),
    }


def stop_daemon(timeout: float = 2.0) -> bool:
    pid = running_pid()
    if pid is None:
        return False
    try:
        os.kill(pid, signal.SIGTERM)
    except OSError:
        return False
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if running_pid() is None:
            return True
        time.sleep(0.05)
    return running_pid() is None


def make_controller(hypr: Any, overlay: Any) -> GestureController:
    """The gestures this session needs. osmund-wm does edge snapping and MorphGlass itself, so there
    only the shake is left; Hyprland does none of them."""
    if os.environ.get("HYPRLAND_INSTANCE_SIGNATURE", "").startswith("osmund_wm_"):
        state = MorphOverlayClient()
        if state.path.exists():                 # groups of an earlier Hyprland session
            state.hide()
        return GestureController(hypr, overlay=overlay, compositor_snaps=True)
    morph = MorphGlass(hypr)
    morph.hide()                                # whatever an earlier run left behind
    return GestureController(hypr, overlay=overlay, morph=morph)


def run_daemon() -> int:
    """Run the event-driven window gestures daemon until SIGTERM/SIGINT or Hyprland exit."""
    lock_fd = _acquire_singleton_lock()
    if lock_fd is None:
        return 0  # already running

    hypr = HyprSocket()
    overlay = SnapOverlayClient()
    ctrl = make_controller(hypr, overlay)

    stop_flag = False
    reload_flag = False

    def _on_stop(_signum: int, _frame: Any) -> None:
        nonlocal stop_flag
        stop_flag = True

    def _on_reload(_signum: int, _frame: Any) -> None:
        nonlocal reload_flag
        reload_flag = True

    # Python goes back to waiting after a signal. With no window in front it waits without end, so it never saw the request to
    # stop and held up signing out and shutting down for 90 seconds: a signal also writes here, which ends the wait.
    woken, wake = socket.socketpair()
    woken.setblocking(False)
    wake.setblocking(False)
    signal.set_wakeup_fd(wake.fileno(), warn_on_full_buffer=False)
    signal.signal(signal.SIGTERM, _on_stop)
    signal.signal(signal.SIGINT, _on_stop)
    signal.signal(signal.SIGUSR1, _on_reload)

    ev_sock: socket.socket | None = None
    try:
        # Wait briefly at login if Hyprland's event socket is still coming up
        for _ in range(40):
            if stop_flag:
                return 0
            ev_sock = hypr.connect_events()
            if ev_sock is not None:
                break
            time.sleep(0.25)

        if ev_sock is None:
            return 1

        buf = ""
        timeout: float | None = ctrl.poll_once()

        while not stop_flag:
            if reload_flag:
                reload_flag = False
                ctrl.reload_config(force=True)
                timeout = ctrl.poll_once()

            try:
                ready, _, _ = select.select([ev_sock, woken], [], [], timeout)
            except InterruptedError:
                continue
            except OSError:
                break

            if woken in ready:
                with contextlib.suppress(OSError):
                    woken.recv(64)
                continue
            if ready:
                try:
                    chunk = ev_sock.recv(16384)
                except BlockingIOError:
                    chunk = b""
                except OSError:
                    break
                if not chunk:
                    # Hyprland .socket2.sock closed (session logout)
                    break
                buf += chunk.decode("utf-8", errors="replace")
                while "\n" in buf:
                    line, buf = buf.split("\n", 1)
                    if line:
                        ctrl.handle_hypr_event(line)

            timeout = ctrl.poll_once()
        return 0
    finally:
        ctrl.cancel_drag()
        overlay.close()
        if ctrl.morph is not None:
            ctrl.morph.close()
        if ev_sock is not None:
            try:
                ev_sock.close()
            except OSError:
                pass
        try:
            pid_path().unlink(missing_ok=True)
        except OSError:
            pass
        try:
            fcntl.flock(lock_fd, fcntl.LOCK_UN)
        except OSError:
            pass
        os.close(lock_fd)


def main(argv: list[str] | None = None) -> int:
    args = sys.argv[1:] if argv is None else list(argv)
    cmd = args[0] if args else "daemon"
    if cmd == "daemon":
        return run_daemon()
    if cmd == "status":
        print(json.dumps(daemon_status(), indent=2))
        return 0
    if cmd == "stop":
        stop_daemon()
        return 0
    print("Usage: python3 -m desktop.window_gestures [daemon|status|stop]", file=sys.stderr)
    return 2


if __name__ == "__main__":
    sys.exit(main())

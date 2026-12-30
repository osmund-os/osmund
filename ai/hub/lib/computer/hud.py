"""
Live On-Screen HUD Controller for Obuntu Computer Control.
Uses strict 0700 $XDG_RUNTIME_DIR/obuntu/computer/ with cryptographic 128-bit nonces.
Supports transparent capture-hiding (so HUD overlays never pollute OCR or SoM captures)
and fail-closed confirmation gates (never defaults Enter to Approve!).
"""
from __future__ import annotations

import atexit
import fcntl
import json
import os
import pathlib
import secrets
import shutil
import subprocess
import threading
import time
from typing import Any

from . import (
    ABORT_FLAG_PATH,
    ACTIVE_FLAG_PATH,
    CONFIRM_REQ_PATH,
    CONFIRM_RESP_PATH,
    HUD_STATE_PATH,
    PAUSE_FLAG_PATH,
    Rect,
    get_runtime_dir,
)


def _atomic_write(path: pathlib.Path, data: dict[str, Any]) -> None:
    get_runtime_dir()
    tmp = path.with_suffix(path.suffix + f".{os.getpid()}.{threading.get_ident()}.tmp")
    fd = os.open(tmp, os.O_WRONLY | os.O_CREAT | os.O_TRUNC | getattr(os, "O_NOFOLLOW", 0), 0o600)
    try:
        with os.fdopen(fd, "w", encoding="utf-8") as f:
            f.write(json.dumps(data, separators=(",", ":")))
    except Exception:
        tmp.unlink(missing_ok=True)
        raise
    os.replace(tmp, path)


CONFIRM_STALE_S = 300.0
DEFAULT_CONFIRM_TIMEOUT_S = 90.0
DEFAULT_MOBILE_CONFIRM_TIMEOUT_S = 120.0
MIN_CONFIRM_TIMEOUT_S = 15.0
MAX_CONFIRM_TIMEOUT_S = 300.0


def mobile_companion_available() -> bool:
    """True when a paired OSmund/Obuntu mobile companion or live permission-bus socket is present."""
    if os.environ.get("OSMUND_MOBILE_APPROVAL", "").strip().lower() in ("0", "off", "no", "false"):
        return False
    xdg_run = os.environ.get("XDG_RUNTIME_DIR", "").strip()
    if xdg_run:
        rbase = pathlib.Path(xdg_run)
        for rel in ("osmund/phone/perm.sock", "obuntu/phone/perm.sock", "osmund/companion/perm.sock"):
            if (rbase / rel).exists():
                return True
    xdg_cfg = pathlib.Path(os.environ.get("XDG_CONFIG_HOME", pathlib.Path.home() / ".config"))
    xdg_data = pathlib.Path(os.environ.get("XDG_DATA_HOME", pathlib.Path.home() / ".local/share"))
    for cand in (
        xdg_cfg / "osmund/phone/devices.json",
        xdg_cfg / "obuntu/phone/devices.json",
        xdg_data / "osmund/phone/devices.json",
        xdg_data / "obuntu/phone/devices.json",
    ):
        if cand.is_file():
            try:
                data = json.loads(cand.read_text(encoding="utf-8"))
                if isinstance(data, dict) and data:
                    return True
                if isinstance(data, list) and data:
                    return True
            except Exception:
                continue
    return False


def _resolve_confirm_timeout(timeout_s: float | None, *, mobile_avail: bool) -> float:
    if timeout_s is not None:
        return max(0.05, float(timeout_s))
    try:
        from ai import providers as ap
        pol = ap.load_full_policy()
        raw = (pol.get("computer") or {}).get("confirm_timeout_s")
        if raw is not None:
            return max(MIN_CONFIRM_TIMEOUT_S, min(MAX_CONFIRM_TIMEOUT_S, float(raw)))
    except Exception:
        pass
    return DEFAULT_MOBILE_CONFIRM_TIMEOUT_S if mobile_avail else DEFAULT_CONFIRM_TIMEOUT_S


def _notify_approval_needed(summary: str, reason: str, *, mobile_avail: bool, timeout_s: float) -> None:
    """Non-blocking desktop + mobile companion alert when a safety confirmation card is waiting."""
    if os.environ.get("OBUNTU_TESTING") == "1" or not os.environ.get("WAYLAND_DISPLAY"):
        return
    if not shutil.which("notify-send"):
        return
    where = "Press Alt+A, click Approve, or tap Allow on your phone" if mobile_avail else "Press Alt+A or click Approve"
    body = f"{summary[:110]}\n{reason[:110]}\n{where} ({int(round(timeout_s))}s)"
    try:
        subprocess.Popen(
            ["notify-send", "-a", "OSmund", "-u", "critical", "--", "OSmund Approval Needed", body],
            stdin=subprocess.DEVNULL,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
    except Exception:
        pass


def _pid_alive(pid: Any) -> bool:
    try:
        pid = int(pid)
    except (TypeError, ValueError):
        return False
    if pid <= 0:
        return False
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return False
    except PermissionError:
        return True
    return True


def card_is_live(card: dict[str, Any] | None, now: float | None = None) -> bool:
    """A card on screen must be answerable: its requester still waits and its time is not up.
    (Cards from older code have no pid/deadline: they count as stale.)"""
    if not isinstance(card, dict) or not card.get("nonce"):
        return False
    t = time.time() if now is None else now
    try:
        if float(card.get("deadline") or 0) < t:
            return False
    except (TypeError, ValueError):
        return False
    return _pid_alive(card.get("pid"))


def clear_stale_confirm() -> bool:
    """Remove an approval card whose requester died or whose time ran out (obuntu-computer runs
    this; the overlay also hides such cards on its own). True when something was removed."""
    removed = False
    try:
        req = json.loads(CONFIRM_REQ_PATH.read_text()) if CONFIRM_REQ_PATH.is_file() else None
    except (OSError, ValueError):
        req = {}
    if req is not None and not card_is_live(req):
        CONFIRM_REQ_PATH.unlink(missing_ok=True)
        CONFIRM_RESP_PATH.unlink(missing_ok=True)
        removed = True
    try:
        st = json.loads(HUD_STATE_PATH.read_text()) if HUD_STATE_PATH.is_file() else None
    except (OSError, ValueError):
        st = None
    if isinstance(st, dict) and st.get("confirm") and not card_is_live(st["confirm"]):
        st["confirm"] = None
        if st.get("status") == "confirm":
            owner_alive = _pid_alive(st.get("pid")) if st.get("pid") else False
            st["status"] = "active" if owner_alive else "idle"
            st["active"] = owner_alive
            if not owner_alive:
                ACTIVE_FLAG_PATH.unlink(missing_ok=True)
        st["ts"] = time.time()
        try:
            _atomic_write(HUD_STATE_PATH, st)
            removed = True
        except Exception:
            pass
    return removed


def _pending_confirm() -> dict[str, Any] | None:
    """The approval card that is up right now (any session's), so a hud.json write from another
    Pilot/MCP session never hides it."""
    try:
        if CONFIRM_REQ_PATH.is_symlink() or not CONFIRM_REQ_PATH.is_file():
            return None
        if time.time() - CONFIRM_REQ_PATH.stat().st_mtime > CONFIRM_STALE_S:
            return None
        d = json.loads(CONFIRM_REQ_PATH.read_text())
        return d if card_is_live(d) else None
    except (OSError, ValueError):
        return None


class _ConfirmTurn:
    """One approval card on screen at a time across every Pilot/MCP process: an exclusive flock on
    confirm.lock. The next request waits its turn (Stop still aborts) instead of overwriting the
    card, so each waiter only ever sees the answer to its own nonce."""

    def __init__(self, wait_s: float) -> None:
        self.wait_s = wait_s
        self.fd: int | None = None

    def acquire(self) -> str:
        get_runtime_dir()
        path = CONFIRM_REQ_PATH.with_name("confirm.lock")
        self.fd = os.open(path, os.O_RDWR | os.O_CREAT | getattr(os, "O_NOFOLLOW", 0), 0o600)
        deadline = time.monotonic() + self.wait_s
        while True:
            try:
                fcntl.flock(self.fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
                return "ok"
            except BlockingIOError:
                pass
            if ABORT_FLAG_PATH.exists():
                return "abort"
            if time.monotonic() >= deadline:
                return "timeout"
            time.sleep(0.05)

    def release(self) -> None:
        if self.fd is not None:
            try:
                fcntl.flock(self.fd, fcntl.LOCK_UN)
            finally:
                os.close(self.fd)
                self.fd = None


def _quickshell_running() -> bool:
    if not os.environ.get("WAYLAND_DISPLAY"):
        return False
    try:
        for p in pathlib.Path("/proc").iterdir():
            if not p.name.isdigit():
                continue
            try:
                if (p / "comm").read_text().strip() in ("osmund-shell", "quickshell"):
                    return True
            except Exception:
                pass
    except Exception:
        pass
    return False


HUD_STALE_S = 60.0          # a non-Pilot owner that has not updated the HUD for this long is gone


def _read_hud() -> dict[str, Any] | None:
    try:
        d = json.loads(HUD_STATE_PATH.read_text())
        return d if isinstance(d, dict) else None
    except (OSError, ValueError):
        return None


def hud_is_stale(st: dict[str, Any] | None, now: float | None = None) -> bool:
    """An active HUD whose owner is gone: no pid, a dead pid, or (for agents other than Pilot,
    which can think for a long time between updates) no update for HUD_STALE_S."""
    if not st or not st.get("active"):
        return False
    if not _pid_alive(st.get("pid")):
        return True
    t = time.time() if now is None else now
    return st.get("owner", "pilot") != "pilot" and t - float(st.get("ts") or 0) > HUD_STALE_S


def _idle_state(confirm: dict[str, Any] | None = None) -> dict[str, Any]:
    return {"ts": time.time(), "active": False, "status": "idle", "capturing": False, "model": "", "caption": "",
            "step": 0, "max_steps": 0, "target": None, "target_label": "", "ripple": None, "confirm": confirm,
            "pid": None, "owner": None, "mouse_free": False}


def sync_external_pause(paused: bool, reason: str = "user") -> bool:
    """Reflect explicit HUD Pause / Resume immediately for non-Pilot (MCP) HUD owners."""
    st = _read_hud()
    if not st or not st.get("active") or st.get("owner", "pilot") == "pilot":
        return False
    if not _pid_alive(st.get("pid")):
        return False
    if st.get("confirm"):
        return False
    if paused:
        st["status"] = "paused"
        st["paused_reason"] = reason or "user"
        st["control"] = "user"
        st["caption"] = "Paused — click Resume when ready"
    else:
        if st.get("status") != "paused":
            return False
        st["status"] = "active"
        st["paused_reason"] = ""
        st["control"] = st.get("owner") or "mcp"
        st["caption"] = "Resumed"
    st["ts"] = time.time()
    try:
        _atomic_write(HUD_STATE_PATH, st)
        return True
    except Exception:
        return False


def clear_stale_hud() -> bool:
    """obuntu-computer runs this: an 'in control' pill left by a process that is gone goes idle."""
    st = _read_hud()
    if not hud_is_stale(st):
        return False
    try:
        _atomic_write(HUD_STATE_PATH, _idle_state(_pending_confirm()))
    except Exception:
        return False
    ACTIVE_FLAG_PATH.unlink(missing_ok=True)
    return True


class HudController:
    def __init__(self, model_label: str = "local", mode: str = "active", *, owner: str = "pilot",
                 owner_label: str = "", idle_after_s: float | None = None,
                 on_idle: Any = None, mouse_free: bool = False):
        self.model_label = model_label
        self.mode = mode  # active | guide
        # Who the pill names: "pilot" (Obuntu's Pilot) or an outside agent ("mcp": "An AI agent").
        self.owner = owner
        self.owner_label = owner_label or ("Pilot" if owner == "pilot" else "An AI agent")
        # Agents without a task loop (MCP): the HUD goes idle this long after their last action.
        self.idle_after_s = idle_after_s
        self.on_idle = on_idle
        # True when running in Co-Pilot mode (casual mouse movement does not pause the agent).
        self.mouse_free = bool(mouse_free)
        self._seq = 0
        self._idle_timer: threading.Timer | None = None
        self._atexit = False
        self.active = False
        self._last_state: dict[str, Any] = {}
        self._lock = threading.Lock()
        # Pilot panel extras merged into every hud.json write: task_id, backend{id,label,privacy},
        # paused_reason, thumb, mode. Set by the Pilot loops; harmless for older readers.
        self.extra: dict[str, Any] = {}
        self._my_nonce = ""

    def update(
        self,
        *,
        status: str = "active",  # idle | active | guide | paused | confirm | done | aborted
        caption: str = "",
        step: int = 0,
        max_steps: int = 0,
        target_rect: Rect | dict[str, int] | None = None,
        target_label: str = "",
        ripple: tuple[int, int] | None = None,
        capturing: bool = False,
        confirm: dict[str, Any] | None = None,
        model_label: str | None = None,
        mouse_free: bool | None = None,
    ) -> None:
        if model_label:
            self.model_label = model_label
        if mouse_free is not None:
            self.mouse_free = bool(mouse_free)
        self.active = status in ("active", "guide", "paused", "confirm")
        if self.active and not self._atexit:
            atexit.register(self._exit_clear)     # the pill never outlives this process
            self._atexit = True
        self._seq += 1
        if self._idle_timer is not None:
            self._idle_timer.cancel()
            self._idle_timer = None
        if self.active:
            try:
                get_runtime_dir()
                ACTIVE_FLAG_PATH.write_text(str(os.getpid()))
            except Exception:
                pass
        else:
            ACTIVE_FLAG_PATH.unlink(missing_ok=True)

        if confirm is None:
            pend = _pending_confirm()
            if pend is not None:          # another session's card is up: keep showing it
                confirm, status = pend, "confirm"
        rect_dict = None
        if isinstance(target_rect, Rect):
            rect_dict = target_rect.to_dict()
        elif isinstance(target_rect, dict):
            rect_dict = target_rect

        state = {
            "ts": time.time(),
            "active": self.active,
            "status": status,
            "capturing": capturing,
            "model": self.model_label,
            "caption": caption[:160],
            "step": step,
            "max_steps": max_steps,
            "target": rect_dict,
            "target_label": target_label[:80],
            "ripple": {"x": ripple[0], "y": ripple[1], "ts": time.time()} if ripple else None,
            "confirm": confirm,
            "pid": os.getpid(),
            "owner": self.owner,
            "owner_label": self.owner_label,
            "mouse_free": self.mouse_free,
            **self.extra,
        }
        with self._lock:
            self._last_state = state
            try:
                _atomic_write(HUD_STATE_PATH, state)
            except Exception:
                pass
        if self.active and self.idle_after_s:
            self._arm_idle(self._seq)

    def hide_for_capture(self, hide: bool) -> None:
        """Briefly hides the HUD layer during grim capture so HUD boxes/text never leak into OCR/SoM."""
        with self._lock:
            if not self._last_state or not _quickshell_running():
                return
            st = dict(self._last_state)
            st["capturing"] = hide
            st["ts"] = time.time()
            try:
                _atomic_write(HUD_STATE_PATH, st)
            except Exception:
                return
        if hide:
            time.sleep(0.05)

    def flash_and_clear(self, status: str, caption: str, hold_s: float = 1.4) -> None:
        self.update(status=status, caption=caption)
        if _quickshell_running() and hold_s > 0:
            time.sleep(min(hold_s, 3.0))
        self.clear()

    def _arm_idle(self, seq: int) -> None:
        if self._idle_timer is not None:
            self._idle_timer.cancel()
        t = threading.Timer(float(self.idle_after_s or 0), self._idle_fire, args=(seq,))
        t.daemon = True
        self._idle_timer = t
        t.start()

    def _idle_fire(self, seq: int) -> None:
        if seq != self._seq or not self.active:
            return                                   # something happened since: not idle
        if PAUSE_FLAG_PATH.exists():
            return                                   # keep the paused banner visible until Resume / Stop
        self.clear()
        if self.on_idle is not None:
            try:
                self.on_idle()
            except Exception:
                pass

    def _exit_clear(self) -> None:
        cur = _read_hud()
        if cur and cur.get("active") and cur.get("pid") == os.getpid():
            self.clear()

    def clear(self, force: bool = False) -> None:
        self.active = False
        self._seq += 1
        if self._idle_timer is not None:
            self._idle_timer.cancel()
            self._idle_timer = None
        cur = _read_hud()
        others = not force and bool(cur and cur.get("active") and cur.get("pid") not in (None, os.getpid())
                      and _pid_alive(cur.get("pid")))
        if not others:                               # never blank another live session's pill
            ACTIVE_FLAG_PATH.unlink(missing_ok=True)
        with self._lock:
            try:
                if not others:
                    _atomic_write(HUD_STATE_PATH, _idle_state(_pending_confirm()))
            except Exception:
                pass
        pend = _pending_confirm()
        if pend is None or pend.get("nonce") == self._my_nonce:   # never another session's card
            CONFIRM_REQ_PATH.unlink(missing_ok=True)
            CONFIRM_RESP_PATH.unlink(missing_ok=True)

    def _read_matching_resp(self, nonce: str, detail_out: dict | None) -> str | None:
        if not CONFIRM_RESP_PATH.is_file():
            return None
        try:
            resp = json.loads(CONFIRM_RESP_PATH.read_text())
            if resp.get("nonce") == nonce:
                if detail_out is not None:
                    detail_out.update(resp)
                    detail_out.setdefault("via", "desktop")
                    detail_out["timed_out"] = False
                dec = str(resp.get("decision", "deny")).lower()
                return dec if dec in ("approve", "deny", "abort") else "deny"
        except Exception:
            pass
        return None

    def request_confirmation(self, summary: str, reason: str, target_rect: Rect | None = None,
                             timeout_s: float | None = None,
                             extra: dict | None = None, detail_out: dict | None = None) -> str:
        """
        extra: more card fields (an access card: kind/client/scopes, see computer/grants.py).
        detail_out: filled with the person's whole answer (scopes ticked, remember choice, via, timed_out).
        Fail-closed multi-channel human confirmation gate using a 128-bit cryptographic nonce:
          1. Native Quickshell ComputerOverlay card (accessible keyboard shortcuts Alt+A / Alt+D / Esc
             + mouse click) raced concurrently with OSmund Mobile Companion (`confirm.req.json` SSE)
          2. Fuzzel keyboard dmenu fallback raced concurrently with Mobile Companion (first response wins)
          3. Headless / remote Mobile Companion wait when paired phone is available
          4. Interactive TTY prompt (default Deny)
          5. Non-interactive without any channel -> Deny (fail-closed)
        Returns: 'approve' | 'deny' | 'abort'
        """
        nonce = secrets.token_hex(16)
        qs_up = _quickshell_running()
        mobile_avail = mobile_companion_available()
        eff_timeout_s = _resolve_confirm_timeout(timeout_s, mobile_avail=mobile_avail)
        channels = ["desktop", "mobile"] if mobile_avail else ["desktop"]
        is_secret = (extra or {}).get("kind") == "secret"

        if is_secret and not qs_up and not mobile_avail:
            if detail_out is not None:
                detail_out.update({"timed_out": False, "via": "none", "channels": []})
            return "deny"          # a private password needs the masked desktop card or E2E encrypted phone app

        def _make_confirm_obj() -> dict[str, Any]:
            return {
                "nonce": nonce,
                "summary": summary[:160],
                "reason": reason[:160],
                "pid": os.getpid(),                       # the overlay hides the card if this dies
                "deadline": round(time.time() + eff_timeout_s, 3),
                "timeout_s": round(eff_timeout_s, 1),
                "channels": channels,
                "mobile_sent": mobile_avail,
                "allow_keyboard_approve": not is_secret,
                "shortcuts": {"approve": "Alt+A", "deny": "Alt+D", "abort": "Esc"},
                **(extra or {}),
            }

        if qs_up:
            turn = _ConfirmTurn(wait_s=max(eff_timeout_s * 3, 60.0))
            got = turn.acquire()
            if got != "ok":
                turn.release()
                if detail_out is not None:
                    detail_out.update({"timed_out": got == "timeout", "via": got, "channels": channels})
                return "abort" if got == "abort" else "deny"
            self._my_nonce = nonce
            CONFIRM_RESP_PATH.unlink(missing_ok=True)
            confirm_obj = _make_confirm_obj()
            try:
                _atomic_write(CONFIRM_REQ_PATH, confirm_obj)
            except Exception:
                pass
            _notify_approval_needed(summary, reason, mobile_avail=mobile_avail, timeout_s=eff_timeout_s)
            self.update(
                status="confirm",
                caption=f"Confirmation required: {summary}",
                target_rect=target_rect,
                target_label="Confirm Action",
                confirm=confirm_obj,
            )
            try:
                deadline = time.monotonic() + eff_timeout_s
                while time.monotonic() < deadline:
                    if ABORT_FLAG_PATH.exists():
                        if detail_out is not None:
                            detail_out.update({"timed_out": False, "via": "abort", "channels": channels})
                        return "abort"
                    dec = self._read_matching_resp(nonce, detail_out)
                    if dec is not None:
                        return dec
                    time.sleep(0.08)
                if detail_out is not None:
                    detail_out.update({
                        "timed_out": True,
                        "via": "timeout",
                        "timeout_s": round(eff_timeout_s, 1),
                        "channels": channels,
                    })
                return "deny"
            finally:
                CONFIRM_RESP_PATH.unlink(missing_ok=True)
                CONFIRM_REQ_PATH.unlink(missing_ok=True)
                self._my_nonce = ""
                try:
                    cur = _read_hud()
                    if cur and isinstance(cur.get("confirm"), dict) and cur["confirm"].get("nonce") == nonce:
                        self.update(status="active", caption="", confirm=None)
                except Exception:
                    pass
                turn.release()

        access = (extra or {}).get("kind") == "access"
        offered = [x["id"] for x in (extra or {}).get("scopes", [])]

        # Fuzzel keyboard dmenu fallback — raced concurrently against Mobile Companion (`confirm.req.json`)
        # so the FIRST response from desktop keyboard OR mobile phone wins!
        if not is_secret and os.environ.get("WAYLAND_DISPLAY") and shutil.which("fuzzel"):
            turn = _ConfirmTurn(wait_s=max(eff_timeout_s * 2, 60.0))
            got = turn.acquire()
            if got != "ok":
                turn.release()
                return "abort" if got == "abort" else "deny"
            self._my_nonce = nonce
            CONFIRM_RESP_PATH.unlink(missing_ok=True)
            try:
                _atomic_write(CONFIRM_REQ_PATH, _make_confirm_obj())
            except Exception:
                pass
            _notify_approval_needed(summary, reason, mobile_avail=mobile_avail, timeout_s=eff_timeout_s)
            if access:
                who = (extra or {}).get("client", "this app")
                opts = ["Deny", "Allow once (this session)"] + ([f"Always allow {who}"] if (extra or {}).get("can_remember") else [])
                cmd = ["fuzzel", "--dmenu", f"--prompt={who}: {', '.join(offered)}"[:90], "--width=60", "--lines=3"]
                stdin_data = "\n".join(opts) + "\n"
            else:
                # Fail-closed: Deny is FIRST so a stray/injected Return never approves!
                cmd = ["fuzzel", "--dmenu", f"--prompt=Confirm ({reason[:32]}) ❯ ", "--width=54", "--lines=3"]
                stdin_data = "Deny Action\nTake Over / Abort\nApprove Once\n"

            proc: subprocess.Popen[str] | None = None
            try:
                proc = subprocess.Popen(cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True)
                if proc.stdin is not None:
                    try:
                        proc.stdin.write(stdin_data)
                        proc.stdin.close()
                    except Exception:
                        pass
                deadline = time.monotonic() + eff_timeout_s
                while time.monotonic() < deadline:
                    if ABORT_FLAG_PATH.exists():
                        if detail_out is not None:
                            detail_out.update({"timed_out": False, "via": "abort", "channels": channels})
                        return "abort"
                    dec = self._read_matching_resp(nonce, detail_out)
                    if dec is not None:
                        return dec
                    if proc.poll() is not None:
                        out_txt = (proc.stdout.read() if proc.stdout else "").strip().lower()
                        if access:
                            if detail_out is not None:
                                detail_out.update({
                                    "scopes": offered,
                                    "remember": "always" if out_txt.startswith("always") else "once",
                                    "via": "desktop",
                                    "timed_out": False,
                                })
                            return "approve" if out_txt.startswith(("allow", "always")) else "deny"
                        if detail_out is not None:
                            detail_out.update({"via": "desktop", "timed_out": False})
                        if out_txt == "approve once":
                            return "approve"
                        if "abort" in out_txt or "take over" in out_txt:
                            return "abort"
                        return "deny"
                    time.sleep(0.08)
                if detail_out is not None:
                    detail_out.update({
                        "timed_out": True,
                        "via": "timeout",
                        "timeout_s": round(eff_timeout_s, 1),
                        "channels": channels,
                    })
                return "deny"
            finally:
                if proc is not None:
                    try:
                        if proc.poll() is None:
                            proc.terminate()
                            proc.wait(timeout=1.0)
                    except Exception:
                        try:
                            proc.kill()
                        except Exception:
                            pass
                    try:
                        if proc.stdout:
                            proc.stdout.close()
                    except Exception:
                        pass
                CONFIRM_RESP_PATH.unlink(missing_ok=True)
                CONFIRM_REQ_PATH.unlink(missing_ok=True)
                self._my_nonce = ""
                turn.release()

        # Headless / non-Quickshell path WITH paired Mobile Companion: send card to phone and wait!
        if mobile_avail and not os.isatty(0):
            turn = _ConfirmTurn(wait_s=max(eff_timeout_s * 2, 60.0))
            got = turn.acquire()
            if got != "ok":
                turn.release()
                return "abort" if got == "abort" else "deny"
            self._my_nonce = nonce
            CONFIRM_RESP_PATH.unlink(missing_ok=True)
            try:
                _atomic_write(CONFIRM_REQ_PATH, _make_confirm_obj())
            except Exception:
                pass
            try:
                deadline = time.monotonic() + eff_timeout_s
                while time.monotonic() < deadline:
                    if ABORT_FLAG_PATH.exists():
                        if detail_out is not None:
                            detail_out.update({"timed_out": False, "via": "abort", "channels": ["mobile"]})
                        return "abort"
                    dec = self._read_matching_resp(nonce, detail_out)
                    if dec is not None:
                        return dec
                    time.sleep(0.08)
                if detail_out is not None:
                    detail_out.update({
                        "timed_out": True,
                        "via": "timeout",
                        "timeout_s": round(eff_timeout_s, 1),
                        "channels": ["mobile"],
                    })
                return "deny"
            finally:
                CONFIRM_RESP_PATH.unlink(missing_ok=True)
                CONFIRM_REQ_PATH.unlink(missing_ok=True)
                self._my_nonce = ""
                turn.release()

        if access and os.isatty(0):
            print(f"\n[ACCESS] {(extra or {}).get('client', 'An app')} asks to: {', '.join(offered)}")
            try:
                ans = input("  [o]nce this session / [a]lways / [d]eny? [d]: ").strip().lower()
            except EOFError:
                return "deny"
            if detail_out is not None:
                detail_out.update({"scopes": offered, "remember": "always" if ans.startswith("a") else "once", "via": "tty", "timed_out": False})
            return "approve" if ans[:1] in ("o", "a", "y") else "deny"

        if os.isatty(0):
            print(f"\n[SAFETY GATE] {reason}")
            print(f"  Action: {summary}")
            try:
                ans = input("  [a]pprove once / [d]eny / [q]uit & take over? [d]: ").strip().lower()
            except EOFError:
                return "deny"
            if detail_out is not None:
                detail_out.update({"via": "tty", "timed_out": False})
            if ans in ("a", "y", "yes", "approve"):
                return "approve"
            if ans in ("q", "abort", "stop"):
                return "abort"
            return "deny"

        if detail_out is not None:
            detail_out.update({"timed_out": False, "via": "none", "channels": []})
        return "deny"


def trigger_global_stop(reason: str = "User stopped session") -> None:
    try:
        get_runtime_dir()
        ABORT_FLAG_PATH.write_text(json.dumps({"ts": time.time(), "reason": reason}) + "\n")
    except Exception:
        pass
    PAUSE_FLAG_PATH.unlink(missing_ok=True)
    ACTIVE_FLAG_PATH.unlink(missing_ok=True)
    HudController().clear(force=True)


def clear_control_flags() -> None:
    get_runtime_dir()
    ABORT_FLAG_PATH.unlink(missing_ok=True)
    PAUSE_FLAG_PATH.unlink(missing_ok=True)
    CONFIRM_REQ_PATH.unlink(missing_ok=True)
    CONFIRM_RESP_PATH.unlink(missing_ok=True)


_VOICE_APPROVE_PHRASES = frozenset({
    "osmund approve", "osmund allow", "osmund confirm", "osmund yes approve",
})
_VOICE_DENY_PHRASES = frozenset({
    "osmund deny", "osmund reject", "osmund cancel", "osmund no",
})
_VOICE_ABORT_PHRASES = frozenset({
    "osmund stop", "osmund abort", "osmund emergency stop",
})


def parse_voice_confirm(transcript: str) -> str | None:
    """Parse an explicit wake-prefixed voice confirmation command (`osmund approve|deny|stop`).

    Returns `'approve' | 'deny' | 'abort' | None`. Requires the explicit `osmund` wake prefix so
    casual background speech can NEVER accidentally trigger approval.
    """
    import re as _re
    cleaned = _re.sub(r"[^a-z0-9\s]+", " ", (transcript or "").lower())
    cleaned = " ".join(cleaned.split())
    if cleaned in _VOICE_ABORT_PHRASES:
        return "abort"
    if cleaned in _VOICE_DENY_PHRASES:
        return "deny"
    if cleaned in _VOICE_APPROVE_PHRASES:
        return "approve"
    return None


def submit_voice_confirmation(transcript: str) -> tuple[bool, str]:
    """Answer the currently waiting confirmation card via local voice command (first-writer-wins).

    Fail-closed for `secret` password cards: voice can NEVER approve a password card (only deny/abort).
    """
    dec = parse_voice_confirm(transcript)
    if dec is None:
        return False, "not a recognized wake-prefixed voice confirmation command"
    req = _pending_confirm()
    if not req:
        return False, "no live confirmation card waiting"
    if str(req.get("kind") or "") == "secret" and dec == "approve":
        return False, "voice cannot approve a private password card (use desktop masked field or phone app)"
    payload = {
        "nonce": str(req["nonce"]),
        "decision": dec,
        "ts": time.time(),
        "via": "voice",
    }
    tmp = CONFIRM_RESP_PATH.with_name(f"{CONFIRM_RESP_PATH.name}.{os.getpid()}.{secrets.token_hex(4)}.tmp")
    fd = os.open(tmp, os.O_WRONLY | os.O_CREAT | os.O_EXCL | getattr(os, "O_NOFOLLOW", 0), 0o600)
    try:
        with os.fdopen(fd, "w", encoding="utf-8") as f:
            f.write(json.dumps(payload, separators=(",", ":")))
        try:
            os.link(tmp, CONFIRM_RESP_PATH)
            return True, f"voice {dec} accepted"
        except FileExistsError:
            return False, "already answered by desktop or phone"
    finally:
        tmp.unlink(missing_ok=True)

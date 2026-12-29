"""Shared human-first pre-takeover grace gate (`takeover_grace_ms = 2500`).

Python mirror of `core/crates/osmund-mcp/src/lib.rs` (`TakeoverGate` & `SafetyPolicy`)
and `core/mcp-spec/osmund-mcp-contract.json`, ensuring identical safety semantics across
Linux (`ai/hub/bin/osmund-mcp`), Windows (`os/windows`), and Headless nodes.
"""
from __future__ import annotations

import dataclasses
import enum
import time
from typing import Callable

DEFAULT_TAKEOVER_GRACE_MS = 2500
MAX_TAKEOVER_GRACE_MS = 10_000
DEFAULT_IDLE_REARM_SECS = 30


class CancelReason(str, enum.Enum):
    MOUSE_MOVED = "mouse_moved"
    ESCAPE_DOUBLE_PRESS = "escape_double_press"
    HUD_STOP_CLICKED = "hud_stop_clicked"
    SCREEN_LOCKED = "screen_locked"


@dataclasses.dataclass
class SafetyPolicy:
    allow_mcp_control: bool = True
    allow_clipboard_read: bool = False
    mouse_yank_override: bool = True
    require_confirm_sensitive: bool = True
    pause_on_lock_screen: bool = True
    takeover_grace_ms: int = DEFAULT_TAKEOVER_GRACE_MS
    idle_rearm_secs: int = DEFAULT_IDLE_REARM_SECS

    def __post_init__(self) -> None:
        self.takeover_grace_ms = max(0, min(int(self.takeover_grace_ms), MAX_TAKEOVER_GRACE_MS))
        self.idle_rearm_secs = max(0, int(self.idle_rearm_secs))

    @classmethod
    def from_computer_policy(cls, cpol: dict | None) -> "SafetyPolicy":
        cfg = cpol or {}
        raw_grace = cfg.get("takeover_grace_ms", DEFAULT_TAKEOVER_GRACE_MS)
        raw_rearm = cfg.get("idle_rearm_secs", DEFAULT_IDLE_REARM_SECS)
        return cls(
            allow_mcp_control=bool(cfg.get("allow_mcp_control", True)),
            allow_clipboard_read=bool(cfg.get("allow_clipboard_read", False)),
            mouse_yank_override=bool(cfg.get("mouse_takeover", True)),
            require_confirm_sensitive=bool(cfg.get("require_confirmation", True)),
            pause_on_lock_screen=bool(cfg.get("pause_on_lock_screen", True)),
            takeover_grace_ms=int(raw_grace),
            idle_rearm_secs=int(raw_rearm),
        )


class TakeoverGate:
    """Session arming & visible pre-takeover grace countdown gate.

    Before the first physical mouse/keyboard input (and again after `idle_rearm_secs` of
    inactivity, or after `cancel()` / `stop_and_rearm()`), `requires_grace_countdown()`
    returns True so the HUD displays a visible countdown giving the human time to cancel.
    """

    def __init__(self, policy: SafetyPolicy | None = None) -> None:
        self.policy = policy if policy is not None else SafetyPolicy()
        self._armed_at: float | None = None
        self._aborted: CancelReason | None = None

    def requires_grace_countdown(self, now: float | None = None) -> bool:
        if self.policy.takeover_grace_ms <= 0:
            return False
        ts = time.monotonic() if now is None else float(now)
        if self._armed_at is None:
            return True
        return (ts - self._armed_at) > float(self.policy.idle_rearm_secs)

    def mark_armed(self, now: float | None = None) -> None:
        self._armed_at = time.monotonic() if now is None else float(now)
        self._aborted = None

    def cancel(self, reason: CancelReason) -> None:
        self._armed_at = None
        self._aborted = reason

    def stop_and_rearm(self) -> None:
        self._armed_at = None
        self._aborted = None

    @property
    def aborted_reason(self) -> CancelReason | None:
        return self._aborted

    def run_grace_countdown(
        self,
        *,
        now_fn: Callable[[], float] = time.monotonic,
        sleep_fn: Callable[[float], None] = time.sleep,
        on_tick: Callable[[int], None] | None = None,
        check_cancel: Callable[[], CancelReason | None] | None = None,
        tick_ms: int = 250,
    ) -> CancelReason | None:
        """Run the pre-takeover grace countdown if required.

        Returns None when armed and clear to proceed, or the `CancelReason` if cancelled
        by the human or lock screen during the grace window.
        """
        now = now_fn()
        if not self.requires_grace_countdown(now):
            self.mark_armed(now)
            return None

        remaining_ms = self.policy.takeover_grace_ms
        step_ms = max(50, int(tick_ms))
        while remaining_ms > 0:
            if check_cancel is not None:
                reason = check_cancel()
                if reason is not None:
                    self.cancel(reason)
                    return reason
            if on_tick is not None:
                on_tick(remaining_ms)
            dt_ms = min(step_ms, remaining_ms)
            sleep_fn(dt_ms / 1000.0)
            remaining_ms -= dt_ms

        if check_cancel is not None:
            reason = check_cancel()
            if reason is not None:
                self.cancel(reason)
                return reason

        self.mark_armed(now_fn())
        return None

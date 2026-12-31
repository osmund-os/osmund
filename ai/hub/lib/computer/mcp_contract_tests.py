#!/usr/bin/env python3
"""Contract compliance tests between `core/mcp-spec/osmund-mcp-contract.json`,
`core/crates/osmund-mcp` (`TakeoverGate`), and `ai/hub/bin/obuntu-mcp` (`osmund-mcp`)."""
from __future__ import annotations

import pathlib as _pl
import sys as _sys

_LIB = next(p for p in _pl.Path(__file__).resolve().parents if (p / "obuntu_testenv.py").is_file())
if str(_LIB) not in _sys.path:
    _sys.path.insert(0, str(_LIB))
import obuntu_testenv  # noqa: E402,F401

import importlib.machinery  # noqa: E402
import json  # noqa: E402
import pathlib  # noqa: E402
import unittest  # noqa: E402

from computer.takeover_gate import (  # noqa: E402
    DEFAULT_IDLE_REARM_SECS,
    DEFAULT_TAKEOVER_GRACE_MS,
    MAX_TAKEOVER_GRACE_MS,
    CancelReason,
    SafetyPolicy,
    TakeoverGate,
)

HUB = _LIB.parent
MONOREPO = HUB.parents[1]
CONTRACT_PATH = MONOREPO / "core/mcp-spec/osmund-mcp-contract.json"
MCP_BIN = HUB / "bin/obuntu-mcp"


class TakeoverGateTests(unittest.TestCase):
    def test_defaults_and_clamping_match_rust_osmund_mcp(self):
        pol = SafetyPolicy()
        self.assertEqual(pol.takeover_grace_ms, 2500)
        self.assertEqual(pol.idle_rearm_secs, 30)
        clamped = SafetyPolicy(takeover_grace_ms=99_999)
        self.assertEqual(clamped.takeover_grace_ms, MAX_TAKEOVER_GRACE_MS)
        zero = SafetyPolicy(takeover_grace_ms=-50)
        self.assertEqual(zero.takeover_grace_ms, 0)

    def test_arming_burst_idle_rearm_and_cancel(self):
        gate = TakeoverGate(SafetyPolicy())
        self.assertTrue(gate.requires_grace_countdown(1000.0))

        gate.mark_armed(1000.0)
        self.assertFalse(gate.requires_grace_countdown(1010.0))
        self.assertTrue(gate.requires_grace_countdown(1000.0 + DEFAULT_IDLE_REARM_SECS + 1.0))

        gate.mark_armed(2000.0)
        gate.cancel(CancelReason.MOUSE_MOVED)
        self.assertEqual(gate.aborted_reason, CancelReason.MOUSE_MOVED)
        self.assertTrue(gate.requires_grace_countdown(2001.0))

        gate.stop_and_rearm()
        self.assertIsNone(gate.aborted_reason)
        self.assertTrue(gate.requires_grace_countdown(2002.0))

    def test_countdown_ticks_and_cancels_cleanly(self):
        ticks: list[int] = []
        sleeps: list[float] = []
        t = [100.0]

        def fake_sleep(dt: float) -> None:
            sleeps.append(dt)
            t[0] += dt

        gate = TakeoverGate(SafetyPolicy(takeover_grace_ms=600))
        res = gate.run_grace_countdown(
            now_fn=lambda: t[0],
            sleep_fn=fake_sleep,
            on_tick=ticks.append,
            tick_ms=250,
        )
        self.assertIsNone(res)
        self.assertEqual(ticks, [600, 350, 100])
        self.assertAlmostEqual(sum(sleeps), 0.6, places=3)
        self.assertFalse(gate.requires_grace_countdown(t[0] + 1.0))

        # Cancelling mid-countdown leaves gate unarmed and records the exact reason
        gate.stop_and_rearm()
        ticks.clear()
        calls = [0]

        def cancel_on_second():
            calls[0] += 1
            return CancelReason.ESCAPE_DOUBLE_PRESS if calls[0] >= 2 else None

        res2 = gate.run_grace_countdown(
            now_fn=lambda: t[0],
            sleep_fn=fake_sleep,
            on_tick=ticks.append,
            check_cancel=cancel_on_second,
            tick_ms=250,
        )
        self.assertEqual(res2, CancelReason.ESCAPE_DOUBLE_PRESS)
        self.assertEqual(gate.aborted_reason, CancelReason.ESCAPE_DOUBLE_PRESS)
        self.assertTrue(gate.requires_grace_countdown(t[0] + 0.1))


class McpContractParityTests(unittest.TestCase):
    def test_contract_tools_and_safety_policy_match_runtime(self):
        if not CONTRACT_PATH.is_file():
            self.skipTest("core/mcp-spec/osmund-mcp-contract.json not present")
        spec = json.loads(CONTRACT_PATH.read_text(encoding="utf-8"))
        self.assertEqual(spec["safety_policy"]["takeover_grace_ms"], DEFAULT_TAKEOVER_GRACE_MS)

        mcp = importlib.machinery.SourceFileLoader("osmund_mcp_contract_check", str(MCP_BIN)).load_module()
        local_names = {t["name"] for t in mcp.READONLY_TOOLS}
        comp_names = {t["name"] for t in mcp.COMPUTER_TOOLS}

        expected_local = set(spec["servers"]["osmund-local"]["tools"])
        expected_comp = set(spec["servers"]["osmund-computer"]["tools"])

        self.assertTrue(
            expected_local <= (local_names | comp_names),
            f"Missing osmund-local tools in MCP server: {expected_local - (local_names | comp_names)}",
        )
        self.assertTrue(
            expected_comp <= comp_names,
            f"Missing osmund-computer tools in MCP server: {expected_comp - comp_names}",
        )

        # Zero-Vision Semantic UI (`servers.osmund-ui`, Core PR #58) contract parity
        self.assertTrue(spec["safety_policy"].get("zero_vision_semantic_ui"))
        from computer import semantic_mcp as SM
        expected_ui = list(spec["servers"]["osmund-ui"]["tools"])
        self.assertEqual(list(SM.CANONICAL_UI_TOOLS), expected_ui)
        self.assertEqual(SM.OSMUND_UI_SERVER, "osmund-ui")
        self.assertTrue(set(expected_ui) <= SM.SUPPORTED_TOOLS)

    def test_policy_toml_declares_takeover_grace_ms(self):
        import tomllib

        pol_path = HUB / "etc/osmund/ai-policy.toml"
        data = tomllib.loads(pol_path.read_text(encoding="utf-8"))
        self.assertEqual(data["computer"]["takeover_grace_ms"], DEFAULT_TAKEOVER_GRACE_MS)

    def test_mcp_cli_self_test_computer_passes(self):
        import subprocess
        r = subprocess.run(
            [_sys.executable, str(MCP_BIN), "--self-test", "--computer"],
            capture_output=True, text=True, timeout=15,
        )
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("self-test PASSED", r.stdout)


if __name__ == "__main__":
    unittest.main()

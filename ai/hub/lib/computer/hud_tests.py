#!/usr/bin/env python3
"""Approval card queue (computer/hud.py): two Pilot/MCP sessions asking at the same time.

No display, no Quickshell: files in a temp runtime dir; _quickshell_running is faked and a
thread plays the person answering the card that is on screen.

    cd overlay/usr/local/lib/obuntu && python3 -m unittest -q computer.hud_tests
"""
from __future__ import annotations
import pathlib as _pl  # noqa: E402  test sandbox first: temp HOME/XDG_*, never the live session
import sys as _sys  # noqa: E402
_sys.path.insert(0, str(next(p for p in _pl.Path(__file__).resolve().parents if (p / "obuntu_testenv.py").is_file())))
import obuntu_testenv  # noqa: E402,F401

import json
import os
import pathlib
import sys
import tempfile
import threading
import time
import unittest
from unittest import mock

_TMP = tempfile.mkdtemp(prefix="obuntu-hud-tests-")
os.environ["XDG_RUNTIME_DIR"] = _TMP
sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[1]))  # .../lib/obuntu

from computer import ABORT_FLAG_PATH, CONFIRM_REQ_PATH, CONFIRM_RESP_PATH, HUD_STATE_PATH, hud  # noqa: E402


class Person(threading.Thread):
    """Answers each card it sees on screen (hud.json 'confirm'), in order, with the next decision."""

    def __init__(self, decisions: list[str], hold_s: float = 0.25) -> None:
        super().__init__(daemon=True)
        self.decisions, self.hold_s = list(decisions), hold_s
        self.seen: list[dict] = []
        self.overlap = False
        self.stop = threading.Event()

    def run(self) -> None:
        while not self.stop.is_set() and self.decisions:
            try:
                card = json.loads(HUD_STATE_PATH.read_text()).get("confirm")
                req = json.loads(CONFIRM_REQ_PATH.read_text())
            except (OSError, ValueError):
                card = req = None
            if card and req and card.get("nonce") == req.get("nonce") \
                    and not any(c["nonce"] == card["nonce"] for c in self.seen):
                self.seen.append(card)
                time.sleep(self.hold_s)                 # reading the card...
                try:   # nobody may replace the card while it is up
                    self.overlap |= json.loads(CONFIRM_REQ_PATH.read_text()).get("nonce") != card["nonce"]
                except (OSError, ValueError):
                    self.overlap = True
                CONFIRM_RESP_PATH.write_text(json.dumps({"nonce": card["nonce"], "decision": self.decisions.pop(0)}))
            time.sleep(0.02)


class ConfirmQueueTests(unittest.TestCase):
    def setUp(self):
        for p in (ABORT_FLAG_PATH, CONFIRM_REQ_PATH, CONFIRM_RESP_PATH, HUD_STATE_PATH):
            p.unlink(missing_ok=True)
        self.qs = mock.patch.object(hud, "_quickshell_running", return_value=True)
        self.qs.start()

    def tearDown(self):
        self.qs.stop()
        ABORT_FLAG_PATH.unlink(missing_ok=True)

    def test_two_sessions_get_one_card_each_with_their_own_answer(self):
        person = Person(["approve", "deny"])
        person.start()
        a, b = hud.HudController("mcp-a"), hud.HudController("mcp-b")
        out: dict[str, str] = {}

        def ask(name, h, delay):
            time.sleep(delay)
            out[name] = h.request_confirmation(f"{name}: send the email", "sends a message", timeout_s=5)
        ta = threading.Thread(target=ask, args=("a", a, 0.0))
        tb = threading.Thread(target=ask, args=("b", b, 0.05))     # nearly the same moment
        ta.start(); tb.start(); ta.join(15); tb.join(15)
        person.stop.set()
        self.assertEqual(out, {"a": "approve", "b": "deny"})
        self.assertEqual([c["summary"][:1] for c in person.seen], ["a", "b"])   # one card at a time, in turn
        self.assertNotEqual(person.seen[0]["nonce"], person.seen[1]["nonce"])
        self.assertFalse(person.overlap)
        self.assertFalse(CONFIRM_REQ_PATH.exists())

    def test_other_session_updates_never_hide_the_card(self):
        person = Person(["approve"], hold_s=0.6)
        person.start()
        a, b = hud.HudController("pilot"), hud.HudController("mcp")
        res = {}
        t = threading.Thread(target=lambda: res.setdefault("a", a.request_confirmation("delete file", "deletes", timeout_s=5)))
        t.start()
        for _ in range(100):
            if CONFIRM_REQ_PATH.exists():
                break
            time.sleep(0.02)
        b.update(status="active", caption="Typing")        # the other session keeps working
        self.assertIsNotNone(json.loads(HUD_STATE_PATH.read_text()).get("confirm"))
        b.clear()                                            # ...or finishes: still not its card to remove
        self.assertTrue(CONFIRM_REQ_PATH.exists())
        t.join(10)
        person.stop.set()
        self.assertEqual(res["a"], "approve")

    def test_card_carries_requester_and_deadline(self):
        person = Person(["deny"])
        person.start()
        self.assertEqual(hud.HudController().request_confirmation("x", "y", timeout_s=5), "deny")
        person.stop.set()
        card = person.seen[0]
        self.assertEqual(card["pid"], os.getpid())
        self.assertGreater(card["deadline"], time.time())

    def test_stale_cards_are_dropped(self):
        import subprocess
        dead = subprocess.Popen([sys.executable, "-c", "pass"])
        dead.wait()
        now = time.time()
        live = {"nonce": "n1", "summary": "s", "pid": os.getpid(), "deadline": now + 30}
        self.assertTrue(hud.card_is_live(live))
        self.assertFalse(hud.card_is_live({**live, "pid": dead.pid}))         # the test/session is gone
        self.assertFalse(hud.card_is_live({**live, "deadline": now - 1}))     # time ran out
        self.assertFalse(hud.card_is_live({"nonce": "old", "summary": "s"}))  # older cards: no pid/deadline
        # a card left behind by a process that died: obuntu-computer removes it
        orphan = {**live, "pid": dead.pid}
        CONFIRM_REQ_PATH.write_text(json.dumps(orphan))
        HUD_STATE_PATH.write_text(json.dumps({"status": "confirm", "active": True, "confirm": orphan,
                                              "pid": dead.pid}))
        self.assertIsNone(hud._pending_confirm())
        self.assertTrue(hud.clear_stale_confirm())
        self.assertFalse(CONFIRM_REQ_PATH.exists())
        st = json.loads(HUD_STATE_PATH.read_text())
        self.assertEqual((st["confirm"], st["status"], st["active"]), (None, "idle", False))
        self.assertFalse(hud.clear_stale_confirm())                          # nothing left to do
        # a live card is never touched
        CONFIRM_REQ_PATH.write_text(json.dumps(live))
        self.assertFalse(hud.clear_stale_confirm())
        self.assertTrue(CONFIRM_REQ_PATH.exists())
        CONFIRM_REQ_PATH.unlink()

    def test_pill_names_its_owner_and_pid(self):
        h = hud.HudController("mcp-agent", owner="mcp", owner_label="An AI agent")
        h.update(status="active", caption="Test 10: close desktop menu")
        st = json.loads(HUD_STATE_PATH.read_text())
        self.assertEqual((st["owner"], st["owner_label"], st["pid"]), ("mcp", "An AI agent", os.getpid()))
        self.assertFalse(st["mouse_free"])
        self.assertEqual(hud.HudController().owner_label, "Pilot")
        h.clear()

    def test_hud_carries_mouse_free_and_external_pause_sync(self):
        h = hud.HudController("mcp-agent", owner="mcp", owner_label="Antigravity", mouse_free=True)
        h.update(status="active", caption='Clicking "Send" in Ladybird')
        st = json.loads(HUD_STATE_PATH.read_text())
        self.assertTrue(st["mouse_free"])
        self.assertEqual(st["status"], "active")
        self.assertTrue(hud.sync_external_pause(True, "user"))
        st = json.loads(HUD_STATE_PATH.read_text())
        self.assertEqual((st["status"], st["paused_reason"], st["control"]), ("paused", "user", "user"))
        self.assertTrue(st["mouse_free"])
        self.assertTrue(hud.sync_external_pause(False))
        st = json.loads(HUD_STATE_PATH.read_text())
        self.assertEqual((st["status"], st["paused_reason"], st["control"]), ("active", "", "mcp"))
        h.clear()
        st_idle = json.loads(HUD_STATE_PATH.read_text())
        self.assertFalse(st_idle["mouse_free"])

    def test_outside_agent_pill_goes_idle_after_its_last_action(self):
        idled = threading.Event()
        h = hud.HudController("mcp-agent", owner="mcp", idle_after_s=0.3, on_idle=idled.set)
        h.update(status="active", caption="click")
        time.sleep(0.2)
        h.update(status="active", caption="type")            # still working: timer restarts
        time.sleep(0.2)
        self.assertTrue(json.loads(HUD_STATE_PATH.read_text())["active"])
        self.assertTrue(idled.wait(2))
        st = json.loads(HUD_STATE_PATH.read_text())
        self.assertEqual((st["active"], st["status"]), (False, "idle"))

    def test_stale_pill_rules(self):
        import subprocess
        dead = subprocess.Popen([sys.executable, "-c", "pass"])
        dead.wait()
        now = time.time()
        live = {"active": True, "status": "active", "pid": os.getpid(), "ts": now, "owner": "mcp"}
        self.assertFalse(hud.hud_is_stale(live, now))
        self.assertTrue(hud.hud_is_stale({**live, "pid": None}, now))            # the bug: owner unknown
        self.assertTrue(hud.hud_is_stale({**live, "pid": dead.pid}, now))        # owner exited
        self.assertTrue(hud.hud_is_stale({**live, "ts": now - 61}, now))         # agent silent > 60 s
        self.assertFalse(hud.hud_is_stale({**live, "owner": "pilot", "ts": now - 600}, now))  # Pilot thinks long
        self.assertFalse(hud.hud_is_stale({**live, "active": False, "pid": None}, now))
        HUD_STATE_PATH.write_text(json.dumps({**live, "pid": None, "caption": "Test 10: close desktop menu"}))
        self.assertTrue(hud.clear_stale_hud())
        self.assertEqual(json.loads(HUD_STATE_PATH.read_text())["status"], "idle")
        self.assertFalse(hud.clear_stale_hud())

    def test_clear_never_blanks_another_live_session(self):
        import subprocess
        other = subprocess.Popen([sys.executable, "-c", "import time; time.sleep(30)"])
        try:
            HUD_STATE_PATH.write_text(json.dumps({"active": True, "status": "active", "pid": other.pid,
                                                  "ts": time.time(), "owner": "pilot", "caption": "Pilot step"}))
            hud.HudController().clear()
            self.assertTrue(json.loads(HUD_STATE_PATH.read_text())["active"])
            hud.HudController().clear(force=True)                     # obuntu-computer stop
            self.assertFalse(json.loads(HUD_STATE_PATH.read_text())["active"])
        finally:
            other.kill()
            other.wait()

    def test_pill_is_cleared_when_the_process_exits(self):
        import subprocess
        code = ("import sys; sys.path.insert(0, %r); from computer.hud import HudController as H;"
                "H('mcp-agent', owner='mcp').update(status='active', caption='working')" % str(pathlib.Path(hud.__file__).parents[1]))
        subprocess.run([sys.executable, "-c", code], check=True, timeout=30,
                       env={**{k: v for k, v in os.environ.items() if k != "WAYLAND_DISPLAY"},
                            "XDG_RUNTIME_DIR": str(HUD_STATE_PATH.parents[2])})
        st = json.loads(HUD_STATE_PATH.read_text())
        self.assertEqual((st["active"], st["status"]), (False, "idle"))

    def test_card_is_cleared_from_hud_json_when_confirmation_returns(self):
        person = Person(["approve"])
        person.start()
        self.assertEqual(hud.HudController().request_confirmation("x", "y", timeout_s=5), "approve")
        person.stop.set()
        st = json.loads(HUD_STATE_PATH.read_text())
        self.assertIsNone(st["confirm"])
        self.assertNotEqual(st["status"], "confirm")

    def test_stop_while_waiting_for_a_turn(self):
        holder = hud._ConfirmTurn(1.0)
        self.assertEqual(holder.acquire(), "ok")
        try:
            threading.Timer(0.15, lambda: ABORT_FLAG_PATH.write_text("{}")).start()
            self.assertEqual(hud.HudController().request_confirmation("x", "y", timeout_s=5), "abort")
        finally:
            holder.release()

    def test_confirmation_exposes_keyboard_shortcuts_mobile_channel_and_phone_first_wins(self):
        # Simulate mobile companion paired + responding first via confirm.resp.json
        def phone_answer():
            for _ in range(100):
                if CONFIRM_REQ_PATH.is_file():
                    req = json.loads(CONFIRM_REQ_PATH.read_text())
                    self.assertTrue(req["allow_keyboard_approve"])
                    self.assertEqual(req["shortcuts"]["approve"], "Alt+A")
                    self.assertTrue(req["mobile_sent"])
                    self.assertEqual(req["channels"], ["desktop", "mobile"])
                    CONFIRM_RESP_PATH.write_text(json.dumps({
                        "nonce": req["nonce"],
                        "decision": "approve",
                        "via": "phone",
                        "device": "Jordan Pixel",
                    }))
                    return
                time.sleep(0.02)

        detail: dict = {}
        t = threading.Thread(target=phone_answer, daemon=True)
        t.start()
        with mock.patch.object(hud, "mobile_companion_available", return_value=True):
            dec = hud.HudController("mcp").request_confirmation(
                "Click Publish", "Irreversible or sensitive button ('Publish')", timeout_s=5, detail_out=detail
            )
        t.join(5)
        self.assertEqual(dec, "approve")
        self.assertEqual(detail["via"], "phone")
        self.assertEqual(detail["device"], "Jordan Pixel")
        self.assertFalse(detail["timed_out"])

    def test_headless_mobile_companion_and_fuzzel_mobile_race_first_wins(self):
        # 1. Headless (no Quickshell, no fuzzel, no tty) WITH paired mobile companion -> phone approves!
        def phone_answer_once():
            for _ in range(100):
                if CONFIRM_REQ_PATH.is_file():
                    req = json.loads(CONFIRM_REQ_PATH.read_text())
                    CONFIRM_RESP_PATH.write_text(json.dumps({
                        "nonce": req["nonce"],
                        "decision": "approve",
                        "via": "phone",
                        "device": "Work Phone",
                    }))
                    return
                time.sleep(0.02)

        detail: dict = {}
        t = threading.Thread(target=phone_answer_once, daemon=True)
        t.start()
        with mock.patch.object(hud, "_quickshell_running", return_value=False), \
             mock.patch.object(hud, "mobile_companion_available", return_value=True), \
             mock.patch.object(hud.os, "isatty", return_value=False), \
             mock.patch.dict(os.environ, {"WAYLAND_DISPLAY": ""}, clear=False):
            dec = hud.HudController("mcp").request_confirmation("Publish post", "sensitive", timeout_s=5, detail_out=detail)
        t.join(5)
        self.assertEqual(dec, "approve")
        self.assertEqual(detail["via"], "phone")

        # 2. Timeout sets clear timed_out + via="timeout" metadata (never misreported as user deny)
        t_detail: dict = {}
        with mock.patch.object(hud, "mobile_companion_available", return_value=True):
            dec_to = hud.HudController("mcp").request_confirmation("Publish post", "sensitive", timeout_s=0.12, detail_out=t_detail)
        self.assertEqual(dec_to, "deny")
        self.assertTrue(t_detail["timed_out"])
        self.assertEqual(t_detail["via"], "timeout")

        # 3. Default timeout is generous (120s with mobile companion, 90s desktop-only)
        with mock.patch.object(hud, "mobile_companion_available", return_value=True):
            self.assertGreaterEqual(hud._resolve_confirm_timeout(None, mobile_avail=True), 120.0)
        self.assertGreaterEqual(hud._resolve_confirm_timeout(None, mobile_avail=False), 90.0)

    def test_hands_free_voice_confirmation_wake_prefix_secret_guard_and_race(self):
        # Background speech without explicit "osmund" wake prefix is ALWAYS ignored
        self.assertIsNone(hud.parse_voice_confirm("yes approve please"))
        self.assertIsNone(hud.parse_voice_confirm("ok allow"))
        self.assertEqual(hud.parse_voice_confirm("OSmund, approve!"), "approve")
        self.assertEqual(hud.parse_voice_confirm("osmund deny"), "deny")
        self.assertEqual(hud.parse_voice_confirm("OSmund stop."), "abort")

        # Voice approval answers live plain card with via="voice"
        def speak_approve():
            for _ in range(100):
                if CONFIRM_REQ_PATH.is_file():
                    ok, _ = hud.submit_voice_confirmation("OSmund, approve!")
                    self.assertTrue(ok)
                    return
                time.sleep(0.02)

        detail: dict = {}
        t = threading.Thread(target=speak_approve, daemon=True)
        t.start()
        dec = hud.HudController("mcp").request_confirmation("Publish article", "sensitive", timeout_s=5, detail_out=detail)
        t.join(5)
        self.assertEqual(dec, "approve")
        self.assertEqual(detail["via"], "voice")

        # Fail-closed: voice can NEVER approve a secret password card
        secret_req = {"nonce": "sec123", "summary": "pw", "reason": "r", "kind": "secret",
                      "pid": os.getpid(), "deadline": time.time() + 30}
        CONFIRM_REQ_PATH.write_text(json.dumps(secret_req))
        ok_sec, msg_sec = hud.submit_voice_confirmation("osmund approve")
        self.assertFalse(ok_sec)
        self.assertIn("password", msg_sec)
        CONFIRM_REQ_PATH.unlink(missing_ok=True)

    def test_confirmation_summary_and_reason_use_human_button_name_not_random_ids(self):
        from computer import Rect, UIElement
        from computer.safety import classify_action_safety, format_confirmation_summary

        btn = UIElement(id="b7k", role="push button", name="Publish story", rect=Rect(100, 200, 120, 36), source="cdp", clickable=True)
        win = {"class": "brave-browser", "title": "New story – Medium"}
        needs, reason = classify_action_safety("click", {"target": "b7k"}, active_window=win, target_element=btn)
        self.assertTrue(needs)
        self.assertIn("Publish story", reason)
        self.assertNotIn("b7k", reason)

        summary = format_confirmation_summary(
            "click", {"target": "b7k"}, active_window=win, target_element=btn, app_name="Brave"
        )
        self.assertIn("Publish story", summary)
        self.assertIn("Brave", summary)
        self.assertNotIn("b7k", summary)
        self.assertNotIn("MCP click:", summary)

        # Also verify numeric/short IDs like t23 or e4 never leak into summary/reason
        del_btn = UIElement(id="t23", role="button", name="Delete account", rect=Rect(10, 10, 90, 30), source="ocr", clickable=True)
        needs2, reason2 = classify_action_safety("click", {"target": "t23"}, active_window=win, target_element=del_btn)
        self.assertTrue(needs2)
        self.assertIn("Delete account", reason2)
        self.assertNotIn("t23", reason2)


if __name__ == "__main__":
    unittest.main()

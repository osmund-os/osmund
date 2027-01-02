#!/usr/bin/env python3
"""Offline tests for computer.verifier (cheap Pilot step checks + the learned-verifier label schema)."""
from __future__ import annotations
import pathlib as _pl  # noqa: E402  test sandbox first: temp HOME/XDG_*, never the live session
import sys as _sys  # noqa: E402
_sys.path.insert(0, str(next(p for p in _pl.Path(__file__).resolve().parents if (p / "obuntu_testenv.py").is_file())))
import obuntu_testenv  # noqa: E402,F401

import pathlib
import sys
import unittest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[1]))  # .../lib/obuntu

from computer import verifier as V  # noqa: E402


def v(cls="mail", title="Mail", wins=(("mail", "Mail"),), els=(("push button", "Send", ""), ("entry", "To", ""), ("label", "Inbox", "")),
      addr="0x1", url=""):
    return {"class": cls, "title": title, "address": addr, "url": url, "windows": sorted(wins), "elements": sorted(els)}


class VerdictTests(unittest.TestCase):
    def test_failed_action_is_an_error(self):
        r = V.verdict(v(), v(), {"type": "click"}, False)
        self.assertEqual(r["effect"], "error")
        self.assertFalse(r["ask_llm"])

    def test_screen_that_did_not_change_is_no_effect_and_worth_saying(self):
        r = V.verdict(v(), v(), {"type": "click"}, True)
        self.assertEqual((r["effect"], r["blocker"]), ("no_effect", "none"))
        self.assertIn("changed nothing", V.note_for(r, "click Send"))

    def test_nothing_readable_means_unsure_not_no_effect_note(self):
        thin = v(els=())
        r = V.verdict(thin, thin, {"type": "click"}, True)
        self.assertTrue(r["ask_llm"])
        self.assertEqual(V.note_for(r), "")

    def test_typed_text_visible_is_worked(self):
        after = v(els=(("entry", "To", "sam@example.org"), ("push button", "Send", ""), ("label", "Inbox", "")))
        r = V.verdict(v(), after, {"type": "type", "text": "sam@example.org"}, True)
        self.assertEqual(r["effect"], "worked")
        self.assertGreaterEqual(r["confidence"], 0.85)

    def test_new_dialog_and_error_and_sign_in_are_blockers(self):
        after = v(wins=(("mail", "Mail"), ("org.gnome.dialog", "Delete this?")))
        r = V.verdict(v(), after, {"type": "click"}, True)
        self.assertEqual(r["blocker"], "dialog")
        self.assertTrue(r["ask_llm"])
        self.assertIn("dialog", V.note_for(r))
        after = v(wins=(("mail", "Mail"), ("app", "Error: could not send")))
        self.assertEqual(V.verdict(v(), after, {"type": "click"}, True)["blocker"], "error_message")
        after = v(wins=(("mail", "Mail"), ("browser", "Sign in to continue")))
        r = V.verdict(v(), after, {"type": "click"}, True)
        self.assertEqual(r["blocker"], "sign_in")
        self.assertIn("never type credentials", V.note_for(r))

    def test_open_only_goal_is_done_when_the_app_is_in_front(self):
        before = v(cls="kitty", title="shell", wins=(("kitty", "shell"),), els=(("label", "x", ""),) * 1)
        after = v(cls="firefox", title="Mozilla Firefox", wins=(("kitty", "shell"), ("firefox", "Mozilla Firefox")), addr="0x2")
        r = V.verdict(before, after, {"type": "open_app", "target": "firefox"}, True, goal="open firefox")
        self.assertEqual(r["goal_done"], "yes")
        self.assertGreaterEqual(r["confidence"], 0.9)

    def test_longer_goals_are_never_declared_done(self):
        after = v(cls="firefox", title="Mozilla Firefox", wins=(("firefox", "Mozilla Firefox"),), addr="0x2")
        for goal in ("open firefox and search for cats", "open firefox, then log in", "find my invoice in firefox"):
            r = V.verdict(v(), after, {"type": "open_app", "target": "firefox"}, True, goal=goal)
            self.assertEqual(r["goal_done"], "unknown", goal)

    def test_goal_is_open_only(self):
        self.assertEqual(V.goal_is_open_only("Open the Firefox app please"), "firefox")
        self.assertEqual(V.goal_is_open_only("go to bbc.co.uk"), "bbc.co.uk")
        self.assertEqual(V.goal_is_open_only("open firefox and then x"), "")
        self.assertEqual(V.goal_is_open_only("message sam"), "")


class TrainingRowTests(unittest.TestCase):
    EP = {"id": "e1", "goal": "set dark mode", "status": "success", "split": "train", "steps": [
        {"n": 1, "obs": {"elements": [{"role": "button", "name": "Appearance"}], "active": {"class": "settings", "title": "Settings"}},
         "action": {"type": "click", "target": "Appearance"}, "result": {"ok": True}},
        {"n": 2, "obs": {"elements": [{"role": "button", "name": "Appearance"}, {"role": "switch", "name": "Dark"}],
                         "active": {"class": "settings", "title": "Settings"}},
         "action": {"type": "click", "target": "Dark"}, "result": {"ok": True}, "obs_after": {
            "elements": [{"role": "button", "name": "Appearance"}, {"role": "switch", "name": "Dark", "value": "on"}],
            "active": {"class": "settings", "title": "Settings"}}},
    ]}

    def test_rows_have_schema_signals_and_weak_labels(self):
        rows = V.rows_from_episode(self.EP)
        self.assertEqual(len(rows), 2)
        self.assertTrue(all(r["schema"] == V.SCHEMA and r["label_source"] == "weak:trajectory" for r in rows))
        self.assertEqual([r["label"]["goal_done"] for r in rows], ["no", "yes"])        # only the last step of a success
        self.assertEqual(rows[0]["label"]["effect"], "worked")
        for r in rows:
            self.assertIn(r["label"]["effect"], V.EFFECT)
            self.assertIn(r["label"]["blocker"], V.BLOCKER)
            self.assertIn(r["label"]["goal_done"], V.GOAL_DONE)

    def test_failed_episode_has_no_done_label_and_eval_episodes_are_refused(self):
        ep = dict(self.EP, status="fail")
        self.assertTrue(all(r["label"]["goal_done"] == "no" for r in V.rows_from_episode(ep)))
        self.assertEqual(V.rows_from_episode(dict(self.EP, split="eval")), [])
        self.assertEqual(V.rows_from_episode(dict(self.EP, eval_only=True)), [])

    def test_unreadable_steps_are_skipped(self):
        self.assertEqual(V.rows_from_episode({"status": "success", "steps": [{"n": 1, "obs": None, "action": {}}]}), [])


class LearnedLayerTests(unittest.TestCase):
    """The optional learned check (verifier_model.py): off without a model file, flags a step that moved nowhere near the goal."""

    def setUp(self):
        import json, tempfile
        from computer import verifier_model as M
        self.M = M
        self.tmp = tempfile.mkdtemp()
        head = {"features": ["s_changed", "s_cov_added"], "mean": [0, 0], "std": [1, 1], "platt": [1.0, 0.0], "threshold": 0.9,
                "layers": [{"w": [[0.0], [4.0]], "b": [-3.0]}]}      # p(worked) = sigmoid(4 * cov_added - 3)
        self.path = f"{self.tmp}/m.json"
        with open(self.path, "w") as fh:
            fh.write(json.dumps({"schema": M.MODEL_SCHEMA, "version": "t", "heads": {"step_worked": head}}))
        self._paths = M.MODEL_PATHS

    def tearDown(self):
        self.M.MODEL_PATHS = self._paths

    def test_missing_model_means_rules_only(self):
        self.M.MODEL_PATHS = (f"{self.tmp}/none.json",)
        self.assertIsNone(self.M.load())
        r = V.verdict(v(), v(els=(("entry", "Other", ""),) * 3 + (("label", "x", ""),)), {"type": "click"}, True, "send the mail", start=v())
        self.assertNotIn("not_progress", r)

    def test_unrelated_change_is_flagged_and_related_one_is_not(self):
        self.M.MODEL_PATHS = (self.path,)
        goal = "write a message to Sam"
        unrelated = v(els=(("push button", "Send", ""), ("entry", "To", ""), ("label", "Settings", ""), ("label", "Volume", "")))
        r = V.verdict(v(), unrelated, {"type": "click"}, True, goal, start=v())
        self.assertIn("not_progress", r)
        self.assertTrue(r["ask_llm"])
        self.assertIn("did not get closer", V.note_for(r, "click"))
        related = v(els=(("push button", "Send", ""), ("entry", "To", ""), ("label", "Message to Sam", ""), ("label", "Sam", "")))
        self.assertNotIn("not_progress", V.verdict(v(), related, {"type": "click"}, True, goal, start=v()))

    def test_never_without_start_view_or_when_asked_off_or_for_failed_and_observe_steps(self):
        self.M.MODEL_PATHS = (self.path,)
        unrelated = v(els=(("label", "Settings", ""),) * 3 + (("label", "Volume", ""),))
        self.assertNotIn("not_progress", V.verdict(v(), unrelated, {"type": "click"}, True, "write a message to Sam"))
        self.assertNotIn("not_progress", V.verdict(v(), unrelated, {"type": "click"}, True, "write a message to Sam", start=v(), learned=False))
        self.assertNotIn("not_progress", V.verdict(v(), unrelated, {"type": "click"}, False, "write a message to Sam", start=v()))
        self.assertNotIn("not_progress", V.verdict(v(), unrelated, {"type": "wait"}, True, "write a message to Sam", start=v()))

    def test_ticking_top_bar_readouts_are_not_a_change(self):
        class S:
            active_window, windows = {"class": "foot", "title": "t"}, []
            def __init__(self, cpu, step):
                self.elements = [
                    type("E", (), {"role": "button", "name": f"Performance, CPU {cpu} percent", "value": ""})(),
                    type("E", (), {"role": "button", "name": f"Processor {cpu}%, memory 22%", "value": ""})(),
                    type("E", (), {"role": "button", "name": f"Stop computer pilot, PILOT {step}/20", "value": ""})(),
                    type("E", (), {"role": "button", "name": f"{step} AI tasks running", "value": ""})(),
                    type("E", (), {"role": "button", "name": "Send", "value": ""})(),
                ]
        self.assertEqual(V.view(S(10, 1)), V.view(S(90, 2)))

    def test_features_are_cheap_and_pure(self):
        import time
        f = self.M.featurize("close the terminal", v(), v(), {"type": "click"}, v(cls="x", title="X", wins=()), True)
        t = time.perf_counter()
        for _ in range(100):
            self.M.featurize("close the terminal", v(), v(), {"type": "click"}, v(cls="x", title="X", wins=()), True)
        self.assertLess((time.perf_counter() - t) / 100, 0.01)
        self.assertEqual(f["s_n_removed_w"], 1.0)


class SemanticDeltaVerifierV3Tests(unittest.TestCase):
    def test_zero_vision_delta_confirms_worked_without_screenshots_or_llm(self):
        delta = {
            "mode": "delta",
            "added": [{"id": "btn-save-ok", "role": "label", "label": "Saved settings"}],
            "changed": [{"id": "toggle-dark", "role": "switch", "label": "Dark mode", "value": "on"}],
            "removed": [],
            "unchanged_count": 30,
            "vision_tokens": 0,
        }
        r = V.verdict_from_semantic_delta(delta, {"type": "ui_click", "target": "toggle-dark"}, True)
        self.assertEqual(r["effect"], "worked")
        self.assertEqual(r["blocker"], "none")
        self.assertGreaterEqual(r["confidence"], 0.9)
        self.assertFalse(r["ask_llm"])
        self.assertEqual(r["signals"]["semantic_vision_tokens"], 0)
        self.assertEqual(r["signals"]["semantic_compression_x"], 16.0)

    def test_zero_vision_delta_detects_no_effect_and_blockers(self):
        empty_delta = {"mode": "delta", "added": [], "changed": [], "removed": [], "unchanged_count": 20, "vision_tokens": 0}
        r_noop = V.verdict_from_semantic_delta(empty_delta, {"type": "ui_click"}, True)
        self.assertEqual(r_noop["effect"], "no_effect")
        self.assertGreaterEqual(r_noop["confidence"], 0.85)

        signin_delta = {
            "mode": "delta",
            "added": [{"id": "dlg-1", "role": "dialog", "label": "Sign in to continue"}],
            "changed": [],
            "removed": [],
            "vision_tokens": 0,
        }
        r_sign = V.verdict_from_semantic_delta(signin_delta, {"type": "ui_click"}, True)
        self.assertEqual(r_sign["blocker"], "sign_in")
        self.assertTrue(r_sign["ask_llm"])

        err_delta = {
            "mode": "delta",
            "added": [{"id": "toast-err", "role": "alert", "label": "Error: connection refused"}],
            "changed": [],
            "removed": [],
            "vision_tokens": 0,
        }
        r_err = V.verdict_from_semantic_delta(err_delta, {"type": "ui_click"}, True)
        self.assertEqual(r_err["blocker"], "error_message")
        self.assertTrue(r_err["ask_llm"])

    def test_zero_vision_delta_confirms_typed_text_and_sub_half_ms_latency(self):
        import time

        delta = {
            "mode": "delta",
            "added": [],
            "changed": [{"id": "inp-search", "role": "textbox", "label": "Search", "value": "osmund ai"}],
            "removed": [],
            "unchanged_count": 40,
            "vision_tokens": 0,
        }
        r = V.verdict_from_semantic_delta(delta, {"type": "ui_type", "text": "osmund ai"}, True)
        self.assertEqual(r["effect"], "worked")
        self.assertTrue(r["signals"]["typed_text_visible"])
        self.assertFalse(r["ask_llm"])

        t0 = time.perf_counter()
        for _ in range(500):
            V.verdict_from_semantic_delta(delta, {"type": "ui_type", "text": "osmund ai"}, True)
        avg_ms = (time.perf_counter() - t0) * 1000.0 / 500
        self.assertLess(avg_ms, 0.5)


if __name__ == "__main__":
    unittest.main()

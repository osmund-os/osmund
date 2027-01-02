#!/usr/bin/env python3
"""Offline tests for what a message carries: attachments, rules, effort, a front end's own id,
and the watch that picks up where it was. Same throwaway HOME and stub CLIs as tasks_tests.

Run:  python3 -m unittest ai.tasks.message_tests   (from hub/lib)
"""
from __future__ import annotations
import pathlib as _pl  # noqa: E402  test sandbox first: temp HOME/XDG_*, never the live session
import sys as _sys  # noqa: E402
_sys.path.insert(0, str(next(p for p in _pl.Path(__file__).resolve().parents if (p / "obuntu_testenv.py").is_file())))
import obuntu_testenv  # noqa: E402,F401

import contextlib
import io
import json
import os
import pathlib
import stat
import unittest

from ai.tasks import tasks_tests as tt
from ai.tasks import attach, cli as at, orchestra, rules, runner, store

PNG = b"\x89PNG\r\n\x1a\n" + b"\0" * 40


def cli(*args, stdin=""):
    out, old = io.StringIO(), _sys.stdin
    _sys.stdin = io.StringIO(stdin)
    try:
        with contextlib.redirect_stdout(out):
            code = at.main([str(a) for a in args])
    finally:
        _sys.stdin = old
    return code, [json.loads(ln) for ln in out.getvalue().splitlines() if ln.strip()]


class Base(tt.Base):
    def setUp(self):
        super().setUp()
        import shutil
        shutil.rmtree(rules._dir(), ignore_errors=True)
        self.png = self.wd / "a shot.png"
        self.png.write_bytes(PNG)
        self.txt = self.wd / "notes.md"
        self.txt.write_text("remember the milk\n")

    def files(self, *paths, text=None):
        return attach.read_all([str(p) for p in paths], [text] if text else [])


class Attachments(Base):
    def test_copied_privately_and_gone_with_the_thread(self):
        t = self.new(files=self.files(self.png, self.txt, text="let x = 1;"))
        self.png.unlink()
        a = attach.of(store.load(t["id"]))
        self.assertEqual([x["kind"] for x in a], ["picture", "file", "text"])
        self.assertEqual(a[2]["text"], "let x = 1;")
        p = attach.path_of(t["id"], a[0]["id"])
        self.assertEqual(p.read_bytes(), PNG)
        self.assertEqual(stat.S_IMODE(p.stat().st_mode), 0o600)
        self.assertEqual(stat.S_IMODE(p.parent.stat().st_mode), 0o700)
        self.assertNotIn(" ", str(p))
        at.delete(t["id"])
        self.assertFalse(p.exists())

    def test_names_are_made_safe(self):
        for bad, good in (("../../etc/passwd", "passwd"), ("a\x1b[2Jb\n.txt", "a[2Jb.txt"), ("..", "attachment"),
                          ("C:\\x\\y.png", "y.png"), ("gpj.\u202eexe.png", "gpj.exe.png"), ("-rf", "-rf"), ("", "attachment")):
            self.assertEqual(attach.clean_name(bad), good)
        self.assertLessEqual(len(attach.clean_name("x" * 999 + ".png")), 101)
        odd = self.wd / "--help $(id) ; `id`.png"
        odd.write_bytes(PNG)
        t = self.new(files=self.files(odd))
        self.assertRegex(attach.path_of(t["id"], attach.of(t)[0]["id"]).name, r"^a[0-9a-f]{12}-[A-Za-z0-9-]+\.png$")

    def test_refused(self):
        big = self.wd / "big.txt"
        with open(big, "wb") as f:
            f.truncate(attach.MAX_FILE + 1)
        (self.wd / "x.png").write_bytes(b"\x7fELF" + b"\0" * 20)
        (self.wd / "empty.txt").write_bytes(b"")
        os.mkfifo(self.wd / "pipe")
        for name, why in (("big.txt", "over 20 MB"), ("x.png", "only pictures"), ("empty.txt", "empty"), ("pipe", "isn't a file"),
                          ("none.txt", "can't open"), (".", "isn't a file|can't open")):
            with self.assertRaisesRegex(attach.Error, why):
                self.files(self.wd / name)
        with self.assertRaisesRegex(attach.Error, "at most"):
            self.files(*[self.txt] * 11)
        with self.assertRaisesRegex(attach.Error, "64 KB"):
            self.files(text="x" * 70000)
        before = len(store.all_tasks())
        code, out = cli("new", "--project", self.wd, "--prompt", "x", "--attach", self.wd / "x.png", "--json")
        self.assertEqual(code, 1)
        self.assertIn("error", out[0])
        self.assertEqual(len(store.all_tasks()), before, "a refused attachment starts nothing")

    def test_an_id_is_not_a_path(self):
        t = self.new(files=self.files(self.txt))
        for bad in ("../task.json", "", "a*", "a" + "0" * 12, "/etc/passwd"):
            self.assertIsNone(attach.path_of(t["id"], bad))

    def test_each_tool_gets_them_its_own_way(self):
        t = self.new(files=self.files(self.png, self.txt, text="picked words"))
        atts = attach.of(t)
        png = str(attach.path_of(t["id"], atts[0]["id"]))
        d = str(attach.folder(t["id"]))
        for pid, flags in (("codex-sub", ["--image", png]), ("gemini-sub", ["--include-directories", d]),
                           ("antigravity-sub", ["--add-dir", d]), ("grok-sub", ["--add-dir", d]), ("opencode-sub", ["--file", png])):
            text, argv, cant = attach.for_provider(t["id"], pid, False, atts)
            self.assertEqual(argv[:2], flags, pid)
            self.assertIn("picked words", text)
            self.assertEqual(cant, [])
            full = runner.build_cmd(pid, None, "edit", text, "/w", extra=argv)["argv"]
            self.assertTrue(full[full.index(argv[-1]) + 1].startswith("-"), f"{pid}: a list flag must not take the prompt")
        self.assertIn("@" + png, attach.for_provider(t["id"], "gemini-sub", False, atts)[0])
        text, argv, cant = attach.for_provider(t["id"], "ollama", False, atts)
        self.assertIn(png, text)
        self.assertIn("remember the milk", text)
        self.assertEqual((argv, cant), ([], []))

    def test_says_what_an_ai_did_not_get(self):
        pdf = self.wd / "a.pdf"
        pdf.write_bytes(b"%PDF-1.7\n\xff")
        t = self.new(files=self.files(pdf))
        self.assertIn("a.pdf", attach.for_provider(t["id"], "ollama", False, attach.of(t))[2][0])
        attach.path_of(t["id"], attach.of(t)[0]["id"]).unlink()
        t = self.run_fg(t)
        self.assertTrue([e for e in tt.kinds(t, "status") if "didn't get a.pdf" in e["text"]])

    def test_runs_with_them_and_a_follow_up_sends_only_new_ones(self):
        t = self.run_fg(self.new(provider="claude-sub", files=self.files(self.txt)))
        c = tt.calls("claude")[0]
        first = str(attach.path_of(t["id"], attach.of(t)[0]["id"]))
        self.assertIn(first, c["prompt"])
        self.assertEqual(c["argv"][c["argv"].index("--add-dir") + 1], str(attach.folder(t["id"])))
        at.send(t["id"], "and this", spawn=False, files=self.files(self.png))
        t = self.run_fg(t)
        c = tt.calls("claude")[1]
        self.assertIn("--resume", c["argv"])
        self.assertNotIn(first, c["prompt"])
        self.assertIn("a shot.png", c["prompt"])
        at.switch(t["id"], "codex-sub", spawn=False)        # another AI has seen none of them
        self.run_fg(t)
        c = tt.calls("codex")[0]
        self.assertIn(first, c["prompt"])
        self.assertIn("--image", c["argv"])

    def test_queued_ones_arrive_with_their_message(self):
        tt.set_mode("claude", "sleep")
        t = self.new(provider="claude-sub")
        th = tt.run_bg(t["id"])
        tt.wait_for(lambda: tt.calls("claude"))
        orchestra.queue(t["id"], "then look at this", files=self.files(self.png), client_id="q1")
        tt.wait_for(lambda: attach.of(store.load(t["id"])) or None)
        orchestra.queue(t["id"], "then look at this", files=self.files(self.png), client_id="q1")
        orchestra.rename(t["id"], "New name")
        tt.wait_for(lambda: store.load(t["id"])["title"] == "New name")
        at.stop(t["id"])
        th.join(15)
        t = store.load(t["id"])
        self.assertEqual([e["data"]["client_id"] for e in tt.kinds(t, "user")[1:]], ["q1"])
        self.assertEqual(len(attach.of(t)), 1)


class Rules(Base):
    def test_outermost_first_and_inherited(self):
        p = self.new(group="Release", provider="claude-sub")
        kid = orchestra.delegate(p["id"], "part one", spawn=False)
        rules.put("global", "", "Use plain English.")
        rules.put("group", "Release", "Never push.")
        rules.put("thread", p["id"], "Keep the old API.")
        rules.put("thread", kid["id"], "Only touch app.py.")
        got = rules.effective(store.load(kid["id"]))
        self.assertEqual([(r["scope"], r["target"]) for r in got],
                         [("global", ""), ("group", "Release"), ("thread", p["id"]), ("thread", kid["id"])])
        self.assertEqual(at.public(store.load(kid["id"]), full=True)["rules"], got)
        self.assertEqual(len(rules.effective(store.load(p["id"]))), 3)
        rules.put("group", "Release", "")
        self.assertEqual(rules.get("group", "Release"), [])
        at.delete(p["id"])
        self.assertEqual(rules.get("thread", p["id"]), [])

    def test_every_ai_gets_them_and_the_projects_file_is_left_alone(self):
        (self.wd / "CLAUDE.md").write_text("project rules\n")
        rules.put("global", "", "Say moo.")
        t = self.run_fg(self.new(provider="claude-sub"))
        c = tt.calls("claude")[0]
        given = pathlib.Path(c["argv"][c["argv"].index("--append-system-prompt-file") + 1])
        self.assertIn("Say moo.", given.read_text())
        self.assertNotIn("Say moo.", c["prompt"])
        rules.put("thread", t["id"], "Say baa.")            # counts from the next message, resumed session or not
        at.send(t["id"], "again", spawn=False)
        self.run_fg(t)
        self.assertIn("Say baa.", given.read_text())
        self.run_fg(self.new(provider="codex-sub"))
        self.assertTrue(tt.calls("codex")[0]["prompt"].startswith(rules.HEAD))
        self.assertEqual((self.wd / "CLAUDE.md").read_text(), "project rules\n")

    def test_the_command(self):
        t = self.new()
        self.assertEqual(cli("rules", "--global", "--set", "-", "--json", stdin="Be brief.\n")[1][0][0]["text"], "Be brief.")
        self.assertEqual(cli("rules", "--group", "../../x", "--set", "a", "--json")[0], 0)
        self.assertTrue(all(p.parent == rules._dir() / "groups" for p in rules._dir().rglob("*x*")))
        self.assertEqual([r["scope"] for r in cli("rules", t["id"], "--set", "Mine.", "--json")[1][0]], ["global", "thread"])
        self.assertEqual([r["scope"] for r in cli("rules", t["id"], "--clear", "--json")[1][0]], ["global"])
        self.assertEqual(cli("rules", "--json")[0], 1)
        self.assertEqual(cli("rules", "--global", "--set", "x" * 20000)[0], 1)


class OwnIdsEffortAndModels(Base):
    def test_the_same_id_again_does_nothing(self):
        os.environ["OBUNTU_AI_TASKS_NO_SPAWN"] = "1"
        self.addCleanup(os.environ.pop, "OBUNTU_AI_TASKS_NO_SPAWN")
        a = self.new(client_id="n-1")
        self.assertEqual(self.new("something else", client_id="n-1")["id"], a["id"])
        d = orchestra.delegate(a["id"], "sub", client_id="d-1")
        self.assertEqual(orchestra.delegate(a["id"], "sub", client_id="d-1")["id"], d["id"])
        self.assertEqual(len(store.all_tasks()), 2)
        t = self.run_fg(a)
        for _ in range(2):
            at.send(t["id"], "more", spawn=False, client_id="s-1")
        self.assertEqual(len(tt.kinds(store.load(t["id"]), "user")), 2)
        self.assertEqual(tt.kinds(store.load(t["id"]), "user")[1]["data"]["client_id"], "s-1")
        with self.assertRaises(ValueError):
            self.new(client_id="../x")

    def test_effort(self):
        t = self.run_fg(self.new(provider="claude-sub", model="opus", effort="high"))
        c = tt.calls("claude")[0]["argv"]
        self.assertEqual(c[c.index("--effort") + 1], "high")
        at.switch(t["id"], "gemini-sub", spawn=False, effort="high")     # has no such setting
        self.run_fg(t)
        self.assertNotIn("high", tt.calls("gemini")[0]["argv"])
        self.assertIn("model_reasoning_effort=low", runner.build_cmd("codex-sub", None, "edit", "p", "/w", effort="low")["argv"])

    def test_switching_the_model_of_a_running_thread_sticks(self):
        tt.set_mode("claude", "sleep")
        t = self.new(provider="claude-sub", model="sonnet")
        th = tt.run_bg(t["id"])
        tt.wait_for(lambda: tt.calls("claude"))
        tt.set_mode("claude", "ok")
        at.switch(t["id"], model="opus", effort="low")
        th.join(20)
        argv = tt.calls("claude")[-1]["argv"]
        self.assertEqual(argv[argv.index("--model") + 1], "opus")
        self.assertEqual(argv[argv.index("--effort") + 1], "low")

    def test_models(self):
        tt.set_state(providers=[tt.prov("ollama", kind="local", model="qwen3:8b"), tt.prov("claude-sub")])
        f = pathlib.Path(os.environ["OBUNTU_AI_TASKS_STATE"])
        st = json.loads(f.read_text())
        st["models"] = {"ollama": [{"id": "qwen3:8b"}], "claude-sub": [{"id": "opus", "label": "Opus"}, {"id": "auto"}]}
        f.write_text(json.dumps(st))
        m = cli("models", "--json")[1][0]
        self.assertEqual([(x["id"], x["local"], x["provider"]) for x in m],
                         [("qwen3:8b", True, "ollama"), ("opus", False, "claude-sub")])
        self.assertIn("max", m[1]["efforts"])


class Watch(Base):
    def lines(self, **kw):
        out = io.StringIO()
        at.watch(out, once=True, **kw)
        return [json.loads(x) for x in out.getvalue().splitlines()]

    def test_picks_up_where_it_was(self):
        a, b, gone = self.new(), self.new(), self.new()
        cur = self.lines(cursor=True)[0]["cursor"]
        self.assertEqual(cur[a["id"]], a["seq"])
        store.add_event(b, "assistant", "while you were away")
        store.save(b)
        at.delete(gone["id"])
        fresh = self.new("a new one")
        got = self.lines(cursor=True, after=cur)
        self.assertEqual(got[0]["cursor"][b["id"]], b["seq"])
        rest = [(x["thread_id"], x["event"]["text"]) for x in got[1:]]
        self.assertNotIn(a["id"], [x[0] for x in rest])
        self.assertIn((b["id"], "while you were away"), rest)
        self.assertIn((fresh["id"], "a new one"), rest)
        self.assertIn((gone["id"], "deleted"), rest)
        self.assertEqual({x["project"] for x in got[1:] if x["thread_id"] == b["id"]}, {str(self.wd)})
        self.assertEqual(self.lines(after=dict(got[0]["cursor"])), [])

    def test_show_after(self):
        t = self.run_fg(self.new())
        self.assertEqual([e["seq"] for e in cli("show", t["id"], "--after", t["seq"] - 1, "--json")[1][0]["events"]], [t["seq"]])


if __name__ == "__main__":
    unittest.main()

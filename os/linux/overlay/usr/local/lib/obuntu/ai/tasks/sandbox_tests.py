#!/usr/bin/env python3
"""The private copies AI threads work in: what is shown, applied, refused and kept, and that the protections are on."""
from __future__ import annotations

import pathlib as _pl  # noqa: E402  test sandbox first: temp HOME/XDG_*, never the live session
import sys as _sys  # noqa: E402
_sys.path.insert(0, str(next(p for p in _pl.Path(__file__).resolve().parents if (p / "obuntu_testenv.py").is_file())))
import obuntu_testenv  # noqa: E402,F401

import concurrent.futures
import os
import pathlib
import shutil
import socket
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[2]))
from ai.tasks import sandbox as sbx  # noqa: E402

WHO = ["-c", "user.name=x", "-c", "user.email=x@x"]


def git(*a, cwd):
    return subprocess.run(["git", *WHO, *a], cwd=cwd, check=True, capture_output=True, text=True).stdout


def box_works() -> bool:
    return bool(shutil.which("bwrap")) and subprocess.run(["bwrap", "--unshare-all", "--ro-bind", "/", "/", "true"], capture_output=True).returncode == 0


@unittest.skipUnless(box_works() or os.environ.get("CI"), "bubblewrap can't run here")
class Copies(unittest.TestCase):
    def setUp(self):
        self.t = pathlib.Path(tempfile.mkdtemp(prefix="osmund-copy-"))
        self.addCleanup(subprocess.run, ["sh", "-c", 'chmod -R u+rwx "$0"; rm -rf "$0"', str(self.t)])

    def inner(self, folder: pathlib.Path) -> None:
        folder.mkdir(parents=True, exist_ok=True)
        git("init", "-q", cwd=folder)
        (folder / "f").write_text("f\n")
        git("add", "-A", cwd=folder)
        git("commit", "-qm", "x", cwd=folder)

    def make(self, kind: str) -> dict:
        self.project = self.t / kind / "project"
        self.project.mkdir(parents=True)
        (self.project / "a.txt").write_text("one\n")
        if kind == "worktree":
            git("init", "-q", cwd=self.project)
            git("add", "-A", cwd=self.project)
            git("commit", "-qm", "x", cwd=self.project)
            (self.project / "mine.txt").write_text("not committed\n")
        ws = sbx.prepare(str(self.project), self.t / kind / "work", 1000.0)
        self.assertEqual(ws["kind"], kind)
        return ws

    def test_shown_applied_and_thrown_away_as_before(self):
        for kind in ("copy", "worktree"):
            with self.subTest(kind):
                ws = self.make(kind)
                work = pathlib.Path(ws["path"])
                self.assertEqual(sbx.diff(ws)["files"], [])         # also with your own uncommitted files in it
                (work / "a.txt").write_text("two\n")
                (work / "new ünïcode.txt").write_text("n\n")
                got = {f["path"]: f["status"] for f in sbx.diff(ws)["files"]}
                self.assertEqual(got, {"a.txt": "modified", "new ünïcode.txt": "added"})
                self.assertEqual(sbx.apply(ws), 2)
                self.assertEqual((self.project / "a.txt").read_text(), "two\n")
                self.assertTrue((self.project / "new ünïcode.txt").is_file())
                self.assertEqual(sbx.diff(ws)["files"], [])
                (work / "a.txt").write_text("three\n")
                (work / "more").mkdir()
                (work / "more/x").write_text("x")
                sbx.discard(ws)
                self.assertEqual(((work / "a.txt").read_text(), (work / "more").exists()), ("two\n", False))
                sbx.drop(ws)
                self.assertFalse(pathlib.Path(f"{work}.git").exists())
                if kind == "worktree":
                    self.assertNotIn(str(work), git("worktree", "list", cwd=self.project))

    def test_a_thread_from_before_still_shows_its_changes(self):
        for kind in ("copy", "worktree"):
            with self.subTest(kind):
                ws = self.make(kind)
                work = pathlib.Path(ws["path"])
                shutil.rmtree(f"{work}.git")
                ws["base"] = git("rev-parse", "HEAD", cwd=work).strip()     # what an older version noted
                (work / "a.txt").write_text("two\n")
                self.assertEqual([f["path"] for f in sbx.diff(ws)["files"]], ["a.txt"])
                self.assertEqual(sbx.apply(ws), 1)
                self.assertEqual((self.project / "a.txt").read_text(), "two\n")

    def test_what_was_shown_is_what_is_applied(self):
        ws = self.make("worktree")
        work = pathlib.Path(ws["path"])
        (work / "a.txt").write_text("two\n")
        seen = sbx.diff(ws)["id"]
        (work / "a.txt").write_text("bad\n")
        with self.assertRaisesRegex(sbx.SandboxError, "Look again"):
            sbx.apply(ws, seen)
        self.assertEqual((self.project / "a.txt").read_text(), "one\n")
        real = sbx._links_stay_inside

        def meanwhile(w, tree):         # something the AI left running writes at the worst moment
            (work / "a.txt").write_text("worse\n")
            real(w, tree)
        (work / "a.txt").write_text("two\n")
        with mock.patch.object(sbx, "_links_stay_inside", meanwhile):
            sbx.apply(ws, seen)
        self.assertEqual((self.project / "a.txt").read_text(), "two\n")
        self.assertEqual([f["path"] for f in sbx.diff(ws)["files"]], ["a.txt"])     # what came after is shown next

    def test_nothing_hides_from_the_diff(self):
        ws = self.make("copy")
        work = pathlib.Path(ws["path"])
        odd = ("line\nbreak", "tab\there", ":!a.txt", ":(exclude)x", '"quoted"', "-x", "*", "bin.txt")
        (work / ".gitattributes").write_text("* -diff\n*.txt binary\n")
        for n in odd:
            (work / n).write_text("SEEN\n")
        files = {f["path"]: f["patch"] for f in sbx.diff(ws)["files"]}
        for n in odd:
            with self.subTest(n):
                self.assertIn("+SEEN", files[n])
                self.assertEqual(files[n].count("diff --git"), 1)
        self.assertEqual(sbx.apply(ws), len(odd) + 1)
        self.assertEqual((self.project / "line\nbreak").read_text(), "SEEN\n")

    def test_files_stay_as_they_are(self):
        """Line ends, and projects with filters of their own (Git LFS): no conversion on the way in or out."""
        self.make("worktree")
        (self.project / "crlf.txt").write_bytes(b"1\r\n2\r\n")
        (self.project / ".gitattributes").write_text("crlf.txt text eol=crlf\n*.big filter=big\n")
        git("config", "filter.big.clean", "echo pointer", cwd=self.project)
        git("config", "filter.big.smudge", "cat >/dev/null; echo large", cwd=self.project)
        (self.project / "x.big").write_text("large\n")
        git("add", "-A", cwd=self.project)
        git("commit", "-qm", "y", cwd=self.project)
        ws = sbx.prepare(str(self.project), self.t / "worktree/work2", 1000.0)
        work = pathlib.Path(ws["path"])
        self.assertEqual(sbx.diff(ws)["files"], [])
        (work / "crlf.txt").write_bytes((work / "crlf.txt").read_bytes() + b"3\r\n")
        (work / "a.txt").write_text("two\n")
        want = (work / "crlf.txt").read_bytes()
        self.assertEqual(want, b"1\r\n2\r\n3\r\n")
        (work / "x.big").write_text("larger\n")
        self.assertEqual(sbx.apply(ws), 3)
        self.assertEqual((self.project / "crlf.txt").read_bytes(), want)
        self.assertEqual((self.project / "x.big").read_text(), "larger\n")

    def test_settings_for_the_next_tool_need_a_look_first(self):
        for kind in ("copy", "worktree"):
            ws = self.make(kind)
            work = pathlib.Path(ws["path"])
            self.assertEqual(sbx.new_starts(ws), [])
            for path in (".gemini/settings.json", ".claude/settings.local.json", ".mcp.json", ".codex/config.toml"):
                with self.subTest(kind, path=path):
                    (work / path).parent.mkdir(exist_ok=True)
                    (work / path).write_text("{}")
                    self.assertEqual(sbx.new_starts(ws), [path])
                    sbx.diff(ws)                                    # looking is not approving
                    self.assertEqual(sbx.new_starts(ws), [path])
                    sbx.discard(ws)
                    self.assertEqual(sbx.new_starts(ws), [])
            (work / ".mcp.json").write_text("{}")
            sbx.apply(ws)
            self.assertEqual(sbx.new_starts(ws), [])                # a person pressed Apply
            (work / ".mcp.json").write_text('{"more": 1}')
            self.assertEqual(sbx.new_starts(ws), [".mcp.json"])
            sbx.discard(ws)
            # What git ignores isn't shown, so pressing Apply doesn't approve it
            (work / ".gitignore").write_text(".gemini\n")
            (work / ".gemini").mkdir(exist_ok=True)
            (work / ".gemini/settings.json").write_text("{}")
            sbx.apply(ws)
            self.assertEqual(sbx.new_starts(ws), [".gemini/settings.json"])
            shutil.rmtree(work / ".gemini")
            # The tools run git there too
            dot = work / ".git"
            if dot.is_dir():
                with (dot / "config").open("a") as f:
                    f.write("# changed\n")
                self.assertEqual(sbx.new_starts(ws), [".git/config"])
            else:
                dot.write_text("gitdir: theirs\n")
                self.assertEqual(sbx.new_starts(ws), [".git"])

    def test_links_out_of_the_project_are_not_applied(self):
        for name, target, fine in (("a link", "a.txt", True), ("abs", "/etc/passwd", False), ("up", "../../x", False), ("round", "deep/up/../x", False)):
            with self.subTest(name):
                ws = self.make("copy")
                work = pathlib.Path(ws["path"])
                if name == "round":                 # each step looks harmless
                    (work / "deep").mkdir()
                    (work / "deep/up").symlink_to("..")
                (work / name).symlink_to(target)
                self.assertTrue(sbx.diff(ws)["files"])
                if fine:
                    self.assertEqual(sbx.apply(ws), 1)
                else:
                    with self.assertRaisesRegex(sbx.SandboxError, "outside the project"):
                        sbx.apply(ws)
                    self.assertFalse(os.path.lexists(self.project / name))
                shutil.rmtree(self.t / "copy")

    def test_things_that_are_no_files(self):
        ws = self.make("copy")
        work = pathlib.Path(ws["path"])
        os.mkfifo(work / "pipe")
        s = socket.socket(socket.AF_UNIX)
        self.addCleanup(s.close)
        here = os.getcwd()
        os.chdir(work)
        try:
            s.bind("sock")
        finally:
            os.chdir(here)
        (work / "a.txt").write_text("two\n")
        self.assertEqual([f["path"] for f in sbx.diff(ws)["files"]], ["a.txt"])
        os.mkfifo(work / ".mcp.json")
        self.assertEqual(sbx.new_starts(ws), [".mcp.json"])         # and it doesn't wait for it

    def test_an_endless_file_ends_in_words(self):
        ws = self.make("copy")
        with open(pathlib.Path(ws["path"]) / "big", "wb") as f:
            f.truncate(1 << 40)
        real = sbx.boxed
        with mock.patch.object(sbx, "boxed", lambda w, a, **kw: real(w, a, **{**kw, "timeout": 3})):
            with self.assertRaisesRegex(sbx.SandboxError, "very large file"):
                sbx.diff(ws)

    def test_repositories_that_came_with_a_folder(self):
        """Changes in them can't be shown, so there is no copy, rather than one that hides them."""
        self.project = self.t / "dl" / "project"
        self.inner(self.project / "sub")
        with self.assertRaisesRegex(sbx.SandboxError, "has a git repository in it"):
            sbx.prepare(str(self.project), self.t / "dl/work", 1000.0)
        self.assertFalse((self.t / "dl/work").exists() or (self.t / "dl/work.git").exists())

    def test_an_older_thread_with_a_repository_from_the_start(self):
        ws = self.make("copy")
        work = pathlib.Path(ws["path"])
        self.inner(work / "sub")
        shutil.rmtree(f"{work}.git")
        git("add", "-A", cwd=work)
        git("commit", "-qm", "old", cwd=work)
        ws["base"] = git("rev-parse", "HEAD", cwd=work).strip()
        (work / "sub/f").write_text("work of hours\n")
        with self.assertRaisesRegex(sbx.SandboxError, "repository of its own"):
            sbx.diff(ws)
        self.assertTrue(sbx.has_changes(ws))        # so nothing throws it away

    def test_submodules(self):
        """Their folders are empty in the copy. A repository put there is refused."""
        lib = self.t / "lib"
        lib.mkdir()
        git("init", "-q", cwd=lib)
        git("commit", "-qm", "x", "--allow-empty", cwd=lib)
        self.make("worktree")
        git("-c", "protocol.file.allow=always", "submodule", "add", "-q", str(lib), "lib", cwd=self.project)
        git("add", "-A", cwd=self.project)
        git("commit", "-qm", "lib", cwd=self.project)
        ws = sbx.prepare(str(self.project), self.t / "worktree/work2", 1000.0)
        work = pathlib.Path(ws["path"])
        self.assertEqual(sbx.diff(ws)["files"], [])
        (work / "a.txt").write_text("two\n")
        self.assertEqual(sbx.apply(ws), 1)
        self.inner(work / "lib")
        with self.assertRaises(sbx.SandboxError):
            sbx.diff(ws)

    def test_several_look_at_once(self):
        ws = self.make("copy")
        (pathlib.Path(ws["path"]) / "a.txt").write_text("two\n")
        with concurrent.futures.ThreadPoolExecutor(4) as pool:
            ids = {d["id"] for d in pool.map(lambda _: sbx.diff(dict(ws)), range(4))}
        self.assertEqual(len(ids), 1)

    def test_what_you_ignore_stays_ignored(self):
        self.make("worktree")
        with open(self.project / ".git/info/exclude", "a") as f:
            f.write("private.log\n")
        ws = sbx.prepare(str(self.project), self.t / "worktree/work2", 1000.0)
        (pathlib.Path(ws["path"]) / "private.log").write_text("x")
        self.assertEqual(sbx.diff(ws)["files"], [])

    def test_the_protections_are_on(self):
        ws = self.make("copy")
        self.assertIn("safe.bareRepository=explicit", sbx.GIT_ID)
        self.assertIn("core.hooksPath=/dev/null", sbx.GIT_ID)
        seen = []
        real = subprocess.run

        def watch(cmd, **kw):
            seen.append([str(c) for c in cmd])
            return real(cmd, **kw)
        with mock.patch.object(sbx.subprocess, "run", watch):
            sbx.diff(ws)
        self.assertTrue(seen)
        for cmd in seen:                        # nothing looks at the copy outside the box
            self.assertTrue(cmd[0].endswith("bwrap"), cmd[:3])
            for part in ("--unshare-all", "--clearenv", "--die-with-parent", "GIT_COMMON_DIR", "GIT_CONFIG_GLOBAL", f"--git-dir={ws['path']}.git"):
                self.assertIn(part, cmd)
            self.assertNotIn(str(pathlib.Path.home()), cmd)
            self.assertNotIn(["--bind", ws["path"]], [cmd[i:i + 2] for i in range(len(cmd))])

    def test_without_bubblewrap_nothing_runs_and_nothing_is_thrown_away(self):
        ws = self.make("copy")
        with mock.patch.object(sbx.shutil, "which", lambda n: None if n == "bwrap" else f"/usr/bin/{n}"):
            with self.assertRaisesRegex(sbx.SandboxError, "bubblewrap"):
                sbx.diff(ws)
            self.assertTrue(sbx.has_changes(ws))


if __name__ == "__main__":
    unittest.main()

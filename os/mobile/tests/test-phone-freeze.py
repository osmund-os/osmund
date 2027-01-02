#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""Apps are frozen and thawed for real: real processes, in a control group of this test's own.

It starts itself again in a scope that systemd gives to this user, so nothing else on the computer is in reach. The
compositor is a stand-in. Without a user's systemd (a build machine) it says so and stops."""
import contextlib
import importlib.machinery
import importlib.util
import io
import json
import os
import pathlib
import signal
import socket
import subprocess
import sys
import tempfile
import time

PROGRAM = pathlib.Path(__file__).resolve().parents[1] / "rootfs-overlay/usr/lib/osmund/phone-apps"
BUSY = "while :; do :; done"


def load(runtime):
    os.environ["XDG_RUNTIME_DIR"] = str(runtime)
    loader = importlib.machinery.SourceFileLoader("phone_apps", str(PROGRAM))
    mod = importlib.util.module_from_spec(importlib.util.spec_from_loader(loader.name, loader))
    loader.exec_module(mod)
    mod.CHOICES = runtime / "app-battery.json"
    mod.GRACE, mod.DARK_GRACE, mod.ALWAYS_GRACE, mod.RECHECK, mod.DARK_RECHECK = 0.3, 0.6, 0.1, 0.5, 0.5
    return mod


class Screen:
    """What phone-apps asks of the compositor."""

    def __init__(self):
        self.open, self.place = {}, "home"

    def ask(self, kind, text=""):
        if kind == 1:
            return [{"name": self.place, "focused": True}]
        return {"nodes": [{"type": "workspace", "name": f"app-{pid}", "nodes": [{"type": "con", "pid": pid, "id": pid, "app_id": app, "name": app}]} for pid, app in self.open.items()]}

    def do(self, command):
        if command.startswith("workspace "):
            self.place = command.split('"')[1]


class Phone:
    def __init__(self, mod):
        self.mod, self.screen, self.up = mod, Screen(), []
        mod.Sway = lambda: self.screen
        self.apps = mod.Apps()

    def start(self, app, script, **kw):
        p = subprocess.Popen(["sh", "-c", script], start_new_session=True, **kw)
        self.up.append(p)
        self.screen.open[p.pid] = app
        time.sleep(0.2)
        self.apps.look()
        return p.pid

    def type(self, pid):
        """Return, in its terminal: by now it has its own group, as when a person starts something."""
        next(p for p in self.up if p.pid == pid).stdin.write(b"\n")
        next(p for p in self.up if p.pid == pid).stdin.flush()
        time.sleep(0.2)

    def go(self, where):
        self.screen.place = where
        self.apps.enter(where)

    def wait(self, seconds):
        end = time.time() + seconds
        while time.time() < end:
            self.apps.rest()
            time.sleep(0.05)

    def frozen(self, pid):
        """What the kernel says, not what the program thinks."""
        return "frozen 1" in (self.apps.freezer.base / f"app-{pid}" / "cgroup.events").read_text()

    def works(self, pid):
        before = self.apps.freezer.used(pid)
        time.sleep(0.3)
        return self.apps.freezer.used(pid) - before > 20000

    def close(self, pid):
        self.apps.freezer.set(pid, False)
        os.killpg(pid, signal.SIGKILL)
        next(p for p in self.up if p.pid == pid).wait()
        del self.screen.open[pid]

    def end(self):
        for p in self.up:
            if p.poll() is None:
                self.apps.freezer.set(p.pid, False)
                with contextlib.suppress(ProcessLookupError):
                    os.killpg(p.pid, signal.SIGKILL)
                p.wait()
        # What left its parent is still in its group
        for group in self.apps.freezer.base.glob("app-*"):
            for p in self.apps.freezer.inside(int(group.name[4:])):
                os.kill(p, signal.SIGKILL)
        time.sleep(0.1)
        self.apps.freezer.tidy(set())


def test_out_of_sight_and_back(t):
    pid = t.start("game", BUSY)
    t.wait(0.6)
    assert not t.frozen(pid) and t.works(pid), "the one in front runs"
    t.go("home")
    t.wait(0.15)
    assert not t.frozen(pid), "it gets a moment to finish up"
    t.wait(0.5)
    assert t.frozen(pid) and not t.works(pid), "then it takes no processor time at all"
    t.go(f"app-{pid}")
    assert not t.frozen(pid) and t.works(pid), "and goes on at once when it is opened"


def test_dark_screen(t):
    pid = t.start("game", BUSY)
    t.apps.hear("dark")
    t.wait(0.35)
    assert not t.frozen(pid), "a screen that is lit again at once stops nothing"
    t.wait(0.6)
    assert t.frozen(pid), "the app in front rests in the dark"
    t.apps.hear("light")
    assert not t.frozen(pid) and t.works(pid), "the screen is on with it in front"
    t.go("home")
    t.wait(0.6)
    t.apps.hear("dark")
    t.apps.hear("light")
    assert t.frozen(pid), "one that is not in front stays frozen when the screen goes on"


def test_work_goes_on(t):
    job = t.start("foot", "sh -c 'sleep 60; true' & wait")
    idle = t.start("foot", "read x", stdin=subprocess.PIPE)
    left = t.start("foot", "read go; (setsid -f sleep 61); read x", stdin=subprocess.PIPE)
    t.type(left)
    part = t.start("firefox", f"exec 5>{t.dir}/film.mkv.part; sleep 60")
    t.go("home")
    t.apps.hear("dark")
    t.wait(0.8)
    assert not t.frozen(job), "a program in a terminal"
    assert t.frozen(idle), "a terminal that only waits for its owner"
    assert not t.frozen(left), "one that left its terminal, as tmux does"
    assert not t.frozen(part), "a download"
    why = {a["id"]: a["busy"] for a in json.loads((t.dir / "apps.json").read_text())["apps"]}
    assert (why[job], why[left], why[part]) == ("sleep", "sleep", "download"), why


def test_t3_code_at_work(t):
    busy, quiet = t.start("t3-code", BUSY), t.start("t3-code", "sleep 60")
    t.go("home")
    t.wait(1.2)
    assert not t.frozen(busy) and t.frozen(quiet)


def test_choices(t):
    (t.dir / "app-battery.json").write_text('{"radio": "on", "foot": "frozen", "odd": 7}')
    radio, term, odd = t.start("radio", BUSY), t.start("foot", "sleep 60 & wait"), t.start("odd", BUSY)
    t.go("home")
    t.wait(0.7)
    assert not t.frozen(radio), "always on"
    assert t.frozen(term), "always frozen, busy or not"
    assert t.frozen(odd), "nonsense is no choice"
    (t.dir / "app-battery.json").write_text('{"foot": "on"}')
    t.apps.hear("choices")
    assert not t.frozen(term), "a new choice counts at once"
    t.wait(0.7)
    assert not t.frozen(term) and t.frozen(radio)
    t.apps.hear("wake radio")
    assert not t.frozen(radio), "something needs it"
    t.wait(0.7)
    assert t.frozen(radio), "and rests again after"


def test_what_closed_apps_used(t):
    pid = t.start("org.game.Chess", BUSY)
    time.sleep(0.3)
    t.close(pid)
    t.apps.look()
    t.wait(0.2)
    gone = json.loads((t.dir / "apps-gone.json").read_text())[str(pid)]
    assert gone["app"] == "org.game.Chess" and gone["usec"] > 200000, gone
    assert not (t.apps.freezer.base / f"app-{pid}").exists()


def test_a_job_that_outlives_its_window_is_not_left_frozen(t):
    pid = t.start("foot", "read go; (setsid -f sleep 62); sleep 60", stdin=subprocess.PIPE)
    t.type(pid)
    t.apps.freezer.set(pid, True)
    group = t.apps.freezer.base / f"app-{pid}"
    try:
        os.killpg(pid, signal.SIGKILL)
        del t.screen.open[pid]
        t.apps.look()
        assert group.exists() and not t.frozen(pid)
    finally:
        for p in t.apps.freezer.inside(pid):
            os.kill(p, signal.SIGKILL)


def test_the_line(t):
    """Words from the shell reach the one that runs, and it ends with everything thawed."""
    env = {**os.environ, "SWAYSOCK": str(t.dir / "none")}
    with socket.socket(socket.AF_UNIX, socket.SOCK_DGRAM) as s:
        s.bind(str(t.dir / "phone-apps.sock"))
        s.settimeout(5)
        subprocess.run([sys.executable, str(PROGRAM), "dark"], env=env, check=True)
        assert s.recv(200) == b"dark"
        subprocess.run([sys.executable, str(PROGRAM), "wake", "firefox"], env=env, check=True)
        assert s.recv(200) == b"wake firefox"
    (t.dir / "phone-apps.sock").unlink()
    subprocess.run([sys.executable, str(PROGRAM), "light"], env=env, check=True)


def main():
    for name, fn in list(globals().items()):
        if name.startswith("test_"):
            with tempfile.TemporaryDirectory() as tmp, contextlib.redirect_stdout(io.StringIO()):
                t = Phone(load(pathlib.Path(tmp)))
                t.dir = pathlib.Path(tmp)
                try:
                    fn(t)
                finally:
                    t.end()
            print("ok", name[5:].replace("_", " "))
    print("OK: freezing")


if __name__ == "__main__":
    if sys.argv[1:] == ["--inside"]:
        main()
    elif subprocess.run(["systemctl", "--user", "show", "--property=Version"], capture_output=True).returncode:
        print("skipped: no systemd for this user")
    else:
        sys.exit(subprocess.run(["systemd-run", "--user", "--scope", "--quiet", "--collect", "--property=Delegate=yes", sys.executable, __file__, "--inside"]).returncode)

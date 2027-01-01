#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""Types into real programs on a compositor nobody sees: no letter is lost or doubled at 12 keys a second,
passwords are left alone, and a correction can be taken back.

Needs sway, foot and zenity; skips without them, unless OSMUND_REQUIRE_KEYBOARD is set. OSMUND_KEYS_BIN names
the program to test. OSMUND_FIREFOX adds a web page in that Firefox. Nothing here touches the running desktop:
everything has its own runtime folder, home and session bus."""
import concurrent.futures
import contextlib
import http.server
import importlib.util
import json
import os
import pathlib
import random
import shutil
import signal
import subprocess
import sys
import tempfile
import threading
import time

ROOT = pathlib.Path(__file__).resolve().parents[1]
BIN = os.environ.get("OSMUND_KEYS_BIN") or str(ROOT / "target/release/osmund-keys")
PACE = 1 / 12


class Keys:
    """osmund-keys, and the shell's side of it."""

    def __init__(self, env):
        self.queue = pathlib.Path(env["XDG_RUNTIME_DIR"]) / "keyboard-queue.json"
        self.page = {}
        self.state, self.clips, self.local, self.n, self.waiting = {}, {}, [], 0, []
        self.news = threading.Condition()
        self.proc = subprocess.Popen([BIN], env=env, stdout=subprocess.PIPE, text=True)
        threading.Thread(target=self.listen, daemon=True).start()
        self.until(lambda s: "on" in s)

    def listen(self):
        for line in self.proc.stdout:
            said = json.loads(line)
            with self.news:
                if "on" in said:
                    self.state = said
                    self.waiting = [w for w in self.waiting if w["n"] > said["done"]]
                elif "found" in said or "emoji" in said:
                    self.page.update(said)
                elif "clips" in said:
                    self.clips = said
                else:
                    self.local.append(said)
                self.news.notify_all()

    def until(self, what, within=8):
        with self.news:
            assert self.news.wait_for(lambda: what(self.state), within), f"never came: {self.state}"
        return self.state

    def send(self, op, **more):
        self.n += 1
        with self.news:
            self.waiting.append({"n": self.n, "op": op, **more})
            self.queue.write_text(json.dumps({"ops": self.waiting}))

    def done(self):
        return self.until(lambda s: s["done"] >= self.n)

    def types(self, text, pace=PACE):
        for c in text:
            self.press("enter") if c == "\n" else self.press("erase") if c == "\b" else self.send("text", text=c)
            time.sleep(pace)
        self.done()

    def press(self, key, **more):
        self.send("press", key=key, **more)

    def close(self):
        self.proc.stdout.close() if self.proc.poll() is not None else self.proc.terminate()
        self.proc.wait(5)


@contextlib.contextmanager
def session():
    """A compositor of our own, the size of the phone."""
    with tempfile.TemporaryDirectory(prefix="okb", dir="/tmp") as tmp:
        os.chmod(tmp, 0o700)
        gone = ("WAYLAND_DISPLAY", "DISPLAY", "DBUS_SESSION_BUS_ADDRESS", "HYPRLAND_INSTANCE_SIGNATURE", "SWAYSOCK")
        env = {k: v for k, v in os.environ.items() if k not in gone and not k.startswith("XDG_")}
        (pathlib.Path(tmp) / "home").mkdir()
        env.update(XDG_RUNTIME_DIR=tmp, HOME=tmp + "/home", OSMUND_HELPERS=tmp + "/helpers", WLR_BACKENDS="headless", WLR_LIBINPUT_NO_DEVICES="1", LANG="C.UTF-8",
                   WLR_RENDERER="pixman", LIBGL_ALWAYS_SOFTWARE="1", GSK_RENDERER="cairo", GTK_A11Y="none", GDK_BACKEND="wayland",
                   DBUS_SESSION_BUS_ADDRESS="unix:path=/nonexistent", GSETTINGS_BACKEND="memory", MOZ_ENABLE_WAYLAND="1")
        conf = pathlib.Path(tmp) / "conf"
        conf.write_text("output * resolution 1440x3120 scale 3\ndefault_border none\nxwayland disable\n")
        sway = subprocess.Popen(["sway", "-c", str(conf)], env=env, stdout=subprocess.DEVNULL, stderr=(pathlib.Path(tmp) / "log").open("w"))
        try:
            for _ in range(100):
                socks = [p.name for p in pathlib.Path(tmp).glob("wayland-*") if not p.name.endswith(".lock")]
                if socks:
                    break
                time.sleep(0.05)
            env["WAYLAND_DISPLAY"] = socks[0]
            env["SWAYSOCK"] = str(next(pathlib.Path(tmp).glob("sway-ipc*")))
            yield env
        finally:
            sway.terminate()
            sway.wait(10)


def zenity(env, *args):
    return subprocess.Popen(["zenity", *args], env=env, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True)


def said_by(program):
    return program.communicate(timeout=10)[0].rstrip("\n")


def test_no_letter_is_lost(env, keys):
    text = "".join(random.Random(4).choice("abcdefghijklmnopqrstuvwxyz0123456789@#&-+/") for _ in range(120)) + "\u00a3\u20ac\u00e9\U0001f600"
    box = zenity(env, "--entry", "--text", "type")
    keys.until(lambda s: s["on"] and s["kind"] == "text")
    keys.types(text)
    keys.press("enter")
    assert said_by(box) == text


def test_sentences(env, keys):
    box = zenity(env, "--entry", "--text", "type")
    keys.until(lambda s: s["on"] and s["caps"])
    keys.types("I dont know teh answer  Its")
    time.sleep(0.5)
    assert keys.state["typed"] == "Its", keys.state
    keys.types(" see teh \b")                    # the correction, taken back
    keys.types("\b\b\b\btomor")
    assert "tomorrow" in keys.state["words"], keys.state
    keys.send("pick", text="tomorrow")
    keys.types(".")
    keys.press("enter")
    assert said_by(box) == "I don't know the answer. Its see tomorrow."


def test_passwords(env, keys):
    home = pathlib.Path(env["HOME"])
    box = zenity(env, "--password")
    s = keys.until(lambda s: s["on"] and s["private"])
    assert s["kind"] == "password" and not s["caps"]
    for c in "teh Hunter2 dont ":
        keys.types(c)
        assert not keys.state["words"] and not keys.state["typed"], keys.state
    keys.press("enter")
    assert said_by(box) == "teh Hunter2 dont "
    keys.until(lambda s: not s["on"])
    keys.close()
    kept = home / ".local/share/osmund/keyboard/learned.json"
    assert not kept.exists() or "unter" not in kept.read_text()
    assert "unter" not in keys.queue.read_text() or keys.waiting == []


def test_terminal(env, keys):
    out = pathlib.Path(env["XDG_RUNTIME_DIR"]) / "typed"
    foot = subprocess.Popen(["foot", "sh", "-c", f"cat > {out}; sleep 0.2; exec cat > {out}2"], env=env, stderr=subprocess.DEVNULL)
    s = keys.until(lambda s: s["on"])
    assert s["kind"] == "terminal" and not s["words"], s
    text = "echo dont teh | grep -v \"$HOME\" && ls ~/x_y; {a} \u00e9\u00a3\u20ac\U0001f600\n"
    keys.types(text)
    keys.press("d", ctrl=True)
    time.sleep(0.6)
    assert out.read_text() == text, out.read_text()
    keys.types("ab\bc\n")
    keys.press("tab")
    keys.types("x\n", pace=0)
    keys.press("d", ctrl=True)
    foot.wait(5)
    got = pathlib.Path(f"{out}2").read_text()
    assert got == "ac\n\tx\n", repr(got)


def test_goes_and_returns(env, keys):
    one = zenity(env, "--entry", "--text", "one")
    first = keys.until(lambda s: s["on"])["asked"]
    one.terminate()
    keys.until(lambda s: not s["on"])
    two = zenity(env, "--entry", "--text", "two")
    assert keys.until(lambda s: s["on"])["asked"] > first
    two.terminate()
    keys.until(lambda s: not s["on"])


def test_a_tap_moves_the_cursor(env, keys):
    """After a tap in the program nothing at the old place may be offered or changed."""
    spec = importlib.util.spec_from_file_location("styles", ROOT / "tests/test-phone-styles.py")
    styles = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(styles)
    finger = styles.Finger(str(pathlib.Path(env["XDG_RUNTIME_DIR"]) / env["WAYLAND_DISPLAY"]))
    firefox = os.environ.get("OSMUND_FIREFOX")
    if not firefox:
        return print("SKIP: Firefox (OSMUND_FIREFOX is not set)")
    got = [""]

    class Web(http.server.BaseHTTPRequestHandler):
        def do_GET(self):
            self.send_response(200)
            self.send_header("Content-Type", "text/html")
            self.end_headers()
            self.wfile.write(b"""<body style="margin:0"><input id=a autofocus style="position:absolute;left:0;top:0;width:470px;height:60px;font:30px monospace">
<script>a.oninput = () => fetch("/", { method: "POST", body: a.value })</script>""")

        def do_POST(self):
            got[0] = self.rfile.read(int(self.headers["Content-Length"])).decode()
            self.send_response(204)
            self.end_headers()

        def log_message(self, *a):
            pass

    web = http.server.HTTPServer(("127.0.0.1", 0), Web)
    threading.Thread(target=web.serve_forever, daemon=True).start()
    fox = open_firefox(env, firefox, f"http://127.0.0.1:{web.server_port}/", "--kiosk")
    try:
        keys.until(lambda s: s["on"], within=40)
        time.sleep(1.5)
        keys.types("Well one two teh")
        time.sleep(0.5)
        finger.tap(2, 30)                   # in front of all of it
        keys.send("moved")                  # the shell's word may be there before Firefox has noticed
        keys.done()
        assert not keys.state["words"] and not keys.state["fixing"], keys.state
        time.sleep(1)
        keys.types("so teh ")
        time.sleep(1)
        assert got[0].endswith("Well one two teh") and got[0].startswith("so t"), got
    finally:
        fox.terminate()
        fox.wait(20)


def test_the_shells_own_boxes(env, keys):
    keys.send("local", field={"kind": "text", "lines": True}, before="", after="")
    keys.until(lambda s: s["local"] and s["caps"])
    text = ""
    keys.local.clear()
    keys.types("I dont ")
    for said in keys.local:
        text = text[:len(text) - said["edit"]["erase"]] + said["edit"]["text"]
    assert text == "I don't ", keys.local
    keys.send("here", before="how are ", after="")
    keys.done()
    keys.until(lambda s: s["words"] and s["words"][0] == "you")
    keys.send("away")
    keys.until(lambda s: not s["local"] and s["private"])


def test_voice_typing(env, keys):
    helpers = pathlib.Path(env["OSMUND_HELPERS"]) / "speech"
    helpers.mkdir(parents=True, exist_ok=True)
    asked = helpers / "asked"
    engine = helpers / "ours"
    config = pathlib.Path(env["HOME"]) / ".config/osmund"
    config.mkdir(parents=True, exist_ok=True)

    def says(then):
        # It waits for a file before it says more, so that the test decides when
        engine.write_text(f"""#!/bin/sh
echo "$*" > {asked}
echo '{{"level":0.05}}'; echo '{{"so_far":"see"}}'
{then}""")
        engine.chmod(0o755)

    go = helpers / "go"
    wait = f"while [ ! -e {go} ]; do sleep 0.05; done; rm {go}\n"
    put = """echo '{"put":"See you at six."}'\n"""
    says(wait + put + wait + put.replace("See", " And") + "read -r w; echo '{\"put\":\" Bye.\"}'; echo '{\"over\":true}'")

    def box(program="text", **field):
        keys.send("away")
        keys.send("local", field={"kind": program, **field}, before="Hello.", after="")
        keys.done()
        return keys.until(lambda s: s["kind"] == program)

    def typed():
        return "".join(x["edit"]["text"] for x in keys.local if "edit" in x)

    # No engine chosen, or one that can't: no key for it, and asking does nothing
    assert not box()["talks"]
    (config / "assistant.json").write_text('{"speech": "ours"}')
    assert not box()["talks"]
    keys.send("talk")
    keys.done()
    assert keys.state["talk"] is None and not asked.exists()
    (helpers / "ours.live").write_text("")
    # Into a box: what is heard is shown, what is said is typed, with a space after the word before
    keys.local.clear()
    assert box(lines=True)["talks"]
    keys.send("talk")
    keys.until(lambda s: s["talk"] and s["talk"]["so_far"] == "see" and s["talk"]["level"] == 30)
    assert asked.read_text() == "type lines\n" and typed() == ""
    go.touch()
    keys.until(lambda s: s["talk"] and s["talk"]["so_far"] == "")
    assert typed() == " See you at six."
    go.touch()
    deadline = time.time() + 5
    while "And" not in typed() and time.time() < deadline:
        time.sleep(0.05)
    keys.send("talk", on=False)
    keys.until(lambda s: s["talk"] is None)
    assert typed() == " See you at six. And you at six. Bye." and keys.state["trouble"] == ""

    def running():
        return subprocess.run(["pgrep", "-f", str(engine)], capture_output=True, text=True).stdout.split()

    # It ends at once, program and all, with its box, when asked to, and nothing it says later is typed
    for end in [lambda: keys.send("hush"), lambda: keys.send("away"), lambda: box("password"), lambda: box("search")]:
        box()
        keys.local.clear()
        keys.send("talk")
        keys.until(lambda s: s["talk"] and s["talk"]["so_far"] == "see")
        end()
        keys.until(lambda s: s["talk"] is None)
        go.touch()
        time.sleep(0.3)
        assert typed() == "" and not running(), (typed(), running())
        go.unlink()
    # Never in these, whatever is asked
    for kind in ["password", "pin", "number", "email", "terminal"]:
        asked.unlink(missing_ok=True)
        assert not box(kind)["talks"], kind
        keys.send("talk")
        keys.done()
        assert keys.state["talk"] is None and not asked.exists(), kind
    # It says why it ended
    says("echo '{\"problem\":\"The microphone is switched off in quick settings\"}'")
    box()
    keys.send("talk")
    keys.until(lambda s: "switched off" in s["trouble"])
    keys.send("away")


def test_voice_typing_in_programs(env, keys):
    """The password box of another program, and a program that goes away while someone speaks."""
    helpers = pathlib.Path(env["OSMUND_HELPERS"]) / "speech"
    helpers.mkdir(parents=True)
    config = pathlib.Path(env["HOME"]) / ".config/osmund"
    config.mkdir(parents=True, exist_ok=True)
    (config / "assistant.json").write_text('{"speech": "ours"}')
    (helpers / "ours.live").write_text("")
    (helpers / "ours").touch(0o755)
    (helpers / "ours").write_text("""#!/bin/sh
echo '{"so_far":"see"}'; sleep 1; echo '{"put":"See you at six."}'; exec sleep 30""")
    secret = zenity(env, "--password")
    keys.until(lambda s: s["on"] and s["private"])
    assert not keys.state["talks"]
    keys.send("talk")
    keys.done()
    assert keys.state["talk"] is None
    keys.press("esc")
    secret.wait(10)
    keys.until(lambda s: not s["on"])
    # One that hides its text and doesn't say so: a single letter shows it, and is taken back
    hides = zenity(env, "--entry", "--hide-text", "--text", "x")
    keys.until(lambda s: s["on"])
    keys.send("talk")
    keys.until(lambda s: "hides" in s["trouble"])
    assert keys.state["talk"] is None
    keys.press("enter")
    assert said_by(hides) == ""
    keys.until(lambda s: not s["on"])
    plain = zenity(env, "--entry", "--text", "x")
    keys.until(lambda s: s["on"] and s["talks"])
    keys.send("talk")
    keys.until(lambda s: s["talk"] and s["talk"]["so_far"] == "see")
    time.sleep(1.5)
    keys.press("enter")
    assert said_by(plain) == "See you at six."
    keys.until(lambda s: not s["on"] and s["talk"] is None)
    assert not subprocess.run(["pgrep", "-f", str(helpers / "ours")], capture_output=True).stdout


def test_emoji(env, keys):
    box = zenity(env, "--entry", "--text", "x")
    keys.until(lambda s: s["on"])
    keys.send("find", text="pizza")
    keys.until(lambda s: keys.page.get("asked") == "pizza")
    assert keys.page["found"][0] == "\U0001f355"
    # A flag, a skin tone and a joined one each arrive whole, and Backspace takes a whole one away
    typed = ["\U0001f355", "\U0001f1ec\U0001f1e7", "\U0001f44d\U0001f3fd", "\U0001f469\u200d\U0001f4bb"]
    for e in typed:
        keys.send("emoji", text=e)
        time.sleep(PACE)
    keys.send("emoji", text="not one")
    keys.done()
    time.sleep(0.4)
    keys.send("emojis")
    keys.until(lambda s: "recent" in keys.page)
    assert keys.page["recent"] == typed[::-1] and len(keys.page["emoji"]) > 1800
    keys.press("enter")
    assert said_by(box) == "".join(typed)
    # In a password box they are typed, and forgotten
    box = zenity(env, "--password")
    keys.until(lambda s: s["on"] and s["private"])
    keys.send("emoji", text="\U0001f511")
    keys.page.pop("recent")
    keys.send("emojis")
    keys.until(lambda s: "recent" in keys.page)
    assert "\U0001f511" not in keys.page["recent"]
    box.terminate()


def test_swipe(env, keys):
    config = pathlib.Path(env["HOME"]) / ".config/osmund/keyboard.json"
    config.write_text('{"swipe": true}')
    where = [(c, 24 + shift + 48 * i, y) for row, shift, y in (("qwertyuiop", 0, 0), ("asdfghjkl", 24, 56), ("zxcvbnm", 72, 112)) for i, c in enumerate(row)]
    at = {c: (x, y) for c, x, y in where}
    box = zenity(env, "--entry", "--text", "x")
    keys.until(lambda s: s["on"])
    for n, word in enumerate("good morning everyone".split()):
        keys.send("text", text=word[0].upper() if n == 0 else word[0])
        way = [at[c] for c in word]
        keys.send("swipe", wide=48, keys=where, points=[(a[0] + (b[0] - a[0]) * i / 6, a[1] + (b[1] - a[1]) * i / 6) for a, b in zip(way, way[1:]) for i in range(7)])
        time.sleep(0.2)
    keys.done()
    keys.press("enter")
    assert said_by(box) == "Good morning everyone"


def test_clipboard(env, keys):
    def paste():
        return subprocess.run(["wl-paste", "-n"], env=env, capture_output=True, text=True, timeout=5).stdout

    def copy(text, *more):
        subprocess.run(["wl-copy", *more], env=env, input=text, text=True, timeout=5, check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    copy("first \u00a3")
    keys.until(lambda s: keys.clips.get("clip") == "first \u00a3")
    keys.send("copy", text="ours\nline two")
    keys.until(lambda s: keys.clips["clips"][0] == "ours\nline two")
    assert paste() == "ours\nline two"
    copy("theirs again")
    keys.until(lambda s: keys.clips["clips"] == ["theirs again", "ours\nline two", "first \u00a3"])
    keys.send("copy", text="hush", secret=True)
    keys.until(lambda s: keys.clips["clip"] == "hush")
    assert paste() == "hush" and "hush" not in keys.clips["clips"]
    box = zenity(env, "--password")
    keys.until(lambda s: s["on"] and s["private"])
    copy("from a manager")
    keys.until(lambda s: keys.clips["clip"] == "from a manager")
    assert "from a manager" not in keys.clips["clips"]
    box.terminate()
    keys.until(lambda s: not s["on"])
    box = zenity(env, "--entry", "--text", "x")
    keys.until(lambda s: s["on"])
    time.sleep(0.3)
    keys.send("paste", text="pasted \u00a35")
    time.sleep(0.4)
    keys.press("enter")
    assert said_by(box) == "pasted \u00a35"
    keys.send("unclip")
    keys.until(lambda s: keys.clips["clips"] == [])
    keys.send("covers", points=320)
    keys.done()
    time.sleep(0.1)
    assert json.loads((pathlib.Path(env["XDG_RUNTIME_DIR"]) / "keys.json").read_text()) == {"wanted": False, "covers": 320}


PAGE = """<!doctype html><title>keys</title><form onsubmit="return false">""" + "".join(
    f'<input id={k} type={k} {"autofocus" if k == "text" else ""}><br>' for k in ("text", "email", "url", "tel", "number", "password", "search")) + """
<textarea id=area></textarea></form><script>
addEventListener("input", e => fetch("/" + e.target.id, { method: "POST", body: e.target.value }));</script>"""


def open_firefox(env, firefox, page, *more):
    profile = pathlib.Path(env["HOME"]) / "profile"
    profile.mkdir()
    (profile / "user.js").write_text("".join(f"user_pref({json.dumps(k)}, {json.dumps(v)});\n" for k, v in {
        "browser.shell.checkDefaultBrowser": False, "datareporting.policy.dataSubmissionEnabled": False, "app.update.enabled": False,
        "browser.aboutwelcome.enabled": False, "network.captive-portal-service.enabled": False, "signon.rememberSignons": False,
        "toolkit.telemetry.enabled": False, "termsofuse.bypassNotification": True, "browser.preonboarding.enabled": False,
        "datareporting.policy.dataSubmissionPolicyBypassNotification": True, "services.settings.server": "http://127.0.0.1:1", "browser.startup.page": 0}.items()))
    env = {k: v for k, v in env.items() if k not in ("LD_LIBRARY_PATH", "GSETTINGS_BACKEND")}
    return subprocess.Popen([firefox, "--no-remote", "--profile", str(profile), *more, page],
                           env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)


def test_firefox(env, keys):
    firefox = os.environ.get("OSMUND_FIREFOX")
    if not firefox:
        return print("SKIP: Firefox (OSMUND_FIREFOX is not set)")
    got, order = {}, []

    class Web(http.server.BaseHTTPRequestHandler):
        def do_GET(self):
            self.send_response(200)
            self.send_header("Content-Type", "text/html")
            self.end_headers()
            self.wfile.write(PAGE.encode())

        def do_POST(self):
            order.append(self.path)
            got[self.path[1:]] = self.rfile.read(int(self.headers["Content-Length"])).decode()
            self.send_response(204)
            self.end_headers()

        def log_message(self, *a):
            pass

    web = http.server.HTTPServer(("127.0.0.1", 0), Web)
    threading.Thread(target=web.serve_forever, daemon=True).start()
    fox = open_firefox(env, firefox, f"http://127.0.0.1:{web.server_port}/", "--kiosk")
    try:
        time.sleep(1)
        keys.until(lambda s: s["on"] and s["kind"] == "text", within=40)
        time.sleep(1)
        keys.types("Well, ")                      # a box is only trusted once it has shown what is typed
        time.sleep(0.6)
        keys.types("i dont know teh answer ")
        text = "abcdefghijklmnopqrstuvwxyz0123456789\u00e9\u00a3\u20ac\U0001f600"
        # A phone's browser is busy now and then: what is typed meanwhile must all arrive
        stop = threading.Event()

        def stall():
            while not stop.is_set():
                fox.send_signal(signal.SIGSTOP)
                time.sleep(0.3)
                fox.send_signal(signal.SIGCONT)
                time.sleep(0.15)
        busy = threading.Thread(target=stall)
        busy.start()
        keys.types(text)
        stop.set()
        busy.join()
        # On a busy machine it takes its time; what counts is that all of it comes, and in order
        for _ in range(100):
            if got.get("text", "").endswith(text[-1]):
                break
            time.sleep(0.2)
        assert got["text"] == "Well, I don't know the answer " + text, got
        kinds = {}
        for name in ("email", "url", "tel", "number", "password", "search", "area"):
            asked = keys.state["asked"]
            keys.press("tab")
            s = keys.until(lambda s: s["on"] and s["asked"] > asked)
            time.sleep(0.3)
            kinds[name] = (keys.state["kind"], keys.state["private"], keys.state["lines"])
            keys.types("12" if name == "number" else "teh ab ")
        time.sleep(1)
        print("Firefox says:", kinds)
        assert got["password"] == "teh ab " and got["number"] == "12" and got["tel"] == "teh ab ", got
        assert kinds["password"][:2] == ("password", True), kinds
        assert [kinds[k][0] for k in ("email", "url", "tel", "number")] == ["email", "url", "phone", "number"], kinds
    finally:
        fox.terminate()
        fox.wait(20)


def test_firefox_opens_on_a_password(env, keys):
    """Firefox says that a password box it opens on is plain text. Only the dots in it say otherwise."""
    firefox = os.environ.get("OSMUND_FIREFOX")
    if not firefox:
        return print("SKIP: Firefox (OSMUND_FIREFOX is not set)")

    class Web(http.server.BaseHTTPRequestHandler):
        def do_GET(self):
            self.send_response(200)
            self.send_header("Content-Type", "text/html")
            self.end_headers()
            self.wfile.write(b"<input type=password autofocus>")

        def log_message(self, *a):
            pass

    web = http.server.HTTPServer(("127.0.0.1", 0), Web)
    threading.Thread(target=web.serve_forever, daemon=True).start()
    fox = open_firefox(env, firefox, f"http://127.0.0.1:{web.server_port}/")
    try:
        keys.until(lambda s: s["on"], within=40)
        time.sleep(1.5)
        for c in "zorblax quuxly zorblax ":
            keys.send("text", text=c)
            keys.done()
            assert not keys.state["typed"] and not any(w.lower().startswith(("z", "q")) for w in keys.state["words"]), keys.state
            time.sleep(0.1)
        keys.until(lambda s: s["private"])
        keys.press("enter")
        time.sleep(0.5)
    finally:
        fox.terminate()
        fox.wait(20)
    keys.send("local", field={"kind": "text"}, before="", after="")
    keys.types("zorb")
    assert "zorblax" not in keys.state["words"], "it was learned"


def main():
    missing = [t for t in ("sway", "foot", "zenity", "wl-copy", BIN) if not shutil.which(t)]
    if missing:
        assert not os.environ.get("OSMUND_REQUIRE_KEYBOARD"), f"needs {missing}"
        print("SKIP: the keyboard test needs", ", ".join(missing))
        return
    wanted = sys.argv[1:]

    def one(name):
        with session() as env:
            keys = Keys(env)
            globals()[name](env, keys)
            keys.close()
        print("ok:", name[5:].replace("_", " "), flush=True)

    # Each has a session of its own, so they needn't wait for each other
    with concurrent.futures.ThreadPoolExecutor(3) as pool:
        list(pool.map(one, wanted or [n for n in globals() if n.startswith("test_")]))
    print("OK: keyboard")


if __name__ == "__main__":
    main()

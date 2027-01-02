#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""Android windows under a real Sway and the real phone-apps, with a stand-in for Android.

  test-android-windows.py BRIDGE STAND_IN TAP

Needs sway, grim and a control group it may write to. It starts its own Sway with no screen, so
the desktop it runs on is not touched.
"""
import json
import os
import pathlib
import re
import signal
import subprocess
import sys
import tempfile
import time

ROOT = pathlib.Path(__file__).resolve().parents[1]
PHONE_APPS = ROOT / "rootfs-overlay/usr/lib/osmund/phone-apps"
CONF = ROOT / "rootfs-overlay/etc/osmund/mobile/compositor.conf"
BRIDGE, STAND_IN, TAP = (str(pathlib.Path(p).resolve()) for p in sys.argv[1:4])
RED, GREEN, BLUE, START = (0xE0, 0x20, 0x10), (0x10, 0xC0, 0x40), (0x20, 0x60, 0xFF), (0x04, 0x0B, 0x1C)

failed = 0
procs = []


def check(what, got, want=True):
    global failed
    ok = got == want
    failed += not ok
    print(f"{'PASS' if ok else 'FAIL'} {what}{'' if ok else f': {got!r}, wanted {want!r}'}", flush=True)


def until(what, seconds=10):
    end = time.time() + seconds
    while time.time() < end:
        if what():
            return True
        time.sleep(0.05)
    return False


with tempfile.TemporaryDirectory() as tmp:
    run = pathlib.Path(tmp)
    env = dict(os.environ, XDG_RUNTIME_DIR=tmp, WLR_BACKENDS="headless", WLR_RENDERER="pixman",
               WLR_LIBINPUT_NO_DEVICES="1", SWAYSOCK=f"{tmp}/sway")
    env.pop("WAYLAND_DISPLAY", None)
    # The phone's own settings, without the programs it starts
    conf = "".join(l for l in CONF.read_text().splitlines(True) if not l.startswith("exec"))
    (run / "conf").write_text(conf + "output HEADLESS-1 resolution 480x1040\n")

    def start(*args, **kw):
        p = subprocess.Popen([str(a) for a in args], env=env, **kw)
        procs.append(p)
        return p

    def app(name, colour, mode=""):
        args = [run / "windows", f"com.example.{name.lower()}", name, "%02x%02x%02x" % colour, run / name]
        return start(STAND_IN, *args, *([mode] if mode else []), stderr=subprocess.DEVNULL)

    def sway(*cmd):
        return subprocess.run(["swaymsg", *cmd], env=env, capture_output=True, text=True).stdout

    def phone(*cmd):
        subprocess.run([sys.executable, PHONE_APPS, *map(str, cmd)], env=env)

    def apps():
        try:
            return {a["title"]: a for a in json.loads((run / "apps.json").read_text())["apps"]}
        except (OSError, ValueError):
            return {}

    def colour():
        r = subprocess.run(["grim", "-t", "ppm", "-g", "100,300 1x1", "-"], env=env, capture_output=True)
        return tuple(r.stdout[-3:])

    def log(name):
        return (run / name).read_text() if (run / name).exists() else ""

    def count(name):
        return int((run / f"{name}.count").read_text() or 0)

    def moves(name):
        before = count(name)
        return until(lambda: count(name) > before, 1)

    def front():
        return next((t for t, a in apps().items() if a["front"]), "home")

    def freezes(name):
        return until(lambda: apps()[name]["frozen"], 14)

    try:
        start("sway", "-c", run / "conf", stderr=subprocess.DEVNULL)
        assert until(lambda: list(run.glob("wayland-?"))), "sway did not start"
        env["WAYLAND_DISPLAY"] = next(run.glob("wayland-?")).name
        start(sys.executable, PHONE_APPS, "run")
        start(BRIDGE, "serve", run / "windows", os.getuid())
        assert until(lambda: (run / "windows").exists() and (run / "apps.json").exists())

        print("-- windows and recents")
        red = app("Red", RED)
        check("its colours are right", until(lambda: colour() == RED))
        app("Green", GREEN)
        check("a second app comes to the front", until(lambda: colour() == GREEN and front() == "Green"))
        check("each is an entry of its own", sorted((t, a["app"]) for t, a in apps().items()),
              [("Green", "android.com.example.green"), ("Red", "android.com.example.red")])
        check("each has its own process", len({a["id"] for a in apps().values()}), 2)
        check("it fills the screen", "Size { width: 480, height: 1040, scale: 1 }" in log("Green"))
        app("Quiet", RED, "quiet")
        check("a slow app has a window at once", until(lambda: front() == "Quiet" and colour() == START))
        phone("show", apps()["Green"]["id"])
        check("recents brings one back", until(lambda: front() == "Green" and colour() == GREEN))

        print("-- touch and back")
        # A mouse stands in for a finger here; real touch events have a test in window.rs
        subprocess.run([TAP, "200", "500", "480", "1040"], env=env)
        check("a touch arrives and is drawn", until(lambda: colour() == BLUE))
        check("in the right place", re.findall(r"Touch \{ what: (\w+), finger: 0, x: (\d+), y: (\d+)", log("Green")),
              [("Down", "200", "500"), ("Up", "200", "500")])
        subprocess.run(["wtype", "-s", "300", "Hé 5!", "-k", "BackSpace"], env=env)
        typed = lambda: "".join(re.findall(r'Text \{ text: "(.)" \}', log("Green"))) + str(log("Green").count("Key { code: 67, down: true }"))
        check("typing arrives, with accents, signs and delete", until(lambda: typed() == "Hé 5!1") or typed())
        phone("back")
        check("Back goes back inside the app", until(lambda: colour() == GREEN) and front() == "Green")
        phone("back")
        check("and then home", until(lambda: front() == "home"))

        print("-- freezing")
        app("Deaf", RED, "deaf")
        until(lambda: front() == "Deaf")
        began = time.time()
        phone("back")
        check("an app that ignores Back goes home", until(lambda: front() == "home") and time.time() - began < 3)
        app("Song", RED, "sound")
        until(lambda: front() == "Song")
        phone("home")
        check("out of sight, it freezes", freezes("Green"))
        check("and Android's side has stopped too", moves("Green"), False)
        check("one that plays sound does not", until(lambda: apps()["Song"]["busy"] == "sound", 14)
              and not apps()["Song"]["frozen"] and moves("Song"))
        check("one that cannot stop is not called frozen", apps()["Deaf"]["frozen"], False)
        phone("show", apps()["Green"]["id"])
        check("it wakes when shown", until(lambda: front() == "Green" and colour() == GREEN) and moves("Green"))

        print("-- size of the glass")
        sway("output", "HEADLESS-1", "scale", "2")
        check("it is told to draw finer", until(lambda: "Size { width: 480, height: 1040, scale: 2 }" in log("Green")))
        check("and does", until(lambda: colour() == GREEN))
        sway("output", "HEADLESS-1", "scale", "1")

        print("-- the end")
        phone("close", apps()["Red"]["id"])
        check("closing in recents closes the app", until(lambda: red.poll() == 0 and "Red" not in apps()))
        song = next(p for p in procs if "Song" in p.args)
        song.kill()
        check("an app that dies takes its window along", until(lambda: "Song" not in apps()))
        for bad in ("bad-memory", "bad-size"):
            p = app("Bad", RED, bad)
            check(f"{bad} is thrown out", until(lambda: p.poll() is not None) and until(lambda: "Bad" not in apps()))
        check("the others carry on", {"Green", "Quiet"} <= set(apps()))
        start(BRIDGE, "serve", run / "other", os.getuid() + 1, stderr=subprocess.DEVNULL)
        until(lambda: (run / "other").exists())
        p = start(STAND_IN, run / "other", "com.example.liar", "Liar", "ffffff", run / "Liar", stderr=subprocess.DEVNULL)
        check("another user is refused", until(lambda: p.poll() is not None) and "Liar" not in apps())
    finally:
        for p in reversed(procs):
            if p.poll() is None:
                p.send_signal(signal.SIGTERM)
        for p in procs:
            try:
                p.wait(3)
            except subprocess.TimeoutExpired:
                p.kill()

print(f"RESULT {'ALL PASS' if not failed else f'{failed} FAILED'}")
sys.exit(bool(failed))

#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""osmund-bluetooth against a pretend BlueZ on a bus of its own. Nothing here can reach a real radio, sound or the
running desktop: its own bus, its own home and runtime folder, and stand-ins for every helper.

  test-bluetooth.py [osmund-bluetooth binary]

Needs dbus-daemon and Python's dbus and gi; skips without them, unless OSMUND_REQUIRE_BLUETOOTH is set."""
import json
import os
import pathlib
import shutil
import signal
import struct
import subprocess
import sys
import tempfile
import threading
import time

HERE = pathlib.Path(__file__).resolve().parent
PRETEND = HERE / "lib/pretend_bluez.py"
CONF = """<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-BUS Bus Configuration 1.0//EN" "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig><type>session</type><listen>unix:path={dir}/bus</listen><auth>EXTERNAL</auth>
<policy context="default"><allow send_destination="*" eavesdrop="true"/><allow eavesdrop="true"/><allow own="*"/></policy></busconfig>"""
PLAYER = """
import dbus, dbus.service, dbus.mainloop.glib, os
from gi.repository import GLib
dbus.mainloop.glib.DBusGMainLoop(set_as_default=True)
bus = dbus.bus.BusConnection(os.environ["DBUS_SESSION_BUS_ADDRESS"])
class P(dbus.service.Object):
    s = "Playing"
    def did(self, what, s):
        self.s = s; open(os.environ["HOME"] + "/played", "a").write(what + "\\n")
    @dbus.service.method("org.freedesktop.DBus.Properties", in_signature="ss", out_signature="v")
    def Get(self, f, n): return self.s
    @dbus.service.method("org.mpris.MediaPlayer2.Player")
    def Pause(self): self.did("pause", "Paused")
    @dbus.service.method("org.mpris.MediaPlayer2.Player")
    def Play(self): self.did("play", "Playing")
    @dbus.service.method("org.mpris.MediaPlayer2.Player")
    def Next(self): self.did("next", self.s)
name = dbus.service.BusName("org.mpris.MediaPlayer2.test", bus)
P(bus, "/org/mpris/MediaPlayer2")
GLib.MainLoop().run()
"""


RIGS = []


def end_all():
    for r in list(RIGS):
        r.end()


class Rig:
    def __init__(self, binary, *how, chosen=None, serve=True):
        self.bin = str(binary)
        self.d = pathlib.Path(tempfile.mkdtemp(prefix="obt", dir="/tmp"))
        self.up, self.did, self.seen = [], [], 0
        RIGS.append(self)
        (self.d / "bus.conf").write_text(CONF.format(dir=self.d))
        for sub in ("bin", "helpers", "sys", "dev", ".config/osmund"):
            (self.d / sub).mkdir(parents=True)
        address = f"unix:path={self.d}/bus"
        self.env = {"PATH": f"{self.d}/bin:/usr/bin:/bin", "HOME": str(self.d), "XDG_RUNTIME_DIR": str(self.d), "LANG": "C.UTF-8",
                    "DBUS_SYSTEM_BUS_ADDRESS": address, "DBUS_SESSION_BUS_ADDRESS": address, "OSMUND_HELPERS": str(self.d / "helpers"),
                    "OSMUND_INPUT_SYS": str(self.d / "sys"), "OSMUND_INPUT_DEV": str(self.d / "dev")}
        for where, name in (("bin", "rfkill"), ("bin", "wpctl"), ("helpers", "volume"), ("helpers", "telephony")):
            self.stub(where, name, f'echo "{name} $*" >> "{self.d}/ran"')
        self.stub("bin", "pw-dump", f'cat "{self.d}/sinks" 2>/dev/null || echo "[]"')
        if chosen:
            (self.d / ".config/osmund/bluetooth.json").write_text(json.dumps(chosen))
        self.run("dbus-daemon", "--nofork", f"--config-file={self.d}/bus.conf")
        self.until(lambda: (self.d / "bus").exists(), "a bus")
        self.bluez(*how)
        if serve:
            self.run(self.bin, "serve")
            self.until(lambda: self.state().get("present"), "the program knows BlueZ")

    def stub(self, where, name, text):
        f = self.d / where / name
        f.write_text("#!/bin/sh\n" + text + "\n")
        f.chmod(0o755)

    def run(self, *cmd, **more):
        assert self.env["XDG_RUNTIME_DIR"].startswith("/tmp/") and not {"WAYLAND_DISPLAY", "DISPLAY", "HYPRLAND_INSTANCE_SIGNATURE", "SWAYSOCK"} & self.env.keys(), "never in a real session"
        p = subprocess.Popen(cmd, env=self.env, **{"stdin": subprocess.DEVNULL, "stdout": subprocess.DEVNULL, "stderr": None if os.environ.get("LOUD") else subprocess.DEVNULL, **more})
        self.up.append(p)
        return p

    def bluez(self, *how):
        self.radio = self.run(sys.executable, str(PRETEND), *how, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
        threading.Thread(target=self.listen, args=(self.radio,), daemon=True).start()
        self.heard(ready=True)

    def listen(self, p):
        for line in p.stdout:
            self.did.append(json.loads(line))

    def do(self, deed, /, **more):
        self.radio.stdin.write(json.dumps({"do": deed, **more}) + "\n")
        self.radio.stdin.flush()

    def heard(self, **what):
        """Waits until the pretend BlueZ says this, after the last thing waited for."""
        def found():
            for n in range(self.seen, len(self.did)):
                assert "wrong" not in self.did[n], self.did[n]
                if what.items() <= self.did[n].items():
                    self.seen = n + 1
                    return self.did[n]
            return None
        return self.until(found, f"{what}, among {self.did[self.seen:]}")

    def never(self, key, wait=0.35):
        time.sleep(wait)
        assert not any(key in d for d in self.did[self.seen:]), (key, self.did[self.seen:])

    def until(self, test, what, most=15):
        end = time.time() + most
        while not (got := test()):
            assert time.time() < end, f"waited in vain for {what}; the state is {self.state()}"
            time.sleep(0.02)
        return got

    def state(self):
        try:
            return json.loads((self.d / "bluetooth.json").read_text())
        except (OSError, ValueError):
            return {}

    def sees(self, what, test):
        return self.until(lambda: test(self.state()), what)

    def ask(self, cmd, **more):
        r = subprocess.run([self.bin, "ask"], env=self.env, input=json.dumps({"cmd": cmd, **more}), capture_output=True, text=True, timeout=12)
        return json.loads(r.stdout)

    def ok(self, cmd, **more):
        r = self.ask(cmd, **more)
        assert r["ok"], (cmd, more, r)
        return r

    def question(self, kind):
        return self.sees(f"the question {kind}", lambda s: s["ask"] if s.get("ask") and s["ask"]["kind"] == kind else None)

    def answer(self, kind, yes, **more):
        return self.ask("answer", ask=self.question(kind)["id"], yes=yes, **more)

    def near(self, n):
        dev = f"dev_02_00_00_00_00_{n}"
        self.sees(f"{n} near", lambda s: any(d["id"] == dev for d in s["near"]))
        return dev

    def one(self, dev):
        return next((d for d in self.state()["devices"] if d["id"] == dev), None)

    def ran(self):
        try:
            return (self.d / "ran").read_text()
        except OSError:
            return ""

    def __enter__(self):
        return self

    def __exit__(self, *_):
        RIGS.remove(self)
        self.end()

    def end(self):
        for p in reversed(self.up):
            p.kill()
            p.wait()
        shutil.rmtree(self.d, ignore_errors=True)


def test_nothing_pairs_while_nobody_looks(b):
    with Rig(b, "--found") as r:
        assert r.heard(agent="KeyboardDisplay")
        # Whatever was left on is put right at once
        r.heard(set="Discoverable", to=False)
        r.heard(set="Pairable", to=False)
        r.never("search")
        assert oct((r.d / "bluetooth.json").stat().st_mode)[-3:] == "600" and oct((r.d / "bluetooth.sock").stat().st_mode)[-3:] == "600"
        r.do("add", id="01", name="Stranger", **{"class": 0x5a020c})
        for what, more in (("RequestConfirmation", {"code": 1}), ("RequestAuthorization", {}), ("RequestPinCode", {}), ("RequestPasskey", {}), ("AuthorizeService", {"service": "x"})):
            r.do("ask", id="01", what=what, **more)
            r.heard(asked="01", yes=False)
        assert r.state()["ask"] is None and r.state()["near"] == []
        assert not r.ask("pair", id="dev_02_00_00_00_00_01")["ok"], "pairing needs the page"
        r.never("pair", 0.1)


def test_the_page_opens_and_closes_everything(b):
    with Rig(b) as r:
        r.ok("page", on=True)
        r.heard(set="Discoverable", to=True)
        r.heard(search=True)
        # BlueZ's own time limit runs out: said again while the page is open
        r.do("add", id="01", name="Phone", **{"class": 0x5a020c})
        r.near("01")
        r.do("ask", id="01", what="RequestConfirmation", code=42)
        q = r.question("confirm")
        assert q["code"] == "000042" and q["theirs"] and q["name"] == "Phone" and q["what"] == "phone", q
        # A second one can't slip under the finger
        r.do("add", id="02", name="Other")
        r.near("02")
        r.do("ask", id="02", what="RequestAuthorization")
        r.heard(asked="02", yes=False)
        assert r.question("confirm")["id"] == q["id"]
        r.ok("page", on=False)
        r.heard(asked="01", yes=False)
        r.heard(set="Discoverable", to=False)
        r.heard(set="Pairable", to=False)
        r.heard(search=False)
        assert r.state()["ask"] is None and r.state()["near"] == []
        assert not r.ask("answer", ask=q["id"], yes=True)["ok"], "a late yes is nothing"
        # And again with a yes
        r.ok("page", on=True)
        r.do("ask", id="01", what="RequestAuthorization")
        assert r.answer("allow", True)["ok"]
        r.heard(asked="01", yes=True)
        r.heard(set="Trusted", to=True)
        r.do("ask", id="01", what="AuthorizeService", service="x")
        r.heard(asked="01", yes=True)
        r.ok("page", on=False)


def test_pairing(b):
    with Rig(b) as r:
        r.ok("page", on=True)
        r.do("add", id="01", name="Headphones", **{"class": 0x240404})
        r.do("add", id="02")
        r.do("add", id="03", name="Key\u202eboard\u200b\n  <b>x</b>", **{"class": 0x2540}, pair="show")
        r.do("add", id="04", name="Car", **{"class": 0x340408}, pair="confirm")
        r.do("add", id="05", name="Old thing", pair="pin")
        r.do("add", id="06", name="Broken", pair="fail")
        r.near("06")
        s = r.state()
        assert [(d["name"], d["kind"]) for d in s["near"]] == [("Headphones", "headphones"), ("Keyboard <b>x</b>", "keyboard"), ("Car", "car"), ("Old thing", "other"), ("Broken", "other")], s["near"]

        dev = r.near("01")
        r.ok("pair", id=dev)
        r.question("pair")
        r.never("pair")
        assert r.answer("pair", False)["ok"]
        r.never("pair")
        r.ok("pair", id=dev)
        assert r.answer("pair", True)["ok"]
        r.heard(search=False)
        r.heard(pair="01")
        r.heard(set="Trusted", to=True)
        r.heard(connect="01")
        r.sees("connected", lambda s: any(d["id"] == dev and d["connected"] and d["doing"] == "" for d in s["devices"]))
        r.heard(search=True)
        r.do("battery", id="01", percent=70)
        r.sees("its battery", lambda s: s["devices"][0]["battery"] == 70)

        # The number is right, or not
        dev = r.near("04")
        r.ok("pair", id=dev)
        r.answer("pair", True)
        q = r.question("confirm")
        assert q["code"] == "042917" and not q["theirs"]
        r.answer("confirm", False)
        r.heard(refused="04")
        r.sees("nothing going on", lambda s: s["ask"] is None and all(d["doing"] == "" for d in s["near"]))
        assert r.state()["note"]["text"] == "", "one's own no needs no words"
        r.ok("pair", id=dev)
        r.answer("pair", True)
        r.answer("confirm", True)
        r.heard(agreed="04")
        r.sees("the car", lambda s: any(d["id"] == dev and d["connected"] for d in s["devices"]))

        # A keyboard types the code; the screen shows how far it is
        dev = r.near("03")
        r.ok("pair", id=dev)
        r.answer("pair", True)
        assert r.question("show")["code"] == "070123"
        r.sees("three typed", lambda s: s["ask"]["typed"] == 3)
        r.answer("show", False)
        r.heard(cancelled="03")
        r.sees("given up", lambda s: s["ask"] is None and all(d["doing"] == "" for d in s["near"]))

        dev = r.near("05")
        r.ok("pair", id=dev)
        r.answer("pair", True)
        for bad in ("", "a b", "é", "1" * 17):
            assert not r.answer("pin", True, code=bad)["ok"], bad
        assert r.answer("pin", True, code="0000")["ok"]
        r.heard(agreed="05", code="0000")

        r.sees("nothing going on", lambda s: all(d["doing"] == "" for d in s["near"] + s["devices"]))
        dev = r.near("06")
        r.ok("pair", id=dev)
        r.answer("pair", True)
        r.sees("words for it", lambda s: s["note"]["text"].startswith("Broken and this phone didn't agree"))

        # Closing the page in the middle of it ends it
        dev = r.near("03")
        r.ok("pair", id=dev)
        r.answer("pair", True)
        r.question("show")
        r.ok("page", on=False)
        r.heard(cancelled="03")

        first = "dev_02_00_00_00_00_01"
        r.ok("disconnect", id=first)
        r.sees("disconnected", lambda s: not r.one(first)["connected"] and r.one(first)["doing"] == "")
        r.ok("connect", id=first)
        r.heard(connect="01")
        r.ok("forget", id=first)
        r.heard(forgot="01")
        r.sees("forgotten", lambda s: r.one(first) is None)
        assert not r.ask("connect", id=first)["ok"]


def test_power_and_name(b):
    with Rig(b, "--off") as r:
        assert r.state()["on"] is False and r.state()["name"] == "Pretend phone"
        r.ok("page", on=True)
        r.never("search")
        r.ok("power", on=True)
        r.heard(set="Powered", to=True)
        r.heard(search=True)
        assert "rfkill unblock bluetooth" in r.ran()
        r.ok("name", name="  My\u202e ph\u200bone ")
        r.heard(set="Alias", to="My phone")
        r.sees("the name", lambda s: s["name"] == "My phone")
        assert not r.ask("name", name="\u200b")["ok"]
        r.ok("power", on=False)
        r.sees("off", lambda s: not s["on"])
        # BlueZ ends and comes back: it is asked to ask us again
        r.radio.kill()
        r.sees("gone", lambda s: not s["present"])
        r.bluez("--found")
        r.heard(agent="KeyboardDisplay")
        r.sees("back", lambda s: s["present"] and s["page"])
        for odd in ("", "what", None):
            assert not r.ask(odd)["ok"]
        assert not r.ask("set", name="calls", on=True)["ok"], "trying calls out is not a button"


def test_nobody_else_can_ask(b):
    with Rig(b) as r:
        r.ok("page", on=True)
        r.do("add", id="01", name="Buds")
        r.near("01")
        code = """
import dbus, os, sys
b = dbus.bus.BusConnection(os.environ["DBUS_SYSTEM_BUS_ADDRESS"])
for n in b.list_names():
    if n.startswith(":"):
        try:
            b.get_object(n, "/uk/osmund/bluetooth/agent", introspect=False).RequestConfirmation(dbus.ObjectPath("/org/bluez/hci0/dev_02_00_00_00_00_01"), dbus.UInt32(5), dbus_interface="org.bluez.Agent1", timeout=2)
            sys.exit("someone said yes")
        except dbus.DBusException as e:
            if "Rejected" in e.get_dbus_name(): print("rejected")
"""
        out = subprocess.run([sys.executable, "-c", code], env=r.env, capture_output=True, text=True)
        assert out.returncode == 0 and "rejected" in out.stdout, out
        assert r.state()["ask"] is None


def press(pipe, code):
    pipe.write(struct.pack("<qqHHi", 0, 0, 1, code, 1) + struct.pack("<qqHHi", 0, 0, 1, code, 0))
    pipe.flush()


def test_headphones(b):
    with Rig(b) as r:
        r.run(sys.executable, "-c", PLAYER)
        node = lambda i, p: {"id": i, "type": "PipeWire:Interface:Node", "info": {"props": {"media.class": "Audio/Sink", **p}}}
        sinks = lambda now: json.dumps([{"id": 30, "props": {"metadata.name": "default"}, "metadata": [{"key": "default.audio.sink", "value": {"name": now}}]},
                                        node(41, {"node.name": "alsa_output.x", "osmund.phone-speakers": "true"}),
                                        node(42, {"node.name": "bluez_output.1", "node.description": "x", "api.bluez5.address": "02:00:00:00:00:01"})])
        (r.d / "sinks").write_text(sinks("alsa_output.x"))
        r.do("add", id="01", name="Headphones", paired=True, trusted=True, **{"class": 0x240404})
        r.do("set", id="01", Connected=True)
        r.do("stream", id="01", on=False)
        # What was just connected gets the sound
        r.until(lambda: "wpctl set-default 42" in r.ran(), "the sound goes there")
        s = r.sees("where sound goes", lambda s: s if len(s["outputs"]) == 2 and s["outputs"][1]["current"] else None)
        assert [o["name"] for o in s["outputs"]] == ["Phone speakers", "Headphones"] and s["speakers"] == {"id": 41, "node": "alsa_output.x"}
        r.ok("output", id=41)
        r.until(lambda: "wpctl set-default 41" in r.ran(), "the speakers, when chosen")
        assert not r.ask("output", id=7)["ok"]
        r.do("stream", id="01", on=True)
        r.sees("playing", lambda s: s["playing"])

        # Its buttons
        os.mkfifo(r.d / "dev/event5")
        (r.d / "sys/event5/device").mkdir(parents=True)
        (r.d / "sys/event5/device/name").write_text("Headphones (AVRCP)\n")
        (r.d / "sys/event6/device").mkdir(parents=True)
        (r.d / "sys/event6/device/name").write_text("A keyboard\n")
        hold = os.open(r.d / "dev/event5", os.O_RDWR)
        r.ok("look")
        with os.fdopen(hold, "wb", buffering=0) as pipe:
            time.sleep(0.6)
            played = lambda: (r.d / "played").read_text().split() if (r.d / "played").exists() else []
            press(pipe, 201)
            r.until(lambda: played() == ["pause"], "pause")
            press(pipe, 200)
            r.until(lambda: played() == ["pause", "play"], "play")
            press(pipe, 163)
            r.until(lambda: played()[-1] == "next", "next")
            press(pipe, 115)
            r.until(lambda: "volume step up" in r.ran(), "louder")
            # It rings: play answers, pause doesn't
            (r.d / "telephony.json").write_text(json.dumps({"modem": {"calls": True}, "call": {"id": 7, "ringing": True, "incoming": True, "state": "incoming"}}))
            press(pipe, 201)
            time.sleep(0.3)
            assert "telephony" not in r.ran()
            press(pipe, 200)
            r.until(lambda: "telephony accept 7" in r.ran(), "an answer")
            (r.d / "telephony.json").write_text(json.dumps({"modem": {"calls": True}, "call": {"id": 7, "ringing": False, "state": "active"}}))
            press(pipe, 200)
            time.sleep(0.3)
            assert "hangup" not in r.ran() and played()[-1] == "next", "in a call it does nothing"
            r.ok("set", name="answers", on=False)
            (r.d / "telephony.json").write_text(json.dumps({"call": {"id": 8, "ringing": True, "state": "incoming"}}))
            press(pipe, 200)
            time.sleep(0.3)
            assert "accept 8" not in r.ran()
            # They go: no music for the whole room
            r.do("stream", id="01", on=None)
            r.do("set", id="01", Connected=False)
            r.until(lambda: played()[-1] == "pause", "quiet when they go")
        r.sees("only the phone", lambda s: s["outputs"] == [] and s["speakers"] is None)


def test_keyboard(b):
    with Rig(b) as r:
        r.do("add", id="01", name="Keys", paired=True, trusted=True, **{"class": 0x2540})
        r.sees("known", lambda s: len(s["devices"]) == 1 and not s["keyboard"])
        r.do("set", id="01", Connected=True)
        r.sees("a real keyboard", lambda s: s["keyboard"])
        r.ok("set", name="keys_too", on=True)
        r.sees("kept", lambda s: s["set"] == {"answers": True, "keys_too": True})
        assert json.loads((r.d / ".config/osmund/bluetooth.json").read_text())["keys_too"] is True


def test_a_headset_about_calls(b):
    with Rig(b, chosen={"calls": True}) as r:
        r.heard(profile="0000111f-0000-1000-8000-00805f9b34fb")
        r.do("add", id="01", name="Headset", paired=True, connected=True, **{"class": 0x240404})
        tele = lambda call: ((r.d / "t.new").write_text(json.dumps({"modem": {"calls": True, "signal": 60}, "call": call})), os.rename(r.d / "t.new", r.d / "telephony.json"))
        tele(None)
        r.do("headset", id="01")
        r.heard(headset=True)
        for say, want in (("AT+BRSF=20", "|+BRSF: 32||OK|"), ("AT+CIND?", "|+CIND: 1,0,0,0,3,0,5||OK|"), ("AT+CMER=3,0,0,1", "|OK|"), ("AT+IPHONEACCEV=1,1,3", "|OK|"), ("ATD123;", "|ERROR|")):
            r.do("says", text=say)
            r.heard(heard=want)
        r.sees("its battery", lambda s: s["devices"][0]["battery"] == 40)
        tele({"id": 9, "ringing": True, "incoming": True, "state": "incoming", "number": "+447700900123"})
        r.until(lambda: any("RING" in d.get("heard", "") and "7700" not in d["heard"] for d in r.did), "it rings there")
        r.do("says", text="ATA")
        r.until(lambda: "telephony accept 9" in r.ran(), "an answer")
        tele({"id": 9, "ringing": False, "state": "active"})
        r.until(lambda: any("+CIEV: 2,1" in d.get("heard", "") for d in r.did), "in a call")
        r.do("says", text="AT+CHUP")
        r.until(lambda: "telephony hangup 9" in r.ran(), "the end")


def test_it_ends_with_the_shell(b):
    with Rig(b, serve=False) as r:
        shell = r.run("sh", "-c", f'"{b}" serve & echo $!; wait', stdout=subprocess.PIPE, text=True)
        pid = int(shell.stdout.readline())
        r.sees("there", lambda s: s.get("present"))
        r.ok("page", on=True)
        r.heard(set="Discoverable", to=True)
        assert subprocess.run([b, "serve"], env=r.env, capture_output=True).returncode == 1, "only one"
        shell.kill()
        r.heard(set="Discoverable", to=False)
        r.until(lambda: not pathlib.Path(f"/proc/{pid}").exists() or "zombie" in pathlib.Path(f"/proc/{pid}/status").read_text(), "its end")


if __name__ == "__main__":
    binary = pathlib.Path(sys.argv[1] if len(sys.argv) > 1 and not sys.argv[1].startswith("test_") else HERE.parent / "target/debug/osmund-bluetooth").resolve()
    signal.signal(signal.SIGTERM, lambda *_: (end_all(), os._exit(1)))
    only = [a for a in sys.argv[1:] if a.startswith("test_")]
    lacks = [] if shutil.which("dbus-daemon") and binary.exists() else [str(binary) if not binary.exists() else "dbus-daemon"]
    try:
        import dbus  # noqa: F401
        import gi  # noqa: F401
    except ImportError:
        lacks.append("Python's dbus and gi")
    if lacks:
        print("SKIP: Bluetooth needs " + ", ".join(lacks))
        sys.exit(1 if os.environ.get("OSMUND_REQUIRE_BLUETOOTH") else 0)
    tests = {n: f for n, f in list(globals().items()) if n.startswith("test_") and (not only or n in only)}
    wrong = []

    def one(name, fn):
        try:
            fn(binary)
            print("ok  ", name)
        except Exception as e:  # noqa: BLE001
            import traceback
            wrong.append(name)
            print("FAIL", name, type(e).__name__, str(e)[:1500], traceback.format_exc()[-700:])
    # Each has its own bus, so they run side by side
    threads = [threading.Thread(target=one, args=t) for t in tests.items()]
    for t in threads:
        t.start()
    for t in threads:
        t.join()
    end_all()
    print("FAILED" if wrong else "OK: Bluetooth")
    sys.exit(bool(wrong))

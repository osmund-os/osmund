#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""Picking text with a finger, in the phone's real session, in a compositor nobody sees.

  test-text-select.py <osmund-shell> <osmund-text> [osmund-keys] [style or scene ...]

Never touches a phone or the desktop: its own home, its own session folder, and stand-ins for calls, texts, the
clock and every other helper. Nothing is opened either: what the shell asks the compositor to start is only
written down. PICTURES=folder keeps a picture after every step. Needs sway and grim."""
import concurrent.futures
import importlib.util
import json
import os
import pathlib
import re
import shutil
import subprocess
import sys
import tempfile
import time
import traceback

HERE = pathlib.Path(__file__).resolve().parent
REPO = HERE.parents[2]
spec = importlib.util.spec_from_file_location("styles", HERE / "test-phone-styles.py")
styles = importlib.util.module_from_spec(spec)
spec.loader.exec_module(styles)
W, H = styles.W, styles.H

MESSAGES = [
    (False, "Dinner on us at 7.30pm! We're at 10 Downing Street, London SW1A 2AA now."),
    (False, "Menu: https://www.osmund.uk/menu?table=4 and ring 07700 900123 if you're late. Café £5 😀 é"),
    (True, "Lovely, see you there. Bringing 3 friends and a very long list of questions about the soup."),
    (False, "Verify at http://paypa1.com/login or email help@example.co.uk. Your code is 482913."),
]

TELEPHONY = """#!/usr/bin/env python3
import json, os, sys, time
run = os.environ["XDG_RUNTIME_DIR"]
if sys.argv[1:] == ["watch"]:
    s = {"modem": {"present": True, "calls": True, "texts": True, "short": "LTE", "text": "", "signal": 80}, "call": None, "waiting": None, "ended": None, "arrived": None,
         "audio": {"running": False, "muted": False, "can_mute": False, "speaker": False, "can_speaker": False, "recording": False, "can_record": False},
         "unread": 0, "missed": 0, "rev": {"calls": 1, "texts": 1, "contacts": 1}}
    open(run + "/telephony.json", "w").write(json.dumps(s))
    time.sleep(100000)
q = json.loads(sys.stdin.readline())
open(run + "/asked", "a").write(json.dumps(q) + "\\n")
now = int(time.time())
msgs = [{"id": i + 1, "out": o, "text": t, "at": now - 7000 + i * 60, "state": "sent", "error": "", "picture": False} for i, (o, t) in enumerate(json.load(open(run + "/messages")))]
mum = {"id": 1, "name": "Mum", "letter": "M", "favourite": True, "email": "mum@example.co.uk", "notes": "Lives at 221B Baker Street, London NW1 6XE", "find": " mum", "pad": " 686",
       "numbers": [{"label": "Mobile", "number": "+447700900123", "show": "07700 900123", "key": "+447700900123"}]}
thread = {"key": "+447700900123", "name": "Mum", "number": "07700 900123", "contact": 1, "reply": True, "last": msgs[-1], "unread": 0, "messages": msgs, "more": False}
print(json.dumps({"contacts": {"ok": True, "contacts": [mum], "country": "GB"}, "sms-list": {"ok": True, "threads": [thread]}, "sms-thread": dict(thread, ok=True), "calls": {"ok": True, "groups": [
    {"id": 1, "name": "07700 900456", "key": "07700900456", "kind": "missed", "count": 1, "seconds": 0, "started": now - 300, "contact": 0}]}}.get(q["cmd"], {"ok": True})))
"""

PROBE = """    IpcHandler { target: "t"
        function go(p: string): void { root.panel = p; }
        function thread(): void { root.panel = "messages"; messagesPanel.open("+447700900123"); }
        function person(): void { root.showPerson(1); }
        function edit(): void { root.panel = "contacts"; contactsPanel.edit(null, ""); }
        function join(): void { root.panel = "settings"; settingsPanel.joinSsid = "Test"; settingsPanel.page = "join"; }
        function page(p: string): void { root.panel = "settings"; settingsPanel.page = p; }
        function answer(t: string): void { helper.heard(Object.assign({}, { phase: "done", words: "where is it", answer: t, sign: "", problem: false, away: false, level: 0, settings: helper.settings, engines: [], models: [], key: false, claude: false, working: false, card: null })); root.assistOpen = true; }
        function seen(t): bool { for (let i = t; i; i = i.parent) if (i.visible === false) return false; return true; }
        // Where some words are on the screen: { a: [x, y], b: [x, y] }, the middle of their first and last letter
        function where(zz_find: string): string {
            for (let i = Theme.texts.length - 1; i >= 0; i--) {
                const t = Theme.texts[i];
                if (!t.text || !seen(t)) continue;
                const at = t.text.indexOf(zz_find);
                if (at < 0) continue;
                if (!Theme.words.learn(t.face, t.text)) return "null";      // a finger that rests gives it time for this
                const a = t.spot(at), b = t.spot(at + zz_find.length), p = t.mapToItem(null, 0, 0);
                if (p.y + a.y < 0 || p.y > 1000 || p.x < 0 || (t.width || 0) <= 0) continue;
                const top = root.assistOpen ? 0 : 44;
                return JSON.stringify({ a: [p.x + a.x + 4, p.y + a.y + a.h / 2 + top], b: [p.x + b.x - 4, p.y + b.y + b.h / 2 + top] });
            }
            return "null";
        }
        function box(name: string): string {
            for (const t of Theme.texts) { if (t.placeholder === name) { const p = t.mapToItem(null, 0, 0); if (t.width > 0 && seen(t)) return JSON.stringify([p.x + 60, p.y + t.height / 2 + (root.assistOpen ? 0 : 44)]); } }
            return "null";
        }
        function text(name: string): string { const t = Theme.texts.filter(t => t.placeholder === name); return t.length ? t[t.length - 1].text : "?"; }
        function set(name: string, v: string): void { for (const t of Theme.texts) if (t.placeholder === name) t.text = v; }
        function picked(): string {
            const m = Theme.marks.find(m => m.box !== null), top = root.assistOpen ? 0 : 44;
            if (!m) return JSON.stringify({ on: false });
            const r = o => ({ x: o.x, y: o.y + top, w: o.width, h: o.height, shown: o.visible });
            return JSON.stringify({ on: true, text: m.box.text.slice(m.a, m.b), phase: m.phase, bar: m.split.bar.map(o => o.name), menu: m.split.menu.map(o => o.name), open: m.menu, from: [m.from.x, m.from.y + top, m.from.h], to: [m.to.x, m.to.y + top, m.to.h], where: r(m.menu ? m.listItem : m.barItem), roof: m.roof + top, floor: m.height - m.keysH + top });
        }
        function button(name: string): string {
            const m = Theme.marks.find(m => m.box !== null), top = root.assistOpen ? 0 : 44;
            if (!m) return "null";
            const k = (m.menu ? m.split.menu : m.split.bar).findIndex(o => o.name === name);
            if (name === "More") { const b = m.barItem; return JSON.stringify([b.x + b.width - 28, b.y + 24 + top]); }
            if (k < 0) return "null";
            const it = (m.menu ? m.rowsRep : m.barRep).itemAt(k), p = it.mapToItem(m, 0, 0);
            return JSON.stringify([p.x + it.width / 2, p.y + it.height / 2 + top]);
        }
        function state(): string { return JSON.stringify({ panel: root.panel, page: settingsPanel.page, sheet: root.sheet ? { title: root.sheet.title, note: root.sheet.note || "", items: root.sheet.items.map(i => i.name) } : null, number: dialerPanel.number, tab: dialerPanel.tab, assist: root.assistOpen, about: assistantSheet.about, clip: Theme.words.clipText(), keys: Theme.keys.ready, hud: root.hudText, calls: link.phase }); }
        function copy(t: string): void { Theme.words.copy(t); }
        function pick(what: string): void { root.sheetChosen(what); }
    }
"""


class Phone:
    def __init__(self, style, shell, text, keys, tmp):
        self.style, self.shell, self.tmp, self.shots = style, shell, tmp, 0
        qs = tmp / "core/ui/quickshell"
        shutil.copytree(REPO / "core/ui/quickshell", qs)
        for f in qs.rglob("*.qml"):
            f.write_text(f.read_text().replace("/usr/lib/osmund/", "/nonexistent/"))

        def add(name, after, what):
            f = qs / name
            s = f.read_text()
            assert after in s, (name, after)
            f.write_text(s.replace(after, after + what, 1))
        self.qml = qs / "phone-session.qml"
        add("phone-session.qml", "    id: root\n", PROBE)
        add("theme/Theme.qml", "    id: t\n", "    property var texts: []\n    property var marks: []\n")
        for name, id_ in (("PhoneText", "txt"), ("PhoneEntry", "entry"), ("EditLine", "line")):
            add(f"controls/{name}.qml", f"    id: {id_}\n", f"    Item {{ Component.onCompleted: Theme.texts = Theme.texts.concat([{id_}]) }}\n")
        add("controls/PhoneSelect.qml", "    id: marks\n", "    readonly property var barItem: bar\n    readonly property var listItem: list\n    property var barRep: barRep_\n    property var rowsRep: rowsRep_\n    Item { Component.onCompleted: Theme.marks = Theme.marks.concat([marks]) }\n")
        f = qs / "controls/PhoneSelect.qml"
        s = f.read_text()
        s = s.replace("model: marks.split.bar\n", "id: barRep_\n                model: marks.split.bar\n").replace("model: marks.menu ? marks.split.menu : []\n", "id: rowsRep_\n                    model: marks.menu ? marks.split.menu : []\n")
        f.write_text(s)
        (tmp / "bin").mkdir()
        for name in ("systemctl", "sudo", "pkill", "fprintd-list", "fprintd-verify", "firefox"):
            (tmp / "bin" / name).write_text("#!/bin/sh\nexit 1\n")
        self.opened = tmp / "opened"
        self.opened.write_text("")
        (tmp / "bin/swaymsg").write_text(f'#!/bin/sh\necho "$*" >> {self.opened}\n')
        (tmp / "bin/telephony").write_text(TELEPHONY)
        for f in (tmp / "bin").iterdir():
            f.chmod(0o755)
        (tmp / "messages").write_text(json.dumps(MESSAGES))
        (tmp / ".config/osmund").mkdir(parents=True)
        (tmp / ".config/osmund/mobile-layout.json").write_text(json.dumps({"layout": style}))
        self.env = {"HOME": str(tmp), "USER": "nobody", "PATH": f"{tmp}/bin:/usr/bin:/bin", "XDG_RUNTIME_DIR": str(tmp), "LANG": "en_GB.UTF-8",
                    "OSMUND_FORM": "phone", "OSMUND_PHONE_VIEW": "home", "OSMUND_SHELL_DISPLAY": "direct", "OSMUND_BRAND_DIR": str(REPO / "core/brand"),
                    "OSMUND_TELEPHONY_HELPER": str(tmp / "bin/telephony"), "OSMUND_CLOCK_HELPER": "/bin/false", "OSMUND_ASSISTANT_HELPER": "/bin/false",
                    "OSMUND_TEXT_HELPER": text, "OSMUND_KEYBOARD_HELPER": keys or "/bin/false",
                    "WLR_BACKENDS": "headless", "WLR_LIBINPUT_NO_DEVICES": "1", "WLR_RENDERER": "pixman"}
        (tmp / "sway.conf").write_text(f"output HEADLESS-1 mode {W * 3}x{H * 3} scale 3\nxwayland disable\n")
        self.log = open(tmp / "log", "w")
        quiet = {"stdout": subprocess.DEVNULL, "stderr": subprocess.DEVNULL}
        self.up = [subprocess.Popen([shutil.which("sway"), "-c", str(tmp / "sway.conf")], env=self.env, **quiet)]
        while not (names := [p.name for p in tmp.glob("wayland-*") if not p.name.endswith(".lock")]):
            time.sleep(0.05)
        self.env["WAYLAND_DISPLAY"] = names[0]
        self.up.append(subprocess.Popen([shell, "--enable-processes", "-p", str(self.qml)], env=self.env, stdout=self.log, stderr=self.log))
        end = time.time() + 15
        while not self.call("state"):
            assert time.time() < end, (tmp / "log").read_text()[-2000:]
            time.sleep(0.1)
        time.sleep(1.5)
        self.finger = styles.Finger(str(tmp / names[0]))

    def thread(self):
        self.call("thread")
        self.until(lambda: self.ask("where", "Lovely"), lambda w: w is not None)
        time.sleep(0.5)

    def close(self):
        for p in reversed(self.up):
            p.kill()
            p.wait()
        # What the shell started, which it can't end when it is killed
        subprocess.run(["pkill", "-f", str(self.tmp / "bin") + "/"], check=False)

    def call(self, *a):
        for _ in range(4):                                          # the shell hangs up on one now and then
            r = subprocess.run([self.shell, "-p", str(self.qml), "ipc", "call", "t", *a], env=self.env, capture_output=True, text=True, timeout=20)
            if r.returncode == 0 and r.stdout.strip():
                break
        return r.stdout.strip()

    def ask(self, *a):
        return json.loads(self.call(*a) or "null")

    def until(self, what, want, within=4):
        end = time.time() + within
        while time.time() < end:
            got = what()
            if want(got):
                return got
            time.sleep(0.05)
        self.picture("wrong")
        raise AssertionError(f"{self.style}: never came: {got}")

    def picture(self, name):
        if not os.environ.get("PICTURES"):
            return
        time.sleep(0.25)
        self.shots += 1
        out = pathlib.Path(os.environ["PICTURES"]) / f"{self.style}-{self.scene}-{self.shots}-{name}.png"
        for _ in range(8):                                          # sway refuses one now and then
            if subprocess.run(["grim", "-s", "2", str(out)], env=self.env, stderr=subprocess.DEVNULL).returncode == 0:
                return
            time.sleep(0.1)

    def where(self, words):
        return self.until(lambda: self.ask("where", words) or words, lambda w: isinstance(w, dict))

    def hold(self, x, y, then=(), rest=0.6):
        self.finger.move(x, y)
        time.sleep(0.05)
        self.finger.button(True)
        time.sleep(rest)
        self.slide(x, y, then)
        self.finger.button(False)
        time.sleep(0.15)

    def slide(self, x, y, then):
        for to in then:
            for k in range(1, 7):
                self.finger.move(x + (to[0] - x) * k / 6, y + (to[1] - y) * k / 6)
                time.sleep(0.025)
            x, y = to

    def picked(self):
        return self.ask("picked")

    def tap(self, name):
        x, y = self.until(lambda: self.ask("button", name), lambda b: b is not None)
        self.finger.tap(x, y)
        time.sleep(0.25)

    def outside(self):
        time.sleep(0.3)
        self.finger.tap(455, 150)               # clear of what the shell says at the top
        self.until(self.picked, lambda p: not p["on"])

    def fits(self, p):
        """The bar is on the screen, above the keyboard, and over neither the words nor the handles."""
        b = p["where"]
        assert b["shown"] and b["x"] >= 0 and b["x"] + b["w"] <= W and b["y"] >= p["roof"] and b["y"] + b["h"] <= p["floor"], p
        top, bottom = p["from"][1], p["to"][1] + p["to"][2] + (22 if p["text"] else 0)
        assert b["y"] + b["h"] <= top + 1 or b["y"] >= bottom - 1, f"{self.style}: the bar covers what is picked: {p}"


def address(ph):
    f = ph.finger
    ph.thread()
    # A word in a message, and what it belongs to
    w = ph.where("Downing")
    ph.hold(*w["a"])
    p = ph.until(ph.picked, lambda p: "Open in maps" in p.get("bar", []))
    assert p["text"] == "Downing", p
    ph.fits(p)
    ph.picture("address")
    # The first handle back to the house number
    to, at = ph.where("10 Downing")["a"], p["from"]
    f.swipe(at[0] - 8, at[1] - 6 if ph.style == "ios" else at[1] + at[2] + 14, to[0] - 9, to[1] + (-16 if ph.style == "ios" else 24))
    p = ph.until(ph.picked, lambda p: p["text"] == "10 Downing")
    # The magnifier, while the other one moves
    at = p["to"]
    f.move(at[0] + 8, at[1] + at[2] + 14)
    f.button(True)
    ph.slide(at[0] + 8, at[1] + at[2] + 14, [(at[0] + 50, at[1] + at[2] + 14)])
    ph.picture("magnifier")
    f.button(False)
    p = ph.until(ph.picked, lambda p: p["phase"] == "" and len(p["text"]) > 12)
    ph.tap("Open in maps")
    s = ph.until(lambda: ph.ask("state"), lambda s: s["sheet"] is not None)
    assert s["sheet"]["title"].startswith("Which maps") and ph.opened.read_text() == "", s
    ph.picture("which-maps")
    ph.call("pick", "use-osm")
    ph.until(ph.opened.read_text, lambda t: "openstreetmap.org/search?query=10%20Downing%20Street%2C%20London%20SW1A%202AA" in t)


def words(ph):
    f = ph.finger
    ph.thread()
    # Dragging on goes by the word, over lines
    a, b = ph.where("Lovely"), ph.where("friends")
    ph.hold(*a["a"], [((a["a"][0] + b["b"][0]) / 2, b["b"][1]), b["b"]])
    p = ph.until(ph.picked, lambda p: p["text"] == "Lovely, see you there. Bringing 3 friends")
    ph.fits(p)
    ph.picture("words")
    ph.tap("Copy")
    ph.until(lambda: ph.ask("state"), lambda s: s["clip"] == "Lovely, see you there. Bringing 3 friends")
    ph.until(ph.picked, lambda p: not p["on"])

    # Two taps are a word too, and accents and emoji stay whole
    w = ph.where("Café")
    f.tap(*w["b"])
    f.tap(*w["b"])
    ph.until(ph.picked, lambda p: p.get("text") == "Café" and p["phase"] == "")
    ph.outside()
    w = ph.where("😀")
    ph.hold(*w["a"])
    ph.until(ph.picked, lambda p: p.get("text") == "😀")
    ph.outside()


def links(ph):
    f = ph.finger
    ph.thread()
    # A link: held it is picked whole, tapped it opens, and a bad one asks first
    w = ph.where("osmund.uk/menu")
    ph.hold(*w["a"])
    p = ph.until(ph.picked, lambda p: "Open osmund.uk" in p.get("bar", []))
    assert p["text"] == "https://www.osmund.uk/menu?table=4", p
    ph.fits(p)
    ph.picture("link")
    ph.tap("More")
    p = ph.until(ph.picked, lambda p: p["open"])
    assert "Message options" in p["menu"] and "Ask OSmund AI" in p["menu"], p
    ph.fits(p)
    ph.picture("more")
    ph.outside()
    assert ph.opened.read_text() == ""
    f.tap(*w["a"])
    ph.until(ph.opened.read_text, lambda t: 'exec /usr/lib/osmund/app-env firefox "https://www.osmund.uk/menu?table=4"' in t)
    ph.opened.write_text("")
    ph.thread()
    f.tap(*ph.where("paypa1")["a"])
    s = ph.until(lambda: ph.ask("state"), lambda s: s["sheet"] is not None)
    assert "paypa1.com" in s["sheet"]["note"] and "look like paypal" in s["sheet"]["note"] and "not encrypted" in s["sheet"]["note"], s
    ph.picture("bad-link")
    ph.call("pick", "keep")
    assert ph.opened.read_text() == ""


def number(ph):
    f = ph.finger
    ph.thread()
    # A number fills the keypad and calls nobody
    w = ph.where("07700 900123")
    ph.hold(*w["a"])
    p = ph.until(ph.picked, lambda p: p.get("bar", [""])[0] == "Call")
    assert p["text"] == "07700 900123" and "Add to contacts" in p["bar"] + p["menu"], p
    ph.picture("number")
    ph.tap("Call")
    s = ph.until(lambda: ph.ask("state"), lambda s: s["panel"] == "dialer")
    assert (s["number"], s["tab"], s["calls"]) == ("07700900123", "keypad", ""), s
    ph.picture("keypad")
    ph.hold(240, ph.ask("box", "")[1] if ph.ask("box", "") else 400)
    p = ph.until(ph.picked, lambda p: p.get("text") == "07700900123")
    ph.outside()


def box(ph):
    f = ph.finger
    ph.thread()
    # In a box: cut, paste, typing over what is picked, and an empty one
    ph.call("copy", "old")
    ph.call("set", "Text message", "Bring café £5 or 🍲 stew")
    f.tap(*ph.ask("box", "Text message"))
    time.sleep(0.8)
    ph.hold(*ph.where("café")["a"])
    p = ph.until(ph.picked, lambda p: p.get("text") == "café" and p["bar"])
    assert p["bar"][:3] == ["Cut", "Copy", "Paste"], p
    ph.fits(p)
    ph.picture("box")
    ph.tap("Cut")
    ph.until(lambda: ph.call("text", "Text message"), lambda t: t == "Bring  £5 or 🍲 stew")
    ph.hold(*ph.where("🍲")["a"])
    ph.until(ph.picked, lambda p: p.get("text") == "🍲")
    ph.tap("Paste")
    ph.until(lambda: ph.call("text", "Text message"), lambda t: t == "Bring  £5 or café stew")
    ph.hold(*ph.where("stew")["a"])
    p = ph.until(ph.picked, lambda p: p.get("text") == "stew")
    f.tap(48, p["floor"] + 6 + 46 + 90)                             # A
    t = ph.until(lambda: ph.call("text", "Text message"), lambda t: "stew" not in t)
    assert t.startswith("Bring  £5 or café ") and len(t) == len("Bring  £5 or café ") + 1, t
    ph.call("set", "Text message", "")
    time.sleep(0.3)
    ph.hold(*ph.ask("box", "Text message"))
    p = ph.until(ph.picked, lambda p: p.get("on"))
    assert p["bar"] == ["Paste"], p
    ph.picture("empty-box")
    ph.tap("Paste")
    ph.until(lambda: ph.call("text", "Text message"), lambda t: t == "café")


def password(ph):
    f = ph.finger
    ph.thread()
    # A password is never copied
    ph.call("copy", "old")
    ph.call("join")
    ph.call("set", "Password", "Hunter2 é")
    time.sleep(0.6)
    ph.hold(*ph.ask("box", "Password"))
    p = ph.until(ph.picked, lambda p: p.get("on") and p["phase"] == "")
    assert p["text"] == "Hunter2 é" and set(p["bar"] + p["menu"]) == {"Paste"}, p
    ph.picture("password")


def reading(ph):
    f = ph.finger
    ph.thread()
    # Contacts, and the assistant's answer
    ph.call("person")
    time.sleep(0.6)
    ph.hold(*ph.where("Baker")["a"])
    p = ph.until(ph.picked, lambda p: "Open in maps" in p.get("bar", []))
    ph.fits(p)
    ph.picture("contact")
    ph.outside()
    ph.call("answer", "It's 12 miles, about 25 minutes by car. Leave at 18:40 to be there in time.")
    time.sleep(0.8)
    ph.hold(*ph.where("18:40")["a"])
    p = ph.until(ph.picked, lambda p: "Alarm 18:40" in p.get("bar", []))
    ph.picture("answer")
    ph.tap("Alarm 18:40")
    ph.until(lambda: ph.ask("state"), lambda s: s["panel"] == "clock" and not s["assist"])
    ph.picture("alarm")
    ph.thread()
    ph.hold(*ph.where("questions")["a"])
    ph.until(ph.picked, lambda p: p.get("menu"))
    ph.tap("More")
    ph.tap("Ask OSmund AI")
    ph.until(lambda: ph.ask("state"), lambda s: s["panel"] == "ai" and not s["assist"])
    ph.picture("ask")


def scrolling(ph):
    f = ph.finger
    (ph.tmp / "messages").write_text(json.dumps(MESSAGES * 4 + [(False, "The end of zebra it")] + MESSAGES))
    ph.call("thread")
    was = ph.where("zebra")["a"]
    time.sleep(0.6)
    was = ph.where("zebra")["a"]
    # A finger that starts on words and moves scrolls, and picks nothing, however long it stays
    f.move(100, 600)
    f.button(True)
    ph.slide(100, 600, [(100, 700)])
    time.sleep(0.6)
    f.button(False)
    time.sleep(0.2)
    now = ph.where("zebra")["a"]
    assert now[1] > was[1] + 80 and not ph.picked()["on"], (was, now, ph.picked())
    # With words picked, a drag beside them scrolls and keeps them
    ph.hold(*now)
    before = ph.until(ph.picked, lambda p: p.get("text") == "zebra")
    ph.hold(420, 500, [(420, 460)], rest=0.05)
    after = ph.picked()
    assert after["on"] and after["text"] == "zebra" and after["from"][1] < before["from"][1] - 25, (before, after)
    # A handle at the edge brings the page along
    x, y, h = after["from"]
    ios = ph.style == "ios"
    f.move(x - 8, y - 6 if ios else y + h + 14)
    f.button(True)
    ph.slide(x - 8, y - 6 if ios else y + h + 14, [(20, 130)])
    time.sleep(0.5)
    f.button(False)
    p = ph.until(ph.picked, lambda p: p["phase"] == "")
    assert p["to"][1] > after["to"][1] + 40, (after, p)
    assert p["text"].endswith("zebra") and p["text"].startswith("The end"), p
    ph.outside()
    ph.call("page", "links")
    time.sleep(0.6)
    ph.picture("maps-and-email")


SCENES = (address, words, links, number, box, password, reading, scrolling)


def play(job):
    style, scene, *bins = job
    with tempfile.TemporaryDirectory(prefix="ots", dir="/tmp") as tmp:
        os.chmod(tmp, 0o700)
        tmp = pathlib.Path(tmp)
        ph = None
        try:
            ph = Phone(style, *bins, tmp)
            ph.scene = scene.__name__
            scene(ph)
            asked = [json.loads(q)["cmd"] for q in (tmp / "asked").read_text().splitlines()]
            assert not {"dial", "sms-send", "contact-save"} & set(asked), asked
        except Exception as e:
            log = (tmp / "log").read_text()[-600:] if (tmp / "log").exists() else ""
            return f"{style} {scene.__name__}: {traceback.format_exc(limit=-4)}{log}"
        finally:
            if ph:
                ph.close()
    return ""


def main():
    if len(sys.argv) < 3 or not shutil.which("sway") or not shutil.which("grim"):
        return print("SKIP: picking text needs osmund-shell, osmund-text, sway and grim")
    shell, text = (os.path.abspath(a) for a in sys.argv[1:3])
    keys = os.path.abspath(sys.argv[3]) if len(sys.argv) > 3 and sys.argv[3] else ""
    only = sys.argv[4:]
    jobs = [(s, f, shell, text, keys) for s in styles.STEPS for f in SCENES if not only or s in only or f.__name__ in only]
    # Each has a session of its own, so they needn't wait for each other
    with concurrent.futures.ThreadPoolExecutor(7) as pool:
        bad = [b for b in pool.map(play, jobs) if b]
    print("\n".join(b if os.environ.get("LONG") else b.split("Traceback")[0] + (re.findall(r"line \d+, in (?!until|play).*|AssertionError.*|\w*Error.*", b) or [""])[-1] + str(re.findall(r"line \d+", b)) for b in bad) if bad else f"OK: picking text, {len(jobs)} scenes")
    sys.exit(bool(bad))


if __name__ == "__main__":
    main()

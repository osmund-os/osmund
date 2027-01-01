#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""The phone's Files page in the real phone session, with a real finger and the real Flea engine, in a
compositor nobody sees.

  test-phone-files.py <osmund-shell> <osmund-files> <flea>

Never touches a phone, the desktop or your files: its own home and session folder, and stand-ins for every
helper that could reach hardware, a network or another app. It needs sway and ffmpeg.
PICTURES=folder keeps the pictures it takes on the way.
"""
import importlib.util
import json
import os
import pathlib
import shutil
import subprocess
import sys
import tempfile
import time
import wave

HERE = pathlib.Path(__file__).resolve().parent
REPO = HERE.parents[2]
spec = importlib.util.spec_from_file_location("styles", HERE / "test-phone-styles.py")
styles = importlib.util.module_from_spec(spec)
spec.loader.exec_module(styles)

T, NAV = 44, {"osmund": 52, "ios": 28, "android": 28}
PROBE = """    id: root
    property string lastLink: ""
    property string chosen: ""
    IpcHandler { target: "t"
        function go(p: string): void { root.panel = p; }
        function at(): string { return JSON.stringify(Object.assign({ panel: root.panel, link: root.lastLink, chosen: root.chosen }, filesPanel.probe())); }
        function key(k: string): string { return JSON.stringify(filesPanel.keySpot(k)); }
        function choose(many: bool): void { root.panel = "files"; filesPanel.choosing = { title: "Choose a picture", kinds: ["picture"], many: many }; }
        function names(): string { return JSON.stringify(Object.keys(filesPanel.rows).map(k => k + ":" + filesPanel.rows[k].n)); }
    }
"""
INSIDE = """    function keySpot(k) { const c = keys.cells.find(c => c.id === k); return c ? [c.x + c.w / 2, files.height - keys.height + c.y + c.h / 2, keys.height] : [0, 0, 0]; }
    function probe() { return {
        where: files.where.kind, title: files.title, n: files.count, at: list.at, still: list.still, wrong: files.wrong,
        picking: files.picking, picked: files.pickedCount, which: Object.keys(files.picked).map(k => k.split("/").pop()),
        toast: files.toast, undo: files.toastUndo, sheet: files.sheet ? files.sheet.title : "", small: files.smallCount,
        placing: files.placing !== null, naming: files.naming !== null, sure: files.sure !== null, taken: files.taken !== null, keys: files.typing,
        viewing: files.viewing ? files.viewing.as : "",
        view: { src: viewer.source, part: viewer.part, zoom: viewer.zoom, w: viewer.wide, x: viewer.midX, line: viewer.lines[viewer.lineTop - viewer.lineFrom] || "", top: viewer.lineTop, n: viewer.lineCount, sound: viewer.sound } }; }
"""


def fill(h):
    for d in ("Downloads/Trip to York", "Downloads/Bills", "Pictures/Screenshots", "Documents", "Recordings/Calls"):
        (h / d).mkdir(parents=True)
    colours = [("0x3a5bd9", "0xf2c063"), ("0x2e5e4e", "0xd8e8c5"), ("0xc8102e", "0x040b1c"), ("0x7d8089", "0xf7f5f0"),
               ("0x1fb441", "0x012169"), ("0xe8305a", "0xffd60a"), ("0x64d2ff", "0x1e3e82")]
    made = [subprocess.Popen(["ffmpeg", "-v", "error", "-y", "-f", "lavfi", "-i",
                              f"gradients=s={'1600x1200' if i % 2 else '1200x1600'}:c0={a}:c1={b}:x0=0:y0=0:x1=1200:y1=1200",
                              "-frames:v", "1", str(h / f"Pictures/IMG_20261{i + 100}.jpg")]) for i, (a, b) in enumerate(colours)]
    assert not any(p.wait() for p in made)
    shutil.copy(h / "Pictures/IMG_20261100.jpg", h / "Downloads/beach.jpg")
    for n in ("Boarding pass.pdf", "notes.txt", "holiday \U0001F3D6 plan.md", "it's \"quoted\".txt", "song.mp3", "backup.tar.gz", "clip.mp4"):
        (h / "Downloads" / n).write_text("Hello\n" * 200)
    (h / "Downloads/mystery.xyz").write_bytes(b"\0\1\2")
    (h / "Downloads/Trip to York/ticket.pdf").write_text("x")
    with wave.open(str(h / "Recordings/Calls/Call 2026-12-31 14.02.11.wav"), "wb") as w:
        w.setnchannels(2)
        w.setsampwidth(2)
        w.setframerate(16000)
        w.writeframes(bytes(4 * 16000 * 95))


class Session:
    def __init__(self, tmp, shell, service, flea, name, style):
        self.t, self.shell, self.name, self.style, self.shots = tmp, shell, name, style, 0
        self.h = tmp / "home"
        qs = tmp / "qs"
        shutil.copytree(REPO / "core/ui/quickshell", qs)
        # Helpers that reach hardware answer nothing here, on any machine
        for f in qs.rglob("*.qml"):
            f.write_text(f.read_text().replace("/usr/lib/osmund/", "/nonexistent/"))
        self.f = qs / "phone-session.qml"
        s = self.f.read_text().replace("    id: root\n", PROBE, 1)
        self.f.write_text(s.replace("function openLink(url) {", "function openLink(url) { root.lastLink = url;"))
        self.f.write_text(self.f.read_text().replace("PhoneFiles { id: filesPanel;", 'PhoneFiles { id: filesPanel; onChosen: paths => root.chosen = paths.map(p => p.split("/").pop()).join(",");', 1))
        page = qs / "panels/PhoneFiles.qml"
        page.write_text(page.read_text().replace("    // ---- Where we are\n", INSIDE + "    // ---- Where we are\n", 1))
        conf = self.h / ".config/osmund"
        conf.mkdir(parents=True)
        (conf / "mobile-layout.json").write_text(json.dumps({"layout": style}))
        (conf / "look").write_text("light" if style == "ios" else "dark")
        (tmp / "bin").mkdir()
        stands = {n: f'echo "{n} $*" >> {tmp}/calls; exit 1' for n in (
            "swaymsg", "systemctl", "sudo", "pkill", "fprintd-list", "fprintd-verify", "tailscale", "udisksctl", "xdg-open", "firefox", "nmcli")}
        stands["pw-play"] = f'echo "pw-play $*" >> {tmp}/calls; case "$*" in *-) cat > /dev/null ;; esac; exec sleep 60'
        stands["wl-copy"] = f"cat >> {tmp}/calls"
        for n, text in stands.items():
            (tmp / "bin" / n).write_text(f"#!/bin/sh\n{text}\n")
            (tmp / "bin" / n).chmod(0o755)
        fill(self.h)
        (tmp / "root").mkdir()
        self.env = {"HOME": str(self.h), "USER": "nobody", "PATH": f"{tmp}/bin:/usr/bin:/bin", "XDG_RUNTIME_DIR": str(tmp), "LANG": "en_GB.UTF-8",
                    "OSMUND_FORM": "phone", "OSMUND_PHONE_VIEW": "home", "OSMUND_SHELL_DISPLAY": "direct", "OSMUND_BRAND_DIR": str(REPO / "core/brand"),
                    "OSMUND_FILES_HELPER": service, "OSMUND_FLEA": flea, "OSMUND_FILES_ROOT": str(tmp / "root"),
                    **{f"OSMUND_{n}_HELPER": "/bin/false" for n in ("TELEPHONY", "CLOCK", "ASSISTANT", "CAMERA")}}
        (tmp / "sway.conf").write_text("output HEADLESS-1 mode 1440x3120 scale 3\nxwayland disable\n")
        quiet = {"stdout": subprocess.DEVNULL, "stderr": subprocess.DEVNULL}
        extra = {k: os.environ[k] for k in ("LD_LIBRARY_PATH",) if k in os.environ}
        self.up = [subprocess.Popen([shutil.which("sway"), "-c", str(tmp / "sway.conf")],
                                    env={**self.env, **extra, "WLR_BACKENDS": "headless", "WLR_LIBINPUT_NO_DEVICES": "1", "WLR_RENDERER": "pixman"}, **quiet)]
        try:
            end = time.time() + 10
            while not (names := [p.name for p in tmp.glob("wayland-*") if not p.name.endswith(".lock")]):
                assert time.time() < end, "sway didn't start"
                time.sleep(0.05)
            self.env["WAYLAND_DISPLAY"] = names[0]
            self.up.append(subprocess.Popen([shell, "--enable-processes", "-p", str(self.f)], env=self.env, **quiet))
            self.wait(10, panel="")
            time.sleep(1.5)                                         # the first frames
            self.finger = styles.Finger(str(tmp / names[0]))
        except BaseException:
            self.close()
            raise

    def close(self):
        for p in reversed(self.up):
            p.kill()
            p.wait()

    def cpu(self):
        return int(pathlib.Path(f"/proc/{self.up[1].pid}/schedstat").read_text().split()[0]) / 1e6

    def call(self, *a):
        return subprocess.run([self.shell, "-p", str(self.f), "ipc", "call", "t", *a], env=self.env, capture_output=True, text=True, timeout=20).stdout.strip()

    def at(self):
        try:
            return json.loads(self.call("at"))
        except json.JSONDecodeError:
            return {}

    def wait(self, sec=6, **want):
        end, a = time.time() + sec, {}
        while time.time() < end:
            a = self.at()
            if a and all(v(a.get(k)) if callable(v) else a.get(k) == v for k, v in want.items()):
                return a
            time.sleep(0.04)
        raise AssertionError(f"{self.name}: wanted {list(want)}, got {a}")

    def names(self):
        return json.loads(self.call("names"))

    def row(self, name):
        return next(int(x.split(":")[0]) for x in self.names() if x.split(":", 1)[1] == name)

    def tap(self, x, y):
        self.finger.tap(x, y)
        time.sleep(0.25)

    def hold(self, x, y):
        self.finger.move(x, y)
        self.finger.button(True)
        time.sleep(0.6)
        self.finger.button(False)

    def back(self):
        self.tap(80, 1014)

    def menu(self, n, of):
        """The nth of so many things in a menu"""
        self.tap(200, 1040 - NAV[self.style] - 68 - (24 + 40 + 56 * of) + 52 + 56 * n + 28)

    def type(self, text):
        for c in text:
            x, y, _ = json.loads(self.call("key", "space" if c == " " else c))
            assert x > 0, f"no key for {c}"
            self.finger.tap(x, T + y)
            time.sleep(0.05)

    def save(self):
        """The button beside Cancel, over the keyboard"""
        self.tap(400, 1040 - NAV[self.style] - json.loads(self.call("key", "enter"))[2] - 32)

    def picture(self, what):
        self.shots += 1
        if os.environ.get("PICTURES"):
            time.sleep(0.6)
            for _ in range(8):                                      # sway refuses one now and then
                if subprocess.run(["grim", "-s", "1", f"{os.environ['PICTURES']}/{self.name}-{self.shots:02}-{what}.png"], env=self.env).returncode == 0:
                    return
                time.sleep(0.1)


def row_y(i, crumbs=38):
    return T + 64 + crumbs + 72 * i + 36


def finger(s):
    """A swipe scrolls, a tap opens, only a long hold selects; then delete, undo and looking at files"""
    f, bar, d = s.finger, 1040 - NAV[s.style] - 42, s.h / "Downloads"
    s.call("go", "files")
    s.wait(where="start", title="Files")
    s.picture("start")
    s.tap(*((120, 192) if s.style == "ios" else (360, 146)))
    s.wait(where="folder", n=11)
    s.picture("folder")
    f.swipe(200, 700, 200, 500)
    a = s.wait(still=True)
    assert not a["picking"] and a["viewing"] == "" and a["where"] == "folder", a
    f.swipe(200, 500, 200, 760, rest=0.7)
    assert not s.at()["picking"], "a finger that rests after a swipe selects nothing"
    s.wait(at=0, still=True)
    f.move(200, row_y(2))
    f.button(True)
    time.sleep(0.3)
    assert not s.at()["picking"], "too soon"
    s.wait(picking=True, picked=1)
    for y in range(row_y(2), row_y(5) + 1, 24):
        f.move(200, y)
        time.sleep(0.015)
    s.wait(picked=4)
    f.move(200, row_y(3))
    s.wait(picked=2)
    f.button(False)
    s.wait(picking=True, picked=2)
    s.tap(200, row_y(6))
    s.wait(picked=3)
    s.tap(200, row_y(3))
    s.wait(picked=2)
    s.picture("selecting")
    before = sorted(p.name for p in d.iterdir())
    s.tap(360, bar)
    s.wait(picking=False, n=9, undo=True)
    assert len(list(d.iterdir())) == 9
    s.picture("deleted")
    s.tap(430, 1040 - NAV[s.style] - 42)
    s.wait(n=11, toast="Put back as it was")
    assert sorted(p.name for p in d.iterdir()) == before
    s.tap(200, row_y(9))
    s.wait(viewing="text", view=lambda v: v["line"] == "Hello" and v["n"] == 200)
    f.swipe(240, 800, 240, 300)
    s.wait(view=lambda v: v["top"] > 15 and v["line"] == "Hello")
    s.picture("text")
    s.tap(30, T + 32)
    s.wait(viewing="", where="folder")
    s.tap(200, row_y(3))
    s.wait(viewing="picture", view=lambda v: v["src"] != "" and abs(v["w"] - 480) < 1)
    s.picture("picture")
    f.tap(240, 520)
    f.tap(240, 520)
    s.wait(view=lambda v: v["zoom"] >= 2.5 and v["part"] != "")
    f.swipe(300, 600, 150, 500)
    s.wait(view=lambda v: v["x"] > 0.55 and v["part"] != "")
    s.picture("bigger")
    s.tap(30, T + 32)
    s.wait(viewing="")
    s.tap(200, row_y(8))
    s.wait(sheet="Nothing on this phone can open .xyz files yet")
    s.tap(240, 300)
    s.wait(sheet="")
    s.tap(200, row_y(4))
    s.wait(panel="", link=lambda u: u.endswith("/Downloads/Boarding%20pass.pdf"))
    s.call("go", "files")
    s.wait(where="folder", n=11)


def around(s):
    """Grid, sorting, the next picture, search, settings, Recent, and Back one step at a time"""
    f = s.finger
    s.call("go", "files")
    s.wait(where="start")
    s.tap(120, 234)
    s.wait(title="Pictures", n=8)
    s.tap(450, T + 32)
    s.wait(sheet="Pictures")
    s.menu(2, 5)
    s.wait(small=lambda n: n >= 7, sheet="")
    s.picture("grid")
    s.tap(450, T + 32)
    s.menu(3, 5)
    s.wait(sheet="Sort by")
    s.menu(1, 4)
    s.wait(sheet="")
    s.tap(240, T + 192)
    first = s.wait(viewing="picture", view=lambda v: v["src"] != "")["view"]["src"]
    f.swipe(400, 500, 80, 510)
    s.wait(view=lambda v: v["src"] not in ("", first))
    s.back()
    s.wait(viewing="")
    s.hold(240, 300)
    s.wait(picking=True)
    s.back()
    s.wait(picking=False, where="folder")
    s.back()
    s.wait(where="start", panel="files")
    s.back()
    s.wait(panel="")
    s.call("go", "files")
    s.wait(where="start")
    s.tap(400, T + 32)
    s.wait(keys=True)
    s.type("holiday")
    s.wait(where="search", n=1)
    s.picture("search")
    s.back()
    s.wait(where="start", keys=False)
    s.tap(450, T + 32)
    s.wait(sheet="Files")
    s.menu(0, 1)
    s.wait(where="settings")
    s.tap(400, T + 100)
    time.sleep(0.4)
    s.picture("settings")
    s.tap(240, T + 220)
    s.wait(title="System", n=lambda n: n > 10)
    s.back()
    s.wait(where="settings")
    s.tap(400, T + 100)
    s.back()
    s.wait(where="start")
    s.tap(120, 146)
    s.wait(where="recent", n=lambda n: n > 15)
    s.picture("recent")


def changing(s):
    """New folder, rename, a copy whose name is taken, the Trash, and a call recording"""
    bar, d, p = 1040 - 52 - 42, s.h / "Downloads", s.h / "Pictures"
    s.call("go", "files")
    s.wait(where="start")
    s.tap(360, 146)
    s.wait(where="folder", n=11)
    s.tap(450, T + 32)
    s.wait(sheet="Downloads")
    s.menu(0, 5)
    s.wait(naming=True)
    s.type("york map")
    s.picture("naming")
    s.save()
    s.wait(n=12, naming=False, toast=lambda t: t.lower() == "“york map” is made")
    assert (d / "York map").is_dir() or (d / "York Map").is_dir()
    s.hold(200, row_y(4))
    s.wait(picked=1, which=["beach.jpg"])
    s.tap(280, bar)
    s.wait(naming=True)
    s.type("x")
    s.save()
    s.wait(toast="It is now called “beachx.jpg”")
    assert (d / "beachx.jpg").exists(), "typing goes before the dot"
    (p / "notes.txt").write_text("old")
    # Low on the screen: a finger that hasn't moved doesn't scroll
    s.hold(200, row_y(s.row("notes.txt")))
    s.wait(picked=1, which=["notes.txt"])
    s.tap(120, bar)
    s.wait(placing=True)
    s.picture("placing")
    s.tap(30, T + 95)
    s.wait(title="Phone", n=lambda n: n > 0)
    s.tap(200, row_y(s.row("Pictures"), 0))
    s.wait(title="Pictures")
    s.tap(320, bar)
    s.wait(taken=True)
    s.picture("taken")
    s.menu(0, 4)
    s.wait(taken=False, toast="“notes.txt” copied to Pictures")
    assert (p / "notes.txt").read_text() == "old" and (p / "notes copy.txt").exists()
    s.hold(200, row_y(0))
    s.wait(picked=1)
    s.tap(360, bar)
    s.wait(toast="“Screenshots” is in the Trash")
    while s.at().get("where") != "start":
        s.back()
    time.sleep(0.3)
    s.tap(200, 486)
    s.wait(where="trash", n=1)
    s.tap(450, T + 32)
    s.wait(sheet="Trash")
    s.menu(1, 2)
    s.wait(sure=True)
    s.picture("sure")
    s.tap(100, 948)
    s.wait(sure=False, n=1)
    s.tap(200, row_y(0, 0))
    s.wait(sheet="Screenshots")
    s.menu(0, 2)
    s.wait(n=0, toast="It is back where it was")
    s.back()
    s.wait(where="start")
    s.tap(360, 234)
    s.wait(title="Recordings", n=1)
    s.tap(200, row_y(0))
    s.wait(title="Calls", n=1)
    s.tap(200, row_y(0))
    s.wait(viewing="sound", view=lambda v: v["sound"] and v["sound"]["on"] and v["sound"]["length"] == 95)
    s.picture("sound")
    s.tap(240, 730)
    s.wait(view=lambda v: 45 < v["sound"]["at"] < 52 and v["sound"]["on"])
    s.tap(240, 838)
    s.wait(view=lambda v: not v["sound"]["on"])
    assert "pw-play --raw --rate 16000 --channels 2 --format s16 -" in (s.t / "calls").read_text()
    s.back()
    s.wait(viewing="")


def many(s):
    """Five thousand files cost what fifty do, and a folder that changes keeps its place"""
    f, d, cost = s.finger, s.h / "Downloads", {}
    for name, n in (("few", 50), ("many", 5000)):
        (d / name).mkdir()
        for i in range(n):
            (d / name / f"photo {i:04}.txt").touch()
    closed = d / "aclosed"
    closed.mkdir(mode=0)
    s.call("go", "files")
    s.wait(where="start")
    s.tap(360, 146)
    s.wait(where="folder", n=14)
    if os.geteuid() != 0:
        s.tap(200, row_y(s.row("aclosed")))
        s.wait(wrong="You don't have permission to open this folder")
        s.back()
        s.wait(n=14, wrong="")
    for name, n in (("few", 50), ("many", 5000)):
        s.tap(200, row_y(s.row(name)))
        s.wait(title=name, n=n)
        time.sleep(0.6)
        f.move(240, 900)
        time.sleep(0.2)
        used = s.cpu()
        f.button(True)
        for q in range(100):
            f.move(240, 900 - q * 7)
            time.sleep(0.016)
        time.sleep(0.1)
        cost[n] = (s.cpu() - used) / 100
        f.button(False)
        s.wait(still=True)
        if n == 50:
            s.back()
            s.wait(title="Downloads", n=14)
    print(f"a scroll step: {cost[50]:.1f} ms of processor time with 50 files, {cost[5000]:.1f} ms with 5000")
    assert cost[5000] < cost[50] * 1.6 + 1, cost
    before = s.at()["at"]
    for _ in range(4):
        f.swipe(240, 850, 240, 250)
        time.sleep(0.25)
    a = s.wait(still=True)
    assert a["at"] > before + 4 * 600, "it runs on when thrown"
    f.swipe(240, 800, 240, 760, rest=0.2)
    f.swipe(476, 206, 476, 900)                                     # the handle
    a = s.wait(still=True, at=lambda v: v > 300000)
    time.sleep(0.5)
    i = int(a["at"] // 72) + 3
    assert f"{i}:photo {i:04}.txt" in s.names(), i
    s.hold(200, 500)
    a = s.wait(picked=1)
    (d / "many/photo 0000.txt").unlink()
    b = s.wait(n=4999, picked=1)
    assert abs(a["at"] - b["at"]) < 200, "the place is kept"
    (d / "many" / a["which"][0]).unlink()
    s.wait(n=4998, picking=False)
    s.back()
    s.wait(title="Downloads", n=14)
    f.move(240, 300)
    f.button(True)
    for q in range(16):
        f.move(240, 300 + q * 12)
        time.sleep(0.02)
    assert s.at()["at"] < -64
    f.button(False)
    s.wait(at=0, still=True, n=14)
    closed.chmod(0o755)


def choosing(s):
    """Another panel asks for a picture: only pictures can be chosen, one or several"""
    s.call("choose", "false")
    s.wait(where="start", title="Choose a picture")
    s.tap(360, 146)
    s.wait(title="Downloads", n=11)
    s.picture("choosing")
    s.tap(200, row_y(9))
    s.hold(200, row_y(9))
    a = s.at()
    assert a["chosen"] == "" and a["viewing"] == "" and not a["picking"], a
    s.tap(200, row_y(3))
    s.wait(chosen="beach.jpg")
    s.call("choose", "true")
    s.wait(where="start")
    s.tap(120, 234)
    s.wait(title="Pictures", n=8)
    s.finger.move(200, row_y(1))
    s.finger.button(True)
    time.sleep(0.6)
    s.finger.move(200, row_y(2))
    s.finger.move(200, row_y(3))
    s.wait(picked=3)
    s.finger.button(False)
    s.tap(240, 1040 - 52 - 42)
    s.wait(chosen="IMG_20261100.jpg,IMG_20261101.jpg,IMG_20261102.jpg", picking=False)
    s.back()
    s.wait(where="start", panel="files")
    s.back()
    s.wait(panel="")


PARTS = {"choosing": (choosing, "osmund"), "osmund": (finger, "osmund"), "ios": (finger, "ios"), "android": (finger, "android"),
         "around": (around, "osmund"), "changing": (changing, "osmund"), "many": (many, "osmund")}

if __name__ == "__main__":
    if len(sys.argv) == 5:
        part, style = PARTS[sys.argv[4]]
        with tempfile.TemporaryDirectory(prefix="ofs", dir="/tmp") as tmp:
            os.chmod(tmp, 0o700)
            s = Session(pathlib.Path(tmp), *sys.argv[1:5], style)
            try:
                part(s)
            except AssertionError:
                s.picture("fail")
                raise
            finally:
                s.close()
        print(f"OK: {sys.argv[4]}: {part.__doc__}")
        sys.exit()
    if len(sys.argv) != 4 or not shutil.which("sway") or not shutil.which("ffmpeg"):
        print("SKIP: Files needs osmund-shell, osmund-files, flea, sway and ffmpeg")
        sys.exit()
    # Each has a session of its own, so they run side by side
    runs = [subprocess.Popen([sys.executable, __file__, *map(os.path.abspath, sys.argv[1:4]), name]) for name in PARTS]
    sys.exit(max(p.wait() for p in runs))

#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""The phone's three styles, moved around in with a real finger, in a compositor nobody sees.

  test-phone-styles.py [osmund-shell binary]

Never touches a phone or the desktop: its own home, its own session folder, and stand-ins for every
helper that could reach hardware. It needs sway, the phone's compositor, and the shell; without them only the settings helper is checked.
PICTURES=folder keeps a picture after every step.
"""
import json
import os
import pathlib
import shutil
import socket
import struct
import subprocess
import sys
import tempfile
import time

REPO = pathlib.Path(__file__).resolve().parents[3]
HELPER = REPO / "os/mobile/rootfs-overlay/usr/lib/osmund/mobile-layout"
W, H = 480, 1040
PROBE = """    IpcHandler { target: "t"
        function at(): string { return (root.locked ? "locked" : root.panel === "" ? "home" : root.panel === "settings" && settingsPanel.page !== "root" ? settingsPanel.page : root.panel) + (menuPanel.typing ? "+keys" : ""); }
        function go(p: string): void { root.panel = p; }
        function home(): string { return home.describe(); }
        function pick(id: string): void { home.grid.menu.choose(id); }
        function screens(what: string): string { const s = home.grid.screens; if (what === "later") s.move(1); else if (what === "remove") s.remove(false); else if (what === "sure") s.remove(true); return s.describe(); }
        function size(what: string): string { const s = home.grid.sizes; if (what === "keep") s.keep(); else if (what !== "") s.choose(Number(what)); return home.grid.across + "x" + home.grid.rows + (s.visible ? ", trying" : ""); }
        function widget(id: string): bool { return home.grid.addWidget(id); }
        function back(): void { root.goBack(); }
        function found(): string { return String(menuPanel.rows.length) + " " + menuPanel.typed; }
    }
"""


class Finger:
    """One pointer, over the Wayland wire."""

    def __init__(self, path):
        self.s = socket.socket(socket.AF_UNIX)
        self.s.connect(path)
        self.send(1, 1, struct.pack("<I", 2))                       # get_registry
        self.send(1, 0, struct.pack("<I", 3))                       # sync
        buf, names = b"", {}
        while True:
            buf += self.s.recv(65536)
            done = False
            while len(buf) >= 8:
                obj, word = struct.unpack("<II", buf[:8])
                size, op = word >> 16, word & 0xFFFF
                if len(buf) < size:
                    break
                body, buf = buf[8:size], buf[size:]
                if obj == 2 and op == 0:
                    name, n = struct.unpack("<II", body[:8])
                    names[body[8:8 + n - 1].decode()] = name
                done |= obj == 3
            if done:
                break
        kind = b"zwlr_virtual_pointer_manager_v1\0"
        self.send(2, 0, struct.pack("<II", names[kind[:-1].decode()], len(kind)) + kind.ljust((len(kind) + 3) // 4 * 4, b"\0") + struct.pack("<II", 1, 4))
        self.send(4, 0, struct.pack("<II", 0, 5))                   # create_virtual_pointer

    def send(self, obj, op, body=b""):
        self.s.sendall(struct.pack("<II", obj, (len(body) + 8) << 16 | op) + body)

    def move(self, x, y):
        self.send(5, 1, struct.pack("<IIIII", int(time.monotonic() * 1000) & 0xFFFFFFFF, int(x), int(y), W, H))
        self.send(5, 4)

    def button(self, down):
        self.send(5, 2, struct.pack("<III", int(time.monotonic() * 1000) & 0xFFFFFFFF, 0x110, int(down)))
        self.send(5, 4)

    def swipe(self, x, y, to_x, to_y, rest=0.0):
        self.move(x, y)
        time.sleep(0.05)
        self.button(True)
        for k in range(1, 7):
            time.sleep(0.02)
            self.move(x + (to_x - x) * k / 6, y + (to_y - y) * k / 6)
        time.sleep(rest)
        self.button(False)

    def tap(self, x, y):
        self.swipe(x, y, x, y)

    def pick_up(self, x, y):
        """Holds until the menu is there, then the tile comes along."""
        self.move(x, y)
        time.sleep(0.05)
        self.button(True)
        time.sleep(0.7)

    def carry(self, x, y, to_x, to_y):
        for k in range(1, 13):
            self.move(x + (to_x - x) * k / 12, y + (to_y - y) * k / 12)
            time.sleep(0.015)

    def drag(self, start, end, rest=0.1):
        self.pick_up(*start)
        self.carry(*start, *end)
        time.sleep(rest)
        self.button(False)


def check_helper():
    with tempfile.TemporaryDirectory() as home:
        run = lambda *a: subprocess.run([sys.executable, HELPER, *a], env={"HOME": home}, capture_output=True, text=True)
        said = lambda *a: {k: v for k, v in json.loads(run(*a).stdout).items() if k in ("layout", "nav")}
        assert said("status") == {"layout": "osmund", "nav": "auto"}
        assert said("set", "ios") == {"layout": "ios", "nav": "auto"}
        assert said("nav", "buttons") == {"layout": "ios", "nav": "buttons"}
        assert said("status") == {"layout": "ios", "nav": "buttons"}
        assert said("set", "android") == {"layout": "android", "nav": "auto"}, "a new style brings its own way of moving"
        assert run("set", "windows").returncode == 2 and said("status")["layout"] == "android"
        (pathlib.Path(home) / ".config/osmund/mobile-layout.json").write_text("[1]")
        assert said("status") == {"layout": "osmund", "nav": "auto"}, "a broken file is the usual look"


# What a finger does, and where that leads. Bars: 44 at the top; 28 at the bottom with swipes, 52 with buttons.
UP, LONG = (240, 1026, 240, 930), (240, 1026, 240, 620)
STEPS = {
    "ios": [("swipe left: App Library", (400, 640, 160, 640), "apps"), ("line up: home", UP, "home"),
            ("swipe down: search", (240, 560, 240, 760), "menu+keys"), ("line up: home", UP, "home"),
            ("swipe up on home: nothing", (240, 760, 240, 560), "home"),
            ("pull from the top", (400, 20, 400, 300), "shade"), ("tap outside", (240, 900), "home"),
            ("first app in the dock", (75, 955), "dialer"), ("in from the left: back", (4, 500, 160, 500), "home"),
            ("line far up: open apps", LONG, "recents"), ("line up: home", UP, "home"),
            ("Settings", (297, 296), "settings"), ("Display", (240, 236), "display"),
            ("in from the left: back a page", (4, 500, 160, 500), "settings"), ("and again", (4, 500, 160, 500), "home")],
    "android": [("swipe up: every app", (240, 560, 240, 300), "apps"), ("in from the right: back", (476, 500, 300, 500), "home"),
                ("search box", (240, 962), "menu+keys"), ("back: keys first", (476, 400, 300, 400), "menu"), ("line up: home", UP, "home"),
                ("pull from the top", (240, 20, 240, 300), "shade"), ("swipe it up", (240, 900, 240, 600), "home"),
                ("first app in the dock", (57, 885), "dialer"), ("in from the left: back", (4, 500, 160, 500), "home"),
                ("up and rest: open apps", (*UP[:3], 880, 0.5), "recents"), ("line up: home", UP, "home")],
    "osmund": [("swipe up: every app", (240, 480, 240, 260), "apps"), ("Home button", (240, 1014), "home"),
               ("search box", (240, 940), "menu+keys"), ("Back: keys first", (80, 1014), "menu"), ("Back", (80, 1014), "home"),
               ("pull from the top", (240, 20, 240, 300), "shade"), ("Home button", (240, 1014), "home"),
               ("open apps button", (400, 1014), "recents"), ("the same again", (400, 1014), "home"),
               ("no side swipe with buttons", (4, 300, 160, 300), "home")],
}


# Where a cell of home is, and where the places in the dock are
CELLS = {"osmund": (4, 98, 112), "ios": (4, 52, 112), "android": (5, 52, 100)}
DOCK = {"ios": 954, "android": 885}


def cell(style, x, y):
    columns, top, high = CELLS[style]
    return round(12 + (x + 0.5) * 456 / columns), round(top + (y + 0.4) * high)


def arrange(style, finger, call, saved):
    """Moves things about on home the way a hand does, and looks at what home says it holds."""
    def home():
        text = call("home")
        tiles = dict(reversed(t.rsplit("@", 1)) for t in text.split("; ") if "@" in t)
        return {k.split(" ")[0]: v for k, v in tiles.items()}, next((t[5:].split(",") for t in text.split("; ") if t.startswith("dock:")), []), text.split("; menu ")[1]

    def until(what, check):
        end = time.time() + 4
        while not check(*(now := home())):
            assert time.time() < end, f"{style}: {what}: {now}"
            time.sleep(0.1)
        time.sleep(0.3)
        return now

    tiles, dock, _ = until("home at first", lambda t, d, m: len(t) > 4)
    low = max(int(k.split(",")[2]) for k, t in tiles.items() if t.startswith("app:"))
    a, b = [k for k in sorted(tiles) if int(k.split(",")[2]) == low][:2]
    (ax, ay), (bx, by) = [tuple(map(int, k.split(",")[1:])) for k in (a, b)]
    free = next(((x, y) for y in range(low + 1 if style == "ios" else 0, 7) for x in range(CELLS[style][0]) if (x, y) not in taken(call("home"))), None)

    # Back while a tile is in the hand: it stays where it was, and no page opens
    finger.pick_up(*cell(style, ax, ay))
    until("the menu of a held app", lambda t, d, m: m.startswith("Open"))
    finger.carry(*cell(style, ax, ay), 240, 500)
    call("back")
    finger.carry(240, 500, 240, 200)
    finger.button(False)
    assert until("Back during a drag", lambda t, d, m: m == "closed")[0] == tiles and call("at") == "home", f"{style}: Back during a drag moved something"

    if free:
        finger.drag(cell(style, ax, ay), cell(style, *free))
        until("moved to a free place", lambda t, d, m: t.get(f"0,{free[0]},{free[1]}") == tiles[a] and a not in t)
        finger.drag(cell(style, *free), cell(style, ax, ay))
        until("and back", lambda t, d, m: t == tiles)
    # Onto another app: a folder, which opens, and from which one is taken out
    finger.drag(cell(style, ax, ay), cell(style, bx, by))
    until("a folder", lambda t, d, m: t.get(b, "").startswith("folder:") and a not in t)
    assert call("at") == "home"
    if dock:
        first = dock[0]
        wide = 456 / len(dock)
        # Full: takes no more. One out makes room
        finger.drag((round(12 + wide / 2), DOCK[style]), cell(style, ax, ay))
        until("out of the dock", lambda t, d, m: first not in d and a in t)
        finger.drag(cell(style, ax, ay), (round(12 + wide / 2), DOCK[style]))
        until("into the dock", lambda t, d, m: first in d and a not in t)
    # An empty place
    x, y = cell(style, ax, ay)
    finger.pick_up(x, y)
    finger.button(False)
    until("the menu of an empty place", lambda t, d, m: m == "Add apps; Widgets; Add a screen; All screens; Grid size; Settings; Put the usual apps back")
    call("back")
    until("Back closes it", lambda t, d, m: m == "closed")
    # So does a tap beside the grid, where the clock or the status bar is
    finger.pick_up(x, y)
    finger.button(False)
    until("the menu once more", lambda t, d, m: m.startswith("Add apps"))
    finger.tap(240, 60)
    until("a tap beside the grid closes it", lambda t, d, m: m == "closed")
    assert call("at") == "home", f"{style}: the tap that closed the menu did something else too"
    sizes_and_screens(style, finger, call, until, free)
    kept = json.loads(saved.read_text())
    assert kept["schema"] == "osmund.home-grid/v1" and any(i["kind"] == "folder" for i in kept["phone"]["screens"][style]["items"]), kept


def sizes_and_screens(style, finger, call, until, free):
    """A tile gets bigger by its handle, the grid gets another size, and screens come and go."""
    def says(what, *parts):
        return until(what, lambda t, d, m: all(p in call("home") for p in parts))

    names = lambda: sorted(t.rsplit("@", 1)[0] for t in call("home").split("; ") if "@" in t)
    columns, top, high = CELLS[style]
    # An app pulled wider by the handle on its right
    fx, fy = free
    app = next(t.rsplit("@", 1) for t in call("home").split("; ") if t.startswith("app:") and "@0," in t)
    x, y = map(int, app[1].split(" ")[0].split(",")[1:])
    finger.drag(cell(style, x, y), cell(style, fx, fy))
    says("an app in a free place", f"{app[0]}@0,{fx},{fy} 1x1")
    finger.pick_up(*cell(style, fx, fy))
    finger.button(False)
    until("its menu", lambda t, d, m: m.startswith("Open"))
    edge, middle, wide = round(12 + (fx + 1) * 456 / columns) - 2, round(top + (fy + 0.5) * high), round(456 / columns)
    finger.swipe(edge, middle, edge + wide, middle)
    says("twice as wide", f"{app[0]}@0,{fx},{fy} 2x1")
    finger.swipe(edge + wide, middle, edge, middle)
    says("and back", f"{app[0]}@0,{fx},{fy} 1x1")
    call("back")
    # Another grid: shown at once, back with Back, kept when asked, and nothing lost
    before, all_there = call("home"), names()
    spot = next((x, y) for y in range(6, -1, -1) for x in range(columns) if (x, y) not in taken(before))
    hold = lambda: (finger.pick_up(*cell(style, *spot)), finger.button(False), until("the menu of an empty place", lambda t, d, m: m.startswith("Add apps")))
    hold()
    call("pick", "grids")
    usual = call("size", "")
    call("size", "0")
    assert call("size", "") not in (usual, usual.split(",")[0]) and call("size", "").endswith("trying"), f"{style}: no other grid: {call('size', '')}"
    assert names() == all_there, f"{style}: another grid lost something: {names()}"
    call("back")
    assert call("home") == before, f"{style}: Back didn't bring the old grid back: {call('home')}"
    hold()
    call("pick", "grids")
    call("size", "3")
    call("size", "keep")
    other = call("size", "")
    assert other != usual.split(",")[0] and "trying" not in other and names() == all_there, f"{style}: kept {other}: {names()}"
    call("pick", "grids")
    call("size", str(next(n for n in range(12) if call("size", str(n)).startswith(usual.split(",")[0]))))
    call("size", "keep")
    assert call("size", "") == usual.split(",")[0] and names() == all_there, f"{style}: and back: {call('size', '')}"
    # A new screen, gone when it's left empty and there to stay with something on it. The everyday apps have the second
    hold()
    call("pick", "screen")
    says("a new screen", "page 3 of 3")
    call("widget", "battery")
    says("a widget on it", "widget:Battery@2,0,0 1x1", "page 3 of 3")
    hold_at = cell(style, columns - 1, 3)
    finger.pick_up(*hold_at)
    finger.button(False)
    until("its menu", lambda t, d, m: m.startswith("Add apps"))
    call("pick", "screens")
    assert call("screens", "") == "screen 3 of 3"
    call("screens", "remove")
    assert call("screens", "") == "screen 3 of 3, asking", f"{style}: a screen with something on it has to be asked about"
    call("screens", "sure")
    says("the screen is gone", "page 2 of 2")
    call("back")
    assert names() == all_there, f"{style}: the screens lost something: {names()}"


def taken(text):
    """The cells of the first page that something is on."""
    out = set()
    for t in text.split("; "):
        if "@" in t:
            place, size = t.rsplit("@", 1)[1].split(" ")
            page, x, y = map(int, place.split(","))
            w, h = map(int, size.split("x"))
            out |= {(x + i, y + k) for i in range(w) for k in range(h) if page == 0}
    return out


def drive(style, shell):
    with tempfile.TemporaryDirectory(prefix="ops", dir="/tmp") as tmp:
        os.chmod(tmp, 0o700)
        tmp = pathlib.Path(tmp)
        qs = tmp / "core/ui/quickshell"
        shutil.copytree(REPO / "core/ui/quickshell", qs)
        # Helpers that reach hardware answer nothing here, on any machine
        for f in qs.rglob("*.qml"):
            f.write_text(f.read_text().replace("/usr/lib/osmund/", "/nonexistent/"))
        f = qs / "phone-session.qml"
        s = f.read_text()
        s = s.replace("    id: root\n", "    id: root\n" + PROBE, 1)
        f.write_text(s)
        (tmp / "bin").mkdir()
        for name in ("swaymsg", "systemctl", "sudo", "pkill", "fprintd-list", "fprintd-verify"):
            (tmp / "bin" / name).write_text("#!/bin/sh\nexit 1\n")
            (tmp / "bin" / name).chmod(0o755)
        (tmp / ".config/osmund").mkdir(parents=True)
        (tmp / ".config/osmund/mobile-layout.json").write_text(json.dumps({"layout": style}))
        env = {"HOME": str(tmp), "USER": "nobody", "PATH": f"{tmp}/bin:/usr/bin:/bin", "XDG_RUNTIME_DIR": str(tmp), "LANG": "en_GB.UTF-8",
               "OSMUND_FORM": "phone", "OSMUND_PHONE_VIEW": "home", "OSMUND_SHELL_DISPLAY": "direct", "OSMUND_BRAND_DIR": str(REPO / "core/brand"),
               "OSMUND_TELEPHONY_HELPER": "/bin/false", "OSMUND_CLOCK_HELPER": "/bin/false"}
        quiet = {"stdout": subprocess.DEVNULL, "stderr": subprocess.DEVNULL, "env": env}
        (tmp / "sway.conf").write_text(f"output HEADLESS-1 mode {W * 3}x{H * 3} scale 3\nxwayland disable\n")
        env.update(WLR_BACKENDS="headless", WLR_LIBINPUT_NO_DEVICES="1", WLR_RENDERER="pixman")
        up = [subprocess.Popen([shutil.which("sway"), "-c", str(tmp / "sway.conf")], **quiet)]
        call = lambda *a: subprocess.run([shell, "-p", str(f), "ipc", "call", "t", *a], env=env, capture_output=True, text=True, timeout=20).stdout.strip()

        def wait_for(want, what, most=5):
            end, got = time.time() + most, ""
            while time.time() < end:
                got = call("at")
                if got == want:
                    time.sleep(0.12)                                # and stays there
                    got = call("at")
                    if got == want:
                        return
                time.sleep(0.05)
            raise AssertionError(f"{style}: {what}: wanted {want!r}, got {got!r}")

        try:
            while not (names := [p.name for p in tmp.glob("wayland-*") if not p.name.endswith(".lock")]):
                time.sleep(0.05)
            env["WAYLAND_DISPLAY"] = names[0]
            up.append(subprocess.Popen([shell, "--enable-processes", "-p", str(f)], **quiet))
            wait_for("home", "start", 30)                         # a busy machine takes its time
            time.sleep(1.5)                                         # the first frames
            finger = Finger(str(tmp / names[0]))
            for what, way, want in STEPS[style]:
                finger.tap(*way) if len(way) == 2 else finger.swipe(*way)
                wait_for(want, what)
                time.sleep(0.25)
                if os.environ.get("PICTURES"):
                    name = f"{style}-{STEPS[style].index((what, way, want)):02}-{want}.png"
                    for _ in range(8):                              # sway refuses one now and then
                        if subprocess.run(["grim", "-s", "1", str(pathlib.Path(os.environ["PICTURES"]) / name)], env=env).returncode == 0:
                            break
                        time.sleep(0.1)
            arrange(style, finger, call, tmp / ".config/osmund/home-grid.json")
        finally:
            for p in reversed(up):
                p.kill()
                p.wait()
    print(f"OK: {style}: {len(STEPS[style])} taps and swipes, and home rearranged")


if __name__ == "__main__":
    if len(sys.argv) > 2:
        drive(sys.argv[2], sys.argv[1])
        sys.exit()
    check_helper()
    print("OK: mobile-layout")
    shell = sys.argv[1] if len(sys.argv) > 1 else shutil.which("osmund-shell")
    if not shell or not shutil.which("sway"):
        print("SKIP: swipes need sway and osmund-shell")
        sys.exit()
    # Each style has its own session, so they run side by side
    runs = [subprocess.Popen([sys.executable, __file__, os.path.abspath(shell), style]) for style in STEPS]
    sys.exit(max(p.wait() for p in runs))

#!/usr/bin/env python3
"""osmund-screen-damage: trying, keeping and going back, with a stand-in Hyprland and a stand-in calculation.
The calculation itself is tested in osmund-core, and its JSON in osmund-linux."""
import json
import os
import pathlib
import subprocess
import tempfile
import time
import unittest

TOOL = pathlib.Path(__file__).resolve().parents[1] / "overlay/usr/local/bin/osmund-screen-damage"

HYPRCTL = r'''#!/usr/bin/env python3
import json, os, sys
state = os.environ["FAKE_STATE"]
r = json.load(open(state)) if os.path.exists(state) else [0, 0, 0, 0]
if sys.argv[1] == "keyword":
    f = sys.argv[3].split(",")
    if f[1] == "addreserved" and not os.path.exists(state + ".deaf"):
        t, b, l, rr = map(int, f[2:6]); json.dump([l, t + 24, rr, b], open(state, "w"))
    print("ok")
else:
    print(json.dumps([{"name": "eDP-1", "description": "BOE", "focused": True, "width": 1920, "height": 1200, "scale": 1.25,
                       "transform": 0, "x": 0, "y": 0, "refreshRate": 60, "reserved": r}]))
'''
# A strip along the left is all these tests mark
LINUX = r'''#!/usr/bin/env python3
import json, sys
w, h = int(sys.argv[4]), int(sys.argv[5]); d = json.load(sys.stdin)["displays"][0]
left = max([z["x"] + z["width"] for z in d.get("dead_zones") or []] + [(d.get("insets") or {}).get("left", 0)]) if d.get("enabled", True) else 0
small = w - left < 320; left = 0 if small else left
print(json.dumps({"rect": {"x": left, "y": 0, "width": w - left, "height": h}, "insets": {"top": 0, "bottom": 0, "left": left, "right": 0},
                  "kept": [], "clamped": small}))
'''


def strip(width):
    return json.dumps({"dead_zones": [{"x": 0, "y": 0, "width": width, "height": 960}]})


class ScreenDamage(unittest.TestCase):
    def setUp(self):
        self._t = tempfile.TemporaryDirectory()
        self.addCleanup(self._t.cleanup)
        self.t = pathlib.Path(self._t.name)
        self.file = self.t / "osmund/display-safe-areas.json"
        bin_dir = self.t / "bin"
        bin_dir.mkdir()
        for name, body in (("hyprctl", HYPRCTL), ("osmund-linux", LINUX), ("systemd-run", "#!/bin/sh\nexit 1\n")):
            (bin_dir / name).write_text(body)
            (bin_dir / name).chmod(0o755)
        self.env = {"PATH": f"{bin_dir}:/usr/bin:/bin", "HOME": str(self.t), "XDG_CONFIG_HOME": str(self.t), "XDG_RUNTIME_DIR": str(self.t),
                    "HYPRLAND_INSTANCE_SIGNATURE": "x", "FAKE_STATE": str(self.t / "state"), "OSMUND_LINUX_BIN": str(bin_dir / "osmund-linux")}

    def run_tool(self, *args, code=0):
        r = subprocess.run([str(TOOL), *args], env=self.env, capture_output=True, text=True, timeout=60)
        self.assertEqual(r.returncode, code, r.stderr)
        return r

    def left(self):
        return json.loads((self.t / "state").read_text())[0] if (self.t / "state").exists() else 0

    def store(self):
        return json.loads(self.file.read_text())

    def test_what_is_tried_ends_by_itself_and_never_counts_as_kept(self):
        self.run_tool("try", "eDP-1", "1536", "960", strip(150), "--seconds", "3")
        self.assertEqual(self.left(), 150)
        self.assertEqual(self.store()["monitors"], {})
        self.assertIn("until", self.store()["displays"][0]["trying"])
        for _ in range(100):
            if self.left() == 0:
                break
            time.sleep(0.2)
        self.assertEqual(self.left(), 0)
        self.run_tool("keep", "eDP-1", code=1)

    def test_keep_toggle_reset_and_what_other_programs_wrote(self):
        self.file.parent.mkdir()
        self.file.write_text(json.dumps({"version": 1, "theirs": 7, "monitors": {"DP-3": {"left": 9}},
                                         "displays": [{"output": "eDP-1", "note": "keep me", "insets": {}}]}))
        self.run_tool("try", "eDP-1", "1536", "960", strip(150), "--seconds", "60")
        self.run_tool("keep", "eDP-1")
        s = self.store()
        self.assertEqual((s["theirs"], s["monitors"]["DP-3"], s["monitors"]["eDP-1"]["left"]), (7, {"left": 9}, 150))
        self.assertEqual(s["displays"][0]["note"], "keep me")
        self.assertNotIn("trying", s["displays"][0])
        self.assertIn("addreserved, 0, 0, 150, 0", (self.t / "hypr/monitors.conf").read_text())
        # 75 logical pixels to the right of the middle, in real pixels at 1.25x
        place = self.t / "osmund/lock-place.conf"
        self.assertIn("$lock_x = 94\n$lock_y = 0\n", place.read_text())
        self.run_tool("toggle")
        self.assertIn("$lock_x = 0\n$lock_y = 0\n", place.read_text())
        self.assertEqual((self.left(), self.store()["displays"][0]["enabled"]), (0, False))
        self.run_tool("toggle", "eDP-1")
        self.assertEqual(self.left(), 150)
        # Trying something else, and back: to what was kept
        self.run_tool("try", "eDP-1", "1536", "960", strip(300), "--seconds", "60")
        self.assertEqual(self.left(), 300)
        self.run_tool("back", "eDP-1", "--if", "an older timer")
        self.assertEqual(self.left(), 300)
        self.run_tool("back", "eDP-1")
        self.assertEqual(self.left(), 150)
        self.run_tool("reset", "eDP-1")
        self.assertEqual((self.left(), self.store()["displays"], self.store()["monitors"]), (0, [], {"DP-3": {"left": 9}}))

    def test_it_says_so_when_nothing_happened(self):
        r = self.run_tool("try", "eDP-1", "1536", "960", strip(1400), code=3)
        self.assertIn("clamped", r.stderr)
        self.run_tool("try", "HDMI-9", "1536", "960", strip(150), code=1)
        self.run_tool("toggle", "eDP-1", code=1)
        self.run_tool("try", "eDP-1", "x", "960", strip(150), code=2)
        (self.t / "state.deaf").touch()             # Hyprland says ok and does nothing
        self.run_tool("try", "eDP-1", "1536", "960", strip(150), code=1)
        self.assertEqual(self.store()["displays"], [])


if __name__ == "__main__":
    unittest.main()

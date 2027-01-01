#!/usr/bin/env python3
"""Unit & latency tests for `osmund display safe-area` (`osmund-display-safe-area`)."""
from __future__ import annotations

import importlib.machinery
import importlib.util
import json
import os
import pathlib
import socket
import subprocess
import tempfile
import threading
import unittest

LINUX_DIR = pathlib.Path(__file__).resolve().parents[1]
SA_BIN = LINUX_DIR / "overlay/usr/local/bin/osmund-display-safe-area"


class DisplaySafeAreaTests(unittest.TestCase):
    def setUp(self) -> None:
        shm = "/dev/shm" if os.path.isdir("/dev/shm") and os.access("/dev/shm", os.W_OK) else None
        self._tmp = tempfile.TemporaryDirectory(prefix="osmund-sa-test-", dir=shm)
        self.root = pathlib.Path(self._tmp.name)
        self.cfg = self.root / ".config"
        self.cfg.mkdir(parents=True, exist_ok=True)
        self.env = {
            "PATH": os.environ.get("PATH", "/usr/bin:/bin"),
            "HOME": str(self.root),
            "XDG_CONFIG_HOME": str(self.cfg),
            "OSMUND_SEMANTIC_RUNTIME_DIR": str(self.root),
            "OBUNTU_TESTING": "1",
        }

    def tearDown(self) -> None:
        self._tmp.cleanup()

    def run_cli(self, *args: str, env: dict[str, str] | None = None, check: bool = True) -> subprocess.CompletedProcess[str]:
        res = subprocess.run(
            [str(SA_BIN), *args],
            env=env or self.env,
            stdin=subprocess.DEVNULL,
            capture_output=True,
            text=True,
            check=False,
        )
        if check and res.returncode != 0:
            raise AssertionError(f"osmund-display-safe-area {' '.join(args)} failed: {res.stderr}")
        return res

    def test_set_show_reset_and_validation(self) -> None:
        # 1. Set left dead-zone band of 180px on eDP-1 (under 50ms budget)
        res = json.loads(self.run_cli("set", "eDP-1", "--left", "180", "--top", "24", "--no-reload", "--json").stdout)
        self.assertTrue(res["ok"])
        self.assertLess(res["elapsed_ms"], 50.0)
        self.assertEqual(res["safe_area"]["left"], 180)
        self.assertEqual(res["safe_area"]["top"], 24)

        # Verify canonical JSON + compat symlink + Hyprland monitors.conf managed block
        canonical = self.cfg / "osmund/display-safe-areas.json"
        compat = self.cfg / "obuntu/display-safe-areas.json"
        self.assertTrue(canonical.is_file())
        self.assertTrue(compat.is_symlink())
        data = json.loads(canonical.read_text(encoding="utf-8"))
        self.assertEqual(data["monitors"]["eDP-1"]["left"], 180)

        mconf = (self.cfg / "hypr/monitors.conf").read_text(encoding="utf-8")
        self.assertIn("monitor = eDP-1, addreserved, 24, 0, 180, 0", mconf)

        # 2. Update via --edge / --px shorthand
        res2 = json.loads(self.run_cli("set", "eDP-1", "--edge", "right", "--px", "60", "--no-reload", "--json").stdout)
        self.assertEqual(res2["safe_area"]["left"], 180)
        self.assertEqual(res2["safe_area"]["right"], 60)

        # 3. Show returns exact stored insets
        shown = json.loads(self.run_cli("show", "eDP-1", "--json").stdout)
        self.assertEqual(shown["left"], 180)
        self.assertEqual(shown["right"], 60)

        # 4. Non-interactive calibrate returns clean guidance JSON
        cal = json.loads(self.run_cli("calibrate", "eDP-1", "--step", "20", "--json").stdout)
        self.assertEqual(cal["display"], "eDP-1")
        self.assertEqual(cal["step_px"], 20)
        self.assertEqual(cal["current"]["left"], 180)

        # 5. Reject unsafe display name & insets leaving <320px usable width
        self.assertNotEqual(self.run_cli("set", "../bad", "--left", "10", check=False).returncode, 0)
        self.assertNotEqual(
            self.run_cli("set", "eDP-1", "--left", "1700", "--width", "1920", "--height", "1080", check=False).returncode,
            0,
        )

        # 6. Reset clears monitor entry & managed monitors.conf lines
        rst = json.loads(self.run_cli("reset", "eDP-1", "--no-reload", "--json").stdout)
        self.assertTrue(rst["ok"])
        self.assertEqual(json.loads(self.run_cli("show", "--json").stdout)["monitors"], {})
        self.assertNotIn("addreserved", (self.cfg / "hypr/monitors.conf").read_text(encoding="utf-8"))

    def test_room_is_reserved_under_the_rule_the_screen_already_has(self) -> None:
        """Under any other name Hyprland reserves nothing and resets the screen's mode and scale."""
        loader = importlib.machinery.SourceFileLoader("sa_mod", str(SA_BIN))
        sa = importlib.util.module_from_spec(importlib.util.spec_from_loader(loader.name, loader))
        loader.exec_module(sa)
        panel = {"name": "eDP-1", "description": "BOE 0x0A34 (eDP-1)", "width": 1920, "height": 1200, "refreshRate": 60.001,
                 "x": 0, "y": 0, "scale": 1.25, "transform": 0}
        area = {"eDP-1": {"top": 10, "left": 20}}
        cases = {
            "monitor = desc:BOE 0x0A34, preferred, 0x0, 1.25": ["monitor = desc:BOE 0x0A34, addreserved, 10, 0, 20, 0"],
            "monitor = eDP-1, preferred, auto, 1.5": ["monitor = eDP-1, addreserved, 10, 0, 20, 0"],
            "monitor = desc:Dell, preferred, auto, 1":
                ["monitor = eDP-1, 1920x1200@60.00, 0x0, 1.25", "monitor = eDP-1, addreserved, 10, 0, 20, 0"],
            "monitor = , preferred, auto, 1.5, vrr, 1":      # somebody's own default for every screen still counts
                ["monitor = eDP-1, preferred, auto, 1.5, vrr, 1", "monitor = eDP-1, addreserved, 10, 0, 20, 0"],
        }
        for conf, want in cases.items():
            self.assertEqual(sa.render_hypr_safe_area_lines(area, [panel], conf), want, conf)
            # Our own block is not mistaken for the screen's rule the next time
            again = "\n".join([conf, sa.BLOCK_BEGIN, *want, sa.BLOCK_END])
            self.assertEqual(sa.render_hypr_safe_area_lines(area, [panel], again), want, conf)
        unplugged = sa.render_hypr_safe_area_lines(area, [], "monitor = , preferred, auto, 1.5")
        self.assertEqual(unplugged[0], "monitor = eDP-1, preferred, auto, 1.5")
        turned = sa.render_hypr_safe_area_lines(area, [{**panel, "transform": 1}], "")
        self.assertTrue(turned[0].endswith(", transform, 1"))

    def test_settings_it_does_not_know_survive_a_change(self) -> None:
        store = self.cfg / "osmund/display-safe-areas.json"
        store.parent.mkdir(parents=True)
        marks = {"eDP-1": {"spots": [[1, 2, 3]]}}
        store.write_text(json.dumps({"version": 2, "displays": marks, "monitors": {}}))
        self.run_cli("set", "eDP-1", "--left", "40")
        self.run_cli("reset", "eDP-1")
        saved = json.loads(store.read_text())
        self.assertEqual((saved["version"], saved["displays"]), (2, marks))

    def test_hot_apply_hyprctl_and_unix_sockets(self) -> None:
        mock_bin = self.root / "bin"
        mock_bin.mkdir()
        log_file = self.root / "hyprctl.log"
        hypr = mock_bin / "hyprctl"
        hypr.write_text(f"#!/usr/bin/env bash\nprintf '%s\\n' \"$*\" >> \"{log_file}\"\n", encoding="utf-8")
        hypr.chmod(0o755)

        received: list[dict[str, object]] = []
        sock_path = self.root / "osmund-shell.sock"
        srv = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        srv.bind(str(sock_path))
        srv.listen(4)
        stop = threading.Event()

        def serve() -> None:
            srv.settimeout(0.2)
            while not stop.is_set():
                try:
                    c, _ = srv.accept()
                except socket.timeout:
                    continue
                except OSError:
                    break
                with c:
                    raw = c.recv(4096).decode("utf-8", errors="replace").strip()
                    if raw:
                        received.append(json.loads(raw))
                    c.sendall(b'{"ok":true}\n')

        th = threading.Thread(target=serve, daemon=True)
        th.start()
        try:
            env = dict(
                self.env,
                PATH=f"{mock_bin}:{self.env['PATH']}",
                OSMUND_ALLOW_MOCK_HYPRCTL="1",
            )
            res = json.loads(self.run_cli("set", "DP-1", "--bottom", "140", "--json", env=env).stdout)
            self.assertTrue(res["applied"]["hyprland"])
            self.assertTrue(res["applied"]["osmund_shell"])
            self.assertIn("keyword monitor DP-1,addreserved,0,140,0,0", log_file.read_text(encoding="utf-8"))
            self.assertEqual(len(received), 1)
            self.assertEqual(received[0]["method"], "set_safe_area")
            self.assertEqual(received[0]["params"]["bottom"], 140)
        finally:
            stop.set()
            srv.close()
            th.join(timeout=2.0)


if __name__ == "__main__":
    unittest.main()

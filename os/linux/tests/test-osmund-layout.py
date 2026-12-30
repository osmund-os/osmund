#!/usr/bin/env python3
"""Unit & performance tests for the zero-bloat `osmund layout` switcher (`osmund-layout`).

Verifies:
  1. All 5 built-in layouts (`osmund`, `windows-11`, `omarchy`, `ubuntu`, `macos`) + aliases.
  2. Atomic updates of `~/.config/osmund/current/layout.json`, `~/.config/obuntu/current/layout.json`,
     `bar.json`, `dock-settings.json`, `dock-hidden`, `titlebars.json`, `titlebars.conf`, and
     `window-layout.conf` while preserving user customizations.
  3. Zero interference with `~/.config/flea/config.toml` (upstream-synced Flea stays untouched).
  4. Third-party add-on layout packs (`install` / `remove`), strict ID/bounds validation,
     refusal to overwrite `osmund` or remove built-ins, and clean auto-revert on active removal.
  5. Live switch latency stays strictly below the 50ms budget.
"""
from __future__ import annotations

import json
import os
import pathlib
import subprocess
import sys
import tempfile
import time
import unittest

LINUX_DIR = pathlib.Path(__file__).resolve().parents[1]
REPO_ROOT = LINUX_DIR.parents[1]
LAYOUT_BIN = LINUX_DIR / "overlay/usr/local/bin/osmund-layout"


class OsmundLayoutTests(unittest.TestCase):
    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory(prefix="osmund-layout-test-")
        self.home = pathlib.Path(self._tmp.name)
        self.xdg_cfg = self.home / ".config"
        self.xdg_cfg.mkdir(parents=True, exist_ok=True)
        self.env = {
            "PATH": os.environ.get("PATH", "/usr/bin:/bin"),
            "HOME": str(self.home),
            "XDG_CONFIG_HOME": str(self.xdg_cfg),
            "OBUNTU_TESTING": "1",
            "PYTHONDONTWRITEBYTECODE": "1",
        }

    def tearDown(self) -> None:
        self._tmp.cleanup()

    def run_cli(self, *args: str, check: bool = True) -> subprocess.CompletedProcess[str]:
        res = subprocess.run(
            [str(LAYOUT_BIN), *args],
            env=self.env,
            capture_output=True,
            text=True,
            check=False,
        )
        if check and res.returncode != 0:
            raise AssertionError(f"osmund-layout {' '.join(args)} failed ({res.returncode}):\n{res.stderr}")
        return res

    def test_list_and_default_current(self) -> None:
        res = self.run_cli("list", "--json")
        items = json.loads(res.stdout)
        ids = [x["id"] for x in items]
        self.assertEqual(ids[:5], ["osmund", "windows-11", "omarchy", "ubuntu", "macos"])
        self.assertTrue(all(x["builtin"] for x in items[:5]))
        cur = self.run_cli("current").stdout.strip()
        self.assertEqual(cur, "osmund")

    def test_switch_all_five_builtins_and_preserve_user_keys(self) -> None:
        # Pre-seed custom user bar/dock settings + Flea config that must be preserved untouched
        ob_dir = self.xdg_cfg / "obuntu"
        ob_dir.mkdir(parents=True, exist_ok=True)
        (ob_dir / "bar.json").write_text(json.dumps({"clock": "12h", "world_tz": "America/New_York"}), encoding="utf-8")
        (ob_dir / "dock-settings.json").write_text(json.dumps({"size": "large", "previews": "off"}), encoding="utf-8")
        flea_cfg = self.xdg_cfg / "flea" / "config.toml"
        flea_cfg.parent.mkdir(parents=True, exist_ok=True)
        flea_original = 'theme = "custom"\nshow_hidden = true\n'
        flea_cfg.write_text(flea_original, encoding="utf-8")

        # 1. Windows 11 (via alias `win11`)
        self.run_cli("set", "win11", "--no-reload")
        self.assertEqual(self.run_cli("current").stdout.strip(), "windows-11")
        os_layout = json.loads((self.xdg_cfg / "osmund/current/layout.json").read_text(encoding="utf-8"))
        ob_layout = json.loads((self.xdg_cfg / "obuntu/current/layout.json").read_text(encoding="utf-8"))
        self.assertEqual(os_layout, ob_layout)
        self.assertEqual(os_layout["bar"], "bottom")
        self.assertEqual(os_layout["bar_height_px"], 48)
        self.assertEqual(os_layout["taskbar"], "centered")
        self.assertEqual(os_layout["dock"], "hidden")

        bar = json.loads((ob_dir / "bar.json").read_text(encoding="utf-8"))
        self.assertTrue(bar["visible"])
        self.assertEqual(bar["position"], "bottom")
        self.assertEqual(bar["height_px"], 48)
        self.assertEqual(bar["clock"], "12h")
        self.assertEqual(bar["world_tz"], "America/New_York")

        self.assertEqual((ob_dir / "dock-hidden").read_text(encoding="utf-8").strip(), "1")
        dock = json.loads((ob_dir / "dock-settings.json").read_text(encoding="utf-8"))
        self.assertEqual(dock["size"], "large")
        self.assertEqual(dock["mode"], "hidden")

        tb = json.loads((ob_dir / "titlebars.json").read_text(encoding="utf-8"))
        self.assertTrue(tb["enabled"])
        self.assertEqual(tb["style"], "icons")
        self.assertEqual(tb["side"], "right")

        wl = (ob_dir / "window-layout.conf").read_text(encoding="utf-8")
        self.assertIn("# obuntu-layout: freedom", wl)
        self.assertIn("gaps_in = 0", wl)
        self.assertIn("gaps_out = 0", wl)
        self.assertIn("border_size = 1", wl)
        self.assertIn("obuntu-layout-freedom", wl)

        # Flea config MUST remain completely untouched
        self.assertEqual(flea_cfg.read_text(encoding="utf-8"), flea_original)

        # 2. Omarchy (pure dwindle tiling, zero dock, no titlebars)
        self.run_cli("set", "omarchy", "--no-reload")
        tb = json.loads((ob_dir / "titlebars.json").read_text(encoding="utf-8"))
        self.assertFalse(tb["enabled"])
        self.assertEqual(tb["mode"], "off")
        wl = (ob_dir / "window-layout.conf").read_text(encoding="utf-8")
        self.assertIn("# obuntu-layout: tiling", wl)
        self.assertIn("layout = dwindle", wl)
        self.assertIn("gaps_in = 4", wl)
        self.assertIn("gaps_out = 8", wl)
        self.assertIn("border_size = 2", wl)
        self.assertNotIn("obuntu-layout-freedom", wl)

        # 3. Ubuntu (left vertical rail dock)
        self.run_cli("set", "ubuntu", "--no-reload")
        self.assertEqual((ob_dir / "dock-hidden").read_text(encoding="utf-8").strip(), "0")
        dock = json.loads((ob_dir / "dock-settings.json").read_text(encoding="utf-8"))
        self.assertEqual(dock["position"], "left-rail")
        bar = json.loads((ob_dir / "bar.json").read_text(encoding="utf-8"))
        self.assertEqual(bar["height_px"], 28)
        self.assertEqual(bar["launcher"], "start-menu-left")

        # 4. macOS (left traffic-light dots + bottom pill dock)
        self.run_cli("set", "macos", "--no-reload")
        tb = json.loads((ob_dir / "titlebars.json").read_text(encoding="utf-8"))
        self.assertTrue(tb["enabled"])
        self.assertEqual(tb["style"], "dots")
        self.assertEqual(tb["side"], "left")
        dock = json.loads((ob_dir / "dock-settings.json").read_text(encoding="utf-8"))
        self.assertEqual(dock["position"], "bottom-pill")

        # 5. Back to default OSmund
        self.run_cli("set", "osmund", "--no-reload")
        self.assertEqual(self.run_cli("current").stdout.strip(), "osmund")
        self.assertEqual(flea_cfg.read_text(encoding="utf-8"), flea_original)

    def test_addon_install_validation_and_remove_auto_revert(self) -> None:
        custom = {
            "id": "kde-plasma",
            "display_name": "Plasma Classic",
            "description": "Bottom left-aligned panel",
            "bar": "bottom",
            "bar_height_px": 44,
            "taskbar": "left",
            "dock": "hidden",
            "launcher": "start-menu-left",
            "window_layout": "freedom",
            "titlebar_buttons": "right-icons",
            "gaps_in_px": 4,
            "gaps_out_px": 4,
            "border_px": 1,
            "addon_id": "community-kde-plasma",
        }
        pack = self.home / "kde-plasma.json"
        pack.write_text(json.dumps(custom), encoding="utf-8")

        self.run_cli("install", str(pack))
        items = json.loads(self.run_cli("list", "--json").stdout)
        self.assertIn("kde-plasma", [x["id"] for x in items])

        self.run_cli("set", "kde-plasma", "--no-reload")
        self.assertEqual(self.run_cli("current").stdout.strip(), "kde-plasma")

        # Removing active add-on layout reverts cleanly to `osmund`
        rem = json.loads(self.run_cli("remove", "kde-plasma", "--json").stdout)
        self.assertEqual(rem["removed"], "kde-plasma")
        self.assertTrue(rem["reset_to_default"])
        self.assertEqual(self.run_cli("current").stdout.strip(), "osmund")

        # Refuse overwriting default `osmund`
        bad_default = dict(custom, id="osmund")
        bad_default_path = self.home / "bad-default.json"
        bad_default_path.write_text(json.dumps(bad_default), encoding="utf-8")
        self.assertNotEqual(self.run_cli("install", str(bad_default_path), check=False).returncode, 0)

        # Refuse path traversal ID
        bad_trav = dict(custom, id="../escape")
        bad_trav_path = self.home / "bad-trav.json"
        bad_trav_path.write_text(json.dumps(bad_trav), encoding="utf-8")
        self.assertNotEqual(self.run_cli("install", str(bad_trav_path), check=False).returncode, 0)

        # Refuse removing built-in layout
        self.assertNotEqual(self.run_cli("remove", "windows-11", check=False).returncode, 0)

    def test_switch_latency_under_50ms(self) -> None:
        # Use /dev/shm (tmpfs) when available so ext4 auto_da_alloc writeback stalls on
        # busy CI/host disks do not flake the <50ms in-process compute/apply budget.
        shm = "/dev/shm" if os.path.isdir("/dev/shm") and os.access("/dev/shm", os.W_OK) else None
        with tempfile.TemporaryDirectory(prefix="osmund-layout-perf-", dir=shm) as perf_td:
            perf_env = dict(self.env, HOME=perf_td, XDG_CONFIG_HOME=f"{perf_td}/.config")
            def run_perf(*args: str) -> dict[str, object]:
                r = subprocess.run(
                    [str(LAYOUT_BIN), *args],
                    env=perf_env,
                    capture_output=True,
                    text=True,
                    check=True,
                )
                return json.loads(r.stdout)

            data = run_perf("set", "windows-11", "--no-reload", "--json")
            self.assertLess(
                float(data["elapsed_ms"]),
                50.0,
                f"osmund-layout internal apply took {data['elapsed_ms']}ms (budget <50ms)",
            )

            # Measure full wall-clock CLI invocation across all 5 layouts
            t0 = time.perf_counter()
            for lid in ("omarchy", "ubuntu", "macos", "windows-11", "osmund"):
                d = run_perf("set", lid, "--no-reload", "--json")
                self.assertLess(float(d["elapsed_ms"]), 50.0)
            avg_wall_ms = ((time.perf_counter() - t0) * 1000.0) / 5.0
            # Generous CI wall-clock cap (150ms) including Python process spawn; internal apply is <5ms
            self.assertLess(avg_wall_ms, 150.0, f"CLI avg wall time too slow: {avg_wall_ms:.1f}ms")

    def test_install_on_switch_and_purge_previous_zero_leftovers(self) -> None:
        """Switching windows-11 <-> macos <-> osmund installs target .deb and purges previous with zero leftovers."""
        build_script = LINUX_DIR / "scripts" / "build-osmund-debs.sh"
        with tempfile.TemporaryDirectory(prefix="osmund-layout-pkg-cycle-") as td:
            td_path = pathlib.Path(td)
            debs_dir = td_path / "debs"
            root_dir = td_path / "root"
            packs_dir = root_dir / "usr/share/osmund/layout-packs"
            state_file = td_path / "installed.txt"
            state_file.write_text("", encoding="utf-8")
            debs_dir.mkdir()
            root_dir.mkdir()

            # Build real modular osmund-layout-*.deb packages
            build_env = dict(os.environ, OSMUND_PKG_VERSION="26.04.1+r9999~26.04", OSMUND_ALLOW_UNTRACKED="1")
            subprocess.run(["bash", str(build_script), str(debs_dir)], env=build_env, check=True, stdout=subprocess.DEVNULL)

            # Create a hermetic package-manager hook backed by real dpkg-deb -x / rm -rf
            hook = td_path / "pkg-hook.py"
            hook.write_text(
                f"""#!/usr/bin/env python3
import pathlib, shutil, subprocess, sys
DEBS = pathlib.Path({str(debs_dir)!r})
ROOT = pathlib.Path({str(root_dir)!r})
STATE = pathlib.Path({str(state_file)!r})
PKG_TO_ID = {{
    "osmund-layout-windows": "windows-11",
    "osmund-layout-macos": "macos",
    "osmund-layout-omarchy": "omarchy",
    "osmund-layout-ubuntu": "ubuntu",
}}
installed = [ln.strip() for ln in STATE.read_text().splitlines() if ln.strip()]
act = sys.argv[1]
if act == "list":
    for p in installed:
        print(p)
elif act == "install":
    for p in sys.argv[2:]:
        deb = next(DEBS.glob(f"{{p}}_*.deb"))
        subprocess.run(["dpkg-deb", "-x", str(deb), str(ROOT)], check=True)
        if p not in installed:
            installed.append(p)
    STATE.write_text("\\n".join(installed) + ("\\n" if installed else ""))
elif act == "purge":
    for p in sys.argv[2:]:
        lid = PKG_TO_ID[p]
        shutil.rmtree(ROOT / "usr/share/osmund/layout-packs" / lid, ignore_errors=True)
        installed = [x for x in installed if x != p]
    STATE.write_text("\\n".join(installed) + ("\\n" if installed else ""))
""",
                encoding="utf-8",
            )
            hook.chmod(0o755)

            pkg_env = dict(
                self.env,
                OSMUND_LAYOUT_PKG_CMD=str(hook),
                OSMUND_LAYOUT_PACKS_DIR=str(packs_dir),
            )

            def run_switch(target: str) -> dict[str, object]:
                r = subprocess.run(
                    [str(LAYOUT_BIN), "set", target, "--no-reload", "--json"],
                    env=pkg_env,
                    capture_output=True,
                    text=True,
                    check=True,
                )
                return json.loads(r.stdout)

            # 1. osmund -> windows-11: installs osmund-layout-windows, nothing purged
            ob_cfg = self.home / ".config" / "obuntu"
            d1 = run_switch("windows-11")
            self.assertEqual(d1["pkg_installed"], ["osmund-layout-windows"])
            self.assertEqual(d1["pkg_removed"], [])
            self.assertTrue((packs_dir / "windows-11" / "hyprland.conf").is_file())
            self.assertTrue((packs_dir / "windows-11" / "LayoutModule.qml").is_file())
            self.assertIn("windows-11/hyprland.conf", (ob_cfg / "layout-pack.conf").read_text())

            # 2. windows-11 -> macos: installs osmund-layout-macos AND purges osmund-layout-windows (zero leftovers!)
            d2 = run_switch("macos")
            self.assertEqual(d2["pkg_installed"], ["osmund-layout-macos"])
            self.assertEqual(d2["pkg_removed"], ["osmund-layout-windows"])
            self.assertTrue((packs_dir / "macos" / "hyprland.conf").is_file())
            self.assertTrue((packs_dir / "macos" / "LayoutModule.qml").is_file())
            self.assertFalse((packs_dir / "windows-11").exists(), "Leftover windows-11 layout files after switch!")
            self.assertIn("macos/hyprland.conf", (ob_cfg / "layout-pack.conf").read_text())

            # 3. macos -> osmund: purges osmund-layout-macos, zero layout-pack files remain on disk!
            d3 = run_switch("osmund")
            self.assertEqual(d3["pkg_installed"], [])
            self.assertEqual(d3["pkg_removed"], ["osmund-layout-macos"])
            self.assertFalse((packs_dir / "macos").exists(), "Leftover macos layout files after revert to osmund!")
            leftover_files = [p for p in packs_dir.rglob("*") if p.is_file()] if packs_dir.exists() else []
            self.assertEqual(leftover_files, [], f"Unexpected leftover layout files: {leftover_files}")
            self.assertIn("No external layout pack active", (ob_cfg / "layout-pack.conf").read_text())


if __name__ == "__main__":
    unittest.main()

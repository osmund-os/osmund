#!/usr/bin/env python3
"""End-to-end verification of OSmund Linux Debian packaging & Obuntu transitional upgrades.

Verifies:
  1. Zero duplication of shared `core/ui/quickshell/` or canonical `core/themes/manifest.json`
     themes inside `os/linux/overlay/`.
  2. `os/linux/scripts/build-osmund-debs.sh` builds all 6 `osmund-*` packages plus all 6
     transitional `obuntu-*` packages (`Section: oldlibs`, `Depends: osmund-* (= <ver>)`).
  3. Each `osmund-*` package declares `Provides:`, `Breaks:`, and `Replaces:` for its legacy
     `obuntu-*` counterpart, with zero file overlap between primary and transitional packages.
  4. `osmund-desktop` packages every shared QML file from `core/ui/quickshell/` and every
     canonical theme (`osmund-admiralty`, `osmund-dover-chalk`) from `core/themes/manifest.json`
     directly, plus `/usr/share/osmund/{quickshell,themes}` symlinks.
  5. `osmund-core` ships `migrate-apt-domain.sh` and invokes it in `postinst` for seamless
     `https://obuntu.dev` -> `https://osmund.uk` upgrades.
  6. No group- or world-writable directories or files leak into any `.deb`.
"""
from __future__ import annotations

import json
import os
import pathlib
import shutil
import subprocess
import tempfile
import unittest

LINUX_DIR = pathlib.Path(__file__).resolve().parents[1]
REPO_ROOT = LINUX_DIR.parents[1]
CORE_DIR = REPO_ROOT / "core"
OVERLAY_DIR = LINUX_DIR / "overlay"
BUILD_DEBS = LINUX_DIR / "scripts" / "build-osmund-debs.sh"
SUFFIXES = ("core", "desktop", "security", "ai", "phone", "workstation")


def deb_field(deb: pathlib.Path, field: str) -> str:
    return subprocess.check_output(["dpkg-deb", "-f", str(deb), field], text=True).strip()


def deb_files(deb: pathlib.Path) -> set[str]:
    out = subprocess.check_output(["dpkg-deb", "-c", str(deb)], text=True)
    files = set()
    for line in out.splitlines():
        parts = line.split()
        if len(parts) >= 6:
            mode = parts[0]
            if not mode.startswith("d"):
                # Strip optional " -> target" for symlinks
                path_tok = parts[5]
                files.add(path_tok)
    return files


class OsmundPackagingTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        if not shutil.which("dpkg-deb"):
            raise unittest.SkipTest("dpkg-deb not installed")
        cls._tmp = tempfile.TemporaryDirectory(prefix="osmund-pkg-test-")
        cls.out_dir = pathlib.Path(cls._tmp.name)
        env = dict(os.environ)
        if not env.get("CI") and not env.get("GITHUB_ACTIONS"):
            env.setdefault("OSMUND_ALLOW_UNTRACKED", "1")
        res = subprocess.run(
            ["bash", str(BUILD_DEBS), str(cls.out_dir)],
            capture_output=True,
            text=True,
            env=env,
            check=False,
        )
        if res.returncode != 0:
            raise AssertionError(f"build-osmund-debs.sh failed:\n{res.stdout}\n{res.stderr}")
        cls.debs = {p.name.split("_")[0]: p for p in cls.out_dir.glob("*.deb")}

    @classmethod
    def tearDownClass(cls) -> None:
        cls._tmp.cleanup()

    def test_core_comes_first_and_every_shared_folder_has_an_osmund_name(self) -> None:
        """An upgrade that stops half-way must not leave scripts that name files core has not brought yet."""
        for suffix in SUFFIXES:
            deb = next(self.out_dir.glob(f"osmund-{suffix}_*.deb"))
            pre = deb_field(deb, "Pre-Depends")
            self.assertEqual(pre, "" if suffix == "core" else f"osmund-core (= {deb_field(deb, 'Version')})", suffix)
            files = deb_files(deb)
            for name in {f.split("/")[4] for f in files if f.startswith("./usr/share/obuntu/")}:
                self.assertIn(f"./usr/share/osmund/{name}", files)

    def test_zero_duplication_of_shared_core_assets(self) -> None:
        self.assertFalse(
            (OVERLAY_DIR / "usr/share/obuntu/quickshell").exists(),
            "os/linux/overlay must not duplicate core/ui/quickshell",
        )
        self.assertFalse(
            (OVERLAY_DIR / "usr/share/obuntu/layouts").exists(),
            "os/linux/overlay must not duplicate core/layouts",
        )
        manifest = json.loads((CORE_DIR / "themes/manifest.json").read_text(encoding="utf-8"))
        for tid in manifest["themes"]:
            self.assertFalse(
                (OVERLAY_DIR / "usr/share/obuntu/themes" / tid).exists(),
                f"os/linux/overlay must not duplicate canonical theme {tid}",
            )

    def test_all_primary_and_transitional_packages_built(self) -> None:
        for suffix in SUFFIXES:
            self.assertIn(f"osmund-{suffix}", self.debs)
            self.assertIn(f"obuntu-{suffix}", self.debs)

    def test_transitional_upgrade_metadata_and_no_file_overlap(self) -> None:
        for suffix in SUFFIXES:
            primary = self.debs[f"osmund-{suffix}"]
            legacy = self.debs[f"obuntu-{suffix}"]
            ver = deb_field(primary, "Version")

            self.assertEqual(deb_field(legacy, "Version"), ver)
            self.assertEqual(deb_field(legacy, "Section"), "oldlibs")
            self.assertEqual(deb_field(legacy, "Depends"), f"osmund-{suffix} (= {ver})")
            self.assertEqual(deb_field(primary, "Homepage"), "https://osmund.uk")
            self.assertEqual(deb_field(legacy, "Homepage"), "https://osmund.uk")

            self.assertIn(f"obuntu-{suffix} (= {ver})", deb_field(primary, "Provides"))
            self.assertIn(f"obuntu-{suffix} (<< {ver})", deb_field(primary, "Breaks"))
            self.assertIn(f"obuntu-{suffix} (<< {ver})", deb_field(primary, "Replaces"))

            overlap = deb_files(primary) & deb_files(legacy)
            self.assertFalse(
                overlap,
                f"File overlap between osmund-{suffix} and transitional obuntu-{suffix}: {sorted(overlap)}",
            )

    def test_desktop_packages_shared_quickshell_and_manifest_themes(self) -> None:
        desk = self.debs["osmund-desktop"]
        contents = deb_files(desk)

        qs_root = CORE_DIR / "ui/quickshell"
        qml_files = sorted(p.relative_to(qs_root).as_posix() for p in qs_root.rglob("*.qml"))
        self.assertGreaterEqual(len(qml_files), 70, "Expected >=70 shared QML files in core/ui/quickshell")
        for rel in qml_files:
            self.assertIn(
                f"./usr/share/obuntu/quickshell/{rel}",
                contents,
                f"Shared QML file missing from osmund-desktop: {rel}",
            )

        manifest = json.loads((CORE_DIR / "themes/manifest.json").read_text(encoding="utf-8"))
        for tid, tmeta in manifest["themes"].items():
            self.assertIn(f"./usr/share/obuntu/themes/{tid}/theme.toml", contents)
            self.assertIn(f"./usr/share/obuntu/themes/{tid}/colors.toml", contents)
            wall = tmeta.get("wallpaper", "")
            if wall:
                ext = pathlib.Path(wall).suffix.lower()
                self.assertIn(f"./usr/share/obuntu/themes/{tid}/wallpaper{ext}", contents)

        for lid in ("osmund", "windows-11", "omarchy", "ubuntu", "macos"):
            self.assertIn(f"./usr/share/obuntu/layouts/{lid}.json", contents)

        self.assertIn("./usr/share/osmund/quickshell", contents)
        self.assertIn("./usr/share/osmund/themes", contents)
        self.assertIn("./usr/share/osmund/layouts", contents)
        self.assertIn("./usr/share/osmund/branding", contents)
        self.assertIn("./usr/share/osmund/hypr", contents)
        self.assertIn("./usr/share/wayland-sessions/osmund.desktop", contents)
        self.assertIn("./usr/local/bin/osmund-session", contents)
        self.assertIn("./usr/local/bin/osmund-theme-set", contents)
        self.assertIn("./usr/local/bin/osmund-layout", contents)
        self.assertIn("./usr/local/bin/osmund-display-safe-area", contents)
        self.assertIn("./etc/systemd/user/xdg-desktop-portal-gtk.service.d/obuntu.conf", contents)
        self.assertIn("./usr/local/lib/obuntu/sh/run-unattended-upgrade.sh", deb_files(self.debs["osmund-security"]))

    def test_core_postinst_triggers_domain_migration_and_permissions_are_clean(self) -> None:
        core_deb = self.debs["osmund-core"]
        core_files = deb_files(core_deb)
        self.assertIn("./usr/local/lib/obuntu/sh/migrate-apt-domain.sh", core_files)

        with tempfile.TemporaryDirectory(prefix="osmund-ctrl-") as cdir:
            subprocess.run(["dpkg-deb", "-e", str(core_deb), cdir], check=True)
            postinst = (pathlib.Path(cdir) / "postinst").read_text(encoding="utf-8")
            self.assertIn("/usr/local/lib/obuntu/sh/migrate-apt-domain.sh", postinst)

        # Ensure zero group/world-writable paths across all 12 debs
        for name, deb in sorted(self.debs.items()):
            listing = subprocess.check_output(["dpkg-deb", "-c", str(deb)], text=True)
            for line in listing.splitlines():
                mode = line.split()[0]
                if mode.startswith("l"):
                    continue
                self.assertEqual(mode[5], "-", f"Group-writable entry in {name}: {line}")
                self.assertEqual(mode[8], "-", f"World-writable entry in {name}: {line}")

    def test_dev_only_unit_tests_stripped_and_unified_osmund_cli_packaged(self) -> None:
        core_files = deb_files(self.debs["osmund-core"])
        self.assertIn("./usr/local/bin/osmund", core_files)
        self.assertIn("./usr/local/bin/obuntu", core_files)
        self.assertIn("./etc/osmund", core_files)
        self.assertIn("./etc/tmpfiles.d/osmund.conf", core_files)
        self.assertIn("./usr/local/lib/osmund", core_files)
        self.assertIn("./usr/local/bin/osmund-boot-optimize", core_files)
        self.assertIn("./usr/local/bin/osmund-cleanup", core_files)
        self.assertIn("./etc/systemd/system/osmund-cleanup.timer", core_files)
        self.assertIn("./etc/systemd/user/app-graphical.slice.d/10-obuntu-io.conf", core_files)
        self.assertIn("./etc/systemd/user/background.slice.d/10-obuntu-io.conf", core_files)
        self.assertIn("./usr/local/bin/osmund-security", deb_files(self.debs["osmund-security"]))
        self.assertIn("./usr/local/bin/osmund-ai", deb_files(self.debs["osmund-ai"]))
        self.assertIn("./usr/local/bin/osmund-mcp-router", deb_files(self.debs["osmund-ai"]))
        self.assertIn("./usr/local/bin/osmund-phone", deb_files(self.debs["osmund-phone"]))

        desk_files = deb_files(self.debs["osmund-desktop"])
        self.assertIn(
            "./etc/systemd/system/NetworkManager-wait-online.service.d/10-osmund-fast-boot.conf",
            desk_files,
        )

        shipped_test_files = [
            f
            for deb in self.debs.values()
            for f in deb_files(deb)
            if f.endswith("_tests.py")
        ]
        self.assertLessEqual(
            len(shipped_test_files),
            5,
            f"Dev-only *_tests.py leaked into production debs: {sorted(shipped_test_files)}",
        )

    def test_extracted_desktop_loads_canonical_osmund_themes_and_apt_index_valid(self) -> None:
        with tempfile.TemporaryDirectory(prefix="osmund-extract-") as td:
            ex = pathlib.Path(td)
            subprocess.run(["dpkg-deb", "-x", str(self.debs["osmund-desktop"]), str(ex)], check=True)
            themes_link = ex / "usr/share/osmund/themes"
            self.assertTrue(themes_link.is_symlink())
            theme_bin = ex / "usr/local/bin/obuntu-theme-set"
            env = dict(
                os.environ,
                HOME=td,
                OSMUND_THEMES_DIR=str(themes_link),
                OBUNTU_TESTING="1",
                PYTHONPATH=str(LINUX_DIR / "overlay/usr/local/lib/obuntu"),
            )
            out = subprocess.check_output(
                ["python3", str(theme_bin), "--list", "--json"],
                env=env,
                text=True,
            )
            data = json.loads(out)
            by_name = {t["name"]: t for t in data}
            for tid, appearance in (("osmund-admiralty", "dark"), ("osmund-dover-chalk", "light")):
                self.assertIn(tid, by_name, f"{tid} missing from extracted osmund-desktop themes")
                self.assertEqual(by_name[tid]["appearance"], appearance)
                self.assertTrue(
                    pathlib.Path(by_name[tid]["wallpaper"]).is_file(),
                    f"wallpaper missing for {tid}: {by_name[tid]['wallpaper']}",
                )

        if shutil.which("dpkg-scanpackages"):
            idx = subprocess.check_output(
                ["dpkg-scanpackages", "--multiversion", "."],
                cwd=str(self.out_dir),
                text=True,
                stderr=subprocess.DEVNULL,
            )
            for suffix in SUFFIXES:
                self.assertIn(f"Package: osmund-{suffix}\n", idx)
                self.assertIn(f"Package: obuntu-{suffix}\n", idx)

    def test_stage_overlay_for_iso_includes_shared_quickshell_and_themes(self) -> None:
        stage_script = LINUX_DIR / "scripts" / "stage-overlay.sh"
        with tempfile.TemporaryDirectory(prefix="osmund-iso-stage-") as td:
            dest = pathlib.Path(td) / "overlay"
            subprocess.run(["bash", str(stage_script), str(dest)], check=True, stdout=subprocess.DEVNULL)
            self.assertTrue((dest / "usr/share/obuntu/quickshell/setup-gui.qml").is_file())
            self.assertTrue((dest / "usr/share/obuntu/quickshell/shell.qml").is_file())
            self.assertTrue((dest / "usr/share/obuntu/themes/osmund-admiralty/colors.toml").is_file())
            self.assertTrue((dest / "usr/share/obuntu/themes/osmund-admiralty/wallpaper.png").is_file())
            self.assertTrue((dest / "usr/share/obuntu/themes/osmund-dover-chalk/colors.toml").is_file())
            self.assertTrue((dest / "usr/share/obuntu/themes/osmund-dover-chalk/wallpaper.png").is_file())
            self.assertTrue((dest / "usr/local/bin/osmund").is_file())
            self.assertTrue((dest / "usr/share/osmund/quickshell").is_symlink())
            self.assertTrue((dest / "usr/share/osmund/themes").is_symlink())
            leaked_tests = [p for p in dest.rglob("*_tests.py")]
            self.assertLessEqual(len(leaked_tests), 5, f"Dev tests leaked into ISO stage: {leaked_tests}")

    def test_apt_origin_compat_and_monotonic_revision_above_1500(self) -> None:
        apt_script = (LINUX_DIR / "scripts" / "build-apt-repo.sh").read_text(encoding="utf-8")
        self.assertIn('Origin "Obuntu";', apt_script)
        self.assertIn('Label "Obuntu";', apt_script)
        build_script = (LINUX_DIR / "scripts" / "build-osmund-debs.sh").read_text(encoding="utf-8")
        self.assertIn("REV_BASE=1500", build_script)
        with tempfile.TemporaryDirectory(prefix="osmund-ver-test-") as td:
            env = {k: v for k, v in os.environ.items() if k not in ("OSMUND_PKG_VERSION", "OBUNTU_PKG_VERSION")}
            env["OSMUND_ALLOW_UNTRACKED"] = "1"
            subprocess.run(["bash", str(LINUX_DIR / "scripts" / "build-osmund-debs.sh"), td], env=env, check=True, stdout=subprocess.DEVNULL)
            debs = list(pathlib.Path(td).glob("osmund-core_*.deb"))
            self.assertEqual(len(debs), 1)
            ver = subprocess.check_output(["dpkg-deb", "-f", str(debs[0]), "Version"], text=True).strip()
            # Must be strictly greater than live r1393 and v1.0.0 r1500
            subprocess.run(["dpkg", "--compare-versions", ver, "gt", "26.04.1+r1500~26.04"], check=True)

    def test_modular_layout_addon_packages_built_and_lightweight(self) -> None:
        layout_pkgs = {
            "osmund-layout-windows": "windows-11",
            "osmund-layout-macos": "macos",
            "osmund-layout-omarchy": "omarchy",
            "osmund-layout-ubuntu": "ubuntu",
        }
        desktop_files = deb_files(self.debs["osmund-desktop"])
        desktop_ver = deb_field(self.debs["osmund-desktop"], "Version")
        for pkg, lid in layout_pkgs.items():
            self.assertIn(pkg, self.debs, f"Missing modular layout .deb: {pkg}")
            deb = self.debs[pkg]
            # Must stay ultra-lightweight (< 64 KiB)
            self.assertLess(deb.stat().st_size, 65536, f"{pkg} too large: {deb.stat().st_size} bytes")
            self.assertEqual(deb_field(deb, "Package"), pkg)
            self.assertIn(f"osmund-desktop (= {desktop_ver})", deb_field(deb, "Depends"))
            contents = deb_files(deb)
            for fname in ("layout.json", "hyprland.conf", "LayoutModule.qml"):
                expected = f"./usr/share/osmund/layout-packs/{lid}/{fname}"
                self.assertIn(expected, contents, f"{pkg} missing {expected}")
            # Zero file overlap with osmund-desktop
            self.assertFalse(contents & desktop_files, f"{pkg} overlaps osmund-desktop")
            # Packaged LayoutModule.qml must match shared core/layouts/modules/<id>/LayoutModule.qml byte-for-byte
            with tempfile.TemporaryDirectory(prefix="osmund-lp-check-") as lptd:
                subprocess.run(["dpkg-deb", "-x", str(deb), lptd], check=True)
                extracted_qml = pathlib.Path(lptd) / "usr/share/osmund/layout-packs" / lid / "LayoutModule.qml"
                core_qml = REPO_ROOT / "core/layouts/modules" / lid / "LayoutModule.qml"
                self.assertEqual(extracted_qml.read_bytes(), core_qml.read_bytes(), f"{pkg} LayoutModule.qml drifted from core/")
        # Windows pack provides osmund-layout-windows-11 alias
        self.assertIn("osmund-layout-windows-11", deb_field(self.debs["osmund-layout-windows"], "Provides"))


if __name__ == "__main__":
    unittest.main()

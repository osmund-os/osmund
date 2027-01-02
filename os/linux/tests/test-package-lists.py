#!/usr/bin/env python3
"""Every package list that installs the desktop must name wlsunset, or night light is missing on a
fresh install (obuntu-toggle nightlight only starts a tool that is already on the machine).

Each list is checked as text: the word `wlsunset` must appear in it.
"""
import pathlib
import re
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[1]

# Installer (Ubuntu archive list), ISO customise, desktop .deb depends, and the repair tool's list
LISTS = [
    "scripts/install-obuntu-overlay.sh",
    "scripts/obuntu-customize.sh",
    "scripts/build-osmund-debs.sh",
    "scripts/obuntu-repair.sh",
]


class WlsunsetInPackageLists(unittest.TestCase):
    def test_each_list_names_wlsunset(self):
        for rel in LISTS:
            with self.subTest(file=rel):
                text = (ROOT / rel).read_text()
                self.assertRegex(text, r"(?<![\w-])wlsunset(?![\w-])", f"{rel} does not list wlsunset")

    def test_each_list_names_xrdb_package(self):
        # obuntu-display applies Xft.dpi for XWayland apps with xrdb (x11-xserver-utils)
        for rel in LISTS:
            with self.subTest(file=rel):
                text = (ROOT / rel).read_text()
                self.assertRegex(text, r"(?<![\w-])x11-xserver-utils(?![\w-])", f"{rel} does not list x11-xserver-utils")

    def test_each_list_names_pactl_package(self):
        # voice ducking and record-mic desktop mixing call pactl (pulseaudio-utils)
        for rel in LISTS:
            with self.subTest(file=rel):
                text = (ROOT / rel).read_text()
                self.assertRegex(text, r"(?<![\w-])pulseaudio-utils(?![\w-])", f"{rel} does not list pulseaudio-utils")

    def test_each_list_names_the_icon_packages(self):
        # without the first, apps with only an SVG icon are blank tiles; the second has the pictures for names like web-browser
        for rel in LISTS:
            for pkg in ("qt6-svg-plugins", "adwaita-icon-theme-legacy"):
                with self.subTest(file=rel, package=pkg):
                    self.assertRegex((ROOT / rel).read_text(), rf"(?<![\w-]){pkg}(?![\w-])", f"{rel} does not list {pkg}")

    def test_obuntu_desktop_depends_on_pactl_package(self):
        text = (ROOT / "scripts/build-osmund-debs.sh").read_text()
        m = re.search(r'"osmund-desktop": \{.*?"depends": \((.*?)\n\s*\),', text, re.S)
        self.assertIsNotNone(m)
        self.assertIn("pulseaudio-utils", m.group(1))

    def test_obuntu_desktop_depends_on_xrdb_package(self):
        text = (ROOT / "scripts/build-osmund-debs.sh").read_text()
        m = re.search(r'"osmund-desktop": \{.*?"depends": \((.*?)\n\s*\),', text, re.S)
        self.assertIsNotNone(m)
        self.assertIn("x11-xserver-utils", m.group(1))

    def test_obuntu_desktop_depends_on_wlsunset(self):
        text = (ROOT / "scripts/build-osmund-debs.sh").read_text()
        m = re.search(r'"osmund-desktop": \{.*?"depends": \((.*?)\n\s*\),', text, re.S)
        self.assertIsNotNone(m, "osmund-desktop depends block not found")
        self.assertIn("wlsunset", m.group(1))

    def test_each_list_names_cpio(self):
        # Ubuntu 26.04 satisfies dracut-core with 3cpio, leaving /usr/bin/cpio absent even though
        # /usr/lib/dracut/dracut-initramfs-restore invokes `cpio -id` at shutdown (breaking LUKS2 teardown).
        for rel in LISTS:
            with self.subTest(file=rel):
                text = (ROOT / rel).read_text()
                self.assertRegex(text, r"(?<![\w-])cpio(?![\w-])", f"{rel} does not list cpio")

    def test_obuntu_core_depends_on_cpio(self):
        text = (ROOT / "scripts/build-osmund-debs.sh").read_text()
        m = re.search(r'"osmund-core": \{.*?"depends": "([^"]+)"', text, re.S)
        self.assertIsNotNone(m, "osmund-core depends string not found")
        self.assertRegex(m.group(1), r"(?<![\w-])cpio(?![\w-])")

    def test_every_list_names_quickshell_and_none_our_own_preview(self):
        """Nobody gets our own window manager and shell without asking, until the switch (issue #212)."""
        for rel in LISTS:
            with self.subTest(file=rel):
                text = (ROOT / rel).read_text()
                self.assertRegex(text, r"(?<![\w-])quickshell(?![\w-])", f"{rel} does not list quickshell")
        deps = (ROOT / "scripts/build-osmund-debs.sh").read_text()
        for field in re.findall(r'"(?:pre-depends|depends|recommends)": (\(.*?\n\s*\)|f?"[^"\n]*")', deps, re.S):
            self.assertNotRegex(field, r"(?<![\w-])osmund-(shell|wm)(?![\w-])")
        ours = (ROOT / "docker/Dockerfile.own-desktop").read_text()
        for word in ("Conflicts:", "Replaces:", "Provides:", "usr/bin/hyprctl", "usr/bin/qs", "usr/bin/quickshell"):
            self.assertNotIn(word, ours)
        self.assertIn("\nHidden=true\n", ours)


if __name__ == "__main__":
    unittest.main()

#!/usr/bin/env python3
"""Offline tests: visible page elements from the browser control (CDP) reach perception's observation.

The DevTools transport is stubbed (no browser, no port, no compositor). Run:
  cd /usr/local/lib/osmund && python3 -m unittest computer.browser_cdp_tests
"""
from __future__ import annotations
import pathlib as _pl  # noqa: E402  test sandbox first: temp HOME/XDG_*, never the live session
import sys as _sys  # noqa: E402
_sys.path.insert(0, str(next(p for p in _pl.Path(__file__).resolve().parents if (p / "obuntu_testenv.py").is_file())))
import obuntu_testenv  # noqa: E402,F401

import unittest
from unittest import mock

from computer import browser_cdp as B
from computer import perception as P

CHROME = {"class": "google-chrome", "title": "Shop - Google Chrome", "x": 0, "y": 0, "w": 1280, "h": 800,
          "focused": True, "workspace": "1"}
ZEN = {"class": "zen", "title": "Shop — Zen", "x": 0, "y": 0, "w": 1280, "h": 800, "focused": True, "workspace": "1"}


def _items(n: int) -> list[dict]:
    return [{"id": f"b{i}", "role": "link" if i % 2 else "button", "name": f"Item {i}", "value": "",
             "x": 10, "y": 20 * i, "w": 120, "h": 18, "focused": False, "checked": None,
             "sensitive": False, "editable": False} for i in range(1, n + 1)]


class _FakeSocket:
    """Stands in for _LoopbackWebSocket: answers the one Runtime.evaluate call with canned page data."""
    items: list[dict] = []

    def __init__(self, *a, **k):
        pass

    def __enter__(self):
        return self

    def __exit__(self, *a):
        return False

    def call(self, method, params):
        return {"result": {"value": {"title": "Shop", "url": "https://shop.example/", "vw": 1280, "vh": 720,
                                     "outerW": 1280, "outerH": 800, "items": list(self.items)}}}


class CdpObservationTests(unittest.TestCase):
    def _observe(self, window: dict, items: list[dict], cdp_up: bool = True):
        _FakeSocket.items = items
        patches = [
            mock.patch.object(P, "_agentd_snapshot", return_value=None),
            mock.patch.object(P, "get_hyprland_context", return_value=(
                [{"name": "DP-1", "x": 0, "y": 0, "width": 1280, "height": 800, "scale": 1, "focused": True}],
                [], dict(window), (0, 0))),
            mock.patch.object(P, "collect_atspi_elements", return_value=[]),
            mock.patch.object(P, "clipboard_state", return_value=({}, "")),
            mock.patch.object(B, "_cdp_policy_enabled", return_value=True),
            mock.patch.object(B, "discover_cdp_port", return_value=9222 if cdp_up else None),
            mock.patch.object(B, "list_tabs", return_value=[{
                "index": 1, "id": "T1", "title": "Shop", "url": "https://shop.example/",
                "ws": "ws://127.0.0.1:9222/devtools/page/T1", "port": 9222}] if cdp_up else []),
            mock.patch.object(B, "_LoopbackWebSocket", _FakeSocket),
        ]
        for p in patches:
            p.start()
            self.addCleanup(p.stop)
        return P.observe_desktop(tier="atspi", max_elements=80)

    def test_visible_page_elements_reach_the_observation(self):
        st = self._observe(CHROME, _items(3))
        cdp = [e for e in st.elements if e.source == "cdp"]
        self.assertEqual(len(cdp), 3)
        self.assertIn("cdp", st.tiers_used)
        first = cdp[0]
        self.assertEqual((first.role, first.name), ("link", "Item 1"))
        self.assertEqual(first.rect.y, 100)  # page y 20 + top chrome (outer 800 - inner 720)
        self.assertEqual(first.rect.w, 120)

    def test_page_elements_are_capped(self):
        st = self._observe(CHROME, _items(60))
        cdp = [e for e in st.elements if e.source == "cdp"]
        self.assertLessEqual(len(cdp), 45)
        self.assertGreater(len(cdp), 0)

    def test_without_cdp_nothing_changes(self):
        st = self._observe(CHROME, _items(3), cdp_up=False)
        self.assertFalse([e for e in st.elements if e.source == "cdp"])
        self.assertNotIn("cdp", st.tiers_used)

    def test_firefox_family_window_never_uses_cdp(self):
        st = self._observe(ZEN, _items(3))
        self.assertFalse([e for e in st.elements if e.source == "cdp"])
        self.assertFalse(B.is_chromium_window(ZEN["class"]))

    def test_wayland_ozone_zero_and_partial_outer_height_chrome_offset(self):
        # Exact repro of Jordan's Brave/Wayland bug: window is 1920x1032, viewport is 1920x912
        # (120px chrome), but Wayland/Ozone reports outerH==vh OR partial outerH=948 (only 36px).
        win = {"class": "brave-browser", "title": "DNS - Brave", "x": 100, "y": 40, "w": 1920, "h": 1032}
        btn = {"id": "b23", "role": "button", "name": "Log in to my DNS", "value": "",
               "x": 570, "y": 540, "w": 190, "h": 40, "focused": False, "checked": None,
               "sensitive": False, "editable": False}
        for outer_h in (912, 948, 1032):
            with self.subTest(outer_h=outer_h):
                ox, oy, sx, sy, vvs, vox, voy = B._viewport_transform(
                    win, {"vw": 1920, "vh": 912, "outerW": 1920, "outerH": outer_h}
                )
                self.assertAlmostEqual(sx, 1.0, places=3)
                self.assertAlmostEqual(sy, 1.0, places=3)
                # Must land at wy (40) + true top chrome (1032 - 912 = 120) + y (540) = 700, NEVER 580/616!
                self.assertEqual(round(oy + (btn["y"] - voy) * vvs * sy), 700)
                self.assertEqual(round(ox + (btn["x"] - vox) * vvs * sx), 670)

    def test_tall_browser_chrome_over_220px_does_not_collapse_to_zero(self):
        # Tab bar + omnibox + bookmarks bar + infobar = 256px (> old broken 220px cutoff)
        win = {"class": "brave-browser", "x": 0, "y": 0, "w": 1920, "h": 1080}
        ox, oy, sx, sy, *_ = B._viewport_transform(win, {"vw": 1920, "vh": 824, "outerW": 1920, "outerH": 824})
        self.assertEqual(round(oy), 256)
        self.assertEqual(round(ox), 0)

    def test_page_zoom_fractional_hidpi_pinch_and_doc_rect_override(self):
        # 125% browser zoom: logical window 1920x1080, CSS viewport 1536x768 -> scale = 1.25, chrome = 120px
        win = {"class": "google-chrome", "x": 0, "y": 0, "w": 1920, "h": 1080}
        ox, oy, sx, sy, vvs, vox, voy = B._viewport_transform(
            win, {"vw": 1536, "vh": 768, "outerW": 1536, "outerH": 768, "dpr": 1.25}
        )
        self.assertAlmostEqual(sx, 1.25, places=3)
        self.assertEqual(round(oy), 120)
        self.assertEqual(round(ox + 400 * sx), 500)
        self.assertEqual(round(oy + 300 * sy), 495)

        # 90% browser zoom: logical window 1800x1000, CSS viewport 2000x1000 -> scale = 0.9, scaled_vh=900, chrome=100
        win90 = {"class": "google-chrome", "x": 0, "y": 0, "w": 1800, "h": 1000}
        _, oy90, sx90, sy90, *_ = B._viewport_transform(
            win90, {"vw": 2000, "vh": 1000, "outerW": 2000, "outerH": 1000}
        )
        self.assertAlmostEqual(sx90, 0.9, places=3)
        self.assertEqual(round(oy90), 100)

        # Bottom-docked DevTools (wh - vh = 500 > 380): use DOM chrome (88px), not 500px
        _, oy_dt, *_ = B._viewport_transform(
            win, {"vw": 1920, "vh": 580, "outerW": 1920, "outerH": 668}
        )
        self.assertEqual(round(oy_dt), 88)

        # Exact AT-SPI2 document-web rect override (e.g. Brave vertical tabs 240px on left + 96px top)
        from computer import Rect
        ox_d, oy_d, sx_d, sy_d, *_ = B._viewport_transform(
            win, {"vw": 1680, "vh": 984, "outerW": 1920, "outerH": 984},
            doc_rect=Rect(240, 96, 1680, 984),
        )
        self.assertEqual((round(ox_d), round(oy_d)), (240, 96))
        self.assertAlmostEqual(sx_d, 1.0, places=3)
        self.assertAlmostEqual(sy_d, 1.0, places=3)

    def test_live_wayland_ozone_brave_125_scale_partial_outer_height_5px(self):
        # Exact geometry observed on Hyprland Wayland eDP-1 (scale=1.25, dpr=1.25):
        # Brave reports outerH = vh + 5 (775 vs 770) while actual top chrome is wh - vh = 80px.
        # Old code took outerH - vh = 5 and shifted HUD overlays 75px too high.
        win = {"class": "brave-browser", "x": 8, "y": 54, "w": 1520, "h": 850}
        val = {"vw": 1520, "vh": 770, "outerW": 1520, "outerH": 775, "dpr": 1.25, "vvScale": 1.0}
        ox, oy, sx, sy, vvs, vox, voy = B._viewport_transform(win, val)
        self.assertEqual((round(ox), round(oy)), (8, 134))
        self.assertAlmostEqual(sx, 1.0, places=3)
        self.assertAlmostEqual(sy, 1.0, places=3)
        self.assertEqual((vvs, vox, voy), (1.0, 0.0, 0.0))


if __name__ == "__main__":
    unittest.main()

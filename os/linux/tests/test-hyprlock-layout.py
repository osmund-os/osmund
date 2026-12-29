#!/usr/bin/env python3
"""Geometry and z-order regression tests for OSmund Hyprlock (`hyprlock.conf` + glass card).

Verifies:
  1. Strict zindex ordering: fallback bg (-2) < glass wallpaper (-1) < glass card (0) < foreground widgets (1).
  2. Every foreground widget (logo, clock, longest possible date string, password field, Caps Lock label)
     stays strictly inside the glass card bounding box with generous horizontal and vertical padding
     (zero box overflow, even under Pango 96-DPI pt->px expansion and HiDPI scaling).
  3. No foreground widgets overlap vertically.
"""
from __future__ import annotations

import importlib.machinery
import importlib.util
import pathlib
import re
import unittest

LINUX_DIR = pathlib.Path(__file__).resolve().parents[1]
HYPRLOCK_CONF = LINUX_DIR / "overlay/usr/share/obuntu/hypr/hyprlock.conf"
THEME_SET_BIN = LINUX_DIR / "overlay/usr/local/bin/obuntu-theme-set"


def parse_blocks(text: str) -> list[tuple[str, dict[str, str]]]:
    blocks: list[tuple[str, dict[str, str]]] = []
    for m in re.finditer(r"^(background|shape|image|label|input-field)\s*\{([^}]*)\}", text, re.M | re.S):
        kind = m.group(1)
        kv: dict[str, str] = {}
        for line in m.group(2).splitlines():
            line = line.split("#", 1)[0].strip()
            if "=" in line:
                k, v = line.split("=", 1)
                kv[k.strip()] = v.strip()
        blocks.append((kind, kv))
    return blocks


def parse_pair(val: str) -> tuple[float, float]:
    a, b = val.split(",")
    return float(a.strip()), float(b.strip())


def load_theme_set():
    loader = importlib.machinery.SourceFileLoader("obuntu_theme_set", str(THEME_SET_BIN))
    spec = importlib.util.spec_from_loader(loader.name, loader)
    mod = importlib.util.module_from_spec(spec)
    loader.exec_module(mod)
    return mod


class HyprlockLayoutTests(unittest.TestCase):
    def test_strict_zindex_hierarchy_and_zero_box_overflow(self) -> None:
        ts = load_theme_set()
        glass_txt = ts.glass_lock_conf({"bg": "#0c111a", "fg": "#ffffff"})
        lock_txt = HYPRLOCK_CONF.read_text(encoding="utf-8")

        glass_blocks = parse_blocks(glass_txt)
        lock_blocks = parse_blocks(lock_txt)

        fallback_bgs = [kv for k, kv in lock_blocks if k == "background"]
        glass_bgs = [kv for k, kv in glass_blocks if k == "background"]
        cards = [kv for k, kv in glass_blocks if k == "shape"]
        self.assertEqual(len(fallback_bgs), 1)
        self.assertEqual(len(glass_bgs), 1)
        self.assertEqual(len(cards), 1)

        z_fallback = int(fallback_bgs[0]["zindex"])
        z_glass_bg = int(glass_bgs[0]["zindex"])
        z_card = int(cards[0]["zindex"])
        self.assertLess(z_fallback, z_glass_bg)
        self.assertLess(z_glass_bg, z_card)

        card_w, card_h = parse_pair(cards[0]["size"])
        card_cx, card_cy = parse_pair(cards[0]["position"])
        card_left = card_cx - card_w / 2
        card_right = card_cx + card_w / 2
        card_bottom = card_cy - card_h / 2
        card_top = card_cy + card_h / 2

        fg_boxes: list[tuple[str, float, float, float, float]] = []
        for kind, kv in lock_blocks:
            if kind == "background":
                continue
            z = int(kv.get("zindex", "0"))
            self.assertGreater(z, z_card, f"{kind} must sit strictly above glass card (z={z} <= {z_card})")

            px, py = parse_pair(kv["position"])
            if kind == "image":
                sz = float(kv["size"]) + 2 * float(kv.get("border_size", "0"))
                w, h = sz, sz
                name = "logo"
            elif kind == "input-field":
                w, h = parse_pair(kv["size"])
                w += 2 * float(kv.get("outline_thickness", "0"))
                h += 2 * float(kv.get("outline_thickness", "0"))
                name = "input-field"
            else:
                # Conservative Pango 96-DPI pt->px estimate: height = pt * 1.35, avg glyph width = pt * 0.78
                pt = float(kv["font_size"])
                txt = kv["text"]
                if "$TIME" in txt:
                    est_chars = 5
                    name = "clock"
                elif "date" in txt:
                    # Longest rendered string for "OSmund • Wed, 30 Sep 2026"
                    est_chars = 28
                    name = "date"
                else:
                    est_chars = 22
                    name = "capslock"
                w = est_chars * pt * 0.78
                h = pt * 1.35

            left, right = px - w / 2, px + w / 2
            bottom, top = py - h / 2, py + h / 2
            fg_boxes.append((name, left, right, bottom, top))

            # Must fit strictly inside card with >= 24px breathing room on every edge
            self.assertGreaterEqual(left, card_left + 24, f"{name} overflows card left edge")
            self.assertLessEqual(right, card_right - 24, f"{name} overflows card right edge")
            self.assertGreaterEqual(bottom, card_bottom + 24, f"{name} overflows card bottom edge")
            self.assertLessEqual(top, card_top - 24, f"{name} overflows card top edge")

        # Verify vertical ordering with zero widget-to-widget overlap
        fg_boxes.sort(key=lambda b: b[4], reverse=True)
        for (n1, _, _, b1, _), (n2, _, _, _, t2) in zip(fg_boxes, fg_boxes[1:]):
            self.assertGreaterEqual(
                b1,
                t2 + 6,
                f"Vertical overlap/crowding between {n1} (bottom={b1:.1f}) and {n2} (top={t2:.1f})",
            )


if __name__ == "__main__":
    unittest.main()

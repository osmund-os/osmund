#!/usr/bin/env python3
"""Unit tests for OSmund-first path & brand asset resolution with legacy `obuntu` read fallbacks."""
from __future__ import annotations

import pathlib as _pl
import sys as _sys

_LIB = next(p for p in _pl.Path(__file__).resolve().parents if (p / "obuntu_testenv.py").is_file())
if str(_LIB) not in _sys.path:
    _sys.path.insert(0, str(_LIB))
import obuntu_testenv  # noqa: E402,F401

import os  # noqa: E402
import tempfile  # noqa: E402
import unittest  # noqa: E402
from unittest import mock  # noqa: E402

from ai import osmund_paths as OP  # noqa: E402


class OsmundPathsTests(unittest.TestCase):
    def test_primary_and_legacy_read_fallback(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            cfg = _pl.Path(td) / "cfg"
            with mock.patch.dict(os.environ, {"XDG_CONFIG_HOME": str(cfg)}):
                # Neither exists -> defaults to primary OSmund path
                p0 = OP.resolve_read("pilot.json", kind="config")
                self.assertEqual(p0, cfg / "osmund/pilot.json")

                # Only legacy exists -> falls back cleanly for read
                leg = cfg / "obuntu/pilot.json"
                leg.parent.mkdir(parents=True, exist_ok=True)
                leg.write_text("{}")
                self.assertEqual(OP.resolve_read("pilot.json", kind="config"), leg)

                # Primary OSmund exists -> wins over legacy
                pri = cfg / "osmund/pilot.json"
                pri.parent.mkdir(parents=True, exist_ok=True)
                pri.write_text("{}")
                self.assertEqual(OP.resolve_read("pilot.json", kind="config"), pri)

    def test_brand_constants_and_logo_svg(self) -> None:
        self.assertEqual(OP.BRAND_NAME, "OSmund")
        self.assertEqual(OP.BRAND_URL, "https://osmund.uk")
        self.assertEqual(OP.BRAND_REPO, "https://github.com/osmund-os/osmund")
        logo = OP.brand_logo_path("scarlet")
        self.assertTrue(logo.is_file(), f"Missing brand logo SVG: {logo}")
        self.assertIn("<svg", logo.read_text(encoding="utf-8"))


if __name__ == "__main__":
    unittest.main()

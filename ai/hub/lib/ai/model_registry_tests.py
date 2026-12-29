#!/usr/bin/env python3
"""Unit tests for the canonical OSmund Open-Weight Model Registry."""
from __future__ import annotations

import pathlib as _pl
import sys as _sys

_LIB = next(p for p in _pl.Path(__file__).resolve().parents if (p / "obuntu_testenv.py").is_file())
if str(_LIB) not in _sys.path:
    _sys.path.insert(0, str(_LIB))
import obuntu_testenv  # noqa: E402,F401

import unittest  # noqa: E402

from ai import model_registry as MR  # noqa: E402


class ModelRegistryTests(unittest.TestCase):
    def test_registry_schema_and_zero_weights_policy(self):
        reg = MR.load_registry()
        self.assertEqual(reg["schema_version"], 1)
        hp = reg["hosting_policy"]
        self.assertTrue(hp["weights_in_git_forbidden"])
        self.assertEqual(hp["idle_vram_target_mb"], 0)
        self.assertEqual(hp["rtd3_d3cold_idle_sec"], 300)
        self.assertEqual(hp["canonical_hf_org"], "huggingface.co/osmund-os")

        ids = [m["id"] for m in reg["models"]]
        self.assertEqual(len(ids), len(set(ids)), "Duplicate model ids in registry.json")
        self.assertGreaterEqual(len(ids), 11)
        for m in reg["models"]:
            self.assertTrue(m["id"].startswith("osmund-"), m["id"])
            self.assertTrue(m["legacy_id"].startswith("obuntu-"), m["legacy_id"])
            self.assertIn(m["min_tier"], ("ultra_low", "cpu_standard", "gpu_pro"))
            self.assertIn(m["licence"], ("MIT", "Apache-2.0"))
            self.assertGreater(float(m["runtime_size_mb"]), 0.0)
            self.assertTrue(m["hf_repo"].startswith("osmund-os/"))

    def test_canonical_and_legacy_lookup(self):
        m1 = MR.get_model("osmund-actor-pro")
        m2 = MR.get_model("obuntu-actor-pro")
        self.assertIsNotNone(m1)
        self.assertEqual(m1, m2)
        self.assertIn("65.15%", m1["verified_eval"]["score"])
        self.assertIsNotNone(MR.get_model("osmund-cortex-4b"))
        self.assertIsNone(MR.get_model("does-not-exist"))

    def test_tier_footprints_and_ultra_low_ceiling(self):
        ultra_mb = MR.estimate_tier_footprint_mb("ultra_low")
        std_mb = MR.estimate_tier_footprint_mb("cpu_standard")
        pro_mb = MR.estimate_tier_footprint_mb("gpu_pro")
        self.assertLess(ultra_mb, 560.0, f"ultra_low footprint exceeded 560 MB ceiling: {ultra_mb}")
        self.assertGreater(std_mb, ultra_mb)
        self.assertGreater(pro_mb, std_mb)


if __name__ == "__main__":
    unittest.main()

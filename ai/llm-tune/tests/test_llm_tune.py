#!/usr/bin/env python3
"""CPU-only unit tests for osmund-llm-tune (4-tier VRAM/RAM/NVMe/RPC LLM hardware tuner)."""
from __future__ import annotations

import json
import os
import pathlib
import subprocess
import sys
import unittest

AI_ROOT = pathlib.Path(__file__).resolve().parents[2]
HUB_LIB = AI_ROOT / "hub/lib"
TUNER_BIN = AI_ROOT / "llm-tune/bin/osmund-llm-tune"

if str(HUB_LIB) not in sys.path:
    sys.path.insert(0, str(HUB_LIB))

from ai import llm_engine as le  # noqa: E402


class TestOsmundLlmTune(unittest.TestCase):
    def test_monorepo_dirs_resolved(self):
        self.assertTrue(le.SYS_PROFILES_DIR.is_dir(), f"Missing profiles dir: {le.SYS_PROFILES_DIR}")
        self.assertTrue((le.SYS_PROFILES_DIR / "adaptive-generic.toml").is_file())
        self.assertTrue((le.SYS_PROFILES_DIR / "dell-precision-7680.toml").is_file())
        self.assertTrue(le.NATIVE_SRC_DIR.is_dir(), f"Missing native src dir: {le.NATIVE_SRC_DIR}")
        self.assertTrue((le.NATIVE_SRC_DIR / "test_patches.cpp").is_file())
        self.assertTrue((le.llama_patch_dir("engram") / "apply.sh").is_file())

    def test_engine_self_test_and_native_patches(self):
        res = le.run_self_test(test_native=True)
        self.assertEqual(res["status"], "PASSED")
        self.assertEqual(res["synthetic_plans"]["dense_8b"], "full-vram")
        self.assertEqual(res["synthetic_plans"]["moe_35b"], "vram-ram-moe")
        self.assertEqual(res["synthetic_plans"]["deepseek_v41_iq1m"], "vram-ram-nvme-moe")
        self.assertGreater(res["synthetic_plans"]["rpc_ngl"], 0)
        self.assertGreater(res["synthetic_plans"]["cpu_only_moe_tok_s"], 10.0)

    def test_rtd3_socket_units(self):
        units = le.render_rtd3_socket_units(["llama-server", "-m", "/models/m.gguf"], port=8080, idle_sec=300)
        self.assertTrue(units)
        joined = "\n".join(units.values())
        self.assertIn("300", joined)
        self.assertIn("8080", joined)

    def test_cli_help_and_profile_list(self):
        env = dict(os.environ, CUDA_VISIBLE_DEVICES="", PYTHONDONTWRITEBYTECODE="1")
        r_help = subprocess.run(
            [sys.executable, str(TUNER_BIN), "--help"],
            capture_output=True, text=True, env=env, timeout=20,
        )
        self.assertEqual(r_help.returncode, 0, r_help.stderr)
        self.assertIn("probe", r_help.stdout)
        self.assertIn("plan", r_help.stdout)

        r_prof = subprocess.run(
            [sys.executable, str(TUNER_BIN), "profile", "list", "--json"],
            capture_output=True, text=True, env=env, timeout=20,
        )
        self.assertEqual(r_prof.returncode, 0, r_prof.stderr)
        profiles = json.loads(r_prof.stdout)
        ids = {p["profile_id"] for p in profiles}
        self.assertIn("adaptive-generic", ids)
        self.assertIn("dell-precision-7680", ids)
        self.assertIn("headless-cpu-node", ids)
        self.assertIn("workstation-gpu-16g", ids)

    def test_cli_self_test_flag(self):
        env = dict(os.environ, CUDA_VISIBLE_DEVICES="", PYTHONDONTWRITEBYTECODE="1")
        r = subprocess.run(
            [sys.executable, str(TUNER_BIN), "self-test", "--json"],
            capture_output=True, text=True, env=env, timeout=60,
        )
        self.assertEqual(r.returncode, 0, r.stderr)
        data = json.loads(r.stdout)
        self.assertEqual(data["status"], "PASSED")

    def test_speculative_draft_decoding_plan_flags_and_roofline(self):
        import tempfile
        hw = le.probe_hardware(allow_wake_gpu=False, run_bench=False)
        prof, _ = le.load_effective_profile(hw)
        with tempfile.TemporaryDirectory(prefix="osmund-spec-gguf-") as td:
            p = pathlib.Path(td) / "qwen3-8b-q4k.gguf"
            le._write_synthetic_gguf(
                p,
                {
                    "general.architecture": (8, "qwen3"),
                    "qwen3.block_count": (4, 32),
                    "qwen3.embedding_length": (4, 4096),
                    "qwen3.attention.head_count": (4, 32),
                    "qwen3.attention.head_count_kv": (4, 8),
                },
                [("token_embd.weight", [4096, 151936], 12), ("output.weight", [4096, 151936], 12)]
                + [(f"blk.{i}.attn_q.weight", [4096, 4096], 12) for i in range(32)]
                + [(f"blk.{i}.ffn_gate.weight", [4096, 12288], 12) for i in range(32)],
            )
            ana = le.inspect_gguf(str(p))
            base = le.plan_model(hw, prof, ana, ctx=8192)
            spec = le.plan_model(hw, prof, ana, ctx=8192, draft_model="/models/qwen3-0.6b-q4k.gguf", draft_max=6, draft_p_min=0.65)
            self.assertFalse(base["speculative"]["enabled"])
            self.assertTrue(spec["speculative"]["enabled"])
            cmd = spec["commands"]["llama_cpp"]
            self.assertIn("--model-draft", cmd)
            self.assertIn("/models/qwen3-0.6b-q4k.gguf", cmd)
            self.assertIn("--draft-max", cmd)
            self.assertIn("6", cmd)
            self.assertIn("--draft-p-min", cmd)
            self.assertIn("0.65", cmd)
            self.assertGreater(spec["roofline"]["estimated_tok_s_high"], base["roofline"]["estimated_tok_s_high"])


if __name__ == "__main__":
    unittest.main()

"""Unit tests for tools/training/scratch/hybrid_attn_experiment.py (O(1) KV-cache GLA hybrid)."""
from __future__ import annotations

import importlib.util
import pathlib
import sys
import unittest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[1]))
import hybrid_attn_experiment as HA  # noqa: E402

HAS_TORCH_TF = (
    importlib.util.find_spec("torch") is not None
    and importlib.util.find_spec("transformers") is not None
)


class HybridAttnExperimentTests(unittest.TestCase):
    def test_layer_split_and_kv_cache_accounting(self) -> None:
        self.assertEqual(HA.linear_layer_indices(6, full_every=3), (0, 1, 3, 4))
        self.assertEqual(HA.linear_layer_indices(12, full_every=4), (0, 1, 2, 4, 5, 6, 8, 9, 10))
        kv_pure = HA.kv_cache_bytes(n_full_layers=6, n_linear_layers=0, heads=4, kv_heads=2, head_dim=64, seq_len=4096)
        kv_hyb = HA.kv_cache_bytes(n_full_layers=2, n_linear_layers=4, heads=4, kv_heads=2, head_dim=64, seq_len=4096)
        self.assertEqual(kv_pure["compression_ratio"], 1.0)
        self.assertGreater(kv_hyb["compression_ratio"], 2.0)
        # Linear state size is O(1): unchanged from 4k to 32k context
        kv_hyb_32k = HA.kv_cache_bytes(n_full_layers=2, n_linear_layers=4, heads=4, kv_heads=2, head_dim=64, seq_len=32768)
        self.assertEqual(kv_hyb["linear_state_bytes"], kv_hyb_32k["linear_state_bytes"])
        self.assertEqual(
            HA.ALL_ARMS,
            (
                "full-gqa",
                "hybrid-2to1",
                "hybrid-2to1-engram",
                "hybrid-falcon1a",
                "hybrid-falcon3a",
                "hybrid-falcon1",
            ),
        )

    @unittest.skipUnless(HAS_TORCH_TF, "torch/transformers not installed")
    def test_gla_causality_and_hybrid_llama_forward_backward(self) -> None:
        import torch
        from transformers import LlamaConfig, LlamaForCausalLM

        gla = HA.GatedLinearAttention(hidden_size=32, num_heads=4)
        x1 = torch.randn(1, 8, 32)
        x2 = x1.clone()
        x2[:, 5:, :] = torch.randn(1, 3, 32)
        y1, _ = gla(x1)
        y2, _ = gla(x2)
        # Strict causality: changing tokens >= 5 must not affect outputs at positions < 5
        self.assertTrue(torch.allclose(y1[:, :5, :], y2[:, :5, :], atol=1e-5))

        cfg = LlamaConfig(
            vocab_size=64, hidden_size=32, intermediate_size=64, num_hidden_layers=6,
            num_attention_heads=4, num_key_value_heads=2, max_position_embeddings=64,
            rms_norm_eps=1e-5, tie_word_embeddings=True,
        )
        lm = LlamaForCausalLM(cfg)
        lin_idx = HA.convert_llama_to_hybrid(lm, full_every=3)
        self.assertEqual(lin_idx, (0, 1, 3, 4))
        ids = torch.randint(0, 64, (2, 12))
        logits = lm(input_ids=ids).logits
        self.assertEqual(tuple(logits.shape), (2, 12, 64))
        logits.sum().backward()
        self.assertIsNotNone(lm.model.layers[0].self_attn.g_proj.weight.grad)

    @unittest.skipUnless(HAS_TORCH_TF, "torch/transformers not installed")
    def test_falcon_variants_causality_recurrent_equivalence_and_backward(self) -> None:
        import torch
        from transformers import LlamaConfig, LlamaForCausalLM

        torch.manual_seed(123)
        x = torch.randn(2, 13, 32)
        x_mut = x.clone()
        x_mut[:, 7:, :] = torch.randn(2, 6, 32)

        variants = [
            ("falcon1a", HA.Falcon1AAttention(hidden_size=32, num_heads=4)),
            ("falcon3a", HA.Falcon3AAttention(hidden_size=32, num_heads=4, window_size=4)),
            # Non-divisible seqlen=13 with chunk_size=4 exercises multi-chunk + trailing partial chunk WY solve
            ("falcon1", HA.Falcon1Attention(hidden_size=32, num_heads=4, chunk_size=4)),
        ]

        for name, mod in variants:
            with self.subTest(variant=name):
                y_par, _ = mod(x)
                y_rec = mod.forward_recurrent(x)
                # Parallel / chunk-WY form must match exact O(1)-state recurrence
                self.assertTrue(
                    torch.allclose(y_par, y_rec, atol=1e-4, rtol=1e-4),
                    f"{name} max diff={(y_par - y_rec).abs().max().item():.6f}",
                )
                # Boundary sentinel (x_1 = 0, eta_1 = 0): fresh S_0 = 0 gives zero readout at t = 0
                self.assertTrue(torch.allclose(y_par[:, 0, :], torch.zeros_like(y_par[:, 0, :]), atol=1e-6))

                # Strict causality: mutating tokens >= 7 must not affect outputs < 7
                y_mut, _ = mod(x_mut)
                self.assertTrue(torch.allclose(y_par[:, :7, :], y_mut[:, :7, :], atol=1e-5))

                # Full hybrid Llama forward + backward gradient flow
                cfg = LlamaConfig(
                    vocab_size=64, hidden_size=32, intermediate_size=64, num_hidden_layers=6,
                    num_attention_heads=4, num_key_value_heads=2, max_position_embeddings=64,
                    rms_norm_eps=1e-5, tie_word_embeddings=True,
                )
                lm = LlamaForCausalLM(cfg)
                lin_idx = HA.convert_llama_to_hybrid(lm, full_every=3, kind=name, window_size=4, chunk_size=4)
                self.assertEqual(lin_idx, (0, 1, 3, 4))
                ids = torch.randint(0, 64, (2, 13))
                logits = lm(input_ids=ids).logits
                self.assertEqual(tuple(logits.shape), (2, 13, 64))
                logits.sum().backward()
                attn0 = lm.model.layers[0].self_attn
                self.assertIsNotNone(attn0.beta_proj.weight.grad)
                self.assertIsNotNone(attn0.lambda_proj.weight.grad)

                # BF16 autocast compatibility (guards against CUDA triangular_solve BFloat16 failure)
                lm.zero_grad(set_to_none=True)
                with torch.amp.autocast("cpu", dtype=torch.bfloat16):
                    logits_bf16 = lm(input_ids=ids).logits
                self.assertTrue(torch.isfinite(logits_bf16.float()).all())
                logits_bf16.float().sum().backward()
                self.assertIsNotNone(attn0.beta_proj.weight.grad)

    def test_s2_pretrain_efficiency_hyperparams_parsing(self) -> None:
        import s2_sharded_pretrain as SP

        hp_default = SP.hyperparams({})
        self.assertEqual(hp_default["hybrid_attn"], "off")
        self.assertEqual(hp_default["qat"], "off")

        hp_fused = SP.hyperparams({"OBUNTU_S2_HYBRID_ATTN": "gla-2to1", "OBUNTU_S2_QAT": "paretoq-2bit"})
        self.assertEqual(hp_fused["hybrid_attn"], "gla-2to1")
        self.assertEqual(hp_fused["qat"], "paretoq-2bit")

    @unittest.skipUnless(HAS_TORCH_TF, "torch/transformers not installed")
    def test_s2_pretrain_fuses_gla_engram_and_qat(self) -> None:
        import torch
        import s2_sharded_pretrain as SP

        hp = SP.hyperparams({
            "OBUNTU_S2_ENGRAM_TABLE_MULT": "1.0",
            "OBUNTU_S2_HYBRID_ATTN": "gla-2to1",
            "OBUNTU_S2_QAT": "paretoq-2bit",
        })
        model, _ = SP.build_engram_model(
            vocab=64, eos_id=2, small=True, layers=6, hp=hp, tokenizer_file=None, saved=None,
        )
        eff = SP.apply_s2_efficiency_transforms(model, hybrid_attn=hp["hybrid_attn"], qat=hp["qat"])
        self.assertEqual(eff["linear_layers"], [0, 1, 3, 4])
        self.assertGreater(eff["qat_replaced"], 0)

        ids = torch.randint(0, 64, (2, 10))
        logits = model(input_ids=ids).logits
        self.assertEqual(tuple(logits.shape), (2, 10, 64))
        self.assertTrue(torch.isfinite(logits).all())
        logits.sum().backward()
        # Verify gradients flow through GLA, QAT, and Engram layers simultaneously
        self.assertIsNotNone(model.lm.model.layers[0].self_attn.g_proj.weight.grad)
        self.assertIsNotNone(model.lm.model.layers[0].mlp.gate_proj.scale.grad)


if __name__ == "__main__":
    unittest.main()

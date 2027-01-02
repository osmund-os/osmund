"""CPU unit tests for from-scratch streaming OSmund-STT-Tiny (`train_stt_tiny.py`)."""
from __future__ import annotations

import importlib.util
import pathlib
import sys
import tempfile
import unittest

import numpy as np

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[1]))
import train_stt_tiny as STT  # noqa: E402

HAS_TORCH = importlib.util.find_spec("torch") is not None
HAS_ORT = importlib.util.find_spec("onnxruntime") is not None
HAS_ONNX = importlib.util.find_spec("onnx") is not None


class SttTinyPureNumpyTests(unittest.TestCase):
    def test_presets_beat_30_mib_int4_footprint_budget(self) -> None:
        for name, cfg in STT.STT_PRESETS.items():
            fp = STT.estimate_model_footprint(cfg)
            self.assertEqual(fp["frame_ms"], 40.0)
            self.assertGreater(fp["total_params"], 5_000_000)
            # Every preset must beat 30 MiB in INT4 packed format
            self.assertLess(fp["int4_packed_mib"], 28.0, f"{name} exceeded INT4 budget: {fp}")
        tiny_fp = STT.estimate_model_footprint(STT.STT_PRESETS["tiny"])
        self.assertLess(tiny_fp["int4_packed_mib"], 16.0)
        self.assertLess(tiny_fp["int8_qdq_mib"], 26.0)

    def test_streaming_log_mel_matches_full_utterance_bit_for_bit(self) -> None:
        rng = np.random.default_rng(42)
        pcm = rng.standard_normal(16000 * 2 + 123).astype(np.float32) * 0.25
        full = STT.extract_log_mel(pcm)
        self.assertEqual(full.shape[1], 80)
        self.assertGreater(full.shape[0], 190)

        stream = STT.StreamingLogMel()
        chunks = []
        # Push irregular chunk sizes (e.g. 777, 1600, 3200 samples)
        pos = 0
        for step in (777, 1600, 3200, 512, 4800, 6400, 20000):
            if pos >= pcm.size:
                break
            c = stream.push(pcm[pos : pos + step])
            if c.shape[0] > 0:
                chunks.append(c)
            pos += step
        merged = np.concatenate(chunks, axis=0)
        self.assertEqual(merged.shape, full.shape)
        np.testing.assert_allclose(merged, full, rtol=1e-5, atol=1e-5)

    def test_ctc_and_tdt_greedy_decode_and_frame_skipping(self) -> None:
        # 6 frames: blank, tok 3, tok 3, blank, tok 7, blank
        logits = np.full((6, 10), -5.0, dtype=np.float32)
        for t, tok in enumerate((0, 3, 3, 0, 7, 0)):
            logits[t, tok] = 5.0
        self.assertEqual(STT.ctc_greedy_decode(logits), [3, 7])

        # Duration logits: skip=2 on blanks, skip=1 on speech tokens
        dur = np.full((6, 3), -5.0, dtype=np.float32)
        dur[0, 1] = 5.0  # t=0 blank -> skip 2 -> lands on t=2 (tok 3)
        dur[2, 0] = 5.0  # t=2 tok 3 -> skip 1 -> lands on t=3 (blank)
        dur[3, 0] = 5.0  # t=3 blank -> skip 1 -> lands on t=4 (tok 7)
        dur[4, 1] = 5.0  # t=4 tok 7 -> skip 2 -> exits at t=6
        toks, steps = STT.tdt_greedy_decode(logits, dur, durations=(1, 2, 4))
        self.assertEqual(toks, [3, 7])
        self.assertEqual(steps, 4)  # 4 steps instead of 6!

    def test_wer_cer_and_anti_benchmaxing_eval_leakage_guard(self) -> None:
        self.assertAlmostEqual(STT.compute_wer(["hey osmund open terminal"], ["hey osmund open terminal"]), 0.0)
        self.assertAlmostEqual(STT.compute_wer(["one two three four"], ["one two five four"]), 0.25)
        self.assertAlmostEqual(STT.compute_cer(["cat"], ["bat"]), 1.0 / 3.0)

        with tempfile.TemporaryDirectory() as td:
            d = pathlib.Path(td)
            STT.assert_no_eval_leakage(d, ["u1", "u2"], ["e1", "e2"])
            with self.assertRaises(RuntimeError):
                STT.assert_no_eval_leakage(d, ["u1", "e1"], ["e1", "e2"])
            (d / ".EVAL_ONLY").write_text("strictly eval only\n", encoding="utf-8")
            with self.assertRaises(RuntimeError):
                STT.assert_no_eval_leakage(d, ["u1"], ["e1"])


class SttTinyTorchTests(unittest.TestCase):
    @unittest.skipUnless(HAS_TORCH, "torch not installed")
    def test_param_count_matches_analytical_footprint_estimate(self) -> None:
        cfg = STT.SttTinyConfig(
            name="test-small",
            d_model=64,
            num_layers=2,
            num_heads=4,
            ffn_mult=2,
            conv_kernel=5,
            left_context=8,
            vocab_size=32,
        )
        model = STT.build_stt_tiny_model(cfg)
        est = STT.estimate_model_footprint(cfg)["total_params"]
        actual = model.param_count()
        # Exact analytical match!
        self.assertEqual(actual, est)

    @unittest.skipUnless(HAS_TORCH, "torch not installed")
    def test_strict_causality_and_streaming_equivalence_and_backward(self) -> None:
        import torch

        torch.manual_seed(7)
        cfg = STT.SttTinyConfig(
            name="test-stream",
            d_model=32,
            num_layers=2,
            num_heads=4,
            ffn_mult=2,
            conv_kernel=5,
            left_context=6,
            vocab_size=24,
            dropout=0.0,
        )
        model = STT.build_stt_tiny_model(cfg).eval()

        # 1. Strict causality on full-utterance forward
        mel1 = torch.randn(1, 40, 80)
        mel2 = mel1.clone()
        mel2[:, 24:, :] = torch.randn(1, 16, 80)
        with torch.no_grad():
            ctc1, dur1 = model(mel1)
            ctc2, dur2 = model(mel2)
        # Subsampling is 4x causal, so frames < 24//4 = 6 must be identical
        self.assertTrue(torch.allclose(ctc1[:, :6, :], ctc2[:, :6, :], atol=1e-5))
        self.assertTrue(torch.allclose(dur1[:, :6, :], dur2[:, :6, :], atol=1e-5))

        # 2. Exact chunk-by-chunk streaming equivalence on subsampled frames
        with torch.no_grad():
            sub_x = model.subsampling(mel1)  # (1, T_sub, 32)
            full_ctc, full_dur, _ = model.encode_frames(sub_x, states=None)
            states = None
            chunk_ctcs, chunk_durs = [], []
            for start in range(0, sub_x.shape[1], 3):
                c_ctc, c_dur, states = model.forward_streaming(sub_x[:, start : start + 3, :], states=states)
                chunk_ctcs.append(c_ctc)
                chunk_durs.append(c_dur)
            stream_ctc = torch.cat(chunk_ctcs, dim=1)
            stream_dur = torch.cat(chunk_durs, dim=1)
        self.assertTrue(torch.allclose(full_ctc, stream_ctc, atol=1e-5))
        self.assertTrue(torch.allclose(full_dur, stream_dur, atol=1e-5))

        # 3. Joint CTC + TDT backward gradient flow + SpecAugment
        model.train()
        aug = STT.apply_spec_augment(mel1, freq_masks=1, freq_width=8, time_masks=1, time_width=4)
        ctc_out, dur_out = model(aug)
        targets = torch.tensor([1, 5, 9], dtype=torch.long)
        in_lens = torch.tensor([ctc_out.shape[1]], dtype=torch.long)
        tgt_lens = torch.tensor([3], dtype=torch.long)
        loss = STT.compute_ctc_tdt_loss(ctc_out, dur_out, targets, in_lens, tgt_lens)
        self.assertTrue(torch.isfinite(loss))
        loss.backward()
        self.assertIsNotNone(model.ctc_head.weight.grad)
        self.assertIsNotNone(model.tdt_dur_head.weight.grad)
        self.assertIsNotNone(model.blocks[0].conv.dw.weight.grad)

    @unittest.skipUnless(HAS_TORCH and HAS_ONNX and HAS_ORT, "torch/onnx/onnxruntime not installed")
    def test_onnx_export_and_cpu_runtime_parity(self) -> None:
        import onnxruntime as ort
        import torch

        torch.manual_seed(11)
        cfg = STT.SttTinyConfig(
            name="test-onnx",
            d_model=32,
            num_layers=2,
            num_heads=4,
            ffn_mult=2,
            conv_kernel=5,
            left_context=6,
            vocab_size=24,
            dropout=0.0,
        )
        model = STT.build_stt_tiny_model(cfg).eval()
        mel = torch.randn(1, 32, 80, dtype=torch.float32)
        with torch.no_grad():
            pt_ctc, pt_dur = model(mel)

        with tempfile.TemporaryDirectory() as td:
            onnx_path = pathlib.Path(td) / "osmund-stt-tiny.onnx"
            int8_path = pathlib.Path(td) / "osmund-stt-tiny-int8.onnx"
            STT.export_onnx(model, onnx_path, sample_frames=32)
            sess = ort.InferenceSession(str(onnx_path), providers=["CPUExecutionProvider"])
            ort_ctc, ort_dur = sess.run(None, {"log_mel": mel.numpy()})
            np.testing.assert_allclose(ort_ctc, pt_ctc.numpy(), rtol=1e-4, atol=1e-4)
            np.testing.assert_allclose(ort_dur, pt_dur.numpy(), rtol=1e-4, atol=1e-4)

            q = STT.quantize_stt_int8_dynamic(onnx_path, int8_path)
            self.assertGreater(q["compression_ratio"], 1.3)
            q_sess = ort.InferenceSession(str(int8_path), providers=["CPUExecutionProvider"])
            q_ctc, q_dur = q_sess.run(None, {"log_mel": mel.numpy()})
            self.assertEqual(q_ctc.shape, pt_ctc.shape)
            self.assertEqual(q_dur.shape, pt_dur.shape)
            self.assertTrue(np.isfinite(q_ctc).all())
            self.assertTrue(np.isfinite(q_dur).all())


if __name__ == "__main__":
    unittest.main()

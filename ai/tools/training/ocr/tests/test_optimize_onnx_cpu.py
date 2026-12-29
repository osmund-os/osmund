"""Unit tests for tools/training/optimize_onnx_cpu.py."""
from __future__ import annotations

import pathlib
import sys
import types
import unittest

import numpy as np

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[2]))
import optimize_onnx_cpu as OPT  # noqa: E402


class OptimizeOnnxCpuTests(unittest.TestCase):
    def test_pad_ocr_crop_shape_and_edge_padding(self):
        img = np.full((32, 40), 255, dtype=np.uint8)
        img[:, -1] = 0
        out = OPT.pad_ocr_crop(img, target_w=160, mean=0.5, std=0.25)
        self.assertEqual(out.shape, (1, 1, 32, 160))
        self.assertEqual(out.dtype, np.float32)
        self.assertAlmostEqual(float(out[0, 0, 0, 0]), 2.0, places=4)
        self.assertAlmostEqual(float(out[0, 0, 0, 39]), -2.0, places=4)
        # Edge-replicated padding preserves last column value
        self.assertAlmostEqual(float(out[0, 0, 0, 159]), -2.0, places=4)

    def test_select_head_nodes_to_exclude(self):
        nodes = [
            types.SimpleNamespace(name="conv0", output=["a"]),
            types.SimpleNamespace(name="conv1", output=["b"]),
            types.SimpleNamespace(name="head", output=["logits"]),
        ]
        outs = [types.SimpleNamespace(name="logits")]
        excl = OPT.select_head_nodes_to_exclude(nodes, outs, tail_count=1)
        self.assertEqual(excl, ["head"])

    def test_select_multi_head_centernet_nodes_and_rgb_prep(self):
        nodes = [
            types.SimpleNamespace(name="stem", output=["f0"]),
            types.SimpleNamespace(name="body", output=["f1"]),
            types.SimpleNamespace(name="head_hm", output=["hm"]),
            types.SimpleNamespace(name="head_wh", output=["wh"]),
            types.SimpleNamespace(name="head_off", output=["off"]),
        ]
        outs = [
            types.SimpleNamespace(name="hm"),
            types.SimpleNamespace(name="wh"),
            types.SimpleNamespace(name="off"),
        ]
        excl = OPT.select_head_nodes_to_exclude(nodes, outs, tail_count=1)
        self.assertEqual(set(excl), {"head_hm", "head_wh", "head_off"})

        rgb = np.full((64, 96, 3), 255, dtype=np.uint8)
        x = OPT.prepare_rgb_image(rgb, size=(48, 32))
        self.assertEqual(x.shape, (1, 3, 32, 48))
        self.assertEqual(x.dtype, np.float32)

    def test_quantize_vision_qdq_and_verify_parity_end_to_end(self):
        try:
            import onnx
            from onnx import TensorProto, helper, numpy_helper
            import onnxruntime  # noqa: F401
        except ImportError:
            self.skipTest("onnx / onnxruntime not installed")
        import tempfile

        rng = np.random.default_rng(7)
        w1 = rng.normal(0, 0.25, (16, 3, 3, 3)).astype(np.float32)
        w2 = rng.normal(0, 0.25, (16, 16, 3, 3)).astype(np.float32)
        w_hm = rng.normal(0, 0.2, (2, 16, 1, 1)).astype(np.float32)
        w_wh = rng.normal(0, 0.2, (2, 16, 1, 1)).astype(np.float32)

        graph = helper.make_graph(
            [
                helper.make_node("Conv", ["x", "w1"], ["c1"], name="stem_conv", pads=[1, 1, 1, 1]),
                helper.make_node("Relu", ["c1"], ["r1"], name="stem_relu"),
                helper.make_node("Conv", ["r1", "w2"], ["c2"], name="body_conv", pads=[1, 1, 1, 1]),
                helper.make_node("Relu", ["c2"], ["r2"], name="body_relu"),
                helper.make_node("Conv", ["r2", "w_hm"], ["hm"], name="head_hm"),
                helper.make_node("Conv", ["r2", "w_wh"], ["wh"], name="head_wh"),
            ],
            "tiny_centernet",
            [helper.make_tensor_value_info("x", TensorProto.FLOAT, [1, 3, 32, 32])],
            [
                helper.make_tensor_value_info("hm", TensorProto.FLOAT, [1, 2, 32, 32]),
                helper.make_tensor_value_info("wh", TensorProto.FLOAT, [1, 2, 32, 32]),
            ],
            initializer=[
                numpy_helper.from_array(w1, "w1"),
                numpy_helper.from_array(w2, "w2"),
                numpy_helper.from_array(w_hm, "w_hm"),
                numpy_helper.from_array(w_wh, "w_wh"),
            ],
        )
        model = helper.make_model(graph, opset_imports=[helper.make_opsetid("", 13)])
        model.ir_version = 8
        with tempfile.TemporaryDirectory() as td:
            src = pathlib.Path(td) / "det.onnx"
            dst = pathlib.Path(td) / "det.int8.onnx"
            onnx.save(model, str(src))
            samples = [rng.normal(0, 1.0, (1, 3, 32, 32)).astype(np.float32) for _ in range(8)]
            rep = OPT.quantize_vision_qdq(src, dst, samples, num_samples=8, tail_count=2)
            self.assertIn("head_hm", rep["excluded_fp32_nodes"])
            self.assertIn("head_wh", rep["excluded_fp32_nodes"])
            self.assertTrue(dst.is_file())
            par = OPT.verify_quantized_parity(src, dst, samples[:3], runs=5)
            self.assertGreater(par["min_cosine"], 0.98)

    def test_quant_pre_process_falls_back_when_sympy_missing(self):
        calls: list[dict[str, object]] = []

        def fake_qpp(src, dst, **kwargs):
            calls.append({"src": src, "dst": dst, **kwargs})
            if not kwargs.get("skip_symbolic_shape"):
                raise ImportError("sympy is required for symbolic shape inference")

        fake_mod = types.ModuleType("onnxruntime.quantization")
        fake_mod.quant_pre_process = fake_qpp  # type: ignore[attr-defined]
        fake_root = types.ModuleType("onnxruntime")
        fake_root.quantization = fake_mod  # type: ignore[attr-defined]
        prev_root = sys.modules.get("onnxruntime")
        prev_q = sys.modules.get("onnxruntime.quantization")
        try:
            sys.modules["onnxruntime"] = fake_root
            sys.modules["onnxruntime.quantization"] = fake_mod
            OPT._run_quant_pre_process(pathlib.Path("in.onnx"), pathlib.Path("out.onnx"))
        finally:
            if prev_root is None:
                sys.modules.pop("onnxruntime", None)
            else:
                sys.modules["onnxruntime"] = prev_root
            if prev_q is None:
                sys.modules.pop("onnxruntime.quantization", None)
            else:
                sys.modules["onnxruntime.quantization"] = prev_q
        self.assertEqual(len(calls), 2)
        self.assertNotIn("skip_symbolic_shape", calls[0])
        self.assertTrue(calls[1]["skip_symbolic_shape"])


if __name__ == "__main__":
    unittest.main()

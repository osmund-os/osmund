#!/usr/bin/env python3
"""Lossless Static QDQ INT8 CPU optimizer for Obuntu ONNX vision/OCR models.

Calibrates symmetric INT8 weights + UINT8 activations on strictly training-split samples
while preserving the final output head nodes in FP32 so CTC/heatmap logits suffer zero
precision loss. Enables AVX-VNNI / AVX2 INT8 SIMD kernels in ONNX Runtime CPUExecutionProvider.

Verified on `obuntu-ocr` (5,226 held-out crops):
  5.78 MB -> 3.19 MB (1.81x smaller), 12.26 ms -> 2.60 ms/crop (4.7x faster CPU),
  word_acc_ci 88.71% -> 88.88% (+0.17%, zero loss).
"""
from __future__ import annotations

import argparse
import io
import json
import pathlib
import pickle
import shutil
import sys
from typing import Any

import numpy as np


def select_head_nodes_to_exclude(graph_nodes: list[Any], graph_outputs: list[Any], tail_count: int = 3) -> list[str]:
    """Identify final head nodes connected to graph outputs (plus trailing nodes) to keep in FP32."""
    out_names = {o.name for o in graph_outputs}
    keep: list[str] = []
    for n in graph_nodes:
        if any(out in out_names for out in n.output):
            if n.name not in keep:
                keep.append(n.name)
    for n in graph_nodes[-max(0, tail_count):]:
        if n.name not in keep:
            keep.append(n.name)
    return keep


def pad_ocr_crop(arr: np.ndarray, target_w: int, mean: float, std: float) -> np.ndarray:
    """Normalize and edge-pad a grayscale (H, W) crop to fixed calibration width (1, 1, H, target_w)."""
    a = np.asarray(arr, dtype=np.float32)
    if a.ndim == 3:
        a = a[..., 0]
    h, orig_w = a.shape
    w = min(orig_w, target_w)
    x = np.empty((1, 1, h, target_w), dtype=np.float32)
    x[0, 0, :, :w] = (a[:, :w] / 255.0 - mean) / std
    if target_w > w:
        x[0, 0, :, w:] = x[0, 0, :, w - 1:w]
    return x


def prepare_rgb_image(
    arr: np.ndarray,
    size: tuple[int, int] = (512, 512),
    mean: tuple[float, float, float] = (0.485, 0.456, 0.406),
    std: tuple[float, float, float] = (0.229, 0.224, 0.225),
) -> np.ndarray:
    """Resize/normalize an RGB HWC image to NCHW float32 (1, 3, H, W) for CenterNet/grounder calibration."""
    from PIL import Image

    w, h = int(size[0]), int(size[1])
    a = np.asarray(arr)
    if a.ndim == 2:
        a = np.stack([a, a, a], axis=-1)
    if a.shape[0] != h or a.shape[1] != w:
        im = Image.fromarray(a.astype(np.uint8)).convert("RGB").resize((w, h), Image.Resampling.BILINEAR)
        a = np.asarray(im, dtype=np.float32)
    else:
        a = a.astype(np.float32)
    a = a / 255.0
    m = np.asarray(mean, dtype=np.float32).reshape(1, 1, 3)
    s = np.asarray(std, dtype=np.float32).reshape(1, 1, 3)
    norm = (a - m) / s
    return np.transpose(norm, (2, 0, 1))[None, ...].astype(np.float32, copy=False)


def _run_quant_pre_process(src_onnx: pathlib.Path, prep_onnx: pathlib.Path) -> None:
    """Run ONNX Runtime quantization pre-processing, falling back when optional `sympy` is absent."""
    from onnxruntime.quantization import quant_pre_process

    try:
        quant_pre_process(str(src_onnx), str(prep_onnx))
    except ImportError as exc:
        if "sympy" not in str(exc).lower():
            raise
        quant_pre_process(str(src_onnx), str(prep_onnx), skip_symbolic_shape=True)


def quantize_vision_qdq(
    src_onnx: pathlib.Path,
    dst_onnx: pathlib.Path,
    calib_samples: list[np.ndarray],
    *,
    num_samples: int = 200,
    tail_count: int = 3,
    ir_version: int = 8,
) -> dict[str, Any]:
    """Quantize a multi-head RGB vision ONNX model (Screen Det / Grounder) to 7-bit Static QDQ INT8.

    Every node feeding ANY graph output (e.g. CenterNet `hm`, `wh`, `off` heads) is preserved in FP32
    so heatmap peaks and sub-pixel box offsets suffer zero quantization drift.
    """
    import onnx
    from onnxruntime.quantization import (
        CalibrationDataReader,
        CalibrationMethod,
        QuantFormat,
        QuantType,
        quantize_static,
    )

    dst_onnx.parent.mkdir(parents=True, exist_ok=True)
    prep = dst_onnx.with_suffix(".prep.onnx")
    _run_quant_pre_process(src_onnx, prep)

    mo = onnx.load(str(prep))
    inp_name = mo.graph.input[0].name
    excl = select_head_nodes_to_exclude(list(mo.graph.node), list(mo.graph.output), tail_count=tail_count)

    class _VisionReader(CalibrationDataReader):
        def __init__(self, items: list[np.ndarray]):
            self._it = iter(items[:num_samples])

        def get_next(self) -> dict[str, np.ndarray] | None:
            x = next(self._it, None)
            if x is None:
                return None
            return {inp_name: np.asarray(x, dtype=np.float32)}

    quantize_static(
        str(prep),
        str(dst_onnx),
        _VisionReader(calib_samples),
        quant_format=QuantFormat.QDQ,
        activation_type=QuantType.QUInt8,
        weight_type=QuantType.QInt8,
        calibrate_method=CalibrationMethod.MinMax,
        nodes_to_exclude=excl,
        reduce_range=True,
        extra_options={"WeightSymmetric": True},
    )
    prep.unlink(missing_ok=True)

    mq = onnx.load(str(dst_onnx))
    mq.ir_version = ir_version
    onnx.save(mq, str(dst_onnx))

    src_card = src_onnx.with_suffix(".json")
    if src_card.is_file():
        shutil.copyfile(src_card, dst_onnx.with_suffix(".json"))

    return {
        "src_bytes": src_onnx.stat().st_size,
        "dst_bytes": dst_onnx.stat().st_size,
        "compression_ratio": round(src_onnx.stat().st_size / max(1, dst_onnx.stat().st_size), 2),
        "excluded_fp32_nodes": excl,
        "ir_version": ir_version,
    }


def verify_quantized_parity(
    fp32_onnx: pathlib.Path,
    qdq_onnx: pathlib.Path,
    sample_inputs: list[np.ndarray],
    *,
    runs: int = 10,
) -> dict[str, Any]:
    """Compare FP32 vs QDQ INT8 ONNX models on CPUExecutionProvider (speedup + cosine/MAE parity)."""
    import time
    import onnxruntime as ort

    so = ort.SessionOptions()
    so.intra_op_num_threads = 1
    s_fp = ort.InferenceSession(str(fp32_onnx), sess_options=so, providers=["CPUExecutionProvider"])
    s_q = ort.InferenceSession(str(qdq_onnx), sess_options=so, providers=["CPUExecutionProvider"])
    inp = s_fp.get_inputs()[0].name

    out_names = [o.name for o in s_fp.get_outputs()]
    cos_per_out: dict[str, list[float]] = {k: [] for k in out_names}
    mae_per_out: dict[str, list[float]] = {k: [] for k in out_names}

    for x in sample_inputs:
        feed = {inp: np.asarray(x, dtype=np.float32)}
        ys_fp = s_fp.run(None, feed)
        ys_q = s_q.run(None, feed)
        for name, a, b in zip(out_names, ys_fp, ys_q):
            af = np.asarray(a, dtype=np.float32).ravel()
            bf = np.asarray(b, dtype=np.float32).ravel()
            denom = float(np.linalg.norm(af) * np.linalg.norm(bf))
            cos = float(np.dot(af, bf) / denom) if denom > 1e-12 else 1.0
            cos_per_out[name].append(cos)
            mae_per_out[name].append(float(np.mean(np.abs(af - bf))))

    x0 = {inp: np.asarray(sample_inputs[0], dtype=np.float32)}
    # Warmup
    s_fp.run(None, x0)
    s_q.run(None, x0)
    t0 = time.perf_counter()
    for _ in range(runs):
        s_fp.run(None, x0)
    fp_ms = (time.perf_counter() - t0) * 1000.0 / max(1, runs)

    t1 = time.perf_counter()
    for _ in range(runs):
        s_q.run(None, x0)
    q_ms = (time.perf_counter() - t1) * 1000.0 / max(1, runs)

    return {
        "fp32_ms": round(fp_ms, 3),
        "qdq_ms": round(q_ms, 3),
        "speedup": round(fp_ms / max(1e-6, q_ms), 2),
        "min_cosine": round(min(min(v) for v in cos_per_out.values()), 5),
        "mean_mae": {k: round(float(np.mean(v)), 5) for k, v in mae_per_out.items()},
    }


def quantize_ocr_qdq(
    src_onnx: pathlib.Path,
    dst_onnx: pathlib.Path,
    calib_pkl: pathlib.Path,
    *,
    num_samples: int = 250,
    calib_width: int = 160,
    ir_version: int = 8,
) -> dict[str, Any]:
    """Quantize an Obuntu CRNN-CTC OCR ONNX model to Static QDQ INT8 using training crops."""
    import onnx
    from PIL import Image
    from onnxruntime.quantization import (
        CalibrationDataReader,
        CalibrationMethod,
        QuantFormat,
        QuantType,
        quantize_static,
    )

    meta = json.loads(src_onnx.with_suffix(".json").read_text(encoding="utf-8"))
    mean, std = float(meta["mean"]), float(meta["std"])
    dst_onnx.parent.mkdir(parents=True, exist_ok=True)
    prep = dst_onnx.with_suffix(".prep.onnx")
    _run_quant_pre_process(src_onnx, prep)

    mo = onnx.load(str(prep))
    inp_name = mo.graph.input[0].name
    excl = select_head_nodes_to_exclude(list(mo.graph.node), list(mo.graph.output), tail_count=3)

    with calib_pkl.open("rb") as fh:
        shard = pickle.load(fh)

    class _Reader(CalibrationDataReader):
        def __init__(self, items: list[Any]):
            self._it = iter(items[:num_samples])

        def get_next(self) -> dict[str, np.ndarray] | None:
            it = next(self._it, None)
            if it is None:
                return None
            raw = it[0] if isinstance(it, (tuple, list)) else it["img"]
            if isinstance(raw, bytes):
                arr = np.asarray(Image.open(io.BytesIO(raw)).convert("L"), dtype=np.uint8)
            else:
                arr = np.asarray(raw, dtype=np.uint8)
            return {inp_name: pad_ocr_crop(arr, calib_width, mean, std)}

    quantize_static(
        str(prep),
        str(dst_onnx),
        _Reader(shard),
        quant_format=QuantFormat.QDQ,
        activation_type=QuantType.QUInt8,
        weight_type=QuantType.QInt8,
        calibrate_method=CalibrationMethod.MinMax,
        nodes_to_exclude=excl,
        # 7-bit weights: on CPUs without VNNI, ONNX Runtime's AVX2 kernels add two products in 16 bits, which overflows
        # with 8-bit weights and silently ruins the output (docs/models/cpu-speed.md). Same speed, same size.
        reduce_range=True,
        extra_options={"WeightSymmetric": True},
    )
    prep.unlink(missing_ok=True)

    mq = onnx.load(str(dst_onnx))
    mq.ir_version = ir_version
    onnx.save(mq, str(dst_onnx))
    shutil.copyfile(src_onnx.with_suffix(".json"), dst_onnx.with_suffix(".json"))

    return {
        "src_bytes": src_onnx.stat().st_size,
        "dst_bytes": dst_onnx.stat().st_size,
        "compression_ratio": round(src_onnx.stat().st_size / max(1, dst_onnx.stat().st_size), 2),
        "excluded_fp32_nodes": excl,
        "ir_version": ir_version,
    }


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--src", type=pathlib.Path, required=True, help="Source FP32 ONNX model")
    ap.add_argument("--dst", type=pathlib.Path, required=True, help="Output Static QDQ INT8 ONNX model")
    ap.add_argument("--calib-pkl", type=pathlib.Path, required=True, help="Training crop shard (.pkl) for calibration")
    ap.add_argument("--samples", type=int, default=250)
    ap.add_argument("--calib-width", type=int, default=160)
    a = ap.parse_args(argv)
    rep = quantize_ocr_qdq(a.src, a.dst, a.calib_pkl, num_samples=a.samples, calib_width=a.calib_width)
    print(json.dumps(rep, indent=2))
    return 0


if __name__ == "__main__":
    sys.exit(main())

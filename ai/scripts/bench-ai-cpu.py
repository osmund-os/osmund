#!/usr/bin/env python3
"""Reproducible CPU-only benchmark harness for OSmund Local AI (`ai/`).

Zero GPU/CUDA execution (`CUDA_VISIBLE_DEVICES=""`), zero network, zero model weight downloads.
Profiles hot paths across C++ SIMD/cache kernels, OCR v2 decode/normalization, Dual Pilot v2
screen-diff & JSON repair, osmund-llm-tune 4-tier split planning, osmund-router, and TakeoverGate.
"""
from __future__ import annotations

import argparse
import io
import json
import os
import pathlib
import shutil
import subprocess
import sys
import tempfile
import time
from typing import Any

import numpy as np
from PIL import Image

os.environ["CUDA_VISIBLE_DEVICES"] = ""

AI_ROOT = pathlib.Path(__file__).resolve().parents[1]
HUB_LIB = AI_ROOT / "hub/lib"
ROUTER_DIR = AI_ROOT / "tools/router"
OSWORLD_DIR = AI_ROOT / "tools/bench/osworld"
STT_DIR = AI_ROOT / "tools/training/stt"

for p in (HUB_LIB, ROUTER_DIR, OSWORLD_DIR, STT_DIR):
    if str(p) not in sys.path:
        sys.path.insert(0, str(p))

from ai import llm_engine as le  # noqa: E402
from computer import screen_det as sd  # noqa: E402
from computer import screen_ocr as so  # noqa: E402
from computer import semantic_mcp as sm  # noqa: E402
from computer import verifier as ver  # noqa: E402
from computer.takeover_gate import SafetyPolicy, TakeoverGate  # noqa: E402
import dual_pilot as dp  # noqa: E402
import osmund_router as rt  # noqa: E402
import train_stt_tiny as stt_tiny  # noqa: E402


def bench_ocr(iters: int) -> dict[str, Any]:
    rng = np.random.default_rng(42)
    charset = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789 .-_/"
    logits = []
    for _ in range(50):
        lg = rng.normal(-3.0, 0.5, (64, len(charset) + 1)).astype(np.float32)
        lg[:, 0] = 3.0
        for pos in range(4, 56, 6):
            lg[pos, 0] = -3.0
            lg[pos, int(rng.integers(1, len(charset) + 1))] = 5.0
        logits.append(lg)

    t0 = time.perf_counter()
    for _ in range(iters):
        for lg in logits:
            so.ctc_decode(lg, charset)
    dt_ctc = (time.perf_counter() - t0) * 1e6 / (iters * len(logits))

    crops = [rng.integers(0, 256, (32, 160), dtype=np.uint8) for _ in range(50)]
    inv_scale = np.float32(1.0 / (255.0 * 0.25))
    bias = np.float32(-0.5 / 0.25)
    t1 = time.perf_counter()
    for _ in range(iters):
        for a in crops:
            x = np.empty((1, 1, 32, 160), np.float32)
            dst = x[0, 0]
            np.multiply(a, inv_scale, out=dst, casting="unsafe")
            dst += bias
    dt_norm = (time.perf_counter() - t1) * 1e6 / (iters * len(crops))

    heat = rng.normal(-4.0, 1.5, (10, 108, 192)).astype(np.float32)
    for _ in range(120):
        c, y, x = int(rng.integers(0, 10)), int(rng.integers(2, 106)), int(rng.integers(2, 190))
        heat[c, y - 1 : y + 2, x - 1 : x + 2] = rng.uniform(0.0, 2.5, (3, 3))
    size_m = rng.uniform(1.0, 3.0, (2, 108, 192)).astype(np.float32)
    off_m = rng.uniform(0.0, 1.0, (2, 108, 192)).astype(np.float32)
    n_det = max(5, iters * 2)
    t2 = time.perf_counter()
    for _ in range(n_det):
        sd.decode(heat, size_m, off_m, stride=4, thresh=0.34, k=300)
    dt_det = (time.perf_counter() - t2) * 1000.0 / n_det
    return {
        "ctc_decode_us": round(dt_ctc, 2),
        "crop_norm_fma_us": round(dt_norm, 2),
        "screen_det_decode_ms": round(dt_det, 2),
    }


def bench_dual_pilot(iters: int) -> dict[str, Any]:
    n_diff = max(5, iters * 2)
    frames: list[bytes] = []
    for i in range(n_diff + 1):
        buf = io.BytesIO()
        Image.new("RGB", (640, 360), (30 + (i % 40), 35 + ((i * 3) % 40), 45)).save(buf, format="PNG")
        frames.append(buf.getvalue())

    dp._SCREEN_THUMB_CACHE.clear()
    dp._screen_diff_ratio(frames[0], frames[1])  # warmup step 0 -> 1
    t0 = time.perf_counter()
    for i in range(1, n_diff):
        # Realistic episode loop: prev frame is cached from step i-1, curr frame is freshly decoded
        dp._screen_diff_ratio(frames[i], frames[i + 1])
    dt_diff = (time.perf_counter() - t0) * 1000.0 / max(1, n_diff - 1)

    sample = '<think>check dialog</think>{"action":"click","element_id":"e4","say":"Save","facts":{"saved=true"},}'
    n_json = max(200, iters * 200)
    t1 = time.perf_counter()
    for _ in range(n_json):
        dp._parse_json_object(sample)
    dt_json = (time.perf_counter() - t1) * 1e6 / n_json
    return {"screen_diff_ms": round(dt_diff, 3), "json_repair_us": round(dt_json, 2)}


def bench_router_and_gate(iters: int) -> dict[str, Any]:
    hw = rt.HardwareProfile(vram_mib=8188, ram_gib=64.0, cpu_cores=28, arch="x86_64", simd=("avx_vnni", "avx2"))
    n = max(500, iters * 500)
    t0 = time.perf_counter()
    for _ in range(n):
        rt.route_request(s1_route="executive", hw=hw)
        rt.route_request(s1_route="act", hw=hw, needs_vision=True, screen_width=3840)
    dt_rt = (time.perf_counter() - t0) * 1e6 / (2 * n)

    gate = TakeoverGate(SafetyPolicy())
    gate.mark_armed(1000.0)
    t1 = time.perf_counter()
    for i in range(n):
        gate.requires_grace_countdown(1000.0 + (i & 15))
    dt_gate = (time.perf_counter() - t1) * 1e6 / n
    return {"route_request_us": round(dt_rt, 3), "takeover_gate_check_us": round(dt_gate, 3)}


def bench_llm_tune() -> dict[str, Any]:
    hw = le.probe_hardware(allow_wake_gpu=False, run_bench=False)
    prof, _ = le.load_effective_profile(hw)
    with tempfile.TemporaryDirectory(prefix="osmund-bench-gguf-") as td:
        p = pathlib.Path(td) / "moe-35b-q4k.gguf"
        le._write_synthetic_gguf(
            p,
            {
                "general.architecture": (8, "qwen3moe"),
                "qwen3moe.block_count": (4, 40),
                "qwen3moe.embedding_length": (4, 2048),
                "qwen3moe.attention.head_count": (4, 16),
                "qwen3moe.attention.head_count_kv": (4, 4),
                "qwen3moe.expert_count": (4, 128),
                "qwen3moe.expert_used_count": (4, 8),
            },
            [("token_embd.weight", [2048, 151936], 12), ("output.weight", [2048, 151936], 12)]
            + [(f"blk.{i}.attn_q.weight", [2048, 2048], 12) for i in range(40)]
            + [(f"blk.{i}.ffn_gate_exps.weight", [2048, 1024, 128], 12) for i in range(40)],
        )
        t0 = time.perf_counter()
        ana = le.inspect_gguf(str(p))
        plan = le.plan_model(hw, prof, ana, ctx=16384, speed="fast")
        dt_ms = (time.perf_counter() - t0) * 1000.0
    return {"gguf_inspect_and_plan_ms": round(dt_ms, 2), "planned_tier": plan["tier"]}


def bench_cpp_kernels(quick: bool) -> dict[str, Any]:
    if not shutil.which("g++"):
        return {"skipped": "g++ not installed"}
    iters_gemv = 25000 if quick else 100000
    iters_cache = 100000 if quick else 400000
    src = f"""
#include <chrono>
#include <iostream>
#include <vector>
#include "patches/avx_vnni_iq1_gemv.hpp"
#include "patches/engram_hot_cache.hpp"

int main() {{
    using namespace obuntu_llm;
    const size_t n_bytes = 4096;
    std::vector<uint8_t> w0(n_bytes, 0xE4), w1(n_bytes, 0x1B), w2(n_bytes, 0xB1), w3(n_bytes, 0x4E);
    std::vector<uint8_t> a(n_bytes * 4, 7);
    const int8_t lut[4] = {{-3, -1, 1, 3}};
    volatile int64_t sink = 0;

    auto t0 = std::chrono::steady_clock::now();
    for (int it = 0; it < {iters_gemv}; ++it) {{
        sink += dot_2bit_lut_u8_block(w0.data(), a.data(), n_bytes, lut);
    }}
    double ms1 = std::chrono::duration<double, std::milli>(std::chrono::steady_clock::now() - t0).count();
    double gops1 = ({float(iters_gemv)} * n_bytes * 4.0) / (ms1 * 1e6);

    int32_t out4[4];
    auto q0 = std::chrono::steady_clock::now();
    for (int it = 0; it < {iters_gemv // 4}; ++it) {{
        dot_2bit_lut_u8_4row(w0.data(), w1.data(), w2.data(), w3.data(), a.data(), n_bytes, lut, out4);
        sink += out4[0] + out4[1] + out4[2] + out4[3];
    }}
    double ms4 = std::chrono::duration<double, std::milli>(std::chrono::steady_clock::now() - q0).count();
    double gops4 = ({float((iters_gemv // 4) * 4)} * n_bytes * 4.0) / (ms4 * 1e6);

    SparseRowHotCache cache(4 * 1024 * 1024, 256, 64);
    std::vector<uint8_t> row(256, 42), dst(256);
    for (uint64_t i = 0; i < 4096; ++i) cache.insert(i, row.data());
    auto c0 = std::chrono::steady_clock::now();
    size_t hits = 0;
    for (int it = 0; it < {iters_cache}; ++it) {{
        hits += cache.try_get(static_cast<uint64_t>(it & 4095), dst.data()) ? 1 : 0;
    }}
    double cms = std::chrono::duration<double, std::milli>(std::chrono::steady_clock::now() - c0).count();
    double mlps = ({float(iters_cache)} / (cms * 1e3));

    std::cout << "{{\\"gemv_1row_gops\\": " << gops1
              << ", \\"gemv_4row_gops\\": " << gops4
              << ", \\"gemv_4row_speedup\\": " << (gops4 / gops1)
              << ", \\"engram_cache_m_lookups_s\\": " << mlps
              << ", \\"sink\\": " << (sink & 1) << ", \\"hits\\": " << hits << "}}\\n";
    return 0;
}}
"""
    with tempfile.TemporaryDirectory(prefix="osmund-cpp-bench-") as td:
        cpp = pathlib.Path(td) / "bench.cpp"
        exe = pathlib.Path(td) / "bench"
        cpp.write_text(src, encoding="utf-8")
        native_dir = AI_ROOT / "llm-tune/native"
        r = subprocess.run(
            ["g++", "-O3", "-march=native", "-std=c++17", "-pthread", f"-I{native_dir}", str(cpp), "-o", str(exe)],
            capture_output=True, text=True, timeout=30,
        )
        if r.returncode != 0:
            subprocess.run(
                ["g++", "-O3", "-std=c++17", "-pthread", f"-I{native_dir}", str(cpp), "-o", str(exe)],
                check=True, capture_output=True, text=True, timeout=30,
            )
        out = subprocess.check_output([str(exe)], text=True, timeout=30).strip()
        data = json.loads(out)
        return {
            "gemv_1row_gops": round(data["gemv_1row_gops"], 2),
            "gemv_4row_gops": round(data["gemv_4row_gops"], 2),
            "gemv_4row_speedup": round(data["gemv_4row_speedup"], 2),
            "engram_cache_m_lookups_s": round(data["engram_cache_m_lookups_s"], 2),
        }


def bench_zero_vision_semantic_mcp(iters: int) -> dict[str, Any]:
    """Measure real UNIX-socket `servers.osmund-ui` Zero-Vision MCP (<1 ms, 0 vision tokens) vs legacy OCR."""
    import socket
    import threading

    tree = {
        "surface_id": "osmund-shell.primary",
        "app_id": "osmund-shell",
        "layout_id": "macos",
        "timestamp_unix_ms": 1735500000000,
        "root": {
            "id": "root",
            "role": "window",
            "name": "OSmund Shell",
            "rect": {"x": 0, "y": 0, "w": 1920, "h": 1080},
            "state": {"enabled": True, "visible": True, "focused": False},
            "actions": [],
            "children": [
                {
                    "id": f"shell.btn.{i}",
                    "role": "button",
                    "name": f"Action {i}",
                    "rect": {"x": 20 * i, "y": 40, "w": 80, "h": 28},
                    "state": {"enabled": True, "visible": True, "focused": False},
                    "actions": ["click", "hover", "focus"],
                    "children": [],
                }
                for i in range(16)
            ],
        },
    }
    tree_json = json.dumps(tree, separators=(",", ":"))

    def _handle(req: dict[str, Any]) -> dict[str, Any] | None:
        if "id" not in req:
            return None
        rid = req["id"]
        m = req.get("method")
        if m == "initialize":
            return {"jsonrpc": "2.0", "id": rid, "result": {"protocolVersion": "2025-06-18", "capabilities": {"tools": {}}}}
        if m == "tools/call":
            name = (req.get("params") or {}).get("name")
            if name in ("ui_observe", "observe"):
                return {"jsonrpc": "2.0", "id": rid, "result": {"content": [{"type": "text", "text": tree_json}]}}
            return {"jsonrpc": "2.0", "id": rid, "result": {"structuredContent": {"ok": True}}}
        return {"jsonrpc": "2.0", "id": rid, "result": {}}

    with tempfile.TemporaryDirectory(prefix="osmund-bench-mcp-") as td:
        sock_path = str(pathlib.Path(td) / "osmund-shell.sock")
        srv = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        srv.bind(sock_path)
        srv.listen(2)
        srv.settimeout(0.05)
        stop = threading.Event()

        def _serve() -> None:
            while not stop.is_set():
                try:
                    conn, _ = srv.accept()
                except socket.timeout:
                    continue
                except OSError:
                    break
                with conn:
                    rf = conn.makefile("r", encoding="utf-8")
                    for ln in rf:
                        ln = ln.strip()
                        if not ln:
                            continue
                        resp = _handle(json.loads(ln))
                        if resp is not None:
                            conn.sendall((json.dumps(resp, separators=(",", ":")) + "\n").encode("utf-8"))

        th = threading.Thread(target=_serve, daemon=True)
        th.start()
        ep = sm.McpEndpoint(name="osmund-shell", transport="unix", socket_path=sock_path)
        router = sm.SemanticMcpRouter([ep], policy=SafetyPolicy(takeover_grace_ms=0), redact_pii=False)
        try:
            # Warmup handshake
            router.observe()
            router.act("ui_click", {"id": "s1"})
            n = max(40, iters * 20)
            t0 = time.perf_counter()
            for _ in range(n):
                router.observe()
            obs_ms = (time.perf_counter() - t0) * 1000.0 / n

            t1 = time.perf_counter()
            for _ in range(n):
                router.act("ui_click", {"id": "s1"})
            act_ms = (time.perf_counter() - t1) * 1000.0 / n

            router.reset_delta()
            router.observe_delta()  # prime snapshot
            t2 = time.perf_counter()
            last_meta: dict[str, Any] = {}
            for _ in range(n):
                _, last_meta = router.observe_delta()
            delta_ms = (time.perf_counter() - t2) * 1000.0 / n
        finally:
            router.close()
            stop.set()
            srv.close()
            th.join(timeout=2.0)

    return {
        "contract": "servers.osmund-ui",
        "semantic_observe_ms": round(obs_ms, 3),
        "semantic_delta_ms": round(delta_ms, 3),
        "semantic_delta_compression_x": last_meta.get("delta_compression_x", 1.0),
        "semantic_click_ms": round(act_ms, 3),
        "semantic_vision_tokens": 0,
        "legacy_screenshot_vision_tokens": sm.LEGACY_VISION_TOKENS_PER_SCREENSHOT,
    }


def bench_stt_tiny(iters: int) -> dict[str, Any]:
    """Benchmark pure-NumPy OSmund-STT-Tiny streaming log-mel front-end + TDT frame-skipping decoder."""
    rng = np.random.default_rng(7)
    pcm = rng.standard_normal(16000 * 2).astype(np.float32) * 0.2
    n_mel = max(5, iters * 2)
    t0 = time.perf_counter()
    for _ in range(n_mel):
        stream = stt_tiny.StreamingLogMel()
        for pos in range(0, pcm.size, 3200):
            stream.push(pcm[pos : pos + 3200])
    mel_ms = (time.perf_counter() - t0) * 1000.0 / n_mel

    t_logits = rng.normal(-2.0, 0.5, (50, 1025)).astype(np.float32)
    t_logits[:, 0] = 3.0
    for idx in (4, 12, 21, 35, 44):
        t_logits[idx, 0] = -3.0
        t_logits[idx, (idx * 7) % 1000 + 1] = 5.0
    d_logits = np.full((50, 3), -2.0, dtype=np.float32)
    d_logits[:, 1] = 3.0  # skip=2 on blanks
    for idx in (4, 12, 21, 35, 44):
        d_logits[idx, 0] = 4.0  # skip=1 on speech tokens
        d_logits[idx, 1] = -2.0

    n_dec = max(200, iters * 200)
    t1 = time.perf_counter()
    steps = 50
    for _ in range(n_dec):
        _, steps = stt_tiny.tdt_greedy_decode(t_logits, d_logits, durations=(1, 2, 4))
    dec_us = (time.perf_counter() - t1) * 1e6 / n_dec
    fp = stt_tiny.estimate_model_footprint(stt_tiny.STT_PRESETS["tiny"])
    return {
        "preset": "tiny",
        "params": fp["total_params"],
        "int4_packed_mib": fp["int4_packed_mib"],
        "int8_qdq_mib": fp["int8_qdq_mib"],
        "streaming_log_mel_2s_ms": round(mel_ms, 2),
        "tdt_decode_50f_us": round(dec_us, 2),
        "tdt_steps_vs_50": steps,
    }


def bench_verifier_v3(iters: int) -> dict[str, Any]:
    """Benchmark zero-vision `osmund-verifier/3` semantic-delta step verification."""
    delta = {
        "mode": "delta",
        "added": [{"id": "toast-ok", "role": "label", "label": "Saved"}],
        "changed": [{"id": "btn-1", "role": "button", "label": "Apply", "value": "done"}],
        "removed": [],
        "unchanged_count": 46,
        "vision_tokens": 0,
    }
    n = max(400, iters * 400)
    t0 = time.perf_counter()
    last: dict[str, Any] = {}
    for _ in range(n):
        last = ver.verdict_from_semantic_delta(delta, {"type": "ui_click", "target": "btn-1"}, True)
    us = (time.perf_counter() - t0) * 1e6 / n
    return {
        "schema": ver.SCHEMA,
        "verdict_us": round(us, 2),
        "vision_tokens": last["signals"]["semantic_vision_tokens"],
        "compression_x": last["signals"]["semantic_compression_x"],
    }


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--quick", action="store_true", help="Fast CI/smoke iteration counts")
    a = ap.parse_args(argv)
    iters = 5 if a.quick else 20
    ocr_rep = bench_ocr(iters)
    sem_rep = bench_zero_vision_semantic_mcp(iters)
    legacy_loop_ms = ocr_rep["screen_det_decode_ms"] + (ocr_rep["ctc_decode_us"] * 16.0) / 1000.0
    sem_rep["vs_legacy_ocr_speedup"] = round(legacy_loop_ms / max(1e-4, sem_rep["semantic_observe_ms"]), 1)
    report = {
        "ocr_v2": ocr_rep,
        "zero_vision_semantic_mcp": sem_rep,
        "verifier_v3": bench_verifier_v3(iters),
        "stt_tiny": bench_stt_tiny(iters),
        "dual_pilot_v2": bench_dual_pilot(iters),
        "router_and_gate": bench_router_and_gate(iters),
        "llm_tune": bench_llm_tune(),
        "cpp_native_kernels": bench_cpp_kernels(a.quick),
    }
    print(json.dumps(report, indent=2))
    return 0


if __name__ == "__main__":
    sys.exit(main())

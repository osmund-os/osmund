#!/usr/bin/env python3
"""Reproducible OSmund Linux performance & packaging benchmark suite.

Measures:
  1. Debian packaging wall time (12 packages: 6 osmund-* + 6 transitional obuntu-*),
     total archive size, and `dpkg-deb -x` extraction latency (APT unpack cost).
  2. `waypilot-core` release binary 1080p PNG dHash & sensitive-region blackout latency.
  3. `osmund-linux` release CLI cold-start latency (`status --synthetic --json`,
     `audit --ce-plus --synthetic --json`, `doctor --synthetic --json`).
"""
from __future__ import annotations

import json
import os
import pathlib
import subprocess
import sys
import tempfile
import time

LINUX_DIR = pathlib.Path(__file__).resolve().parents[1]
BUILD_DEBS = LINUX_DIR / "scripts" / "build-osmund-debs.sh"
WAYPILOT_BIN = LINUX_DIR / "rust" / "waypilot-core" / "target" / "release" / "waypilot-core"
OSMUND_LINUX_BIN = LINUX_DIR / "target" / "release" / "osmund-linux"


def main() -> int:
    results: dict[str, object] = {}
    with tempfile.TemporaryDirectory(prefix="osmund-linux-bench-") as td:
        td_path = pathlib.Path(td)

        # 1. Packaging & extraction benchmark
        deb_dir = td_path / "debs"
        deb_dir.mkdir()
        env = dict(os.environ, OSMUND_ALLOW_UNTRACKED="1")
        t0 = time.perf_counter()
        subprocess.run(["bash", str(BUILD_DEBS), str(deb_dir)], env=env, check=True, stdout=subprocess.DEVNULL)
        build_s = time.perf_counter() - t0
        debs = sorted(deb_dir.glob("*.deb"))
        total_bytes = sum(p.stat().st_size for p in debs)

        ex_dir = td_path / "extract"
        ex_dir.mkdir()
        t1 = time.perf_counter()
        for d in debs:
            subprocess.run(["dpkg-deb", "-x", str(d), str(ex_dir)], check=True)
        extract_s = time.perf_counter() - t1
        results["packaging"] = {
            "deb_count": len(debs),
            "build_s": round(build_s, 3),
            "extract_s": round(extract_s, 3),
            "total_mib": round(total_bytes / (1024 * 1024), 2),
        }

        # 2. waypilot-core 1080p vision benchmark (when release binary exists)
        if WAYPILOT_BIN.is_file():
            try:
                from PIL import Image
                img_path = td_path / "screen_1080p.png"
                im = Image.new("RGB", (1920, 1080))
                px = im.load()
                for y in range(1080):
                    for x in range(1920):
                        px[x, y] = ((x * 255) // 1920, (y * 255) // 1080, ((x + y) // 8) % 256)
                im.save(img_path)

                dhash_ms = []
                last_hash = ""
                for _ in range(10):
                    ts = time.perf_counter()
                    last_hash = subprocess.check_output([str(WAYPILOT_BIN), "dhash", str(img_path)], text=True).strip()
                    dhash_ms.append((time.perf_counter() - ts) * 1000)

                bo_ms = []
                for i in range(5):
                    cp = td_path / f"bo_{i}.png"
                    cp.write_bytes(img_path.read_bytes())
                    ts = time.perf_counter()
                    subprocess.run(
                        [str(WAYPILOT_BIN), "blackout", str(cp), "0,0,1920,1080", "100,100,400,200", "800,400,300,120"],
                        check=True,
                    )
                    bo_ms.append((time.perf_counter() - ts) * 1000)

                results["waypilot_core_1080p"] = {
                    "dhash_avg_ms": round(sum(dhash_ms) / len(dhash_ms), 2),
                    "dhash_min_ms": round(min(dhash_ms), 2),
                    "dhash_hex": last_hash,
                    "blackout_avg_ms": round(sum(bo_ms) / len(bo_ms), 2),
                    "blackout_min_ms": round(min(bo_ms), 2),
                }
            except ImportError:
                results["waypilot_core_1080p"] = {"skipped": "PIL not installed"}

        # 3. osmund-linux CLI cold-start latency
        if OSMUND_LINUX_BIN.is_file():
            cli_metrics = {}
            for name, argv in (
                ("status_json", ["status", "--synthetic", "--json"]),
                ("audit_json", ["audit", "--ce-plus", "--synthetic", "--json"]),
                ("doctor_json", ["doctor", "--synthetic", "--json"]),
            ):
                samples = []
                for _ in range(10):
                    ts = time.perf_counter()
                    subprocess.run([str(OSMUND_LINUX_BIN), *argv], check=True, stdout=subprocess.DEVNULL)
                    samples.append((time.perf_counter() - ts) * 1000)
                cli_metrics[name] = {
                    "avg_ms": round(sum(samples) / len(samples), 2),
                    "min_ms": round(min(samples), 2),
                }
            results["osmund_linux_cli"] = cli_metrics

    print(json.dumps(results, indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

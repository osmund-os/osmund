#!/usr/bin/env python3
"""
OSmund Wayland Compositor Benchmark Harness:
Head-to-head measurement of Bloodlang (`osmund-wm-blood`) vs Hyprland 0.53.3
on Ubuntu 26.04 LTS.

All tests run safely in isolated temporary XDG_RUNTIME_DIR sockets without
disturbing the live Hyprland desktop session.
"""

import json
import os
import re
import shutil
import signal
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
BIN_OPT3 = ROOT / "build" / "osmund-wm-blood"
BIN_OPTZ = ROOT / "build" / "osmund-wm-blood-optz"
CLIENT_BIN = ROOT / "build" / "wl-bench-client"


def read_proc_mem(pid: int) -> dict:
    """Read RSS, PSS, Private_Dirty, Shared, and thread count from /proc/<pid>."""
    out = {}
    try:
        with open(f"/proc/{pid}/status", "r", encoding="utf-8") as f:
            for line in f:
                for key in ("VmRSS", "VmSize", "RssAnon", "RssFile", "RssShmem", "Threads"):
                    if line.startswith(key + ":"):
                        val = int(line.split()[1])
                        out[key] = val
    except FileNotFoundError:
        return {}

    try:
        with open(f"/proc/{pid}/smaps_rollup", "r", encoding="utf-8") as f:
            for line in f:
                for key in ("Rss", "Pss", "Private_Dirty", "Private_Clean", "Shared_Clean", "Shared_Dirty"):
                    if line.startswith(key + ":"):
                        out[f"smaps_{key}_kb"] = int(line.split()[1])
    except (FileNotFoundError, PermissionError):
        pass

    rss_kb = out.get("smaps_Rss_kb", out.get("VmRSS", 0))
    pss_kb = out.get("smaps_Pss_kb", rss_kb)
    out["rss_mb"] = round(rss_kb / 1024.0, 3)
    out["pss_mb"] = round(pss_kb / 1024.0, 3)
    out["private_dirty_mb"] = round(out.get("smaps_Private_Dirty_kb", 0) / 1024.0, 3)
    return out


def measure_binary_info(path: Path) -> dict:
    if not path.exists():
        return {}
    raw_bytes = path.stat().st_size
    stripped_bytes = raw_bytes
    with tempfile.NamedTemporaryFile(delete=False) as tf:
        tmp_path = Path(tf.name)
    try:
        shutil.copy2(path, tmp_path)
        rc = subprocess.run(["strip", "--strip-all", str(tmp_path)], capture_output=True)
        if rc.returncode == 0:
            stripped_bytes = tmp_path.stat().st_size
    finally:
        tmp_path.unlink(missing_ok=True)

    ldd = subprocess.run(["ldd", str(path)], capture_output=True, text=True)
    shared_libs = [
        line.strip().split()[0]
        for line in ldd.stdout.splitlines()
        if "=>" in line or line.strip().startswith("/")
    ]
    return {
        "path": str(path),
        "raw_bytes": raw_bytes,
        "raw_kb": round(raw_bytes / 1024.0, 1),
        "raw_mb": round(raw_bytes / (1024.0 * 1024.0), 3),
        "stripped_bytes": stripped_bytes,
        "stripped_kb": round(stripped_bytes / 1024.0, 1),
        "stripped_mb": round(stripped_bytes / (1024.0 * 1024.0), 3),
        "shared_lib_count": len(shared_libs),
        "shared_libs": shared_libs,
    }


def bench_blood_cold_startup(extra_args: list[str], runs: int = 10) -> dict:
    wall_ms = []
    internal_us = []
    for _ in range(runs):
        with tempfile.TemporaryDirectory(prefix="osw-start-") as rdir:
            os.chmod(rdir, 0o700)
            env = os.environ.copy()
            env["XDG_RUNTIME_DIR"] = rdir
            env.pop("WAYLAND_DISPLAY", None)
            t0 = time.perf_counter()
            proc = subprocess.Popen(
                [str(BIN_OPT3), "--backend", "headless", *extra_args],
                env=env,
                stdout=subprocess.PIPE,
                stderr=subprocess.PIPE,
                text=True,
            )
            try:
                line = proc.stdout.readline()
                t1 = time.perf_counter()
                m = re.search(r"startup_us=(\d+)", line)
                if m:
                    wall_ms.append((t1 - t0) * 1000.0)
                    internal_us.append(int(m.group(1)))
            finally:
                proc.send_signal(signal.SIGTERM)
                try:
                    proc.wait(timeout=2)
                except subprocess.TimeoutExpired:
                    proc.kill()
                    proc.wait()
    return {
        "runs": len(wall_ms),
        "wall_median_ms": round(statistics.median(wall_ms), 3) if wall_ms else None,
        "wall_min_ms": round(min(wall_ms), 3) if wall_ms else None,
        "wall_max_ms": round(max(wall_ms), 3) if wall_ms else None,
        "internal_median_us": round(statistics.median(internal_us), 1) if internal_us else None,
        "internal_min_us": min(internal_us) if internal_us else None,
        "internal_max_us": max(internal_us) if internal_us else None,
    }


def bench_blood_clients(num_clients: int, extra_args: list[str], dump_ppm: str | None = None) -> dict:
    with tempfile.TemporaryDirectory(prefix="osw-clients-") as rdir:
        os.chmod(rdir, 0o700)
        env = os.environ.copy()
        env["XDG_RUNTIME_DIR"] = rdir
        env.pop("WAYLAND_DISPLAY", None)

        cmd = [str(BIN_OPT3), "--backend", "headless", "--stats-json", *extra_args]
        if dump_ppm:
            cmd.extend(["--dump-ppm", dump_ppm])

        comp = subprocess.Popen(
            cmd,
            env=env,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
        )
        clients = []
        mapped_geoms = []
        try:
            ready_line = comp.stdout.readline().strip()
            m = re.search(r"socket=(\S+)", ready_line)
            if not m:
                raise RuntimeError(f"Compositor failed to report socket: {ready_line!r}")
            sock = m.group(1)
            time.sleep(0.08)
            mem_idle = read_proc_mem(comp.pid)

            cenv = env.copy()
            cenv["WAYLAND_DISPLAY"] = sock
            colors = [
                "FF06132E", "FF0A1E44", "FF0E295A", "FF123470", "FF163F86",
                "FF1A2A4A", "FF0C1F3D", "FF142D52", "FF1C3B68", "FF091833",
            ]
            for idx in range(num_clients):
                cp = subprocess.Popen(
                    [
                        str(CLIENT_BIN),
                        "--wait",
                        "--frames",
                        "5",
                        "--title",
                        f"osmund-client-{idx + 1}",
                        "--color",
                        colors[idx % len(colors)],
                    ],
                    env=cenv,
                    stdout=subprocess.PIPE,
                    stderr=subprocess.PIPE,
                    text=True,
                )
                clients.append(cp)

            for cp in clients:
                line = cp.stdout.readline().strip()
                mapped_geoms.append(line)

            # Let frames settle and render across all clients
            time.sleep(0.25)
            mem_loaded = read_proc_mem(comp.pid)
        finally:
            comp.send_signal(signal.SIGTERM)
            stdout_rest, stderr_rest = comp.communicate(timeout=5)
            for cp in clients:
                if cp.poll() is None:
                    cp.terminate()
                    try:
                        cp.wait(timeout=2)
                    except subprocess.TimeoutExpired:
                        cp.kill()
                        cp.wait()

        stats = {}
        for line in stdout_rest.splitlines():
            line = line.strip()
            if line.startswith("{") and line.endswith("}"):
                stats = json.loads(line)

        return {
            "num_clients": num_clients,
            "idle_mem": mem_idle,
            "loaded_mem": mem_loaded,
            "mapped_clients": len([g for g in mapped_geoms if g.startswith("CLIENT_MAPPED")]),
            "sample_geoms": mapped_geoms[:5],
            "telemetry": stats,
        }


def bench_layout_micro() -> dict:
    proc = subprocess.run(
        [str(BIN_OPT3), "--bench-layout", "10000"],
        capture_output=True,
        text=True,
        check=True,
    )
    return json.loads(proc.stdout.strip())


def inspect_live_hyprland() -> dict:
    hypr_bin = Path(shutil.which("Hyprland") or "/usr/bin/Hyprland")
    info = {"binary": measure_binary_info(hypr_bin)}
    pg = subprocess.run(["pgrep", "-x", "Hyprland"], capture_output=True, text=True)
    pids = [int(x) for x in pg.stdout.split() if x.isdigit()]
    if pids:
        pid = pids[0]
        info["live_pid"] = pid
        info["live_mem"] = read_proc_mem(pid)
        clients = subprocess.run(["hyprctl", "clients", "-j"], capture_output=True, text=True)
        if clients.returncode == 0:
            try:
                info["live_client_count"] = len(json.loads(clients.stdout))
            except json.JSONDecodeError:
                pass
    ver = subprocess.run([str(hypr_bin), "--version"], capture_output=True, text=True)
    info["version_line"] = ver.stdout.splitlines()[0] if ver.stdout else "unknown"
    return info


def bench_real_foot_client() -> dict:
    """Verify a real third-party Wayland app (/usr/bin/foot) maps and commits frames."""
    foot_bin = shutil.which("foot")
    if not foot_bin:
        return {"available": False}
    with tempfile.TemporaryDirectory(prefix="osw-foot-") as rdir:
        os.chmod(rdir, 0o700)
        env = os.environ.copy()
        env["XDG_RUNTIME_DIR"] = rdir
        env.pop("WAYLAND_DISPLAY", None)
        comp = subprocess.Popen(
            [str(BIN_OPT3), "--backend", "headless", "--stats-json"],
            env=env,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
        )
        try:
            ready = comp.stdout.readline().strip()
            m = re.search(r"socket=(\S+)", ready)
            if not m:
                return {"available": True, "ok": False, "error": ready}
            fenv = env.copy()
            fenv["WAYLAND_DISPLAY"] = m.group(1)
            t0 = time.perf_counter()
            foot = subprocess.Popen(
                [foot_bin, "--", "sh", "-c", "sleep 0.35"],
                env=fenv,
                stdout=subprocess.PIPE,
                stderr=subprocess.PIPE,
                text=True,
            )
            _, f_err = foot.communicate(timeout=8)
            dt_ms = (time.perf_counter() - t0) * 1000.0
        finally:
            comp.send_signal(signal.SIGTERM)
            c_out, _ = comp.communicate(timeout=5)
        stats = {}
        for line in c_out.splitlines():
            line = line.strip()
            if line.startswith("{") and line.endswith("}"):
                stats = json.loads(line)
        return {
            "available": True,
            "ok": foot.returncode == 0 and stats.get("peak_windows", 0) >= 1 and stats.get("commits", 0) >= 1,
            "foot_rc": foot.returncode,
            "elapsed_ms": round(dt_ms, 2),
            "telemetry": stats,
            "foot_warnings": len(f_err.splitlines()),
        }


def bench_compiler_speed() -> dict:
    """Measure Bloodlang incremental check, test, and release build times."""
    blood = shutil.which("blood") or str(Path.home() / ".local/opt/blood-0.0.26/blood")
    out = {}
    for name, cmd in [
        ("blood_check_warm", [blood, "check"]),
        ("blood_lint_warm", [blood, "lint"]),
        ("blood_test", [blood, "test"]),
    ]:
        t0 = time.perf_counter()
        rc = subprocess.run(cmd, cwd=ROOT, capture_output=True, text=True)
        out[name + "_ms"] = round((time.perf_counter() - t0) * 1000.0, 1)
        out[name + "_ok"] = rc.returncode == 0
    return out


def main():
    if not BIN_OPT3.exists() or not CLIENT_BIN.exists():
        print("Build artifacts missing. Run `make build build-optz client` first.", file=sys.stderr)
        sys.exit(1)

    print("[1/6] Collecting binary metadata & live Hyprland metrics...")
    data = {
        "osmund_wm_blood_opt3": measure_binary_info(BIN_OPT3),
        "osmund_wm_blood_optz": measure_binary_info(BIN_OPTZ),
        "live_hyprland": inspect_live_hyprland(),
    }

    print("[2/6] Measuring Bloodlang cold startup (10 runs each: full 1080p FB & protocol-only)...")
    data["blood_startup_fb"] = bench_blood_cold_startup([], runs=10)
    data["blood_startup_nofb"] = bench_blood_cold_startup(["--no-fb"], runs=10)

    print("[3/6] Running Bloodlang BSP/Dwindle layout microbenchmark (10,000 iters x 5 sizes)...")
    data["layout_microbench"] = bench_layout_micro()

    print("[4/6] Benchmarking osmund-wm-blood with 5 & 10 real Wayland SHM clients...")
    ppm_path = str(ROOT / "build" / "verify-5clients-admiralty.ppm")
    data["blood_fb_5clients"] = bench_blood_clients(5, [], dump_ppm=ppm_path)
    data["blood_fb_10clients"] = bench_blood_clients(10, [])
    data["blood_nofb_5clients"] = bench_blood_clients(5, ["--no-fb"])
    data["blood_nofb_10clients"] = bench_blood_clients(10, ["--no-fb"])

    print("[5/6] Verifying real third-party /usr/bin/foot terminal & Blood compiler speed...")
    data["real_foot_e2e"] = bench_real_foot_client()
    data["compiler_speed"] = bench_compiler_speed()

    print("[6/6] Writing structured results JSON...")
    out_json = ROOT / "build" / "benchmark-results.json"
    out_json.write_text(json.dumps(data, indent=2) + "\n", encoding="utf-8")
    print(json.dumps(data, indent=2))


if __name__ == "__main__":
    main()

---
name: osmund-llm-tune
description: Probe hardware, inspect any GGUF model (dense, MoE, or sparse Engram/PLE), compute 4-tier VRAM/RAM/NVMe/RPC split plans, compile optimized inference engines, and generate or apply fine-tuned per-machine OSmund LLM profiles on this laptop or remote machines.
---

# OSmund Universal LLM Optimizer & Machine Tuning Skill (`osmund-llm-tune`)

Use this skill whenever tuning local LLM performance on an OSmund machine (Linux, Windows, or Headless node), planning how to split a model across GPU VRAM, system RAM, NVMe SSD(s), and LAN/Tailscale RPC peers, or compiling optimized engines.

## Architecture Overview

1. **Two-Tier Hardware Profiles** (lowest -> highest precedence):
   - System generic baseline: `/etc/osmund/llm-profiles/adaptive-generic.toml` (monorepo: `ai/llm-tune/profiles/adaptive-generic.toml`)
   - System machine-specific profile (e.g. `/etc/osmund/llm-profiles/dell-precision-7680.toml`)
   - User / AI-tuned override: `~/.config/osmund/llm-profiles/<machine-slug>.toml` (falls back to `~/.config/obuntu/llm-profiles/` on transitional upgrades)
   - **Never overwrite `/etc/osmund/llm-profiles/` during live tuning** — always apply overrides via `osmund-llm-tune profile apply <file.toml>` so they land cleanly in `~/.config/osmund/llm-profiles/`.
2. **Model-Agnostic 4-Tier Splitter (`osmund-llm-tune inspect` + `osmund-llm-tune plan`)**:
   - Classifies every tensor in ANY local or remote HuggingFace GGUF into `dense_attn`, `dense_ffn` (including shared experts), `embed_io`, `routed_moe`, `sparse_lookup` (Engram/PLE), and `norms_misc`.
   - Places weights across **Tier 0 VRAM -> Tier 1 RAM -> Tier 2 NVMe -> Tier 3 LAN/Tailscale RPC**.
3. **Native C/C++ Roofline Tools (`ai/llm-tune/native/` -> `/usr/share/osmund/llm-native/`)**:
   - `obuntu-hw-bench.c`: measures real DDR read BW, SIMD INT8 GOPS (`avx512_vnni`/`avx_vnni`/`avx2`/`neon`), and parallel `O_DIRECT` disk scaling (exposing exFAT serialization and LUKS penalties).
   - `patches/cache_aware_moe_prune.hpp`: drops cold SSD-miss tail experts below `OBUNTU_MOE_MISS_TAU` while always keeping RAM/VRAM hits and guaranteeing `OBUNTU_MOE_MIN_K`.
   - `patches/hybrid_pe_scheduler.hpp`: weighted dynamic work-stealing for hybrid P-core / E-core CPUs.
   - `patches/engram_hot_cache.hpp`: fixed-budget sharded RAM cache for Zipfian sparse lookup tables (Engram/PLE).
   - `patches/avx_vnni_iq1_gemv.hpp`: fused `vpshufb` + `vpdpbusd` AVX-VNNI low-bit LUT GEMV kernel.
   - `llama-patches/engram/`: pinned llama.cpp `b13018` Engram n-gram memory patch.

## Standard AI Tuning Workflow (For Any Machine)

1. **Probe & benchmark the target machine**:
   ```bash
   osmund-llm-tune probe --wake-gpu --bench --json
   ```
   - Never run `--wake-gpu` passively from background timers (respects RTD3 D3cold 0 W idle).
2. **Inspect & plan any target model (before downloading!)**:
   ```bash
   osmund-llm-tune inspect <hf-repo-or-gguf> --quant IQ1_M --json
   osmund-llm-tune plan <hf-repo-or-gguf> --quant IQ1_M --speed fast --json
   ```
3. **Compile the optimal engine for this machine**:
   ```bash
   osmund-llm-tune build-engine ik_llama.cpp --dry-run
   osmund-llm-tune build-engine llama.cpp --patch engram --dry-run
   osmund-llm-tune build-engine xolotl --dry-run
   ```
4. **RTD3 D3cold 0 W idle & Multi-machine Tailscale RPC**:
   - Use `osmund-llm-tune serve <model> --emit-systemd-rtd3` (`systemd-socket-proxyd --exit-idle-time=300s`) so an idle server releases its CUDA context.
   - On a helper peer run `osmund-llm-tune rpc-worker` (defaults to Tailscale IPv4 + `-c` local tensor cache, never unauthenticated `0.0.0.0`); on the client run `osmund-llm-tune serve model.gguf --peers <tailscale-ip>:50052`.

<p align="left">
  <img src="../core/brand/svg/osmund-logo-scarlet.svg" alt="OSmund Ring &amp; Scarlet Arc" width="48" height="48" />
</p>

# OSmund Local AI (`ai/`)

Local-first AI hub, S1/S2 planner, grounder, OCR v2, 4-tier VRAM/RAM/NVMe/RPC LLM hardware tuner (`osmund-llm-tune`), offline practice Gym, and dataset/evaluation harnesses for **OSmund** ([osmund.uk](https://osmund.uk) · [github.com/osmund-os/osmund](https://github.com/osmund-os/osmund)).

Primary paths: `~/.config/osmund`, `~/.local/share/osmund`, `/etc/osmund`, `/usr/share/osmund`, `/run/osmund` (legacy `obuntu` paths remain supported as read-only compatibility fallbacks via [`ai/hub/lib/ai/osmund_paths.py`](./hub/lib/ai/osmund_paths.py)).

> **Zero Weights in Git:** This directory contains **code, configs, and documentation only**. Multi-GB model weights (`.gguf`, `.onnx`, `.safetensors`, `.pt`, `.pth`) and training datasets live on [`huggingface.co/osmund-os`](https://huggingface.co/osmund-os) and are strictly excluded from Git (enforced by [`ai/.gitignore`](./.gitignore) and [`.github/workflows/ci-ai.yml`](../.github/workflows/ci-ai.yml)).

## Layout

| Path | What Lives Here |
| :--- | :--- |
| [`ai/hub/`](./hub/) | Local AI hub runtime (`ai/`, `computer/`, `voice/`, `system/agent_api.py`, `system/agent_layer.py`), `TakeoverGate` (`takeover_grace_ms = 2500`, 100% `osmund-mcp-contract.json` parity), S1/S2 planner, OCR v2 (`screen_ocr.py`), grounder, step verifier, canonical `osmund-*` CLI entrypoints, and `ai-policy.toml` / `cascade.json` defaults |
| [`ai/llm-tune/`](./llm-tune/) | **4-Tier LLM Hardware Tuner (`osmund-llm-tune`)** — hardware prober, model-agnostic GGUF splitter (`VRAM -> RAM -> NVMe -> LAN/Tailscale RPC`), RTD3 D3cold 0 W idle socket proxy, machine profiles (`adaptive-generic.toml`, `dell-precision-7680.toml`, `headless-cpu-node.toml`, `workstation-gpu-16g.toml`), C/C++ roofline & 4-row AVX-VNNI/NEON GEMV / MoE / Engram hot-cache patches (`native/`), and [`SKILL.md`](./llm-tune/SKILL.md) |
| [`ai/crates/`](./crates/) | Dedicated Rust workspace for `osmund-ai-core` (AI threads contract, and a client for it over the network), `osmund-hub-link` (the AI Hub on a paired phone) and `osmund-s1` (on-device MiniLM 4-head CPU router via dynamic ONNX Runtime) |
| [`ai/tools/`](./tools/) | Training, export, evaluation, unified `osmund-router` (RTD3-safe cross-OS hardware detection + `osmund-cortex-4b` Dual Pilot v2 routing), and lossless 7-bit Static QDQ INT8 CPU ONNX optimisation (`training/`, `datasets/`, `gym/`, `bench/`, `router/`, `inferd/`, `longctx/`, `llamacpp/`, `kaggle/`) |
| [`ai/docs/`](./docs/) | [Threads contract](./docs/AI-THREADS-API.md) that every front end uses, and [the AI Hub on a phone](./docs/HUB-LINK.md) with its threat model |
| [`ai/docs/models/`](./docs/models/) | Canonical machine-readable model registry ([`registry.json`](./docs/models/registry.json)), architecture notes, cascade policy, evaluation scorecards, and upstream licences |
| [`ai/scripts/`](./scripts/) | Unified CPU-only test runner (`run-ai-tests.sh`), reproducible CPU benchmark harness (`bench-ai-cpu.py`), and `.deb` model packaging scripts (`build-model-deb.sh`, `package-models.sh`) |

## CPU-Only Verification

All CI and local unit tests run strictly on CPU (`CUDA_VISIBLE_DEVICES=""`) in isolated temporary `HOME` / `XDG_RUNTIME_DIR` sandboxes with no display, microphone, GPU, or network access:

```bash
# Full Python CPU test suite (osmund-llm-tune + hub + datasets/gym/bench/ocr/training tools)
bash ai/scripts/run-ai-tests.sh

# Native C++ LLM optimization patch unit tests
g++ -O2 -std=c++17 -pthread -Iai/llm-tune/native ai/llm-tune/native/test_patches.cpp -o /tmp/test_patches && /tmp/test_patches

# Rust AI crates (osmund-ai-core & osmund-s1)
cargo test --manifest-path ai/crates/Cargo.toml --workspace --all-targets
```

## Privacy Rule

Training and evaluation pipelines must never include personal messages (Teams, email, chat) or real desktop captures. Any opt-in local capture is strictly restricted to OSmund's own UI panels and stays local.

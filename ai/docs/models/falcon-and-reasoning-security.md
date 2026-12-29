# Falcon Fast Weight Attention (`2608.27763`) & Reasoning-Trace Security (`2608.09867`)

Architecture & security evaluation mapping two August 2026 papers directly onto **OSmund AI (`ai/`)**.

---

## 1. Falcon: Fast Weight Attention for Continual Learning (`arXiv:2608.27763`)

- **Authors:** Yifan Zhang et al. (ByteDance Seed), *Fast Weight Attention for Continual Learning* (`https://arxiv.org/abs/2608.27763`, `https://github.com/yifanzhang-pro/fast-weight-attention`).
- **Core mechanism:** Recasts $O(1)$-state linear attention / selective SSMs as online continual-learning updates over a fixed-size fast-weight matrix $S_t \in \mathbb{R}^{d_x \times d_v}$ inside a single forward pass:
  1. **Next-latent alignment:** Writes the prefix-aligned pair $(x_t, y_t) = (\phi(k_{t-1}), v_t)$ with boundary sentinel $x_1 = 0, \eta_1 = 0$ instead of same-step $(\phi(k_t), v_t)$.
  2. **NLMS-normalized step sizes + QK-RMSNorm:** $\eta_t = \beta_t / (E_t + \lambda_t + \varepsilon)$ with positive-decay clamping $\gamma_t = 1 - \min(\eta_t \lambda_t, 1 - \varepsilon_\gamma)$ and QK-RMSNorm for bf16/fp16 stability.
  3. **Variants implemented in [hybrid_attn_experiment.py](../../tools/training/scratch/hybrid_attn_experiment.py):**
     - `hybrid-falcon1a` (`Falcon1AAttention`): Scalar next-latent inner-product fast weight attention (`§4.3`, Fig. 7).
     - `hybrid-falcon3a` (`Falcon3AAttention`): Sliding-window mini-batch ($B=4$) inner-product attention with exact masked-parallel training (`§4.5–4.6`, Alg. 4) and $O(1)+O(B)$ recurrent inference.
     - `hybrid-falcon1` (`Falcon1Attention`): Scalar NLMS ridge-regression (Delta-rule) fast weight attention with exact chunk-parallel WY / Gram triangular solve (`§3.1/4.2`, Fig. 4, Alg. 1) and exact $O(1)$-state recurrent inference.

### Applicability to OSmund AI
- **Not for current pretrained GGUFs (`Actor Pro 4B`, `Cortex-4B`, `S1`, `OCR v2`):** Cannot retrofit onto pretrained Qwen3/GUI-Owl weights and has no `llama.cpp` runtime kernels yet. Cross-session continual learning remains owned by **Engram hashed-table updates** (proven `50×` less forgetting than LoRA in [glm54-and-complementary-learning.md](glm54-and-complementary-learning.md)) and **Pilot episodic memory**.
- **Directly useful for from-scratch `OSmund-Next` long-context ($\ge 16\text{k}$) hybrids:** Earlier plain GLA (`hybrid-2to1`) cut 4k KV cache by `2.82×` (`O(1)` at 32k+) at a `+0.0419 nat` loss vs `full-gqa`. Once `gpu.lock` frees up after `Cortex-4B` finishes training, run the matched 2-seed proxy A/B:
  ```bash
  python3 ai/tools/training/scratch/hybrid_attn_experiment.py \
      --manifest ~/obuntu-models/engram-proxy/shards16k/manifest.json \
      --out ~/obuntu-models/hybrid-falcon-proxy \
      --arms full-gqa,hybrid-2to1,hybrid-falcon1a,hybrid-falcon3a,hybrid-falcon1 \
      --seeds 0,1
  ```
- **CPU Verification:** [test_hybrid_attn_experiment.py](../../tools/training/scratch/tests/test_hybrid_attn_experiment.py) verifies strict causality, boundary sentinels, gradient flow, and machine-precision equivalence (`atol=1e-4`) between parallel/chunk-WY and exact $O(1)$ recurrent forward passes for all three Falcon variants.

---

## 2. Reasoning-Trace Privacy & Replay Hardening (`arXiv:2608.09867`)

- **Authors:** Alexander Panfilov et al., *Stealing Reasoning Traces from Proprietary LLM APIs* (`https://arxiv.org/abs/2608.09867`).
- **Threat model & defensive lessons adopted by OSmund AI:**
  1. **Hidden PII/secret leakage in opaque ciphertext (§4.1):** Plaintext scrubbers cannot inspect opaque cloud reasoning blobs (`encrypted_content`, `thoughtSignature`, `thinking.signature`, `redacted_thinking`, `reasoning_details`). Furthermore, asking an LLM to "anonymize/clean up" a session causes it to copy secrets into hidden reasoning.
  2. **Invisible prompt injections (§4.2):** Replaying foreign encrypted reasoning blocks across sessions or models lets attackers inject hidden instructions invisible to users and plaintext monitors.
  3. **Ephemeral & transparent local reasoning (§5.6):** Local models should not persist raw `<think>...</think>` chains into long-term memory, macros, or shared logs.

### Implemented OSmund Guardrails
- Shared zero-dependency sanitizer in [reasoning_guard.py](../../hub/lib/ai/reasoning_guard.py) (`strip_think_tags`, `redact_opaque_reasoning_text`, `strip_opaque_reasoning_obj`, `contains_opaque_reasoning`), verified by [reasoning_guard_tests.py](../../hub/lib/ai/reasoning_guard_tests.py):
  - **Outbound cloud replay guard ([providers.py](../../hub/lib/ai/providers.py)):** Strips opaque reasoning fields/blocks before any OpenAI-compat, Anthropic, or Gemini request, scrubs opaque blobs in `redact_text()`, and excludes Gemini `thought: true` parts from visible responses.
  - **Session import hygiene ([importers.py](../../hub/lib/ai/tasks/importers.py)):** Scrubs serialized opaque reasoning blobs during `redact()` and skips `thought: true` / reasoning block types in `_text_of()`.
  - **Ephemeral local memory ([episodic_memory.py](../../hub/lib/computer/episodic_memory.py), [trainrec.py](../../hub/lib/computer/trainrec.py)):** Strips `<think>...</think>` and opaque blobs before persisting local episodes or UI recordings.
  - **Dataset hygiene ([decontam.py](../../tools/datasets/decontam.py)):** Rejects training rows carrying leaked cloud opaque reasoning blobs (`why_drop` returns `"opaque-reasoning"`).
  - **Deterministic redaction policy:** Session scrubbing in OSmund (`osmund-core::redact_pii`, `providers.redact_text`, `importers.redact`) is strictly deterministic — never LLM-assisted.
